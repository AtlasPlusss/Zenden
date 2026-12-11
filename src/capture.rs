use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, HMODULE, S_OK};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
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
    Waiting,
    SourceClosed,
    Sample(FrameSample, u64),
}

pub(crate) struct Capture {
    device: ID3D11Device,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame_token: Option<i64>,
    closed_token: Option<i64>,
    samples: Arc<Mutex<Samples>>,
}

impl Capture {
    pub(crate) fn start(item: GraphicsCaptureItem) -> Result<Self> {
        let size = item.Size()?;
        validate_size(size)?;
        let (device, surface_device) = create_device()?;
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
        let samples = Arc::new(Mutex::new(Samples::new(size)));
        let mut capture = Self {
            device,
            item,
            pool,
            session,
            frame_token: None,
            closed_token: None,
            samples,
        };

        let samples = Arc::clone(&capture.samples);
        capture.closed_token =
            Some(capture.item.Closed(&TypedEventHandler::new(move |_, _| {
                if let Ok(mut samples) = samples.lock() {
                    samples.source_closed = true;
                }
                Ok(())
            }))?);

        let samples = Arc::clone(&capture.samples);
        capture.frame_token =
            Some(capture.pool.FrameArrived(&TypedEventHandler::<
                Direct3D11CaptureFramePool,
                IInspectable,
            >::new(move |pool, _| {
                let mut samples = samples.lock().map_err(|_| Error::from_hresult(E_FAIL))?;
                if !samples.stopping && !samples.source_closed && samples.failure.is_none() {
                    let pool = pool.ok()?;
                    if let Err(error) = receive_frame(pool, &worker_device, &mut samples) {
                        samples.failure = Some(error);
                    }
                }
                Ok(())
            }))?);
        capture.session.StartCapture()?;
        Ok(capture)
    }

    pub(crate) fn update(&self) -> Result<CaptureUpdate> {
        // This COM device is owned by the same UI thread that created it.
        unsafe { self.device.GetDeviceRemovedReason()? };
        let mut samples = self
            .samples
            .lock()
            .map_err(|_| Error::from_hresult(E_FAIL))?;
        if samples.source_closed {
            return Ok(CaptureUpdate::SourceClosed);
        }
        if let Some(error) = samples.failure.take() {
            return Err(error);
        }
        Ok(match samples.latest.take() {
            Some(sample) => CaptureUpdate::Sample(sample, samples.replacements),
            None => CaptureUpdate::Waiting,
        })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // Wait for an in-flight callback and invalidate this session before closing.
        // Release the lock before calling the event APIs, which may wait on callbacks.
        if let Ok(mut samples) = self.samples.lock() {
            samples.stopping = true;
            samples.latest = None;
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
    samples: &mut Samples,
) -> Result<()> {
    let arrived = Instant::now();
    let frame = match pool.TryGetNextFrame() {
        Ok(frame) => frame,
        // The projection represents a successful null COM result as an empty error.
        Err(error) if error.code() == S_OK => return Ok(()),
        Err(error) => return Err(error),
    };
    let size = frame.ContentSize();
    let timestamp = frame.SystemRelativeTime();
    frame.Close()?;
    let size = size?;
    validate_size(size)?;
    if size.Width != samples.size.Width || size.Height != samples.size.Height {
        pool.Recreate(&device.resolve()?, FORMAT, BUFFER_COUNT, size)?;
        samples.latest = None;
        samples.size = size;
        return Ok(());
    }
    samples.publish(timestamp?.Duration, arrived);
    Ok(())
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

fn create_device() -> Result<(ID3D11Device, IDirect3DDevice)> {
    let mut device = None;
    // The output slot is writable for the call. No adapter or context is supplied.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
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
    let dxgi = device.cast::<IDXGIDevice>()?;
    // The DXGI device remains alive through the interop call.
    let surface_device = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
    Ok((device, surface_device))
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
