use crate::capture::{Capture, CaptureUpdate};
use windows::Graphics::Capture::{
    GraphicsCaptureItem, GraphicsCapturePicker, GraphicsCaptureSession,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, S_OK, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HRESULT, HSTRING, Interface, PCWSTR, Result, w};
use windows_future::{AsyncStatus, IAsyncOperation};

const START: usize = 101;
const STOP: usize = 102;
const COMMAND: u32 = WM_APP + 1;
const TIMER: usize = 1;

enum State {
    Idle,
    Selecting(IAsyncOperation<GraphicsCaptureItem>),
    Active(Capture),
}

struct Window {
    hwnd: HWND,
    start: HWND,
    stop: HWND,
    status: HWND,
    state: State,
}

impl Window {
    fn start_selection(&mut self) -> Result<()> {
        if !matches!(self.state, State::Idle) {
            return Ok(());
        }
        if !GraphicsCaptureSession::IsSupported()? {
            self.controls("Screen capture is unavailable on this system.");
            return Ok(());
        }
        let picker = GraphicsCapturePicker::new()?;
        let initializer = picker.cast::<IInitializeWithWindow>()?;
        // The top-level HWND belongs to this STA and stays alive while the picker runs.
        unsafe { initializer.Initialize(self.hwnd)? };
        self.state = State::Selecting(picker.PickSingleItemAsync()?);
        self.controls("Choose a window or display in the Windows picker.");
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        match &self.state {
            State::Idle => {}
            State::Selecting(operation) => match operation.Status()? {
                AsyncStatus::Started => {}
                AsyncStatus::Canceled => self.stop("Selection canceled."),
                _ => {
                    let item = match operation.GetResults() {
                        Ok(item) => item,
                        // A completed picker returns a null capture item on dismissal.
                        Err(error) if error.code() == S_OK => {
                            self.stop("Selection canceled.");
                            return Ok(());
                        }
                        Err(error) => return Err(error),
                    };
                    self.status("Starting capture...");
                    self.state = State::Active(Capture::start(item)?);
                    self.controls("Capturing. Waiting for the first frame...");
                }
            },
            State::Active(capture) => match capture.update()? {
                CaptureUpdate::Waiting => {}
                CaptureUpdate::SourceClosed => self.stop("The selected source closed."),
                CaptureUpdate::Sample(sample, replacements) => {
                    let seconds = sample.elapsed_ticks as f64 / 10_000_000.0;
                    let fps = if seconds > 0.0 {
                        (sample.sequence - 1) as f64 / seconds
                    } else {
                        0.0
                    };
                    self.status(&format!(
                        "Capturing · {} × {} px\r\n{} frames · {:.1} average FPS · {} samples replaced\r\nLatest sample age: {} ms",
                        sample.size.Width,
                        sample.size.Height,
                        sample.sequence,
                        fps,
                        replacements,
                        sample.arrived.elapsed().as_millis(),
                    ));
                }
            },
        }
        Ok(())
    }

    fn stop(&mut self, status: &str) {
        release(std::mem::replace(&mut self.state, State::Idle));
        self.controls(status);
    }

    fn status(&self, text: &str) {
        // The child window handle belongs to this UI thread.
        let _ = unsafe { SetWindowTextW(self.status, &HSTRING::from(text)) };
    }

    fn controls(&self, status: &str) {
        self.status(status);
        let idle = matches!(self.state, State::Idle);
        // Both controls are owned by this parent window and UI thread.
        unsafe {
            let _ = EnableWindow(self.start, idle);
            let _ = EnableWindow(self.stop, !idle);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        release(std::mem::replace(&mut self.state, State::Idle));
    }
}

fn release(state: State) {
    if let State::Selecting(operation) = state {
        let _ = operation.Cancel();
    }
}

pub(crate) fn run() -> Result<()> {
    let _apartment = Apartment::initialize()?;
    let mut window = create_window()?;
    window.controls("Ready. Choose a window or display to begin.");
    // The message buffer is initialized, and the HWND is owned by this thread.
    unsafe {
        if SetTimer(Some(window.hwnd), TIMER, 125, None) == 0 {
            return Err(Error::from_thread());
        }
        let _ = ShowWindow(window.hwnd, SW_SHOW);
        let mut message = MSG::default();
        loop {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(Error::from_thread()),
                0 => return Ok(()),
                _ => {}
            }
            if message.hwnd == window.hwnd {
                let result = match message.message {
                    COMMAND if message.wParam.0 == START => window.start_selection(),
                    COMMAND if message.wParam.0 == STOP => {
                        window.stop("Capture stopped.");
                        Ok(())
                    }
                    WM_TIMER if message.wParam.0 == TIMER => window.tick(),
                    _ => {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                        Ok(())
                    }
                };
                if let Err(error) = result {
                    let reason = if error.code() == windows::Win32::Foundation::E_INVALIDARG {
                        "Unsupported source size or capture configuration."
                    } else {
                        "Could not start or continue capture. Try selecting the source again."
                    };
                    window.stop(&format!(
                        "{reason}\r\nWindows code {:#010x}",
                        error.code().0 as u32
                    ));
                }
            } else {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

struct Apartment;

impl Apartment {
    fn initialize() -> Result<Self> {
        // This guard is created and dropped on the UI thread.
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // Matches the successful RoInitialize on this thread.
        unsafe { RoUninitialize() };
    }
}

fn create_window() -> Result<Window> {
    // The class name is static and the module and child handles live on this UI thread.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class_name = w!("ZendenCaptureDiagnostic");
        let class = WNDCLASSW {
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 as usize + 1) as *mut _),
            lpszClassName: class_name,
            lpfnWndProc: Some(window_proc),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("Zenden Capture Diagnostic"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            490,
            192,
            None,
            None,
            Some(instance),
            None,
        )?;
        let start = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("Select and start"),
            WS_VISIBLE | WS_CHILD | WS_TABSTOP,
            18,
            16,
            140,
            32,
            Some(hwnd),
            Some(HMENU(START as *mut _)),
            Some(instance),
            None,
        )?;
        let stop = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("Stop"),
            WS_VISIBLE | WS_CHILD | WS_TABSTOP,
            168,
            16,
            90,
            32,
            Some(hwnd),
            Some(HMENU(STOP as *mut _)),
            Some(instance),
            None,
        )?;
        let status = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            PCWSTR::null(),
            WS_VISIBLE | WS_CHILD,
            18,
            66,
            435,
            76,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )?;
        Ok(Window {
            hwnd,
            start,
            stop,
            status,
            state: State::Idle,
        })
    }
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Windows supplies a valid handle and arguments for this registered window proc.
    unsafe {
        match message {
            WM_COMMAND if wparam.0 >> 16 == 0 && matches!(wparam.0, START | STOP) => {
                // Queue the action so opening the picker cannot reenter application state.
                let _ = PostMessageW(Some(hwnd), COMMAND, wparam, LPARAM(0));
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

pub(crate) fn show_startup_error(code: HRESULT) {
    let message = HSTRING::from(format!(
        "Unable to open the capture diagnostic.\r\nWindows code {:#010x}",
        code.0 as u32
    ));
    // The string buffers remain valid until the modal error dialog returns.
    unsafe {
        MessageBoxW(None, &message, w!("Zenden"), MB_OK | MB_ICONERROR);
    }
}
