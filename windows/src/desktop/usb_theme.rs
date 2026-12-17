use super::{
    NAV_SCREENS, NAV_SETTINGS, NODE, PAGE, SHARE_WINDOW, SOURCE_LIST, START, STOP, TOUCH, UsbSetup,
    WIFI,
};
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

pub(super) fn row_y(index: usize, count: usize) -> i32 {
    292 - 34 + (2 * index as i32 + 1 - count as i32) * 39
}

#[derive(PartialEq, Eq)]
struct Tile {
    selected: bool,
    ready: bool,
    active: bool,
    status: &'static str,
}

struct UsbTheme {
    sidebar_label: HWND,
    card_label: HWND,
    card_status: HWND,
    card_metrics: HWND,
    fields: [HWND; 4],
    picker: [HWND; 3],
    ready: bool,
    tiles: Vec<Tile>,
    page: usize,
    pages: usize,
    active: usize,
    settings: bool,
    wifi_mode: bool,
    choosing: bool,
    touch_active: bool,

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

pub(super) fn install(
    buttons: [(HWND, i32); 3],
    setup: &UsbSetup,
    status: HWND,
    metrics: HWND,
    phone_menu: HWND,
) {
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
            tiles: Vec::new(),
            page: 0,
            pages: 1,
            active: 0,
            settings: false,
            wifi_mode: false,
            choosing: false,
            touch_active: false,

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
            .chain(setup.nodes)
            .chain(setup.pages)
            .chain([
                setup.picker[2],
                setup.view,
                setup.share_window,
                setup.share_display,
                setup.profile,
                setup.stats,
                setup.cursor_button,
                setup.resolution,
                setup.pairing[0],
                setup.transport,
                setup.touch,
                phone_menu,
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
                setup.resolution,
                setup.touch,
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

pub(super) fn set_state(hwnd: HWND, ready: bool, setup: &UsbSetup) {
    let settings = setup.settings;
    let choosing = setup.sources.is_some();
    let changed = THEME.with(|current| {
        let mut current = current.borrow_mut();
        let Some(theme) = current.as_mut() else {
            return false;
        };
        let graph = &setup.graph;
        theme.touch_active = graph
            .current()
            .is_some_and(|stream| stream.touch.mode != super::touch::Mode::Off);
        let tiles: Vec<_> = graph
            .visible()
            .iter()
            .map(|d| {
                let stream = graph.streams.get(&d.slot);
                let status = match stream {
                    Some(s) if !s.live => "Conectando…",
                    Some(s) if s.display.is_some() => "Extendiendo",
                    Some(_) => "Compartiendo",
                    None if d.serial.starts_with("wifi:") && d.authorized => "Wi-Fi · Vinculado",
                    None if d.serial.starts_with("wifi:") => "Wi-Fi · Disponible",
                    None if !d.authorized => "Autoriza USB",
                    None if d.ready => "USB · Listo",
                    None => "Abre Zenden",
                };
                Tile {
                    selected: graph.selected == Some(d.slot),
                    ready: d.ready,
                    active: stream.is_some(),
                    status,
                }
            })
            .collect();
        let changed = (
            theme.ready,
            theme.settings,
            theme.wifi_mode,
            theme.choosing,
            theme.page,
            theme.pages,
            theme.active,
        ) != (
            ready,
            settings,
            setup.graph.wifi_mode,
            choosing,
            graph.page,
            graph.pages(),
            graph.streams.len(),
        ) || theme.tiles != tiles;
        theme.ready = ready;
        theme.settings = settings;
        theme.wifi_mode = setup.graph.wifi_mode;
        theme.choosing = choosing;
        theme.page = graph.page;
        theme.pages = graph.pages();
        theme.active = graph.streams.len();
        theme.tiles = tiles;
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

            let count = self.tiles.len();
            let x = if count == 0 { 355 } else { 205 };
            for (i, tile) in self.tiles.iter().enumerate() {
                let y = row_y(i, count) + 34;
                let color = if tile.active {
                    ACTIVE
                } else if tile.selected {
                    OUTLINE
                } else if tile.ready {
                    ACCENT
                } else {
                    BORDER
                };
                // Each edge leaves the PC and ends at its own USB node.
                SetDCPenColor(dc, color);
                let _ = MoveToEx(dc, x + 178, 292, None);
                let _ = LineTo(dc, 402, 292);
                let _ = LineTo(dc, 448, y);
                let _ = LineTo(dc, 466, y);
                box_at(dc, rect(449, y - 3, 456, y + 4), color, color, 7);
            }
            box_at(dc, rect(x, 209, x + 184, 375), PANEL, BORDER, 20);
            box_at(dc, rect(x + 62, 233, x + 122, 274), OUTLINE, OUTLINE, 9);
            box_at(dc, rect(x + 65, 236, x + 119, 271), INK, INK, 5);
            box_at(dc, rect(x + 90, 274, x + 95, 283), OUTLINE, OUTLINE, 0);
            box_at(dc, rect(x + 77, 282, x + 108, 286), OUTLINE, OUTLINE, 3);
            let old = SelectObject(dc, self.subtitle.into());
            text_in(dc, "PC", rect(x, 294, x + 184, 329), TEXT);
            SelectObject(dc, old);
            let label = match self.active {
                0 => "Este equipo".into(),
                1 => "1 transmisión".into(),
                n => format!("{n} transmisiones"),
            };
            text_in(
                dc,
                &label,
                rect(x, 330, x + 184, 356),
                if self.active > 0 { ACTIVE } else { MUTED },
            );
            if self.pages > 1 {
                text_in(
                    dc,
                    &format!("{} / {}", self.page + 1, self.pages),
                    rect(515, 498, 644, 530),
                    TEXT,
                );
            }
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
            let font = SelectObject(dc, self.body.into());
            if let Some(tile) = self.tiles.get(item.CtlID as usize - NODE) {
                let border = if tile.selected {
                    OUTLINE
                } else if tile.active {
                    ACTIVE
                } else {
                    BORDER
                };
                let bg = if tile.selected { INK } else { PANEL };
                box_at(dc, item.rcItem, bg, border, 16);
                box_at(dc, rect(16, 16, 38, 52), OUTLINE, OUTLINE, 7);
                box_at(dc, rect(18, 18, 36, 50), bg, bg, 5);
                box_at(dc, rect(24, 21, 30, 23), OUTLINE, OUTLINE, 2);
                SetBkMode(dc, TRANSPARENT);
                let mut title = [0; 96];
                let len = GetWindowTextW(item.hwndItem, &mut title) as usize;
                SetTextColor(dc, TEXT);
                DrawTextW(
                    dc,
                    &mut title[..len],
                    &mut rect(51, 9, 217, 34),
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                let color = if tile.active {
                    ACTIVE
                } else if tile.ready {
                    OUTLINE
                } else {
                    MUTED
                };
                box_at(dc, rect(52, 43, 59, 50), color, color, 7);
                let mut status = tile.status.encode_utf16().collect::<Vec<_>>();
                SetTextColor(dc, color);
                DrawTextW(
                    dc,
                    &mut status,
                    &mut rect(67, 34, 218, 58),
                    DT_SINGLELINE | DT_VCENTER,
                );
                if item.itemState.0 & ODS_FOCUS.0 != 0 {
                    let _ = DrawFocusRect(dc, &rect(4, 4, 222, 64));
                }
            }
            for object in [font, pen, brush] {
                SelectObject(dc, object);
            }
        }
    }

    fn button(&self, item: &DRAWITEMSTRUCT) {
        if (NODE..NODE + PAGE).contains(&(item.CtlID as usize)) {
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
        let touch_active = id == TOUCH && self.touch_active;
        let brush = if nav && selected {
            self.panel
        } else if disabled && !nav {
            self.disabled
        } else if nav {
            self.sidebar
        } else if pressed {
            self.pressed
        } else if primary || touch_active {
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
            if id == WIFI {
                connection_icon(
                    dc,
                    rect.left + 15,
                    rect.top + (rect.bottom - rect.top - 18) / 2,
                    self.wifi_mode,
                    foreground,
                );
                bounds.left += 29;
            }
            if nav {
                bounds.left += 14;
                bounds.right -= 8;
            }
            DrawTextW(
                dc,
                &mut text[..len],
                &mut bounds,
                (if nav { DT_LEFT } else { DT_CENTER }) | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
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

fn connection_icon(dc: HDC, x: i32, y: i32, wifi: bool, color: COLORREF) {
    use windows::Win32::Foundation::POINT;
    // The paint handler provides a live DC. Restore its pen before returning.
    unsafe {
        let pen = SelectObject(dc, GetStockObject(DC_PEN));
        let old = SetDCPenColor(dc, color);
        let line = |points: &[(i32, i32)]| {
            let points: Vec<_> = points
                .iter()
                .map(|&(dx, dy)| POINT {
                    x: x + dx,
                    y: y + dy,
                })
                .collect();
            let _ = Polyline(dc, &points);
        };
        if wifi {
            line(&[(0, 5), (4, 2), (9, 1), (14, 2), (18, 5)]);
            line(&[(3, 9), (6, 7), (9, 6), (12, 7), (15, 9)]);
            line(&[(6, 12), (9, 10), (12, 12)]);
            line(&[(8, 15), (11, 15)]);
        } else {
            line(&[(9, 16), (9, 1), (6, 4), (9, 1), (12, 4)]);
            line(&[(9, 11), (4, 7), (4, 4)]);
            line(&[(9, 13), (14, 9), (14, 6), (16, 6), (16, 8), (14, 8)]);
            line(&[(7, 17), (11, 17)]);
        }
        SetDCPenColor(dc, old);
        SelectObject(dc, pen);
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
