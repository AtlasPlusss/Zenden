use super::sources::touch_point;
use crate::live::{Phase, Touch};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::{KeyboardAndMouse::*, Pointer::*};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Off,
    Mouse,
    Independent,
}

#[derive(Default)]
pub(super) struct Input {
    pub mode: Mode,
    mouse_down: bool,
    device: Option<HSYNTHETICPOINTERDEVICE>,
    contacts: [Option<POINT>; 2],
}

impl Input {
    pub fn select(&mut self, owner: HWND, button: HWND, gestures: bool) -> Result<()> {
        self.release();
        let items = [
            (Mode::Off, w!("Desactivar toque")),
            (
                Mode::Mouse,
                if gestures {
                    w!("Mover y arrastrar el ratón")
                } else {
                    w!("Clic con el toque")
                },
            ),
            (Mode::Independent, w!("Táctil independiente")),
        ];
        let count = if gestures { 3 } else { 2 };
        let mut point = POINT::default();
        // The popup menu is owned and destroyed on the workspace UI thread.
        let choice = unsafe {
            let menu = CreatePopupMenu()?;
            let result = (|| -> Result<usize> {
                for (index, (mode, label)) in items.iter().take(count).enumerate() {
                    let flags = if *mode == self.mode {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    };
                    AppendMenuW(menu, flags, index + 1, *label)?;
                }
                let _ = ClientToScreen(button, &mut point);
                Ok(TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN,
                    point.x,
                    point.y,
                    None,
                    owner,
                    None,
                )
                .0 as usize)
            })();
            let _ = DestroyMenu(menu);
            result?
        };
        if let Some((mode, _)) = choice.checked_sub(1).and_then(|i| items[..count].get(i)) {
            self.mode = *mode;
        }
        Ok(())
    }

    pub fn apply(&mut self, display: [u16; 32], event: Touch) -> bool {
        let Touch::Contact { slot, phase, x, y } = event else {
            self.release();
            return true;
        };
        if self.mode == Mode::Off || (self.mode == Mode::Mouse && slot != 0) {
            return true;
        }
        let Some(point) = touch_point(display, x, y) else {
            return false;
        };
        if self.mode == Mode::Mouse {
            // Injection stays on the resolved virtual output. A drag owns a left press until Up.
            return unsafe {
                if SetPhysicalCursorPos(point.x, point.y).is_err() {
                    return false;
                }
                match phase {
                    Phase::Down if !self.mouse_down => {
                        self.mouse_down = mouse(MOUSEEVENTF_LEFTDOWN);
                        self.mouse_down
                    }
                    Phase::Up if self.mouse_down => {
                        if mouse(MOUSEEVENTF_LEFTUP) {
                            self.mouse_down = false;
                        }
                        !self.mouse_down
                    }
                    _ => true,
                }
            };
        }
        self.native(slot, phase, point)
    }

    fn native(&mut self, slot: usize, phase: Phase, point: POINT) -> bool {
        if (phase == Phase::Down) == self.contacts[slot].is_some() {
            return true;
        }
        if self.device.is_none() {
            self.device =
                unsafe { CreateSyntheticPointerDevice(PT_TOUCH, 2, POINTER_FEEDBACK_NONE) }.ok();
        }
        let Some(device) = self.device else {
            return false;
        };
        let mut points = self.contacts;
        if phase != Phase::Up {
            points[slot] = Some(point);
        }
        let mut frame = [POINTER_TYPE_INFO::default(); 2];
        let mut count = 0;
        for (id, position) in points.into_iter().enumerate() {
            if let Some(position) = position {
                let flags = match (id == slot, phase) {
                    (true, Phase::Down) => {
                        POINTER_FLAG_DOWN | POINTER_FLAG_INCONTACT | POINTER_FLAG_INRANGE
                    }
                    (true, Phase::Up) => POINTER_FLAG_UP,
                    _ => POINTER_FLAG_UPDATE | POINTER_FLAG_INCONTACT | POINTER_FLAG_INRANGE,
                };
                frame[count] = pointer(id, position, flags);
                count += 1;
            }
        }
        if !inject_preserving_cursor(device, &mut frame[..count], &points) {
            return false;
        }
        self.contacts = points;
        if phase == Phase::Up {
            self.contacts[slot] = None;
        }
        true
    }

    pub fn release(&mut self) {
        if self.mouse_down {
            let _ = mouse(MOUSEEVENTF_LEFTUP);
            self.mouse_down = false;
        }
        if let Some(device) = self.device.take() {
            let mut frame = self
                .contacts
                .into_iter()
                .enumerate()
                .filter_map(|(id, p)| {
                    p.map(|p| pointer(id, p, POINTER_FLAG_UP | POINTER_FLAG_CANCELED))
                })
                .collect::<Vec<_>>();
            // Release all active contacts before destroying this owned device.
            unsafe {
                if !frame.is_empty() {
                    let _ = inject_preserving_cursor(device, &mut frame, &self.contacts);
                }
                DestroySyntheticPointerDevice(device);
            }
        }
        self.contacts = [None; 2];
    }
}

fn inject_preserving_cursor(
    device: HSYNTHETICPOINTERDEVICE,
    frame: &mut [POINTER_TYPE_INFO],
    physical: &[Option<POINT>; 2],
) -> bool {
    let mut before = POINT::default();
    let mut after = POINT::default();
    // Windows may position the legacy cursor on the primary touch contact. Only
    // undo a jump to a coordinate we injected, leaving unrelated cursor motion alone.
    unsafe {
        let has_cursor = GetPhysicalCursorPos(&mut before).is_ok();
        let origin_x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let origin_y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        for contact in frame.iter_mut() {
            let p = &mut contact.Anonymous.touchInfo.pointerInfo.ptPixelLocation;
            p.x -= origin_x;
            p.y -= origin_y;
        }
        let injected = InjectSyntheticPointerInput(device, frame).is_ok();
        if injected
            && has_cursor
            && GetPhysicalCursorPos(&mut after).is_ok()
            && after != before
            && physical.contains(&Some(after))
        {
            let _ = SetPhysicalCursorPos(before.x, before.y);
        }
        injected
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.release();
    }
}

fn pointer(id: usize, point: POINT, flags: POINTER_FLAGS) -> POINTER_TYPE_INFO {
    POINTER_TYPE_INFO {
        r#type: PT_TOUCH,
        Anonymous: POINTER_TYPE_INFO_0 {
            touchInfo: POINTER_TOUCH_INFO {
                pointerInfo: POINTER_INFO {
                    pointerType: PT_TOUCH,
                    pointerId: (id + 1) as u32,
                    pointerFlags: flags,
                    ptPixelLocation: point,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS) -> bool {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
}
