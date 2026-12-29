//! Hardware video engine diagnostic (ADR-002): lists hardware encoders per GPU,
//! then converts moving GPU frames to NV12 and encodes them on each GPU's encoder.
//! H.264 output is decoded in software and compared with a CPU reference.

#[cfg(windows)]
#[path = "../../codec.rs"]
#[allow(dead_code)]
mod codec;
#[cfg(windows)]
#[path = "../../gpu_video.rs"]
#[allow(dead_code)]
mod gpu_video;

/// Asks NVIDIA Optimus to run this process on the discrete GPU.
#[cfg(windows)]
#[unsafe(no_mangle)]
#[used]
pub static NvOptimusEnablement: u32 = 1;

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    engine::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The hardware codec diagnostic requires Windows.");
    std::process::exit(1);
}

#[cfg(windows)]
mod engine {
    use crate::codec::{Runtime, Settings, StreamDecoder, convert_bgra};
    use crate::gpu_video::{Converter, HardwareEncoder, VideoCodec, hardware_encoders};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1};
    use windows::core::Result;

    const SOURCE: (u32, u32) = (1920, 1080);
    const PATTERN_WIDTH: u32 = SOURCE.0 * 2;
    const FRAMES: usize = 240;
    const MODES: [(u32, u32, u32, u32); 3] = [
        (1280, 720, 60, 10_000_000),
        (1920, 1080, 60, 20_000_000),
        (1920, 1080, 120, 35_000_000),
    ];

    pub(super) fn run() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let _runtime = Runtime::start()?;
        // Drivers that wait with Sleep(1) otherwise round each wait up to 15.6 ms.
        unsafe { windows::Win32::Media::timeBeginPeriod(1) };
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
        let mut index = 0;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
            index += 1;
            let desc = unsafe { adapter.GetDesc1()? };
            let name = String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .to_string();
            if desc.Flags & 2 != 0 {
                continue; // DXGI_ADAPTER_FLAG_SOFTWARE
            }
            let device = create_device(&adapter)?;
            println!("\nGPU: {name}");
            let mut encoders = Vec::new();
            for codec in VideoCodec::ALL {
                encoders.extend(hardware_encoders(codec, &device)?);
            }
            for info in &encoders {
                println!("  encoder: {} {}", info.codec.name(), info.name);
            }
            for info in &encoders {
                for (width, height, fps, bitrate) in MODES {
                    let settings = Settings {
                        width: width as usize,
                        height: height as usize,
                        fps,
                        bitrate,
                        low_latency: true,
                    };
                    match measure(&device, info, settings) {
                        Ok(report) => println!("  {} {}", info.codec.name(), report),
                        Err(error) => println!(
                            "  {} {width}x{height}@{fps}: FAILED {error}",
                            info.codec.name()
                        ),
                    }
                }
            }
        }
        Ok(())
    }

    fn create_device(adapter: &IDXGIAdapter1) -> Result<ID3D11Device> {
        let mut device = None;
        // The adapter and output slot live through the call.
        unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
        }
        let device = device.ok_or_else(|| crate::codec::failure("No D3D11 device"))?;
        let context = unsafe { device.GetImmediateContext()? };
        let _ = unsafe {
            context
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true)
        };
        Ok(device)
    }

    use windows::core::Interface;

    fn texture(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        data: Option<&[u8]>,
    ) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let initial = data.map(|bytes| D3D11_SUBRESOURCE_DATA {
            pSysMem: bytes.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        });
        let mut texture = None;
        // The initial data outlives the call and matches the descriptor's size.
        unsafe {
            device.CreateTexture2D(
                &desc,
                initial.as_ref().map(|d| d as *const _),
                Some(&mut texture),
            )?
        };
        texture.ok_or_else(|| crate::codec::failure("No texture"))
    }

    /// A wide pattern with gradients, text-like stripes and noise. Each frame
    /// scrolls a 1920-wide window over it, so every frame differs.
    fn pattern() -> Vec<u8> {
        let (w, h) = (PATTERN_WIDTH as usize, SOURCE.1 as usize);
        let mut bytes = vec![0; w * h * 4];
        let mut seed = 0x2545_f491_u32;
        for y in 0..h {
            for x in 0..w {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let noise = (seed & 31) as u8;
                let stripe = if (y / 12) % 3 == 0 && (x / 6) % 5 != 0 {
                    180
                } else {
                    0
                };
                let i = (y * w + x) * 4;
                bytes[i] = ((x * 255 / w) as u8).saturating_add(noise); // B
                bytes[i + 1] = ((y * 255 / h) as u8).wrapping_add(stripe); // G
                bytes[i + 2] = (((x + y) * 255 / (w + h)) as u8) ^ noise; // R
                bytes[i + 3] = 255;
            }
        }
        bytes
    }

    fn offset(frame: usize) -> u32 {
        (frame as u32 * 8) % (PATTERN_WIDTH - SOURCE.0)
    }

    fn measure(
        device: &ID3D11Device,
        info: &crate::gpu_video::EncoderInfo,
        settings: Settings,
    ) -> Result<String> {
        let context = unsafe { device.GetImmediateContext()? };
        let pattern_bytes = pattern();
        let pattern = texture(device, PATTERN_WIDTH, SOURCE.1, Some(&pattern_bytes))?;
        let source = texture(device, SOURCE.0, SOURCE.1, None)?;
        let output = (settings.width as u32, settings.height as u32);
        let mut converter = Converter::new(device, SOURCE, output)?;
        let mut encoder = HardwareEncoder::new(info, device, settings)?;
        let mut decoder = if info.codec == VideoCodec::H264 {
            // The check decoder is optional; the phone decodes the real stream.
            StreamDecoder::new(settings).ok()
        } else {
            None
        };
        // Frames are paced at the mode's rate, like a live screen; the time
        // from copy start to the encoded unit is the engine's latency.
        let interval = Duration::from_secs_f64(1.0 / f64::from(settings.fps));
        let mut submitted = std::collections::VecDeque::new();
        let mut times = Vec::with_capacity(FRAMES);
        let mut convert_times = Vec::with_capacity(FRAMES);
        let mut push_times = Vec::with_capacity(FRAMES);
        let mut bytes = 0usize;
        let mut units = 0usize;
        let mut stream = Vec::with_capacity(FRAMES);
        let mut first_unit_ok = false;
        let mut handle = |out: Vec<(i64, Vec<u8>)>,
                          submitted: &mut std::collections::VecDeque<(i64, Instant)>|
         -> Result<()> {
            let now = Instant::now();
            for (timestamp, unit) in out {
                while let Some(&(sent, at)) = submitted.front() {
                    if sent > timestamp {
                        break;
                    }
                    submitted.pop_front();
                    if sent == timestamp {
                        times.push(now - at);
                    }
                }
                if units == 0 {
                    first_unit_ok = starts_with_parameter_sets(&unit, info.codec);
                }
                units += 1;
                bytes += unit.len();
                stream.push((timestamp, unit));
            }
            Ok(())
        };
        let started = Instant::now();
        for frame in 0..FRAMES {
            if let Some(wait) =
                (started + interval * frame as u32).checked_duration_since(Instant::now())
            {
                std::thread::sleep(wait);
            }
            let x = offset(frame);
            let region = D3D11_BOX {
                left: x,
                top: 0,
                front: 0,
                right: x + SOURCE.0,
                bottom: SOURCE.1,
                back: 1,
            };
            let t0 = Instant::now();
            // Both textures belong to this device; the region lies inside the pattern.
            unsafe {
                context.CopySubresourceRegion(&source, 0, 0, 0, 0, &pattern, 0, Some(&region))
            };
            let nv12 = converter.convert(&source)?;
            let t1 = Instant::now();
            convert_times.push(t1 - t0);
            let timestamp = frame as i64 * settings.ticks();
            let out = encoder.push(&nv12, timestamp)?;
            push_times.push(t1.elapsed());
            submitted.push_back((timestamp, t0));
            handle(out, &mut submitted)?;
            let out = encoder.wait_output(started + interval * (frame as u32 + 1))?;
            handle(out, &mut submitted)?;
        }
        let out = encoder.wait_output(Instant::now() + Duration::from_millis(300))?;
        handle(out, &mut submitted)?;
        let wall = started.elapsed();
        // Decoding runs after timing so the check does not slow the encoder down.
        let mut decoded = 0usize;
        let mut last_picture = None;
        let mut decode_error = None;
        if let Some(decoder) = decoder.as_mut() {
            for (timestamp, unit) in &stream {
                match decoder.push_latest(unit, *timestamp) {
                    Ok(Some(picture)) => {
                        decoded += 1;
                        last_picture =
                            Some(((timestamp / settings.ticks()) as usize, picture.to_vec()));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        decode_error = Some(error);
                        break;
                    }
                }
            }
        }
        if times.is_empty() {
            return Err(crate::codec::failure("Encoder produced no units"));
        }
        times.sort();
        let mean = times.iter().sum::<Duration>() / times.len() as u32;
        let p95 = times[times.len() * 95 / 100];
        let rate = bytes as f64 * 8.0 * f64::from(settings.fps) / FRAMES as f64 / 1e6;
        let mut report = format!(
            "{}x{}@{}: {}/{FRAMES} units, latency mean {:.2} ms, p95 {:.2} ms, max {:.2} ms (copy+convert+encode), {:.0} fps paced, {:.1} Mbit/s (target {:.0}), parameter sets first: {}",
            settings.width,
            settings.height,
            settings.fps,
            units,
            ms(mean),
            ms(p95),
            ms(*times.last().unwrap_or(&Duration::ZERO)),
            FRAMES as f64 / wall.as_secs_f64(),
            rate,
            f64::from(settings.bitrate) / 1e6,
            if first_unit_ok { "yes" } else { "NO" },
        );
        report += &format!(
            ", convert mean {:.2} ms, push mean {:.2} ms (input wait), rejected properties: {:?}",
            ms(convert_times.iter().sum::<Duration>() / FRAMES as u32),
            ms(push_times.iter().sum::<Duration>() / FRAMES as u32),
            encoder.rejected,
        );
        if decoder.is_some() {
            report += &format!(", software decoded {decoded}/{FRAMES}");
            if let Some(error) = decode_error {
                report += &format!(" (decoder stopped: {error})");
            }
            if settings.width as u32 == SOURCE.0
                && settings.height as u32 == SOURCE.1
                && let Some((frame, picture)) = last_picture
            {
                report += &format!(
                    ", last decoded frame luma error {:.2}/255",
                    luma_error(&pattern_bytes, frame, &picture)
                );
            }
        }
        Ok(report)
    }

    fn luma_error(pattern: &[u8], frame: usize, picture: &[u8]) -> f64 {
        const W: usize = SOURCE.0 as usize;
        const H: usize = SOURCE.1 as usize;
        let x = offset(frame) as usize;
        let mut bgra = vec![0; W * H * 4];
        for y in 0..H {
            let src = (y * PATTERN_WIDTH as usize + x) * 4;
            bgra[y * W * 4..(y + 1) * W * 4].copy_from_slice(&pattern[src..src + W * 4]);
        }
        let mut reference = vec![0; W * H * 3 / 2];
        convert_bgra::<W, H>(&bgra, &mut reference);
        let total: u64 = reference[..W * H]
            .iter()
            .zip(&picture[..W * H])
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        total as f64 / (W * H) as f64
    }

    /// The first access unit must carry SPS/PPS (H.264) or VPS (HEVC) so the
    /// phone can configure its decoder. AV1 starts with a sequence header OBU.
    fn starts_with_parameter_sets(unit: &[u8], codec: VideoCodec) -> bool {
        // An access unit delimiter may come first, so look at every start code.
        let mut nals = unit
            .windows(4)
            .enumerate()
            .filter(|(_, w)| *w == [0, 0, 0, 1])
            .filter_map(|(i, _)| unit.get(i + 4).copied());
        match codec {
            VideoCodec::H264 => nals.any(|b| b & 0x1f == 7),
            VideoCodec::Hevc => nals.any(|b| (b >> 1) & 0x3f == 32),
            VideoCodec::Av1 => unit
                .first()
                .is_some_and(|b| (b >> 3) & 0xf == 2 || (b >> 3) & 0xf == 1),
        }
    }

    fn ms(d: Duration) -> f64 {
        d.as_secs_f64() * 1000.0
    }
}
