use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::{Error, GUID, Interface, Result};

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const PIXELS: usize = WIDTH * HEIGHT;
const NV12_BYTES: usize = PIXELS * 3 / 2;
const FPS: u32 = 30;
const FRAMES: usize = 30;
const FRAME_TICKS: i64 = 10_000_000 / FPS as i64;
const TARGET_BITRATE: u32 = 4_000_000;

pub(super) fn run() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let _runtime =
        Runtime::start().map_err(|error| format!("Media Foundation startup: {error}"))?;
    let mut pipeline = Pipeline::new().map_err(|error| format!("Codec configuration: {error}"))?;
    let mut bgra = vec![0; PIXELS * 4];
    let mut nv12 = vec![0; NV12_BYTES];
    let mut conversion = Duration::ZERO;
    for sequence in 0..FRAMES {
        fill_pattern(&mut bgra, sequence);
        let started = Instant::now();
        convert_bgra(&bgra, &mut nv12);
        conversion += started.elapsed();
        pipeline
            .encode(&nv12, sequence)
            .map_err(|error| format!("Frame {sequence}: {error}"))?;
    }
    pipeline
        .finish()
        .map_err(|error| format!("Codec drain or verification: {error}"))?;
    let rate = pipeline.encoded_bytes as f64 * 8.0 * f64::from(FPS) / FRAMES as f64;
    println!(
        "Media Foundation H.264 Baseline: {FRAMES} frames, {WIDTH}x{HEIGHT}, {FPS} fps nominal"
    );
    println!(
        "Encoded {} bytes ({:.2} Mbit/s for this sequence, {:.1} Mbit/s target)",
        pipeline.encoded_bytes,
        rate / 1e6,
        f64::from(TARGET_BITRATE) / 1e6
    );
    println!(
        "Mean per input frame: {:.2} ms BGRA to NV12, {:.2} ms encode, {:.2} ms decode",
        ms_per_frame(conversion),
        ms_per_frame(pipeline.encoder.elapsed),
        ms_per_frame(pipeline.decoder.elapsed)
    );
    println!(
        "Verified all decoded timestamps and dimensions. Worst frame mean error: {:.2}/255 luma, {:.2}/255 chroma",
        pipeline.worst_luma_error, pipeline.worst_chroma_error
    );
    Ok(())
}

fn ms_per_frame(elapsed: Duration) -> f64 {
    elapsed.as_secs_f64() * 1000.0 / FRAMES as f64
}

struct Runtime;

impl Runtime {
    fn start() -> Result<Self> {
        // This guard and all transforms stay on the calling thread.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(error);
            }
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // The transforms are dropped before the runtime guard.
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

struct Pipeline {
    encoder: Transform,
    decoder: Transform,
    encoded_bytes: usize,
    decoded: [bool; FRAMES],
    decoded_pixels: Vec<u8>,
    worst_luma_error: f64,
    worst_chroma_error: f64,
}

impl Pipeline {
    fn new() -> Result<Self> {
        let encoder = Transform::new(&CLSID_MSH264EncoderMFT, false)?;
        let decoder = Transform::new(&CLSID_MSH264DecoderMFT, true)?;
        let h264 = media_type(&MFVideoFormat_H264)?;
        let nv12 = media_type(&MFVideoFormat_NV12)?;
        // The built-in synchronous transforms have one input and output, both ID 0.
        unsafe {
            h264.SetUINT32(&MF_MT_AVG_BITRATE, TARGET_BITRATE)?;
            h264.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
            encoder.inner.SetOutputType(0, &h264, 0)?;
            encoder.inner.SetInputType(0, &nv12, 0)?;
            decoder
                .inner
                .SetInputType(0, &encoder.inner.GetOutputCurrentType(0)?, 0)?;
        }
        decoder.select_nv12()?;
        encoder.begin()?;
        decoder.begin()?;
        Ok(Self {
            encoder,
            decoder,
            encoded_bytes: 0,
            decoded: [false; FRAMES],
            decoded_pixels: vec![0; NV12_BYTES],
            worst_luma_error: 0.0,
            worst_chroma_error: 0.0,
        })
    }

    fn encode(&mut self, nv12: &[u8], index: usize) -> Result<()> {
        let sample = sample_with_bytes(nv12, index as i64 * FRAME_TICKS)?;
        self.encoder.input(&sample)?;
        self.deliver_encoded()
    }

    fn deliver_encoded(&mut self) -> Result<()> {
        while let Some(sample) = self.encoder.output()? {
            // The sample holds the encoder allocation throughout decoder submission.
            let bytes = unsafe { sample.GetTotalLength()? };
            if bytes == 0 {
                return Err(failure("Encoder emitted an empty sample"));
            }
            self.encoded_bytes += bytes as usize;
            self.decoder.input(&sample)?;
            self.verify_decoded()?;
        }
        Ok(())
    }

    fn verify_decoded(&mut self) -> Result<()> {
        while let Some(sample) = self.decoder.output()? {
            // The Windows decoder supplies presentation timestamps in 100 ns units.
            let timestamp = unsafe { sample.GetSampleTime()? };
            if timestamp < 0 || timestamp % FRAME_TICKS != 0 {
                return Err(failure("Decoded sample has an invalid timestamp"));
            }
            let index = (timestamp / FRAME_TICKS) as usize;
            let seen = self
                .decoded
                .get_mut(index)
                .ok_or_else(|| failure("Unexpected decoded frame"))?;
            if *seen {
                return Err(failure("Duplicate decoded timestamp"));
            }
            copy_decoded(&sample, &mut self.decoded_pixels)?;
            let absolute_error: u64 = self.decoded_pixels[..PIXELS]
                .iter()
                .enumerate()
                .map(|(position, &actual)| {
                    u64::from(actual.abs_diff(luma(pattern(
                        position % WIDTH,
                        position / WIDTH,
                        index,
                    ))))
                })
                .sum();
            let mean = absolute_error as f64 / PIXELS as f64;
            let chroma_error: u64 = self.decoded_pixels[PIXELS..]
                .chunks_exact(2)
                .enumerate()
                .map(|(position, actual)| {
                    // All synthetic color edges are aligned to the 2 × 2 samples.
                    let x = position % (WIDTH / 2) * 2;
                    let y = position / (WIDTH / 2) * 2;
                    let [b, g, r, _] = pattern(x, y, index);
                    let expected = chroma([i32::from(b), i32::from(g), i32::from(r)]);
                    u64::from(actual[0].abs_diff(expected[0]))
                        + u64::from(actual[1].abs_diff(expected[1]))
                })
                .sum();
            let chroma_mean = chroma_error as f64 / (NV12_BYTES - PIXELS) as f64;
            if mean > 8.0 || chroma_mean > 8.0 {
                return Err(failure("Decoded pixels diverge from the test image"));
            }
            self.worst_luma_error = self.worst_luma_error.max(mean);
            self.worst_chroma_error = self.worst_chroma_error.max(chroma_mean);
            *seen = true;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        self.encoder.drain()?;
        self.deliver_encoded()?;
        self.decoder.drain()?;
        self.verify_decoded()?;
        if !self.decoded.iter().all(|seen| *seen) || self.encoded_bytes == 0 {
            return Err(failure("Codec round trip lost frames"));
        }
        Ok(())
    }
}

struct Transform {
    inner: IMFTransform,
    elapsed: Duration,
    is_decoder: bool,
}

impl Transform {
    fn new(class: &GUID, is_decoder: bool) -> Result<Self> {
        // The caller holds the COM and Media Foundation initialization guard.
        let inner = unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER)? };
        Ok(Self {
            inner,
            elapsed: Duration::ZERO,
            is_decoder,
        })
    }

    fn select_nv12(&self) -> Result<()> {
        for index in 0..32 {
            // Only an advertised NV12 type of the requested geometry is accepted.
            unsafe {
                let kind = self.inner.GetOutputAvailableType(0, index)?;
                if kind.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12
                    && kind.GetUINT64(&MF_MT_FRAME_SIZE)? == packed(WIDTH as u32, HEIGHT as u32)
                {
                    return self.inner.SetOutputType(0, &kind, 0);
                }
            }
        }
        Err(failure("No matching decoder NV12 output type"))
    }

    fn begin(&self) -> Result<()> {
        // These messages have no payload.
        unsafe {
            self.inner
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            self.inner
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
        }
    }

    fn input(&mut self, sample: &IMFSample) -> Result<()> {
        let start = Instant::now();
        // The sample is valid for the duration of the call and COM holds it if needed.
        let result = unsafe { self.inner.ProcessInput(0, sample, 0) };
        self.elapsed += start.elapsed();
        result
    }

    fn output(&mut self) -> Result<Option<IMFSample>> {
        for _ in 0..4 {
            let start = Instant::now();
            let result = self.pull_output();
            self.elapsed += start.elapsed();
            match result {
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(error) if self.is_decoder && error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    self.select_nv12()?
                }
                result => return result.map(Some),
            }
        }
        Err(failure("Decoder repeatedly changed output format"))
    }

    fn pull_output(&self) -> Result<IMFSample> {
        // The transform describes whether it returns its own sample or needs a buffer.
        unsafe {
            let info = self.inner.GetOutputStreamInfo(0)?;
            let allocates = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
            let sample = if info.dwFlags & allocates != 0 {
                None
            } else {
                if info.cbSize == 0 || info.cbSize > 16 * 1024 * 1024 {
                    return Err(failure(
                        "Codec output buffer size is outside the diagnostic limit",
                    ));
                }
                let sample = MFCreateSample()?;
                let buffer = if info.cbAlignment <= 1 {
                    MFCreateMemoryBuffer(info.cbSize)?
                } else {
                    MFCreateAlignedMemoryBuffer(info.cbSize, info.cbAlignment - 1)?
                };
                sample.AddBuffer(&buffer)?;
                Some(sample)
            };
            let mut output = MFT_OUTPUT_DATA_BUFFER {
                pSample: ManuallyDrop::new(sample),
                ..Default::default()
            };
            let mut status = 0;
            let result =
                self.inner
                    .ProcessOutput(0, std::slice::from_mut(&mut output), &mut status);
            // Recover and release the COM references on success and on every error.
            let sample = ManuallyDrop::into_inner(output.pSample);
            drop(ManuallyDrop::into_inner(output.pEvents));
            result?;
            sample.ok_or_else(|| failure("Codec returned no output sample"))
        }
    }

    fn drain(&mut self) -> Result<()> {
        let started = Instant::now();
        // Input is complete and the synchronous transform now emits buffered output.
        let result = unsafe {
            self.inner
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.inner.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
        };
        self.elapsed += started.elapsed();
        result
    }
}

fn failure(message: &'static str) -> Error {
    Error::new(E_FAIL, message)
}

fn packed(first: u32, second: u32) -> u64 {
    (u64::from(first) << 32) | u64::from(second)
}

fn media_type(format: &GUID) -> Result<IMFMediaType> {
    // All attribute keys and values are fixed video settings for the diagnostic.
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, format)?;
        kind.SetUINT64(&MF_MT_FRAME_SIZE, packed(WIDTH as u32, HEIGHT as u32))?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, packed(FPS, 1))?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packed(1, 1))?;
        kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        kind.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        kind.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        kind.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        kind.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(kind)
    }
}

fn sample_with_bytes(bytes: &[u8], timestamp: i64) -> Result<IMFSample> {
    let len = u32::try_from(bytes.len()).map_err(|_| Error::from_hresult(E_INVALIDARG))?;
    // The buffer is exclusively owned here. Its lock guarantees the reported capacity.
    unsafe {
        let buffer = MFCreateMemoryBuffer(len)?;
        let mut data = std::ptr::null_mut();
        let mut available = 0;
        buffer.Lock(&mut data, Some(&mut available), None)?;
        let fits = !data.is_null() && available >= len;
        if fits {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
        }
        buffer.Unlock()?;
        if !fits {
            return Err(failure("Input buffer capacity is too small"));
        }
        buffer.SetCurrentLength(len)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(timestamp)?;
        sample.SetSampleDuration(FRAME_TICKS)?;
        Ok(sample)
    }
}

fn copy_decoded(sample: &IMFSample, dest: &mut [u8]) -> Result<()> {
    // The destination is sized for the negotiated NV12 type. 2D buffers expose a
    // packed copy even when the original surfaces have row padding.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        if let Ok(surface) = buffer.cast::<IMF2DBuffer>() {
            if surface.GetContiguousLength()? as usize != dest.len() {
                return Err(failure("Decoded surface has an unexpected size"));
            }
            return surface.ContiguousCopyTo(dest);
        }
        let mut data = std::ptr::null_mut();
        let mut len = 0;
        buffer.Lock(&mut data, None, Some(&mut len))?;
        let fits = !data.is_null() && len as usize == dest.len();
        if fits {
            std::ptr::copy_nonoverlapping(data, dest.as_mut_ptr(), dest.len());
        }
        buffer.Unlock()?;
        if !fits {
            return Err(failure("Decoded NV12 buffer has an unexpected size"));
        }
        Ok(())
    }
}

fn pattern(x: usize, y: usize, sequence: usize) -> [u8; 4] {
    let column = (x + sequence * 16) / 80;
    [
        (column * 37 % 256) as u8,
        ((y / 48) * 23 % 256) as u8,
        ((column * 23 + y / 64 * 31) % 256) as u8,
        255,
    ]
}

fn fill_pattern(bgra: &mut [u8], sequence: usize) {
    for (position, pixel) in bgra.chunks_exact_mut(4).enumerate() {
        pixel.copy_from_slice(&pattern(position % WIDTH, position / WIDTH, sequence));
    }
}

fn luma([b, g, r, _]: [u8; 4]) -> u8 {
    ((47 * u32::from(r) + 157 * u32::from(g) + 16 * u32::from(b) + 128) / 256 + 16) as u8
}

fn chroma([b, g, r]: [i32; 3]) -> [u8; 2] {
    [
        (128 + ((112 * b - 86 * g - 26 * r + 128) >> 8).clamp(-112, 112)) as u8,
        (128 + ((112 * r - 102 * g - 10 * b + 128) >> 8).clamp(-112, 112)) as u8,
    ]
}

fn convert_bgra(bgra: &[u8], nv12: &mut [u8]) {
    let (y_plane, uv_plane) = nv12.split_at_mut(PIXELS);
    for (y, (row, output)) in bgra
        .chunks_exact(WIDTH * 8)
        .zip(uv_plane.chunks_exact_mut(WIDTH))
        .enumerate()
    {
        let (top, bottom) = row.split_at(WIDTH * 4);
        for (x, uv) in output.chunks_exact_mut(2).enumerate() {
            let start = x * 8;
            let mut sum = [0; 3];
            for (dy, source) in [top, bottom].into_iter().enumerate() {
                for dx in 0..2 {
                    let offset = start + dx * 4;
                    let pixel = [
                        source[offset],
                        source[offset + 1],
                        source[offset + 2],
                        source[offset + 3],
                    ];
                    y_plane[(y * 2 + dy) * WIDTH + x * 2 + dx] = luma(pixel);
                    for (total, component) in sum.iter_mut().zip(pixel) {
                        *total += i32::from(component);
                    }
                }
            }
            uv.copy_from_slice(&chroma(sum.map(|value| (value + 2) / 4)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_conversion_keeps_limited_range_and_uv_order() {
        let mut bgra = vec![0; PIXELS * 4];
        for row in 0..2 {
            for column in 0..4 {
                let color = if column < 2 {
                    [0, 0, 255, 255]
                } else {
                    [255, 255, 255, 255]
                };
                let offset = (row * WIDTH + column) * 4;
                bgra[offset..offset + 4].copy_from_slice(&color);
            }
        }
        let mut converted = vec![0; NV12_BYTES];
        convert_bgra(&bgra, &mut converted);
        assert_eq!(&converted[..5], &[63, 63, 235, 235, 16]);
        assert_eq!(
            &converted[PIXELS..PIXELS + 6],
            &[102, 240, 128, 128, 128, 128]
        );
    }
}
