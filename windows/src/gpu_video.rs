//! GPU video path: D3D11 video processor conversion and Media Foundation
//! hardware encoders fed with D3D11 textures (ADR-002).

use crate::codec::{Settings, failure, media_type};
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LUID, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::{
    VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_UI4,
};
use windows::core::{GUID, Interface, PWSTR, Result};

/// Video formats Zenden can negotiate with the phone.
// The live stream uses H.264 until codec negotiation; zenden-hwcodec measures all.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

#[allow(dead_code)]
impl VideoCodec {
    pub(crate) const ALL: [Self; 3] = [Self::H264, Self::Hevc, Self::Av1];

    fn subtype(self) -> GUID {
        match self {
            Self::H264 => MFVideoFormat_H264,
            Self::Hevc => MFVideoFormat_HEVC,
            Self::Av1 => MFVideoFormat_AV1,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Hevc => "HEVC",
            Self::Av1 => "AV1",
        }
    }
}

/// One hardware encoder transform registered on this PC.
pub(crate) struct EncoderInfo {
    pub(crate) name: String,
    pub(crate) codec: VideoCodec,
    activate: IMFActivate,
}

/// The GPU with a hardware encoder for `codec`, preferring a discrete GPU:
/// Intel encoders measured 25–33 ms per frame against 3–6 ms on NVENC.
/// The caller holds the Media Foundation runtime.
pub(crate) fn preferred_adapter(codec: VideoCodec) -> Result<Option<IDXGIAdapter1>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    let mut best: Option<(IDXGIAdapter1, bool)> = None;
    let mut index = 0;
    // Enumeration returns owned adapters until it runs out.
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
        index += 1;
        let desc = unsafe { adapter.GetDesc1()? };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
            || encoders(codec, desc.AdapterLuid, desc.VendorId)?.is_empty()
        {
            continue;
        }
        let discrete = desc.VendorId != INTEL;
        if best.as_ref().is_none_or(|(_, known)| discrete && !known) {
            best = Some((adapter, discrete));
        }
    }
    Ok(best.map(|(adapter, _)| adapter))
}

const INTEL: u32 = 0x8086;

/// Lists hardware encoders on `device`'s GPU that accept NV12 and produce
/// `codec`. The caller holds the Media Foundation runtime.
pub(crate) fn hardware_encoders(
    codec: VideoCodec,
    device: &ID3D11Device,
) -> Result<Vec<EncoderInfo>> {
    let dxgi = device.cast::<IDXGIDevice>()?;
    // The adapter and its descriptor are owned values.
    let desc = unsafe { dxgi.GetAdapter()?.GetDesc()? };
    encoders(codec, desc.AdapterLuid, desc.VendorId)
}

fn encoders(codec: VideoCodec, adapter: LUID, vendor: u32) -> Result<Vec<EncoderInfo>> {
    let luid = ((adapter.HighPart as u32 as u64) << 32) | u64::from(adapter.LowPart);
    // Not every driver honours the LUID filter, so the vendor is checked as well.
    let vendor = format!("VEN_{vendor:04X}");
    let mut filter = None;
    // The output slot is writable; the store holds only the adapter filter.
    unsafe {
        MFCreateAttributes(&mut filter, 1)?;
    }
    let filter = filter.ok_or_else(|| failure("No attribute store"))?;
    unsafe { filter.SetUINT64(&MFT_ENUM_ADAPTER_LUID, luid)? };
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: codec.subtype(),
    };
    let mut array = std::ptr::null_mut();
    let mut count = 0;
    // Both type descriptors and output slots live through the call.
    unsafe {
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &filter,
            &mut array,
            &mut count,
        )?;
    }
    let mut found = Vec::new();
    for index in 0..count as usize {
        // The array owns one reference per element; reading moves it into Rust.
        let Some(activate) = (unsafe { std::ptr::read(array.add(index)) }) else {
            continue;
        };
        let name = allocated_string(&activate, &MFT_FRIENDLY_NAME_Attribute)
            .unwrap_or_else(|| "Hardware encoder".into());
        let same_vendor = allocated_string(&activate, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute)
            .is_none_or(|id| id.eq_ignore_ascii_case(&vendor));
        // Some drivers register one entry per adapter under the same name.
        if same_vendor && !found.iter().any(|known: &EncoderInfo| known.name == name) {
            found.push(EncoderInfo {
                name,
                codec,
                activate,
            });
        }
    }
    if !array.is_null() {
        // Every element was moved out above; only the array allocation remains.
        unsafe { CoTaskMemFree(Some(array.cast())) };
    }
    Ok(found)
}

fn allocated_string(attributes: &IMFActivate, key: &GUID) -> Option<String> {
    let mut text = PWSTR::null();
    let mut len = 0;
    // On success the attribute store allocates a string that we free below.
    unsafe {
        attributes
            .GetAllocatedString(key, &mut text, &mut len)
            .ok()?;
        let value = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        value
    }
}

/// Converts BGRA textures to NV12 on the GPU, scaling and letterboxing to the
/// output size. Output textures rotate through a small ring because the encoder
/// may still read the previous frames.
pub(crate) struct Converter {
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    immediate: ID3D11DeviceContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    outputs: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next: usize,
    input: (u32, u32),
}

const RING: usize = 4;

impl Converter {
    pub(crate) fn new(
        device: &ID3D11Device,
        input: (u32, u32),
        output: (u32, u32),
    ) -> Result<Self> {
        let video = device.cast::<ID3D11VideoDevice>()?;
        // The immediate context is shared with capture, which enables multithread protection.
        let immediate = unsafe { device.GetImmediateContext()? };
        let context = immediate.cast::<ID3D11VideoContext1>()?;
        let rate = DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input.0,
            InputHeight: input.1,
            OutputFrameRate: rate,
            OutputWidth: output.0,
            OutputHeight: output.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        // The descriptor is valid for the call; the device returns owned objects.
        let (enumerator, processor) = unsafe {
            let enumerator = video.CreateVideoProcessorEnumerator(&desc)?;
            let processor = video.CreateVideoProcessor(&enumerator, 0)?;
            (enumerator, processor)
        };
        let mut outputs = Vec::with_capacity(RING);
        for _ in 0..RING {
            let texture_desc = D3D11_TEXTURE2D_DESC {
                Width: output.0,
                Height: output.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                ..Default::default()
            };
            let view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let mut texture = None;
            let mut view = None;
            // Descriptors and output slots live through these calls.
            unsafe {
                device.CreateTexture2D(&texture_desc, None, Some(&mut texture))?;
                let texture = texture.as_ref().ok_or_else(|| failure("No NV12 texture"))?;
                video.CreateVideoProcessorOutputView(
                    texture,
                    &enumerator,
                    &view_desc,
                    Some(&mut view),
                )?;
            }
            outputs.push((
                texture.ok_or_else(|| failure("No NV12 texture"))?,
                view.ok_or_else(|| failure("No NV12 output view"))?,
            ));
        }
        let fitted = fit(input, output);
        // These state calls take plain values on a processor we own.
        unsafe {
            context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamColorSpace1(
                &processor,
                0,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
            context.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            );
            let source = RECT {
                left: 0,
                top: 0,
                right: input.0 as i32,
                bottom: input.1 as i32,
            };
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&source));
            context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&fitted));
            let black = D3D11_VIDEO_COLOR {
                Anonymous: D3D11_VIDEO_COLOR_0 {
                    RGBA: D3D11_VIDEO_COLOR_RGBA {
                        R: 0.0,
                        G: 0.0,
                        B: 0.0,
                        A: 1.0,
                    },
                },
            };
            context.VideoProcessorSetOutputBackgroundColor(&processor, false, &black);
        }
        Ok(Self {
            video,
            context,
            immediate,
            enumerator,
            processor,
            outputs,
            next: 0,
            input,
        })
    }

    pub(crate) fn input_size(&self) -> (u32, u32) {
        self.input
    }

    /// Converts the top-left `input_size` region of `source` and returns the
    /// NV12 texture that now holds the frame.
    pub(crate) fn convert(&mut self, source: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
        let (texture, output) = &self.outputs[self.next];
        self.next = (self.next + 1) % self.outputs.len();
        let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let mut view = None;
        // The source texture stays alive for the call; the view is released after Blt.
        unsafe {
            self.video.CreateVideoProcessorInputView(
                source,
                &self.enumerator,
                &desc,
                Some(&mut view),
            )?;
            let stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(view),
                ..Default::default()
            };
            let streams = [stream];
            let result = self
                .context
                .VideoProcessorBlt(&self.processor, output, 0, &streams);
            let [stream] = streams;
            drop(ManuallyDrop::into_inner(stream.pInputSurface));
            result?;
            // The encoder runs on its own queue; submit now so it does not wait for a later flush.
            self.immediate.Flush();
        }
        Ok(texture.clone())
    }
}

/// The largest rectangle with the input's aspect ratio, centered in the output.
fn fit(input: (u32, u32), output: (u32, u32)) -> RECT {
    let (iw, ih) = (u64::from(input.0.max(1)), u64::from(input.1.max(1)));
    let (ow, oh) = (u64::from(output.0), u64::from(output.1));
    let (w, h) = if iw * oh >= ih * ow {
        (ow, (ih * ow / iw).max(2))
    } else {
        ((iw * oh / ih).max(2), oh)
    };
    // Even offsets keep NV12 chroma aligned.
    let left = ((ow - w) / 2) & !1;
    let top = ((oh - h) / 2) & !1;
    RECT {
        left: left as i32,
        top: top as i32,
        right: (left + w) as i32,
        bottom: (top + h) as i32,
    }
}

/// Converts and encodes captured BGRA textures for one stream configuration.
/// It must stay on the thread that created it.
pub(crate) struct Pipeline {
    converter: Converter,
    encoder: HardwareEncoder,
    submitted: Instant,
}

impl Pipeline {
    /// Uses the first `codec` hardware encoder on `device`'s GPU.
    pub(crate) fn new(
        device: &ID3D11Device,
        codec: VideoCodec,
        input: (u32, u32),
        settings: Settings,
    ) -> Result<Self> {
        let info = hardware_encoders(codec, device)?
            .into_iter()
            .next()
            .ok_or_else(|| failure("No hardware encoder on the capture GPU"))?;
        let output = (settings.width as u32, settings.height as u32);
        Ok(Self {
            converter: Converter::new(device, input, output)?,
            encoder: HardwareEncoder::new(&info, device, settings)?,
            submitted: Instant::now(),
        })
    }

    pub(crate) fn input_size(&self) -> (u32, u32) {
        self.converter.input_size()
    }

    pub(crate) fn encoder_name(&self) -> &str {
        &self.encoder.name
    }

    /// Whether a recent frame has not produced its unit yet. After 200 ms the
    /// unit is treated as dropped so an idle stream stops polling.
    pub(crate) fn pending(&self) -> bool {
        self.encoder.outstanding > 0 && self.submitted.elapsed() < Duration::from_millis(200)
    }

    /// Collects units that became ready without submitting a frame.
    pub(crate) fn drain(&mut self) -> Result<Vec<Vec<u8>>> {
        let units = self.encoder.wait_output(Instant::now())?;
        Ok(units.into_iter().map(|(_, unit)| unit).collect())
    }

    /// Encodes one frame and waits up to `wait` for its unit. Units the encoder
    /// delays beyond that arrive with a later frame, in order.
    pub(crate) fn encode(
        &mut self,
        texture: &ID3D11Texture2D,
        timestamp: i64,
        wait: Duration,
    ) -> Result<Vec<Vec<u8>>> {
        let nv12 = self.converter.convert(texture)?;
        self.submitted = Instant::now();
        let mut units = self.encoder.push(&nv12, timestamp)?;
        units.extend(self.encoder.wait_output(Instant::now() + wait)?);
        Ok(units.into_iter().map(|(_, unit)| unit).collect())
    }
}

/// An asynchronous Media Foundation hardware encoder fed with NV12 textures.
/// It must stay on the thread that created it.
pub(crate) struct HardwareEncoder {
    transform: IMFTransform,
    activate: IMFActivate,
    events: IMFMediaEventGenerator,
    _manager: IMFDXGIDeviceManager,
    settings: Settings,
    pub(crate) name: String,
    /// Encoder properties the driver refused; it keeps its defaults for them.
    #[allow(dead_code)] // Reported by zenden-hwcodec.
    pub(crate) rejected: Vec<&'static str>,
    /// Input requests received and not yet answered.
    credit: u32,
    /// Frames submitted whose output has not arrived.
    outstanding: u32,
}

impl HardwareEncoder {
    pub(crate) fn new(
        info: &EncoderInfo,
        device: &ID3D11Device,
        settings: Settings,
    ) -> Result<Self> {
        let encoder = Self::create(info, device, settings);
        if encoder.is_err() {
            // A failed setup must not leave a used transform for the next activation.
            let _ = unsafe { info.activate.ShutdownObject() };
        }
        encoder
    }

    fn create(info: &EncoderInfo, device: &ID3D11Device, settings: Settings) -> Result<Self> {
        // The activation object creates the transform; the runtime is held by the caller.
        let transform = unsafe {
            info.activate
                .ActivateObject::<IMFTransform>()
                .map_err(at("activate"))?
        };
        unsafe {
            let attributes = transform.GetAttributes()?;
            if attributes.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 0 {
                return Err(failure("Hardware encoder is not asynchronous"));
            }
            attributes
                .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                .map_err(at("unlock"))?;
            // Some drivers read low latency from the transform attributes, not ICodecAPI.
            let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
        }
        let mut token = 0;
        let mut manager = None;
        unsafe {
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        }
        let manager = manager.ok_or_else(|| failure("No DXGI device manager"))?;
        // The manager keeps a reference to the device; the transform keeps the manager.
        unsafe {
            manager
                .ResetDevice(device, token)
                .map_err(at("device manager"))?;
            transform
                .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
                .map_err(at("set D3D manager"))?;
        }
        let codec = info.codec;
        let output = media_type(&codec.subtype(), settings)?;
        let input = media_type(&MFVideoFormat_NV12, settings)?;
        unsafe {
            output.SetUINT32(&MF_MT_AVG_BITRATE, settings.bitrate)?;
            match codec {
                VideoCodec::H264 => {
                    output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?
                }
                VideoCodec::Hevc => output
                    .SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH265VProfile_Main_420_8.0 as u32)?,
                VideoCodec::Av1 => {}
            }
        }
        let api = transform.cast::<ICodecAPI>()?;
        // Optional properties: encoders that reject one keep their default.
        let properties = [
            ("low latency", CODECAPI_AVLowLatencyMode, flag(true)),
            (
                "CBR",
                CODECAPI_AVEncCommonRateControlMode,
                number(eAVEncCommonRateControlMode_CBR.0 as u32),
            ),
            (
                "bitrate",
                CODECAPI_AVEncCommonMeanBitRate,
                number(settings.bitrate),
            ),
            (
                "no B-frames",
                CODECAPI_AVEncMPVDefaultBPictureCount,
                number(0),
            ),
            (
                "GOP",
                CODECAPI_AVEncMPVGOPSize,
                number(settings.fps.saturating_mul(2)),
            ),
            ("speed", CODECAPI_AVEncCommonQualityVsSpeed, number(0)),
        ];
        let mut rejected = Vec::new();
        for (name, key, value) in properties {
            // The variant holds a scalar and outlives the synchronous call.
            if unsafe { api.SetValue(&key, &value) }.is_err() {
                rejected.push(name);
            }
        }
        unsafe {
            transform
                .SetOutputType(0, &output, 0)
                .map_err(at("output type"))?;
            transform
                .SetInputType(0, &input, 0)
                .map_err(at("input type"))?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(at("begin streaming"))?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        let events = transform.cast::<IMFMediaEventGenerator>()?;
        Ok(Self {
            transform,
            activate: info.activate.clone(),
            events,
            _manager: manager,
            settings,
            name: info.name.clone(),
            rejected,
            credit: 0,
            outstanding: 0,
        })
    }

    /// Submits one NV12 frame without waiting for its unit. Returns the units,
    /// tagged with their timestamps, that arrived while waiting for input room.
    pub(crate) fn push(
        &mut self,
        texture: &ID3D11Texture2D,
        timestamp: i64,
    ) -> Result<Vec<(i64, Vec<u8>)>> {
        let mut units = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(500);
        while self.credit == 0 {
            if !self.poll(&mut units)? {
                if Instant::now() > deadline {
                    return Err(failure("Hardware encoder stopped requesting input"));
                }
                std::thread::sleep(Duration::from_micros(200));
            }
        }
        // The texture and sample stay referenced by the transform as long as it needs them.
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
            let length = buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
            buffer.SetCurrentLength(length)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(timestamp)?;
            sample.SetSampleDuration(self.settings.ticks())?;
            self.transform
                .ProcessInput(0, &sample, 0)
                .map_err(at("process input"))?;
        }
        self.credit -= 1;
        self.outstanding += 1;
        Ok(units)
    }

    /// Collects units until every submitted frame is encoded or `until` passes.
    pub(crate) fn wait_output(&mut self, until: Instant) -> Result<Vec<(i64, Vec<u8>)>> {
        let mut units = Vec::new();
        while self.outstanding > 0 && Instant::now() < until {
            if !self.poll(&mut units)? {
                std::thread::sleep(Duration::from_micros(100));
            }
        }
        Ok(units)
    }

    /// Handles one pending event. Returns false when none is queued.
    fn poll(&mut self, units: &mut Vec<(i64, Vec<u8>)>) -> Result<bool> {
        let event = match unsafe { self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
            Ok(event) => event,
            Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(false),
            Err(error) => return Err(error),
        };
        let kind = MF_EVENT_TYPE(unsafe { event.GetType()? } as i32);
        if kind == METransformNeedInput {
            self.credit += 1;
        } else if kind == METransformHaveOutput {
            if let Some(unit) = self.output()? {
                units.push(unit);
                self.outstanding = self.outstanding.saturating_sub(1);
            }
        } else if kind == MEError {
            return Err(at("encoder event")(unsafe { event.GetStatus()? }.into()));
        }
        Ok(true)
    }

    /// Takes one encoded unit. Returns None when the encoder only announced a
    /// new output format, which Intel encoders do before their first unit.
    fn output(&self) -> Result<Option<(i64, Vec<u8>)>> {
        let mut output = MFT_OUTPUT_DATA_BUFFER::default();
        let mut status = 0;
        // Hardware encoders provide their own samples; recover every COM reference.
        let sample = unsafe {
            let result =
                self.transform
                    .ProcessOutput(0, std::slice::from_mut(&mut output), &mut status);
            let sample = ManuallyDrop::into_inner(output.pSample);
            drop(ManuallyDrop::into_inner(output.pEvents));
            match result {
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let kind = self
                        .transform
                        .GetOutputAvailableType(0, 0)
                        .map_err(at("renegotiate"))?;
                    self.transform
                        .SetOutputType(0, &kind, 0)
                        .map_err(at("renegotiate"))?;
                    return Ok(None);
                }
                result => result.map_err(at("process output"))?,
            }
            sample.ok_or_else(|| failure("Encoder returned no sample"))?
        };
        let timestamp = unsafe { sample.GetSampleTime() }.unwrap_or(0);
        // The contiguous buffer stays locked only while copying.
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut data = std::ptr::null_mut();
            let mut len = 0;
            buffer.Lock(&mut data, None, Some(&mut len))?;
            let bytes = if data.is_null() || len == 0 {
                Err(failure("Encoder emitted an empty sample"))
            } else {
                Ok(Some((
                    timestamp,
                    std::slice::from_raw_parts(data, len as usize).to_vec(),
                )))
            };
            buffer.Unlock()?;
            bytes
        }
    }
}

impl Drop for HardwareEncoder {
    fn drop(&mut self) {
        // Ask the transform to release its queued samples and textures.
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            // Otherwise the next activation hands back this same, used transform.
            let _ = self.activate.ShutdownObject();
        }
    }
}

/// Prefixes an error with the setup step that failed.
fn at(step: &'static str) -> impl FnOnce(windows::core::Error) -> windows::core::Error {
    move |error| windows::core::Error::new(error.code(), format!("{step}: {}", error.message()))
}

fn number(value: u32) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_UI4,
                Anonymous: VARIANT_0_0_0 { ulVal: value },
                ..Default::default()
            }),
        },
    }
}

fn flag(value: bool) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_BOOL,
                Anonymous: VARIANT_0_0_0 {
                    boolVal: if value {
                        windows::Win32::Foundation::VARIANT_TRUE
                    } else {
                        windows::Win32::Foundation::VARIANT_FALSE
                    },
                },
                ..Default::default()
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterbox_keeps_aspect_ratio_and_even_offsets() {
        let wide = fit((2560, 1080), (1920, 1080));
        assert_eq!((wide.left, wide.right), (0, 1920));
        assert_eq!(wide.top % 2, 0);
        assert!(wide.bottom - wide.top < 1080);
        let tall = fit((1080, 2340), (1920, 1080));
        assert_eq!((tall.top, tall.bottom), (0, 1080));
        assert_eq!(tall.left % 2, 0);
        let same = fit((1920, 1080), (1920, 1080));
        assert_eq!(
            (same.left, same.top, same.right, same.bottom),
            (0, 0, 1920, 1080)
        );
    }

    /// Runs on machines with a hardware H.264 encoder and passes trivially elsewhere.
    #[test]
    fn pipeline_encodes_a_capture_texture_with_parameter_sets() -> Result<()> {
        let _runtime = crate::codec::Runtime::start()?;
        let Some(adapter) = preferred_adapter(VideoCodec::H264)? else {
            return Ok(());
        };
        let mut device = None;
        // The adapter and output slot live through the call.
        unsafe {
            D3D11CreateDevice(
                &adapter,
                windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
        }
        let device = device.ok_or_else(|| failure("No device"))?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 1920,
            Height: 1080,
            MipLevels: 1,
            ArraySize: 1,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            ..Default::default()
        };
        let mut texture = None;
        // The descriptor and output slot live through the call.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        let texture = texture.ok_or_else(|| failure("No texture"))?;
        let settings = Settings {
            width: 1280,
            height: 720,
            fps: 30,
            bitrate: 6_000_000,
            low_latency: true,
        };
        let mut pipeline = Pipeline::new(&device, VideoCodec::H264, (1920, 1080), settings)?;
        let mut units = Vec::new();
        for frame in 0..10 {
            units.extend(pipeline.encode(
                &texture,
                frame * settings.ticks(),
                Duration::from_millis(100),
            )?);
        }
        let first = units.first().ok_or_else(|| failure("No encoded unit"))?;
        // The phone configures its decoder from the SPS in the first unit.
        assert!(
            first
                .windows(5)
                .any(|w| w[..4] == [0, 0, 0, 1] && w[4] & 0x1f == 7)
        );
        Ok(())
    }
}
