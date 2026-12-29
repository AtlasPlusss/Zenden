use crate::preview::{Image, Readback};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, HMODULE, S_OK};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device,
    ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter1, IDXGIDevice};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::core::{AgileReference, Error, IInspectable, Interface, Result};

const BUFFER_COUNT: i32 = 2;
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub(crate) struct FrameSample {
    pub(crate) size: SizeInt32,
    pub(crate) sequence: u64,
    pub(crate) elapsed_ticks: u64,
    pub(crate) arrived: Instant,
}

struct Samples {
    size: SizeInt32,
    first_timestamp: Option<i64>,
    sequence: u64,
    replacements: u64,
    latest: Option<FrameSample>,
    failure: Option<Error>,
    source_closed: bool,
    stopping: bool,
}

impl Samples {
    fn new(size: SizeInt32) -> Self {
        Self {
            size,
            first_timestamp: None,
            sequence: 0,
            replacements: 0,
            latest: None,
            failure: None,
            source_closed: false,
            stopping: false,
        }
    }

    fn publish(&mut self, timestamp: i64, arrived: Instant) {
        let first = *self.first_timestamp.get_or_insert(timestamp);
        self.sequence += 1;
        let sample = FrameSample {
            size: self.size,
            sequence: self.sequence,
            elapsed_ticks: timestamp.saturating_sub(first).max(0) as u64,
            arrived,
        };
        if self.latest.replace(sample).is_some() {
            self.replacements += 1;
        }
    }
}

pub(crate) enum CaptureUpdate {
    Busy,
    SourceClosed,
    Active {
        sample: Option<FrameSample>,
        replacements: u64,
        preview: Option<(Image, Instant)>,
        clear_preview: bool,
    },
}

pub(crate) type FrameSink = Box<dyn Fn((Image, Instant)) -> Result<()> + Send>;

/// Receives captured frames as GPU textures. It returns false to refuse them,
/// which switches the capture back to CPU readback.
pub(crate) type TextureSink = Box<dyn Fn(ID3D11Texture2D, Instant) -> Result<bool> + Send>;

/// Hands captured frames to a GPU encoder without a CPU copy.
struct GpuFrames {
    sink: TextureSink,
    /// Copies of the newest frames; the encoder converts one while the next is written.
    ring: Vec<ID3D11Texture2D>,
    next: usize,
    next_copy: Option<Duration>,
}

// shortcut: three slots rely on the encoder converting each frame before two newer
// ones arrive, which holds at 120 FPS on the measured GPUs; add fences if that changes.
const GPU_RING: usize = 3;

struct CaptureState {
    samples: Samples,
    preview: Readback,
    direct_preview: Option<FrameSink>,
    gpu: Option<GpuFrames>,
    clear_preview: bool,
}

pub(crate) struct Capture {
    device: ID3D11Device,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame_token: Option<i64>,
    closed_token: Option<i64>,
    state: Arc<Mutex<CaptureState>>,
}

impl Capture {
    #[cfg(test)]
    pub(crate) fn start(item: GraphicsCaptureItem) -> Result<Self> {
        Self::start_with_profile(item, crate::preview::DEFAULT_PROFILE, true, None)
    }

    pub(crate) fn start_with_profile(
        item: GraphicsCaptureItem,
        profile: crate::preview::Profile,
        cursor: bool,
        device: Option<ID3D11Device>,
    ) -> Result<Self> {
        let size = item.Size()?;
        validate_size(size)?;
        let (device, surface_device) = match device {
            Some(device) => {
                let surface = surface_device(&device)?;
                (device, surface)
            }
            None => create_device(None)?,
        };
        let preview = Readback::new(device.clone(), size, profile)?;
        let worker_device = AgileReference::new(&surface_device)?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &surface_device,
            FORMAT,
            BUFFER_COUNT,
            size,
        )?;
        let session = match pool.CreateCaptureSession(&item) {
            Ok(session) => session,
            Err(error) => {
                let _ = pool.Close();
                return Err(error);
            }
        };
        let state = Arc::new(Mutex::new(CaptureState {
            samples: Samples::new(size),
            preview,
            direct_preview: None,
            gpu: None,
            clear_preview: false,
        }));
        let mut capture = Self {
            device,
            item,
            pool,
            session,
            frame_token: None,
            closed_token: None,
            state,
        };

        let state = Arc::clone(&capture.state);
        capture.closed_token =
            Some(capture.item.Closed(&TypedEventHandler::new(move |_, _| {
                if let Ok(mut state) = state.lock() {
                    state.samples.source_closed = true;
                }
                Ok(())
            }))?);

        let state = Arc::clone(&capture.state);
        capture.frame_token =
            Some(capture.pool.FrameArrived(&TypedEventHandler::<
                Direct3D11CaptureFramePool,
                IInspectable,
            >::new(move |pool, _| {
                let mut state = state.lock().map_err(|_| Error::from_hresult(E_FAIL))?;
                let samples = &state.samples;
                if !samples.stopping && !samples.source_closed && samples.failure.is_none() {
                    let pool = pool.ok()?;
                    if let Err(error) = receive_frame(pool, &worker_device, &mut state) {
                        state.samples.failure = Some(error);
                    }
                }
                Ok(())
            }))?);
        if !cursor {
            capture.session.SetIsCursorCaptureEnabled(false)?;
        }
        if profile.interval < Duration::from_millis(20) {
            // The default WGC interval can skip a 60 Hz present when compositor
            // timing jitters. Our readback still caps the configured stream rate.
            // Older Windows builds lack this property and keep their default.
            let _ = capture
                .session
                .SetMinUpdateInterval(TimeSpan { Duration: 0 });
        }
        capture.session.StartCapture()?;
        Ok(capture)
    }

    pub(crate) fn set_bounds(&self, width: usize, height: usize) -> Result<()> {
        self.state
            .lock()
            .map_err(|_| Error::from_hresult(E_FAIL))?
            .preview
            .set_bounds(width, height);
        Ok(())
    }

    pub(crate) fn set_frame_sink(&self, sink: FrameSink) -> Result<()> {
        self.state
            .lock()
            .map_err(|_| Error::from_hresult(E_FAIL))?
            .direct_preview = Some(sink);
        Ok(())
    }

    pub(crate) fn set_texture_sink(&self, sink: TextureSink) -> Result<()> {
        self.state
            .lock()
            .map_err(|_| Error::from_hresult(E_FAIL))?
            .gpu = Some(GpuFrames {
            sink,
            ring: Vec::new(),
            next: 0,
            next_copy: None,
        });
        Ok(())
    }

    pub(crate) fn update(&self) -> Result<CaptureUpdate> {
        // This COM device is owned by the same UI thread that created it.
        unsafe { self.device.GetDeviceRemovedReason()? };
        let mut state = match self.state.try_lock() {
            Ok(state) => state,
            Err(TryLockError::WouldBlock) => return Ok(CaptureUpdate::Busy),
            Err(TryLockError::Poisoned(_)) => return Err(Error::from_hresult(E_FAIL)),
        };
        if state.samples.source_closed {
            return Ok(CaptureUpdate::SourceClosed);
        }
        if let Some(error) = state.samples.failure.take() {
            return Err(error);
        }
        let mut preview = state.preview.poll()?;
        if let Some(sink) = &state.direct_preview
            && let Some(frame) = preview.take()
        {
            // Deliver under the capture lock so a newer callback cannot overtake this frame.
            sink(frame)?;
        }
        let clear_preview =
            std::mem::take(&mut state.clear_preview) && state.direct_preview.is_none();
        Ok(CaptureUpdate::Active {
            sample: state.samples.latest.take(),
            replacements: state.samples.replacements,
            preview,
            clear_preview,
        })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // Wait for an in-flight callback and invalidate this session before closing.
        // Release the lock before calling the event APIs, which may wait on callbacks.
        if let Ok(mut state) = self.state.lock() {
            state.samples.stopping = true;
            state.samples.latest = None;
        }
        if let Some(token) = self.frame_token.take() {
            let _ = self.pool.RemoveFrameArrived(token);
        }
        if let Some(token) = self.closed_token.take() {
            let _ = self.item.RemoveClosed(token);
        }
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn receive_frame(
    pool: &Direct3D11CaptureFramePool,
    device: &AgileReference<IDirect3DDevice>,
    state: &mut CaptureState,
) -> Result<()> {
    let arrived = Instant::now();
    let frame = match pool.TryGetNextFrame() {
        Ok(frame) => frame,
        // The projection represents a successful null COM result as an empty error.
        Err(error) if error.code() == S_OK => return Ok(()),
        Err(error) => return Err(error),
    };
    let result: Result<Option<SizeInt32>> = (|| {
        let size = frame.ContentSize()?;
        validate_size(size)?;
        if size != state.samples.size {
            return Ok(Some(size));
        }
        // At high cadence, reclaim a finished staging copy as soon as WGC
        // delivers the next frame instead of waiting for the UI timer.
        if let Some(sink) = &state.direct_preview
            && let Some(preview) = state.preview.poll()?
        {
            sink(preview)?;
        }
        let timestamp = frame.SystemRelativeTime()?.Duration;
        if let Some(gpu) = state.gpu.as_mut() {
            if offer_texture(
                gpu,
                &frame,
                size,
                timestamp,
                state.preview.interval(),
                arrived,
            )? {
                state.samples.publish(timestamp, arrived);
                return Ok(None);
            }
            // The encoder refused GPU frames; continue with CPU readback.
            state.gpu = None;
        }
        state.preview.offer(&frame, timestamp, arrived)?;
        state.samples.publish(timestamp, arrived);
        Ok(None)
    })();
    frame.Close()?;
    if let Some(size) = result? {
        pool.Recreate(&device.resolve()?, FORMAT, BUFFER_COUNT, size)?;
        state.samples.latest = None;
        state.samples.size = size;
        state.preview.resize(size);
        if let Some(gpu) = state.gpu.as_mut() {
            gpu.ring.clear();
        }
        state.clear_preview = true;
    }
    Ok(())
}

fn offer_texture(
    gpu: &mut GpuFrames,
    frame: &windows::Graphics::Capture::Direct3D11CaptureFrame,
    size: SizeInt32,
    timestamp: i64,
    interval: Duration,
    arrived: Instant,
) -> Result<bool> {
    let presented = Duration::from_nanos((timestamp.max(0) as u64).saturating_mul(100));
    let Some(next_copy) = crate::preview::advance_copy(gpu.next_copy, presented, interval) else {
        return Ok(true);
    };
    let access = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?;
    // The frame keeps the source surface alive through the copy submission.
    let source = unsafe { access.GetInterface::<ID3D11Texture2D>()? };
    let device = unsafe { source.GetDevice()? };
    if gpu.ring.is_empty() {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.Width as u32,
            Height: size.Height as u32,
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
        for _ in 0..GPU_RING {
            let mut texture = None;
            // The descriptor and output slot live through the call.
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
            gpu.ring
                .push(texture.ok_or_else(|| Error::from_hresult(E_FAIL))?);
        }
    }
    let target = gpu.ring[gpu.next].clone();
    gpu.next = (gpu.next + 1) % gpu.ring.len();
    let region = D3D11_BOX {
        left: 0,
        top: 0,
        front: 0,
        right: size.Width as u32,
        bottom: size.Height as u32,
        back: 1,
    };
    // Both textures belong to the capture device and the region fits both.
    unsafe {
        device.GetImmediateContext()?.CopySubresourceRegion(
            &target,
            0,
            0,
            0,
            0,
            &source,
            0,
            Some(&region),
        );
    }
    gpu.next_copy = Some(next_copy);
    (gpu.sink)(target, arrived)
}

fn validate_size(size: SizeInt32) -> Result<()> {
    let long = size.Width.max(size.Height);
    let short = size.Width.min(size.Height);
    if !(1..=2160).contains(&short) || long > 4096 {
        return Err(Error::new(
            E_INVALIDARG,
            "Source exceeds the diagnostic size limit",
        ));
    }
    Ok(())
}

/// A capture device on `adapter`, usable by the GPU encoder of that adapter.
pub(crate) fn gpu_device(adapter: &IDXGIAdapter1) -> Result<ID3D11Device> {
    Ok(create_device(Some(adapter))?.0)
}

fn create_device(adapter: Option<&IDXGIAdapter1>) -> Result<(ID3D11Device, IDirect3DDevice)> {
    let mut device = None;
    let driver = if adapter.is_some() {
        D3D_DRIVER_TYPE_UNKNOWN
    } else {
        D3D_DRIVER_TYPE_HARDWARE
    };
    // The output slot is writable for the call. The adapter outlives it.
    unsafe {
        D3D11CreateDevice(
            adapter
                .map(|adapter| adapter.cast::<windows::Win32::Graphics::Dxgi::IDXGIAdapter>())
                .transpose()?
                .as_ref(),
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    let device = device.ok_or_else(|| Error::from_hresult(E_FAIL))?;
    // GPU encoders use the immediate context from their own thread.
    let _ = unsafe {
        device
            .GetImmediateContext()?
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true)
    };
    let surface = surface_device(&device)?;
    Ok((device, surface))
}

fn surface_device(device: &ID3D11Device) -> Result<IDirect3DDevice> {
    let dxgi = device.cast::<IDXGIDevice>()?;
    // The DXGI device remains alive through the interop call.
    unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_sample_is_replaced_and_timestamps_stay_relative_to_first_frame() {
        let mut samples = Samples::new(SizeInt32 {
            Width: 640,
            Height: 480,
        });
        let now = Instant::now();
        samples.publish(8000, now);
        samples.publish(9000, now);
        let sample = samples.latest.take().unwrap();
        assert_eq!((sample.sequence, sample.elapsed_ticks), (2, 1000));
        assert_eq!(samples.replacements, 1);
        samples.publish(10_000, now);
        assert_eq!(samples.replacements, 1);
    }

    #[test]
    fn size_limit_handles_portrait_and_invalid_sizes() {
        assert!(
            validate_size(SizeInt32 {
                Width: 2160,
                Height: 4096
            })
            .is_ok()
        );
        assert!(
            validate_size(SizeInt32 {
                Width: 3000,
                Height: 3000
            })
            .is_err()
        );
        assert!(
            validate_size(SizeInt32 {
                Width: 0,
                Height: 480
            })
            .is_err()
        );
    }
}
