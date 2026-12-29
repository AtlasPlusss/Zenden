use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, VARIANT_TRUE};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Variant::{
    VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_UI4,
};
use windows::core::{Error, GUID, Interface, Result};

pub(crate) struct Runtime;

impl Runtime {
    pub(crate) fn start() -> Result<Self> {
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

#[derive(Clone, Copy)]
pub(crate) struct Settings {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) fps: u32,
    pub(crate) bitrate: u32,
    pub(crate) low_latency: bool,
}

impl Settings {
    pub(crate) fn ticks(self) -> i64 {
        10_000_000 / i64::from(self.fps)
    }

    fn pixels(self) -> usize {
        self.width * self.height
    }
}

pub(crate) struct Codec {
    encoder: Transform,
    decoder: Transform,
    decoded_nv12: Vec<u8>,
    settings: Settings,
    pub(crate) encoded_bytes: usize,
    // Release both transforms before shutting down Media Foundation and COM.
    _runtime: Runtime,
}

impl Codec {
    pub(crate) fn new(settings: Settings) -> Result<Self> {
        let runtime = Runtime::start()?;
        let encoder = Transform::encoder(settings)?;
        // The encoder's negotiated type carries the stream's format attributes.
        let negotiated = unsafe { encoder.inner.GetOutputCurrentType(0)? };
        let decoder = Transform::decoder(settings, &negotiated)?;
        Ok(Self {
            encoder,
            decoder,
            decoded_nv12: vec![0; settings.pixels() * 3 / 2],
            settings,
            encoded_bytes: 0,
            _runtime: runtime,
        })
    }

    pub(crate) fn push(
        &mut self,
        nv12: &[u8],
        timestamp: i64,
        mut decoded: impl FnMut(i64, &[u8]) -> Result<()>,
    ) -> Result<()> {
        if nv12.len() != self.decoded_nv12.len() {
            return Err(failure("Unexpected NV12 input size"));
        }
        let sample = sample_with_bytes(nv12, timestamp, self.settings.ticks())?;
        self.encoder.input(&sample)?;
        self.deliver_encoded(&mut decoded)
    }

    #[allow(dead_code)] // Used by the standalone diagnostic, while live Stop discards queued data.
    pub(crate) fn finish(
        &mut self,
        mut decoded: impl FnMut(i64, &[u8]) -> Result<()>,
    ) -> Result<()> {
        self.encoder.drain()?;
        self.deliver_encoded(&mut decoded)?;
        self.decoder.drain()?;
        self.deliver_decoded(&mut decoded)
    }

    #[allow(dead_code)] // The standalone diagnostic reports stage timings separately.
    pub(crate) fn times(&self) -> (Duration, Duration) {
        (self.encoder.elapsed, self.decoder.elapsed)
    }

    fn deliver_encoded(
        &mut self,
        decoded: &mut impl FnMut(i64, &[u8]) -> Result<()>,
    ) -> Result<()> {
        while let Some(sample) = self.encoder.output()? {
            // The sample holds the encoder allocation throughout decoder submission.
            let bytes = unsafe { sample.GetTotalLength()? };
            if bytes == 0 {
                return Err(failure("Encoder emitted an empty sample"));
            }
            self.encoded_bytes = self.encoded_bytes.saturating_add(bytes as usize);
            self.decoder.input(&sample)?;
            self.deliver_decoded(decoded)?;
        }
        Ok(())
    }

    fn deliver_decoded(
        &mut self,
        decoded: &mut impl FnMut(i64, &[u8]) -> Result<()>,
    ) -> Result<()> {
        while let Some(sample) = self.decoder.output()? {
            // Media Foundation timestamps use units of 100 ns.
            let timestamp = unsafe { sample.GetSampleTime()? };
            copy_decoded(&sample, &mut self.decoded_nv12)?;
            decoded(timestamp, &self.decoded_nv12)?;
        }
        Ok(())
    }
}

// The same source is compiled into the desktop and each standalone diagnostic.
#[allow(dead_code)]
pub(crate) struct StreamEncoder {
    transform: Transform,
    settings: Settings,
    _runtime: Runtime,
}

#[allow(dead_code)]
impl StreamEncoder {
    pub(crate) fn new(settings: Settings) -> Result<Self> {
        let runtime = Runtime::start()?;
        Ok(Self {
            transform: Transform::encoder(settings)?,
            settings,
            _runtime: runtime,
        })
    }

    pub(crate) fn push(&mut self, nv12: &[u8], timestamp: i64, maximum: usize) -> Result<Vec<u8>> {
        if nv12.len() != self.settings.pixels() * 3 / 2 {
            return Err(failure("Unexpected NV12 input size"));
        }
        self.transform
            .input(&sample_with_bytes(nv12, timestamp, self.settings.ticks())?)?;
        let sample = self
            .transform
            .output()?
            .ok_or_else(|| failure("Encoder delayed a low-latency frame"))?;
        // This diagnostic requires exactly one complete access unit per input frame.
        if unsafe { sample.GetSampleTime()? } != timestamp || self.transform.output()?.is_some() {
            return Err(failure("Encoder output did not match the submitted frame"));
        }
        let len = unsafe { sample.GetTotalLength()? } as usize;
        if len == 0 || len > maximum {
            return Err(failure(
                "Encoded frame length is outside the diagnostic limit",
            ));
        }
        let mut bytes = vec![0; len];
        copy_decoded(&sample, &mut bytes)?;
        Ok(bytes)
    }
}

#[allow(dead_code)]
pub(crate) struct StreamDecoder {
    transform: Transform,
    pixels: Vec<u8>,
    settings: Settings,
    _runtime: Runtime,
}

#[allow(dead_code)]
impl StreamDecoder {
    pub(crate) fn new(settings: Settings) -> Result<Self> {
        let runtime = Runtime::start()?;
        let input = media_type(&MFVideoFormat_H264, settings)?;
        Ok(Self {
            transform: Transform::decoder(settings, &input)?,
            pixels: vec![0; settings.pixels() * 3 / 2],
            settings,
            _runtime: runtime,
        })
    }

    pub(crate) fn push_latest(&mut self, bytes: &[u8], timestamp: i64) -> Result<Option<&[u8]>> {
        self.transform
            .input(&sample_with_bytes(bytes, timestamp, self.settings.ticks())?)?;
        let mut latest = None;
        // AVC hardware encoders can deliver pictures that the decoder buffers
        // until subsequent input. Present only the most recent decoded picture.
        for _ in 0..16 {
            match self.transform.output()? {
                Some(frame) => latest = Some(frame),
                None => {
                    if let Some(frame) = latest {
                        copy_decoded(&frame, &mut self.pixels)?;
                        return Ok(Some(&self.pixels));
                    }
                    return Ok(None);
                }
            }
        }
        Err(failure("Decoder returned too many pending pictures"))
    }

    pub(crate) fn push(&mut self, bytes: &[u8], timestamp: i64) -> Result<&[u8]> {
        self.transform
            .input(&sample_with_bytes(bytes, timestamp, self.settings.ticks())?)?;
        let sample = self
            .transform
            .output()?
            .ok_or_else(|| failure("Decoder delayed a low-latency frame"))?;
        if unsafe { sample.GetSampleTime()? } != timestamp || self.transform.output()?.is_some() {
            return Err(failure("Decoder output did not match the submitted frame"));
        }
        copy_decoded(&sample, &mut self.pixels)?;
        Ok(&self.pixels)
    }
}

struct Transform {
    inner: IMFTransform,
    elapsed: Duration,
    decode_size: Option<u64>,
}

impl Transform {
    fn encoder(settings: Settings) -> Result<Self> {
        let encoder = Self::new(&CLSID_MSH264EncoderMFT, None)?;
        let h264 = media_type(&MFVideoFormat_H264, settings)?;
        let nv12 = media_type(&MFVideoFormat_NV12, settings)?;
        if settings.low_latency {
            encoder.set_low_latency(false)?;
        }
        if settings.fps >= 60 {
            let value = VARIANT {
                Anonymous: VARIANT_0 {
                    Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                        vt: VT_UI4,
                        Anonymous: VARIANT_0_0_0 { ulVal: 0 },
                        ..Default::default()
                    }),
                },
            };
            // The fast profile favors lighter motion estimation at the higher USB bitrate.
            let api = encoder.inner.cast::<ICodecAPI>()?;
            unsafe { api.SetValue(&CODECAPI_AVEncCommonQualityVsSpeed, &value)? };
        }
        // The built-in encoder uses stream zero and requires an output type first.
        unsafe {
            h264.SetUINT32(&MF_MT_AVG_BITRATE, settings.bitrate)?;
            h264.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
            encoder.inner.SetOutputType(0, &h264, 0)?;
            encoder.inner.SetInputType(0, &nv12, 0)?;
        }
        encoder.begin()?;
        Ok(encoder)
    }

    fn decoder(settings: Settings, input: &IMFMediaType) -> Result<Self> {
        let size = packed(settings.width as u32, settings.height as u32);
        let decoder = Self::new(&CLSID_MSH264DecoderMFT, Some(size))?;
        if settings.low_latency {
            decoder.set_low_latency(true)?;
        }
        // The decoder requires its input type before negotiating output on stream zero.
        unsafe { decoder.inner.SetInputType(0, input, 0)? };
        decoder.select_nv12(size)?;
        decoder.begin()?;
        Ok(decoder)
    }
    fn set_low_latency(&self, decoder: bool) -> Result<()> {
        // The Microsoft H.264 decoder takes a UI4. The encoder takes VARIANT_BOOL.
        // Both variants hold scalar values and do not own COM or string allocations.
        let value = VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: if decoder { VT_UI4 } else { VT_BOOL },
                    Anonymous: if decoder {
                        VARIANT_0_0_0 { ulVal: 1 }
                    } else {
                        VARIANT_0_0_0 {
                            boolVal: VARIANT_TRUE,
                        }
                    },
                    ..Default::default()
                }),
            },
        };
        let api = self.inner.cast::<ICodecAPI>()?;
        // The variant and property key remain valid for the synchronous call.
        unsafe { api.SetValue(&CODECAPI_AVLowLatencyMode, &value) }
    }
    fn new(class: &GUID, decode_size: Option<u64>) -> Result<Self> {
        // The caller holds the COM and Media Foundation initialization guard.
        let inner = unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER)? };
        Ok(Self {
            inner,
            elapsed: Duration::ZERO,
            decode_size,
        })
    }

    fn select_nv12(&self, size: u64) -> Result<()> {
        for index in 0..32 {
            // Only an advertised NV12 type of the requested geometry is accepted.
            unsafe {
                let kind = self.inner.GetOutputAvailableType(0, index)?;
                if kind.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12
                    && kind.GetUINT64(&MF_MT_FRAME_SIZE)? == size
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
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    self.select_nv12(self.decode_size.ok_or(error)?)?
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

pub(crate) fn failure(message: &'static str) -> Error {
    Error::new(E_FAIL, message)
}

pub(crate) fn packed(first: u32, second: u32) -> u64 {
    (u64::from(first) << 32) | u64::from(second)
}

pub(crate) fn media_type(format: &GUID, settings: Settings) -> Result<IMFMediaType> {
    // All attribute keys and values are fixed video settings for the diagnostic.
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, format)?;
        kind.SetUINT64(
            &MF_MT_FRAME_SIZE,
            packed(settings.width as u32, settings.height as u32),
        )?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, packed(settings.fps, 1))?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packed(1, 1))?;
        kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        kind.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        kind.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        kind.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        kind.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(kind)
    }
}

fn sample_with_bytes(bytes: &[u8], timestamp: i64, frame_ticks: i64) -> Result<IMFSample> {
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
        sample.SetSampleDuration(frame_ticks)?;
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

pub(crate) fn luma([b, g, r, _]: [u8; 4]) -> u8 {
    ((47 * u32::from(r) + 157 * u32::from(g) + 16 * u32::from(b) + 128) / 256 + 16) as u8
}

pub(crate) fn chroma([b, g, r]: [i32; 3]) -> [u8; 2] {
    [
        (128 + ((112 * b - 86 * g - 26 * r + 128) >> 8).clamp(-112, 112)) as u8,
        (128 + ((112 * r - 102 * g - 10 * b + 128) >> 8).clamp(-112, 112)) as u8,
    ]
}

pub(crate) fn convert_bgra<const WIDTH: usize, const HEIGHT: usize>(bgra: &[u8], nv12: &mut [u8]) {
    let (y_plane, uv_plane) = nv12.split_at_mut(WIDTH * HEIGHT);
    for ((source, luma_rows), chroma_row) in bgra
        .chunks_exact(WIDTH * 8)
        .zip(y_plane.chunks_exact_mut(WIDTH * 2))
        .zip(uv_plane.chunks_exact_mut(WIDTH))
    {
        let (top, bottom) = source.split_at(WIDTH * 4);
        let (top_y, bottom_y) = luma_rows.split_at_mut(WIDTH);
        for ((((top, bottom), top_y), bottom_y), uv) in top
            .as_chunks::<8>()
            .0
            .iter()
            .zip(bottom.as_chunks::<8>().0)
            .zip(top_y.as_chunks_mut::<2>().0)
            .zip(bottom_y.as_chunks_mut::<2>().0)
            .zip(chroma_row.as_chunks_mut::<2>().0)
        {
            let &[b0, g0, r0, a0, b1, g1, r1, a1] = top;
            let &[b2, g2, r2, a2, b3, g3, r3, a3] = bottom;
            *top_y = [luma([b0, g0, r0, a0]), luma([b1, g1, r1, a1])];
            *bottom_y = [luma([b2, g2, r2, a2]), luma([b3, g3, r3, a3])];
            let average =
                |a, b, c, d| (i32::from(a) + i32::from(b) + i32::from(c) + i32::from(d) + 2) / 4;
            *uv = chroma([
                average(b0, b1, b2, b3),
                average(g0, g1, g2, g3),
                average(r0, r1, r2, r3),
            ]);
        }
    }
}

#[allow(dead_code)]
pub(crate) fn convert_nv12<const WIDTH: usize, const HEIGHT: usize>(nv12: &[u8]) -> Vec<u8> {
    convert_nv12_sized(nv12, WIDTH, HEIGHT)
}

pub(crate) fn convert_nv12_sized(nv12: &[u8], width: usize, height: usize) -> Vec<u8> {
    let (luma, chroma) = nv12.split_at(width * height);
    let mut pixels = vec![0; width * height * 4];
    for (index, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        let uv = (index / width / 2) * width + ((index % width) & !1);
        let u = i32::from(chroma[uv]) - 128;
        let v = i32::from(chroma[uv + 1]) - 128;
        let y = 298 * (i32::from(luma[index]) - 16).max(0);
        let component = |sum: i32| ((sum + 128) >> 8).clamp(0, 255) as u8;
        pixel.copy_from_slice(&[
            component(y + 541 * u),
            component(y - 55 * u - 136 * v),
            component(y + 459 * v),
            255,
        ]);
    }
    pixels
}
