use super::sources::touch_point;
use crate::live::{Phase, Touch};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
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
    held: Option<Held>,
}

/// A logical primary button held by Android, released on lift or cancel.
struct Held {
    button: Physical,
    origin: POINT,
    at: POINT,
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
        let (x, y) = match event {
            Touch::Cancel => {
                self.release();
                return true;
            }
            Touch::Contact { x, y, .. }
            | Touch::Secondary { x, y }
            | Touch::Primary { x, y, .. } => (x, y),
        };
        if self.mode != Mode::Independent {
            return true;
        }
        let Some(point) = touch_point(display, x, y) else {
            return false;
        };
        match event {
            Touch::Contact { slot, phase, .. } => self.native(slot, phase, point),
            Touch::Secondary { .. } => self.secondary(display, point),
            Touch::Primary { phase, .. } => self.primary(display, phase, point),
            Touch::Cancel => true,
        }
    }

    /// One logical secondary click at `point`. The cursor returns to a position
    /// outside the output only after Windows has processed both button events.
    fn secondary(&mut self, display: [u16; 32], point: POINT) -> bool {
        let button = Button::Secondary.physical();
        if self.busy() || button.pressed() {
            return true;
        }
        let Some(origin) = place(point) else {
            return false;
        };
        if !send(&[button.down]) {
            return false;
        }
        let processed = button.settled(true);
        if !send(&[button.up]) {
            return false;
        }
        if processed && button.settled(false) {
            restore(display, origin, point);
        }
        true
    }

    /// Holds the logical primary button from a stationary Android hold until
    /// it lifts. Moves while held drag the cursor across the same output.
    fn primary(&mut self, display: [u16; 32], phase: Phase, point: POINT) -> bool {
        match (phase, self.held.as_mut()) {
            (Phase::Down, None) => {
                let button = Button::Primary.physical();
                if self.busy() || button.pressed() {
                    return true;
                }
                let Some(origin) = place(point) else {
                    return false;
                };
                if !send(&[button.down]) {
                    return false;
                }
                self.held = Some(Held {
                    button,
                    origin,
                    at: point,
                });
                true
            }
            (Phase::Move, Some(held)) => {
                if held.at == point {
                    return true;
                }
                held.at = point;
                move_to(point)
            }
            (Phase::Up, Some(_)) => {
                let Some(held) = self.held.take() else {
                    return true;
                };
                let moved = held.at == point || move_to(point);
                if !send(&[held.button.up]) {
                    return false;
                }
                if moved && held.button.settled(false) {
                    restore(display, held.origin, point);
                }
                moved
            }
            _ => true,
        }
    }

    fn busy(&self) -> bool {
        self.held.is_some() || self.contacts.iter().any(Option::is_some)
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
        if let Some(held) = self.held.take() {
            // Lift in place. Cancellation never moves the cursor.
            let _ = send(&[held.button.up]);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Primary,
    Secondary,
}

/// SendInput flags and GetAsyncKeyState address physical buttons, so a logical
/// button maps through the user's swapped-button setting once per action.
#[derive(Clone, Copy)]
struct Physical {
    down: MOUSE_EVENT_FLAGS,
    up: MOUSE_EVENT_FLAGS,
    key: VIRTUAL_KEY,
}

impl Button {
    fn physical(self) -> Physical {
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        physical_button(self, swapped)
    }
}

fn physical_button(button: Button, swapped: bool) -> Physical {
    if (button == Button::Primary) != swapped {
        Physical {
            down: MOUSEEVENTF_LEFTDOWN,
            up: MOUSEEVENTF_LEFTUP,
            key: VK_LBUTTON,
        }
    } else {
        Physical {
            down: MOUSEEVENTF_RIGHTDOWN,
            up: MOUSEEVENTF_RIGHTUP,
            key: VK_RBUTTON,
        }
    }
}

impl Physical {
    fn pressed(self) -> bool {
        // Reads the asynchronous state of one physical button.
        unsafe { GetAsyncKeyState(i32::from(self.key.0)) as u16 & 0x8000 != 0 }
    }

    /// Waits briefly until Windows has processed an injected transition.
    fn settled(self, down: bool) -> bool {
        let deadline = Instant::now() + Duration::from_millis(100);
        loop {
            if self.pressed() == down {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Moves the cursor onto a validated output point and returns where it was.
fn place(point: POINT) -> Option<POINT> {
    let mut origin = POINT::default();
    unsafe { GetPhysicalCursorPos(&mut origin) }.ok()?;
    move_to(point).then_some(origin)
}

fn move_to(point: POINT) -> bool {
    let mut cursor = POINT::default();
    // Physical coordinates come from the assigned output's display settings.
    unsafe {
        SetPhysicalCursorPos(point.x, point.y).is_ok()
            && GetPhysicalCursorPos(&mut cursor).is_ok()
            && cursor == point
            // A zero relative move delivers the new position as mouse input,
            // which drag operations and raw-input applications observe.
            && send(&[MOUSEEVENTF_MOVE])
    }
}

/// Returns the cursor only when it started outside the assigned output and
/// nothing else moved it after the injected action.
fn restore(display: [u16; 32], origin: POINT, at: POINT) {
    let (Some(first), Some(last)) = (
        touch_point(display, 0, 0),
        touch_point(display, u16::MAX, u16::MAX),
    ) else {
        return;
    };
    let mut cursor = POINT::default();
    unsafe {
        if !inside(origin, first, last) && GetPhysicalCursorPos(&mut cursor).is_ok() && cursor == at
        {
            let _ = SetPhysicalCursorPos(origin.x, origin.y);
        }
    }
}

fn inside(point: POINT, first: POINT, last: POINT) -> bool {
    (first.x..=last.x).contains(&point.x) && (first.y..=last.y).contains(&point.y)
}

fn send(flags: &[MOUSE_EVENT_FLAGS]) -> bool {
    let events = flags
        .iter()
        .map(|&flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        })
        .collect::<Vec<_>>();
    // The events are fully initialized mouse inputs with relative zero motion.
    unsafe { SendInput(&events, std::mem::size_of::<INPUT>() as i32) as usize == events.len() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_buttons_follow_the_swap_setting() {
        let left = physical_button(Button::Primary, false);
        assert_eq!(
            (left.down, left.up, left.key),
            (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, VK_LBUTTON)
        );
        let right = physical_button(Button::Secondary, false);
        assert_eq!(right.key, VK_RBUTTON);
        assert_eq!(physical_button(Button::Primary, true).key, VK_RBUTTON);
        let swapped = physical_button(Button::Secondary, true);
        assert_eq!(
            (swapped.down, swapped.up),
            (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
        );
    }

    #[test]
    fn restoring_is_limited_to_origins_outside_the_output() {
        let first = POINT { x: 1920, y: 0 };
        let last = POINT { x: 3199, y: 719 };
        assert!(inside(POINT { x: 1920, y: 719 }, first, last));
        assert!(!inside(POINT { x: 1919, y: 10 }, first, last));
        assert!(!inside(POINT { x: 2000, y: 720 }, first, last));
    }

    #[test]
    fn inactive_or_unassigned_input_never_injects() {
        let mut input = Input::default();
        let click = Touch::Secondary { x: 1, y: 1 };
        let hold = Touch::Primary {
            phase: Phase::Down,
            x: 1,
            y: 1,
        };
        // Gestures disabled: actions are ignored before any output lookup.
        assert!(input.apply([0; 32], click));
        assert!(input.apply([0; 32], hold));
        assert!(input.held.is_none());
        // Enabled but unassigned output: the action is refused, not injected.
        input.mode = Mode::Independent;
        assert!(!input.apply([0; 32], hold));
        assert!(input.held.is_none());
        // Lifts or moves without a held button are no-ops.
        let lift = Touch::Primary {
            phase: Phase::Up,
            x: 1,
            y: 1,
        };
        assert!(input.primary([0; 32], Phase::Up, POINT::default()));
        assert!(input.primary([0; 32], Phase::Move, POINT::default()));
        assert!(input.apply([0; 32], Touch::Cancel));
        input.mode = Mode::Off;
        assert!(input.apply([0; 32], lift));
    }
}
