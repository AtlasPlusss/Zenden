use super::{Apartment, Capture, CaptureUpdate, State, Worker, release};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, PCWSTR, Result, factory, w};

const FIXTURE_BGR: [u8; 3] = [40, 135, 210];

#[test]
#[ignore = "requires an interactive Windows desktop and a D3D11 capture device"]
fn streams_an_owned_window_to_the_private_receiver() -> Result<()> {
    let executable = std::env::var_os("ZENDEN_TEST_RECEIVER")
        .expect("set ZENDEN_TEST_RECEIVER to the built zenden.exe");
    let _apartment = Apartment::initialize()?;
    let fixture = FixtureWindow::open()?;
    for close_receiver in [true, false] {
        let capture = capture_test_window(fixture.0)?;
        let codec = Worker::start_child_from(Path::new(&executable))?;
        let child_id = codec.child_id().expect("private receiver process");
        let receiver_window = wait_for_receiver_window(child_id);
        let receiver_capture = capture_test_window(receiver_window)?;
        verify_receiver_paint(&capture, &codec, &receiver_capture)?;
        drop(receiver_capture);
        if close_receiver {
            // This HWND was matched against our own receiver child's PID.
            unsafe { PostMessageW(Some(receiver_window), WM_CLOSE, WPARAM(0), LPARAM(0))? };
            let deadline = Instant::now() + Duration::from_secs(5);
            while !codec.child_closed()? {
                wait_for_next_frame(deadline, "receiver did not exit after closing its window");
            }
        }
        let worker = release(State::Active {
            capture,
            codec,
            send: true,
        })
        .expect("codec thread");
        let deadline = Instant::now() + Duration::from_secs(5);
        // This is the same release path used when pressing Stop in the sender.
        while !worker.is_finished() || unsafe { IsWindow(Some(receiver_window)).as_bool() } {
            wait_for_next_frame(
                deadline,
                "receiver or codec thread survived session release",
            );
        }
        worker.join().expect("codec thread failed");
    }

    let capture = capture_test_window(fixture.0)?;
    drop(fixture);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !matches!(capture.update()?, CaptureUpdate::SourceClosed) {
        wait_for_next_frame(deadline, "capture did not report closing the source");
    }
    Ok(())
}

fn capture_test_window(window: HWND) -> Result<Capture> {
    // Callers supply only the solid-color fixture and its verified receiver.
    let item = unsafe {
        factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(window)
    }?;
    Capture::start(item)
}

fn verify_receiver_paint(capture: &Capture, codec: &Worker, receiver: &Capture) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let CaptureUpdate::Active {
            preview: Some(frame),
            ..
        } = capture.update()?
        {
            codec.offer(frame)?;
        }
        codec.take()?;
        if let CaptureUpdate::Active {
            preview: Some((image, _)),
            ..
        } = receiver.update()?
        {
            let center = (image.width * (image.height / 2) + image.width / 2) * 4;
            let color = &image.pixels[center..center + 3];
            if color
                .iter()
                .zip(FIXTURE_BGR)
                .all(|(&actual, expected)| actual.abs_diff(expected) <= 12)
            {
                return Ok(());
            }
        }
        wait_for_next_frame(deadline, "private receiver did not paint the fixture color");
    }
}

fn wait_for_receiver_window(child_id: u32) -> HWND {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut previous = None;
        // Search top-level receiver windows and accept only the exact child process.
        unsafe {
            while let Ok(window) = FindWindowExW(
                None,
                previous,
                PCWSTR::null(),
                w!("Zenden Private Receiver"),
            ) {
                let mut owner = 0;
                GetWindowThreadProcessId(window, Some(&mut owner));
                if owner == child_id && IsWindowVisible(window).as_bool() {
                    return window;
                }
                previous = Some(window);
            }
        }
        wait_for_next_frame(deadline, "private receiver window did not appear");
    }
}

fn wait_for_next_frame(deadline: Instant, failure: &str) {
    assert!(Instant::now() < deadline, "{failure}");
    pump_messages();
    std::thread::sleep(Duration::from_millis(10));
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
