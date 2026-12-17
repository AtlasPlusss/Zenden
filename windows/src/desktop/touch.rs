use super::sources::touch_point;
use crate::live::{Phase, Touch};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::Pointer::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Off,
    LegacyTap,
    Independent,
}

#[derive(Default)]
pub(super) struct Input {
    pub mode: Mode,
    device: Option<HSYNTHETICPOINTERDEVICE>,
    contacts: [Option<POINT>; 2],
}

impl Input {
    pub fn toggle(&mut self, gestures: bool) {
        self.release();
        self.mode = match self.mode {
            Mode::Off if gestures => Mode::Independent,
            Mode::Off => Mode::LegacyTap,
            _ => Mode::Off,
        };
    }

    pub fn apply(&mut self, display: [u16; 32], event: Touch) -> bool {
        let Touch::Contact { slot, phase, x, y } = event else {
            self.release();
            return true;
        };
        if self.mode != Mode::Independent {
            return true;
        }
        let Some(point) = touch_point(display, x, y) else {
            return false;
        };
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
