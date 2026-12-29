use std::time::{Duration, Instant};
use windows::Graphics::Capture::Direct3D11CaptureFrame;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::core::{Error, Interface, Result};

pub(crate) const WIDTH: usize = 448;
pub(crate) const HEIGHT: usize = 256;
#[derive(Clone, Copy)]
pub(crate) struct Profile {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) interval: Duration,
}

pub(crate) const DEFAULT_PROFILE: Profile = Profile {
    width: WIDTH,
    height: HEIGHT,
    interval: Duration::from_millis(125),
};

pub(crate) struct Image {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) pixels: Vec<u8>,
}

pub(crate) struct Readback {
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    staging: Option<ID3D11Texture2D>,
    size: SizeInt32,
    pending: Option<Instant>,
    next_copy: Option<Duration>,
    profile: Profile,
}

impl Readback {
    pub(crate) fn new(device: ID3D11Device, size: SizeInt32, profile: Profile) -> Result<Self> {
        // Windows Graphics Capture can also use the device. Enable runtime protection
        // before starting its session. Our own context operations are serialized as well.
        let context = unsafe { device.GetImmediateContext()? };
        let multithread = context.cast::<ID3D11Multithread>()?;
        let _ = unsafe { multithread.SetMultithreadProtected(true) };
        Ok(Self {
            context,
            device,
            staging: None,
            size,
            pending: None,
            next_copy: None,
            profile,
        })
    }

    pub(crate) fn interval(&self) -> Duration {
        self.profile.interval
    }

    pub(crate) fn set_bounds(&mut self, width: usize, height: usize) {
        self.profile.width = width;
        self.profile.height = height;
    }
    pub(crate) fn resize(&mut self, size: SizeInt32) {
        self.staging = None;
        self.size = size;
        self.pending = None;
        self.next_copy = None;
    }

    pub(crate) fn offer(
        &mut self,
        frame: &Direct3D11CaptureFrame,
        timestamp: i64,
        arrived: Instant,
    ) -> Result<()> {
        // Frame callbacks can wake late or in bursts. Pace the copies by the
        // source presentation time instead of the callback arrival time.
        let presented = Duration::from_nanos((timestamp.max(0) as u64).saturating_mul(100));
        if self.pending.is_some() {
            return Ok(());
        }
        let Some(next_copy) = advance_copy(self.next_copy, presented, self.profile.interval) else {
            return Ok(());
        };
        let access = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?;
        // The frame keeps the source surface alive through the copy submission.
        let texture = unsafe { access.GetInterface::<ID3D11Texture2D>()? };
        self.submit(&texture, arrived)?;
        self.next_copy = Some(next_copy);
        Ok(())
    }

    fn submit(&mut self, texture: &ID3D11Texture2D, captured: Instant) -> Result<()> {
        let width = self.size.Width as u32;
        let height = self.size.Height as u32;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // The device writes to the descriptor for this valid texture.
        unsafe { texture.GetDesc(&mut desc) };
        if desc.Width < width
            || desc.Height < height
            || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || desc.SampleDesc.Count != 1
        {
            return Err(Error::new(E_INVALIDARG, "Unsupported preview texture"));
        }
        if self.staging.is_none() {
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            // The descriptor and writable output slot live through this call.
            unsafe {
                self.device
                    .CreateTexture2D(&staging_desc, None, Some(&mut self.staging))?
            };
        }
        let staging = self
            .staging
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let region = D3D11_BOX {
            right: width,
            bottom: height,
            back: 1,
            ..Default::default()
        };
        // Copy only the valid content. Flush submits work without waiting for completion.
        unsafe {
            self.context
                .CopySubresourceRegion(staging, 0, 0, 0, 0, texture, 0, Some(&region));
            self.context.Flush();
        }
        self.pending = Some(captured);
        Ok(())
    }

    pub(crate) fn poll(&mut self) -> Result<Option<(Image, Instant)>> {
        let Some(captured) = self.pending else {
            return Ok(None);
        };
        let staging = self
            .staging
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let mut mapping = D3D11_MAPPED_SUBRESOURCE::default();
        // This valid CPU-readable staging resource is serialized with the copy path.
        match unsafe {
            self.context.Map(
                staging,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut mapping),
            )
        } {
            Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(None),
            result => result?,
        }
        self.pending = None;
        let width = self.size.Width as usize;
        let height = self.size.Height as usize;
        let stride = mapping.RowPitch as usize;
        let image = if !mapping.pData.is_null() && stride >= width * 4 {
            let extent = (height - 1) * stride + width * 4;
            // D3D guarantees the mapped texture rows and row pitch until Unmap.
            let bytes = unsafe { std::slice::from_raw_parts(mapping.pData.cast::<u8>(), extent) };
            Ok(downsample(bytes, width, height, stride, self.profile))
        } else {
            Err(Error::new(E_FAIL, "Invalid mapped preview texture"))
        };
        // No borrowed bytes escape the copy above.
        unsafe { self.context.Unmap(staging, 0) };
        image.map(|image| Some((image, captured)))
    }
}

pub(crate) fn advance_copy(
    next: Option<Duration>,
    presented: Duration,
    interval: Duration,
) -> Option<Duration> {
    let next = next.unwrap_or(presented);
    let jitter = if interval < Duration::from_millis(20) {
        Duration::from_millis(1)
    } else {
        Duration::ZERO
    };
    if presented + jitter < next {
        return None;
    }
    // Resume at the current frame after a pause without trying to catch up.
    Some(if presented.saturating_sub(next) >= interval {
        presented + interval
    } else {
        next + interval
    })
}

fn downsample(
    source: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    profile: Profile,
) -> Image {
    let Profile {
        width: max_width,
        height: max_height,
        ..
    } = profile;
    let (out_width, out_height) = if width <= max_width && height <= max_height {
        (width, height)
    } else if width * max_height >= height * max_width {
        (max_width, (height * max_width / width).max(1))
    } else {
        ((width * max_height / height).max(1), max_height)
    };
    let mut pixels = vec![0; out_width * out_height * 4];
    let columns: Vec<_> = if width == out_width {
        Vec::new()
    } else {
        (0..out_width).map(|x| x * width / out_width * 4).collect()
    };
    for (y, row) in pixels.chunks_exact_mut(out_width * 4).enumerate() {
        let source_row = y * height / out_height * stride;
        if width == out_width {
            row.copy_from_slice(&source[source_row..source_row + row.len()]);
            continue;
        }
        for (pixel, &column) in row.chunks_exact_mut(4).zip(&columns) {
            let offset = source_row + column;
            pixel.copy_from_slice(&source[offset..offset + 4]);
        }
    }
    Image {
        width: out_width,
        height: out_height,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_nominal_sixty_hz_with_presentation_jitter() {
        let interval = Duration::from_nanos(1_000_000_000 / 60);
        let mut next = None;
        for i in 0..120 {
            // 59.94 Hz with alternating early and late presentation times.
            let offset = if i % 2 == 0 { 0 } else { 750_000 };
            let timestamp = Duration::from_nanos(i * 16_683_333 - offset);
            next = Some(advance_copy(next, timestamp, interval).unwrap());
        }
        let same_presentation = Duration::from_nanos(119 * 16_683_333 - 750_000);
        assert!(advance_copy(next, same_presentation, interval).is_none());
        let resume = Duration::from_secs(4);
        assert_eq!(
            advance_copy(next, resume, interval),
            Some(resume + interval)
        );
    }

    #[test]
    fn preview_uses_row_pitch_and_preserves_top_down_order() {
        let source = [1, 2, 3, 255, 99, 99, 99, 99, 4, 5, 6, 255];
        let image = downsample(&source, 1, 2, 8, DEFAULT_PROFILE);
        assert_eq!((image.width, image.height), (1, 2));
        assert_eq!(image.pixels, [1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn portrait_preview_remains_bounded_and_keeps_its_aspect_ratio() {
        let image = downsample(
            &vec![0; 540 * 1080 * 4],
            540,
            1080,
            540 * 4,
            DEFAULT_PROFILE,
        );
        assert_eq!((image.width, image.height), (128, 256));
        assert_eq!(image.pixels.len(), 128 * 256 * 4);
    }

    #[test]
    fn synthetic_d3d_texture_round_trips_through_nonblocking_readback() -> Result<()> {
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;

        let mut device = None;
        // WARP makes this deterministic without requiring a specific physical adapter.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
        }
        let device = device.ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let size = SizeInt32 {
            Width: 2,
            Height: 2,
        };
        let mut reader = Readback::new(device.clone(), size, DEFAULT_PROFILE)?;
        let bytes = [1u8, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255];
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 2,
            Height: 2,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: bytes.as_ptr().cast(),
            SysMemPitch: 8,
            SysMemSlicePitch: 16,
        };
        let mut texture = None;
        // The input array contains both rows and lives through texture creation.
        unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture))? };
        let texture = texture.ok_or_else(|| Error::from_hresult(E_FAIL))?;
        reader.submit(&texture, Instant::now())?;
        let deadline = Instant::now() + Duration::from_secs(2);
        let image = loop {
            if let Some((image, _)) = reader.poll()? {
                break image;
            }
            if Instant::now() >= deadline {
                return Err(Error::new(E_FAIL, "Synthetic preview readback timed out"));
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(image.pixels, bytes);
        assert!(reader.poll()?.is_none());
        reader.submit(&texture, Instant::now())?;
        reader.resize(SizeInt32 {
            Width: 1,
            Height: 1,
        });
        assert!(reader.poll()?.is_none());
        Ok(())
    }
}
