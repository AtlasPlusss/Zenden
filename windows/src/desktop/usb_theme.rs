use super::{NAV_SCREENS, NAV_SETTINGS, PHONE, SHARE_WINDOW, SOURCE_LIST, START, STOP, UsbSetup};
use std::cell::RefCell;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const TEXT: COLORREF = COLORREF(0xfbf6f8);
const MUTED: COLORREF = COLORREF(0xd1bfc9);
const ACCENT: COLORREF = COLORREF(0xed5287);
const OUTLINE: COLORREF = COLORREF(0xf78ac0);
const INK: COLORREF = COLORREF(0x43202d);
const BACKGROUND: COLORREF = COLORREF(0x261317);
const SIDEBAR: COLORREF = COLORREF(0x211115);
const PANEL: COLORREF = COLORREF(0x311a21);
const BORDER: COLORREF = COLORREF(0x593849);
const ACTIVE: COLORREF = COLORREF(0x9bdd38);
const MAP: RECT = rect(182, 84, 714, 544);
const DETAILS: RECT = rect(734, 84, 974, 544);

thread_local! {
    static THEME: RefCell<Option<UsbTheme>> = const { RefCell::new(None) };
}

struct UsbTheme {
    sidebar_label: HWND,
    card_label: HWND,
    card_status: HWND,
    card_metrics: HWND,
    fields: [HWND; 4],
    picker: [HWND; 3],
    ready: bool,
    streaming: bool,
    settings: bool,
    choosing: bool,
    detected: bool,
    selected: bool,
    background: HBRUSH,
    sidebar: HBRUSH,
    panel: HBRUSH,
    accent: HBRUSH,
    disabled: HBRUSH,
    pressed: HBRUSH,
    stop: HBRUSH,
    body: HFONT,
    title: HFONT,
    subtitle: HFONT,
}

pub(super) fn install(buttons: [(HWND, i32); 3], setup: &UsbSetup, status: HWND, metrics: HWND) {
    let heading = &setup.heading;
    let fields = &setup.controls;
    // All HWNDs belong to this thread and stay alive until window destruction.
    unsafe {
        let theme = UsbTheme {
            sidebar_label: heading[0],
            card_label: heading[2],
            card_status: status,
            card_metrics: metrics,
            fields: *fields,
            picker: setup.picker,
            ready: false,
            streaming: false,
            settings: false,
            choosing: false,
            detected: false,
            selected: false,
            background: CreateSolidBrush(BACKGROUND),
            sidebar: CreateSolidBrush(SIDEBAR),
            panel: CreateSolidBrush(PANEL),
            accent: CreateSolidBrush(ACCENT),
            disabled: CreateSolidBrush(COLORREF(0x442733)),
            pressed: CreateSolidBrush(COLORREF(0xb9346c)),
            stop: CreateSolidBrush(COLORREF(0x513044)),
            body: font(16, FW_MEDIUM.0 as i32),
            title: font(37, FW_BOLD.0 as i32),
            subtitle: font(25, FW_BOLD.0 as i32),
        };
        for (button, y) in buttons {
            let _ = SetWindowPos(button, None, 750, y, 208, 43, SWP_NOACTIVATE | SWP_NOZORDER);
        }
        for button in buttons
            .map(|(button, _)| button)
            .into_iter()
            .chain(setup.nav)
            .chain([
                setup.picker[2],
                setup.device,
                setup.view,
                setup.share_window,
                setup.share_display,
                setup.profile,
                setup.stats,
                setup.cursor_button,
            ])
        {
            let style = GetWindowLongPtrW(button, GWL_STYLE);
            SetWindowLongPtrW(button, GWL_STYLE, (style & !0x0f) | (BS_OWNERDRAW as isize));
        }
        for control in heading
            .iter()
            .chain(fields)
            .chain(&setup.picker)
            .copied()
            .chain([
                status,
                metrics,
                setup.view,
                setup.share_window,
                setup.share_display,
                setup.profile,
                setup.stats,
                setup.cursor_button,
            ])
        {
            let font = if control == heading[1] {
                theme.title
            } else if control == heading[0] || control == heading[2] {
                theme.subtitle
            } else {
                theme.body
            };
            let _ = SendMessageW(
                control,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        let _ = SetWindowPos(
            status,
            None,
            760,
            145,
            190,
            82,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let _ = SetWindowPos(
            metrics,
            None,
            760,
            230,
            190,
            20,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let _ = SendMessageW(
            setup.picker[1],
            LB_SETITEMHEIGHT,
            Some(WPARAM(0)),
            Some(LPARAM(48)),
        );
        THEME.with(|current| current.replace(Some(theme)));
    }
}

unsafe fn font(size: i32, weight: i32) -> HFONT {
    // Segoe UI is installed on the Windows target.
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI Variable Display"),
        )
    }
}

pub(super) fn style_caption(hwnd: HWND) {
    for (attribute, color) in [
        (DWMWA_CAPTION_COLOR, BACKGROUND),
        (DWMWA_TEXT_COLOR, TEXT),
        (DWMWA_BORDER_COLOR, BORDER),
    ] {
        // The color lives through the call. Unsupported attributes leave the system frame in place.
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attribute,
                (&raw const color).cast(),
                std::mem::size_of::<COLORREF>() as u32,
            )
        };
    }
}

pub(super) fn set_state(hwnd: HWND, ready: bool, streaming: bool, setup: &UsbSetup) {
    let settings = setup.settings;
    let choosing = setup.sources.is_some();
    let changed = THEME.with(|current| {
        let mut current = current.borrow_mut();
        let Some(theme) = current.as_mut() else {
            return false;
        };
        let changed = (
            theme.ready,
            theme.streaming,
            theme.settings,
            theme.choosing,
            theme.detected,
            theme.selected,
        ) != (
            ready,
            streaming,
            settings,
            choosing,
            setup.phone_detected,
            setup.selected_device,
        );
        theme.ready = ready;
        theme.streaming = streaming;
        theme.settings = settings;
        theme.choosing = choosing;
        theme.detected = setup.phone_detected;
        theme.selected = setup.selected_device;
        changed
    });
    if changed {
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
}

pub(super) fn remove() {
    THEME.with(|current| current.replace(None));
}

pub(super) fn handle(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    THEME.with(|current| {
        let current = current.borrow();
        let theme = current.as_ref()?;
        // For these messages Windows supplies a paint DC or a live DRAWITEMSTRUCT.
        unsafe {
            match message {
                WM_ERASEBKGND => Some(LRESULT(1)),
                WM_PAINT => {
                    let mut paint = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut paint);
                    let mut client = RECT::default();
                    if GetClientRect(hwnd, &mut client).is_ok() {
                        theme.dashboard(dc, client);
                    }
                    let _ = EndPaint(hwnd, &paint);
                    Some(LRESULT(0))
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                    let dc = HDC(wparam.0 as *mut _);
                    let control = HWND(lparam.0 as *mut _);
                    let on_panel = control == theme.card_label
                        || control == theme.card_status
                        || control == theme.card_metrics
                        || theme.fields.contains(&control)
                        || theme.picker.contains(&control);
                    let on_sidebar = control == theme.sidebar_label;
                    let (color, brush) = if on_panel {
                        (PANEL, theme.panel)
                    } else if on_sidebar {
                        (SIDEBAR, theme.sidebar)
                    } else {
                        (BACKGROUND, theme.background)
                    };
                    let text = if control == theme.card_status || control == theme.card_metrics {
                        MUTED
                    } else {
                        TEXT
                    };
                    let _ = SetTextColor(dc, text);
                    let _ = SetBkMode(dc, OPAQUE);
                    let _ = SetBkColor(dc, color);
                    Some(LRESULT(brush.0 as isize))
                }
                WM_DRAWITEM if lparam.0 != 0 => {
                    let item = &*(lparam.0 as *const DRAWITEMSTRUCT);
                    if item.CtlID as usize == SOURCE_LIST {
                        theme.source_row(item);
                    } else {
                        theme.button(item);
                    }
                    Some(LRESULT(1))
                }
                _ => None,
            }
        }
    })
}

const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

impl UsbTheme {
    fn dashboard(&self, dc: HDC, client: RECT) {
        // Borrow the paint DC and restore its GDI objects before returning.
        unsafe {
            FillRect(dc, &client, self.background);
            FillRect(dc, &rect(0, 0, 160, client.bottom), self.sidebar);

            let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
            let pen = SelectObject(dc, GetStockObject(DC_PEN));
            let font = SelectObject(dc, self.body.into());
            let _ = SetBkMode(dc, TRANSPARENT);
            box_at(dc, rect(160, 0, 161, client.bottom), BORDER, BORDER, 0);
            box_at(dc, rect(16, 22, 45, 51), ACCENT, ACCENT, 10);
            let brand_font = SelectObject(dc, self.subtitle.into());
            text_in(dc, "Z", rect(16, 19, 45, 50), TEXT);
            SelectObject(dc, brand_font);

            box_at(dc, DETAILS, PANEL, BORDER, 22);
            box_at(dc, rect(750, 228, 958, 229), BORDER, BORDER, 0);
            let dot = if self.ready { ACTIVE } else { MUTED };
            box_at(dc, rect(938, 117, 947, 126), dot, dot, 9);
            box_at(
                dc,
                MAP,
                if self.settings || self.choosing {
                    PANEL
                } else {
                    BACKGROUND
                },
                BORDER,
                22,
            );
            if !self.settings && !self.choosing {
                self.diagram(dc);
            }
            for object in [font, pen, brush] {
                SelectObject(dc, object);
            }
        }
    }

    fn diagram(&self, dc: HDC) {
        // The caller selected the stock brush, pen and body font.
        unsafe {
            for y in (106..532).step_by(18) {
                for x in (204..703).step_by(18) {
                    let _ = SetPixelV(dc, x, y, BORDER);
                }
            }

            let link = if self.streaming {
                OUTLINE
            } else if self.ready {
                ACCENT
            } else {
                BORDER
            };
            if self.detected {
                box_at(dc, rect(418, 291, 532, 293), link, link, 0);
                box_at(dc, rect(447, 278, 504, 306), PANEL, link, 14);
                text_in(
                    dc,
                    "USB",
                    rect(447, 278, 504, 306),
                    if self.ready { OUTLINE } else { MUTED },
                );
            }
            let x = if self.detected { 0 } else { 135 };
            box_at(dc, rect(207 + x, 214, 418 + x, 370), PANEL, BORDER, 18);
            box_at(dc, rect(281 + x, 241, 344 + x, 284), OUTLINE, OUTLINE, 9);
            box_at(dc, rect(284 + x, 244, 341 + x, 281), INK, INK, 6);
            box_at(dc, rect(310 + x, 284, 315 + x, 294), OUTLINE, OUTLINE, 0);
            box_at(dc, rect(295 + x, 294, 330 + x, 298), OUTLINE, OUTLINE, 3);
            let label_font = SelectObject(dc, self.subtitle.into());
            text_in(dc, "PC", rect(212 + x, 309, 418 + x, 350), TEXT);
            SelectObject(dc, label_font);
        }
    }

    fn source_row(&self, item: &DRAWITEMSTRUCT) {
        // The list owns its strings and Windows supplies a clipped row DC.
        unsafe {
            let dc = item.hDC;
            let bounds = item.rcItem;
            FillRect(dc, &bounds, self.panel);
            if item.itemID == u32::MAX {
                return;
            }
            let index = Some(WPARAM(item.itemID as usize));
            let len = SendMessageW(item.hwndItem, LB_GETTEXTLEN, index, None).0;
            if !(0..=320).contains(&len) {
                return;
            }
            let mut text = vec![0; len as usize + 1];
            if SendMessageW(
                item.hwndItem,
                LB_GETTEXT,
                index,
                Some(LPARAM(text.as_mut_ptr() as isize)),
            )
            .0 < 0
            {
                return;
            }
            let active = item.itemState.0 & ODS_SELECTED.0 != 0;
            let focus = item.itemState.0 & ODS_FOCUS.0 != 0;
            let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
            let pen = SelectObject(dc, GetStockObject(DC_PEN));
            let font = SelectObject(dc, self.body.into());
            let row = rect(
                bounds.left + 4,
                bounds.top + 3,
                bounds.right - 4,
                bounds.bottom - 3,
            );
            box_at(
                dc,
                row,
                if active { INK } else { BACKGROUND },
                if active || focus { OUTLINE } else { BORDER },
                12,
            );
            let mut label = rect(row.left + 12, row.top, row.right - 37, row.bottom);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, if active { TEXT } else { MUTED });
            DrawTextW(
                dc,
                &mut text[..len as usize],
                &mut label,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            if active {
                text_in(
                    dc,
                    "✓",
                    rect(row.right - 34, row.top, row.right - 8, row.bottom),
                    OUTLINE,
                );
            }
            for object in [font, pen, brush] {
                SelectObject(dc, object);
            }
        }
    }

    fn phone_tile(&self, item: &DRAWITEMSTRUCT) {
        unsafe {
            let dc = item.hDC;
            FillRect(dc, &item.rcItem, self.background);
            let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
            let pen = SelectObject(dc, GetStockObject(DC_PEN));
            let font = SelectObject(dc, self.subtitle.into());
            let border = if self.selected {
                OUTLINE
            } else if self.ready {
                ACCENT
            } else {
                BORDER
            };
            box_at(
                dc,
                item.rcItem,
                if self.selected { INK } else { PANEL },
                border,
                18,
            );
            box_at(dc, rect(64, 14, 93, 59), OUTLINE, OUTLINE, 10);
            box_at(dc, rect(66, 16, 91, 57), PANEL, PANEL, 8);
            box_at(dc, rect(73, 20, 84, 22), OUTLINE, OUTLINE, 2);
            SetBkMode(dc, TRANSPARENT);
            text_in(dc, "Android", rect(0, 66, 157, 110), TEXT);
            if item.itemState.0 & ODS_FOCUS.0 != 0 {
                let _ = DrawFocusRect(dc, &rect(5, 5, 152, 115));
            }
            for object in [font, pen, brush] {
                SelectObject(dc, object);
            }
        }
    }

    fn button(&self, item: &DRAWITEMSTRUCT) {
        if item.CtlID as usize == PHONE {
            self.phone_tile(item);
            return;
        }
        let disabled = item.itemState.0 & ODS_DISABLED.0 != 0;
        let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
        let id = item.CtlID as usize;
        let nav = matches!(id, NAV_SCREENS | NAV_SETTINGS);
        let selected = id
            == if self.settings {
                NAV_SETTINGS
            } else {
                NAV_SCREENS
            };
        let primary = matches!(id, START | SHARE_WINDOW);
        let brush = if nav && selected {
            self.panel
        } else if disabled && !nav {
            self.disabled
        } else if nav {
            self.sidebar
        } else if pressed {
            self.pressed
        } else if primary {
            self.accent
        } else if id == STOP {
            self.stop
        } else {
            self.panel
        };
        let foreground = if disabled { MUTED } else { TEXT };
        // Restore the objects previously selected into the borrowed paint DC.
        unsafe {
            let dc = item.hDC;
            FillRect(
                dc,
                &item.rcItem,
                if nav { self.sidebar } else { self.panel },
            );
            let old_brush = SelectObject(dc, brush.into());
            let outline = !nav && !primary && !disabled && !pressed;
            let old_pen = SelectObject(dc, GetStockObject(if outline { DC_PEN } else { NULL_PEN }));
            if outline {
                SetDCPenColor(dc, BORDER);
            }
            let old_font = SelectObject(dc, self.body.into());
            let rect = item.rcItem;
            let _ = RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, 16, 16);
            if nav && selected {
                FillRect(
                    dc,
                    &RECT {
                        right: rect.left + 3,
                        top: rect.top + 10,
                        bottom: rect.bottom - 10,
                        ..rect
                    },
                    self.accent,
                );
            }
            let _ = SetBkMode(dc, TRANSPARENT);
            let _ = SetTextColor(dc, foreground);
            let mut text = [0; 128];
            let len = GetWindowTextW(item.hwndItem, &mut text) as usize;
            let mut bounds = rect;
            DrawTextW(
                dc,
                &mut text[..len],
                &mut bounds,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            if item.itemState.0 & ODS_FOCUS.0 != 0 {
                let focus = RECT {
                    left: rect.left + 4,
                    top: rect.top + 4,
                    right: rect.right - 4,
                    bottom: rect.bottom - 4,
                };
                let _ = DrawFocusRect(dc, &focus);
            }
            for object in [old_font, old_pen, old_brush] {
                SelectObject(dc, object);
            }
        }
    }
}

unsafe fn box_at(dc: HDC, r: RECT, fill: COLORREF, outline: COLORREF, radius: i32) {
    // The caller has selected the stock DC brush and pen.
    unsafe {
        SetDCBrushColor(dc, fill);
        SetDCPenColor(dc, outline);
        if radius == 0 {
            let _ = Rectangle(dc, r.left, r.top, r.right, r.bottom);
        } else {
            let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
        }
    }
}

unsafe fn text_in(dc: HDC, text: &str, mut bounds: RECT, color: COLORREF) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            &mut wide,
            &mut bounds,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

impl Drop for UsbTheme {
    fn drop(&mut self) {
        for object in [
            self.background.into(),
            self.sidebar.into(),
            self.panel.into(),
            self.accent.into(),
            self.disabled.into(),
            self.pressed.into(),
            self.stop.into(),
            self.body.into(),
            self.title.into(),
            self.subtitle.into(),
        ] {
            let _ = unsafe { DeleteObject(object) };
        }
    }
}
