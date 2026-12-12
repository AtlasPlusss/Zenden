use super::{Apartment, Capture, CaptureUpdate, Worker};
use std::time::{Duration, Instant};
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, Result, factory, w};

const FIXTURE_BGR: [u8; 3] = [40, 135, 210];

#[test]
#[ignore = "requires an interactive Windows desktop and a D3D11 capture device"]
fn captures_and_decodes_an_owned_test_window() -> Result<()> {
    let _apartment = Apartment::initialize()?;
    let fixture = FixtureWindow::open()?;
    let factory = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    // The test passes only the HWND it just created, containing a solid paint color.
    let item = unsafe { factory.CreateForWindow(fixture.0) }?;
    let capture = Capture::start(item)?;
    let codec = Worker::start()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        pump_messages();
        if let CaptureUpdate::Active {
            preview: Some(frame),
            ..
        } = capture.update()?
        {
            codec.offer(frame)?;
        }
        if let Some((image, _)) = codec.take()?.0 {
            let center = (image.width * (image.height / 2) + image.width / 2) * 4;
            let color = &image.pixels[center..center + 3];
            if color
                .iter()
                .zip(FIXTURE_BGR)
                .all(|(&actual, expected)| actual.abs_diff(expected) <= 12)
            {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "did not decode the fixture color"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(fixture);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        pump_messages();
        if matches!(capture.update()?, CaptureUpdate::SourceClosed) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "capture did not report closing the source"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

struct FixtureWindow(HWND);

impl FixtureWindow {
    fn open() -> Result<Self> {
        // The window and its message loop are owned by this test thread.
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class_name = w!("ZendenCaptureTestFixture");
            let class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: class_name,
                lpfnWndProc: Some(fixture_proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::from_thread());
            }
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE,
                class_name,
                w!("Zenden Capture Test Fixture"),
                WS_OVERLAPPED | WS_CAPTION,
                80,
                80,
                380,
                260,
                None,
                None,
                Some(instance),
                None,
            )?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            pump_messages();
            Ok(Self(hwnd))
        }
    }
}

impl Drop for FixtureWindow {
    fn drop(&mut self) {
        // The handle belongs to this thread and is destroyed once.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn pump_messages() {
    let mut message = MSG::default();
    // Dispatch the messages pending for this thread's fixture and WinRT apartment.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn fixture_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // WM_PAINT owns the HDC until EndPaint. Release the brush after FillRect.
    unsafe {
        if msg == WM_PAINT {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let [blue, green, red] = FIXTURE_BGR.map(u32::from);
            let brush = CreateSolidBrush(COLORREF(red | (green << 8) | (blue << 16)));
            FillRect(dc, &paint.rcPaint, brush);
            let _ = DeleteObject(brush.into());
            let _ = EndPaint(hwnd, &paint);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
