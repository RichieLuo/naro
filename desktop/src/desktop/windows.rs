use super::{Language, style::Palette};
use eframe::egui::{
    self, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, ViewportCommand, WidgetInfo, WidgetType,
    pos2, vec2,
};
use std::{
    cell::Cell,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    ptr,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute},
        Gdi::ScreenToClient,
    },
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Input::KeyboardAndMouse::{
            ReleaseCapture, SetCapture, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
        },
        Shell::{
            DefSubclassProc, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
            NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
            RemoveWindowSubclass, SetCurrentProcessExplicitAppUserModelID, SetWindowSubclass,
            Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            GetClientRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
            HTMAXBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDI_APPLICATION, IsZoomed,
            LoadIconW, SM_CXFRAME, SM_CYFRAME, WM_CAPTURECHANGED, WM_LBUTTONUP, WM_MOUSEMOVE,
            WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCMOUSELEAVE,
            WM_NCMOUSEMOVE,
        },
    },
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

const CAPTION_BUTTON_WIDTH: f32 = 46.;
pub(super) const CAPTION_BUTTONS_WIDTH: f32 = 3. * CAPTION_BUTTON_WIDTH;

pub(super) struct TitleBar {
    ctx: egui::Context,
    pub(super) header_drag: Cell<Rect>,
    pub(super) sidebar_drag: Cell<Rect>,
    maximize_button: Cell<Rect>,
    maximize_hovered: Cell<bool>,
    maximize_pressed: Cell<bool>,
}

impl TitleBar {
    pub(super) fn new(ctx: egui::Context) -> Self {
        Self {
            ctx,
            header_drag: Cell::new(Rect::NOTHING),
            sidebar_drag: Cell::new(Rect::NOTHING),
            maximize_button: Cell::new(Rect::NOTHING),
            maximize_hovered: Cell::new(false),
            maximize_pressed: Cell::new(false),
        }
    }

    pub(super) fn install(cc: &eframe::CreationContext<'_>) -> Option<Rc<Self>> {
        let title_bar = cc.window_handle().ok().and_then(|handle| {
            let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return None;
            };
            let hwnd = handle.hwnd.get() as HWND;
            let title_bar = Rc::new(Self::new(cc.egui_ctx.clone()));
            let data = Rc::into_raw(title_bar.clone());
            // SAFETY: The HWND belongs to this thread. The subclass owns one Rc until WM_NCDESTROY.
            unsafe {
                if SetWindowSubclass(hwnd, Some(window_proc), 0, data as usize) == 0 {
                    drop(Rc::from_raw(data));
                    return None;
                }
                // Windows 11 can round the resizable frame around the client-painted title bar.
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                    ptr::from_ref(&DWMWCP_ROUND).cast(),
                    size_of_val(&DWMWCP_ROUND) as u32,
                );
            }
            Some(title_bar)
        });
        if title_bar.is_none() {
            cc.egui_ctx
                .send_viewport_cmd(ViewportCommand::Decorations(true));
        }
        title_bar
    }

    pub(super) fn paint_buttons(&self, ui: &mut egui::Ui, header: Rect) {
        let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
        let language = Language::in_ui(ui);
        let palette = Palette::of(ui);
        let left = header.right() - CAPTION_BUTTONS_WIDTH;
        for (i, (label, command)) in [
            ("最小化", ViewportCommand::Minimized(true)),
            (
                if maximized {
                    "还原窗口"
                } else {
                    "最大化"
                },
                ViewportCommand::Maximized(!maximized),
            ),
            ("关闭", ViewportCommand::Close),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = Rect::from_min_size(
                pos2(left + i as f32 * CAPTION_BUTTON_WIDTH, header.top()),
                vec2(CAPTION_BUTTON_WIDTH, header.height()),
            );
            let response = ui.interact(rect, ui.id().with(("caption button", i)), Sense::click());
            let label = language.text(label);
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
            if response.clicked() {
                ui.ctx().send_viewport_cmd(command);
            }
            let is_maximize = i == 1;
            if is_maximize {
                self.maximize_button.set(rect * ui.ctx().pixels_per_point());
            }
            let hovered = response.hovered()
                || response.has_focus()
                || (is_maximize && self.maximize_hovered.get());
            let pressed = response.is_pointer_button_down_on()
                || (is_maximize && hovered && self.maximize_pressed.get());
            let close = i == 2;
            let fill = match (close, pressed, hovered) {
                (true, true, _) => Color32::from_rgb(159, 33, 24),
                (true, false, true) => Color32::from_rgb(196, 43, 28),
                (false, true, _) => palette.tint,
                (false, false, true) => palette.soft,
                _ => palette.paper,
            };
            let ink = if close && (pressed || hovered) {
                Color32::WHITE
            } else {
                palette.ink
            };
            let painter = ui.painter();
            // The header separator runs below all three caption buttons.
            painter.rect_filled(rect.with_max_y(rect.bottom() - 1.), 0, fill);
            let stroke = Stroke::new(1., ink);
            let center = rect.center();
            let glyph = Rect::from_center_size(center, vec2(10., 10.));
            match i {
                0 => {
                    painter.hline(glyph.x_range(), center.y, stroke);
                }
                1 if maximized => {
                    let front = Rect::from_min_size(glyph.left_top() + vec2(0., 3.), vec2(7., 7.));
                    let back = front.translate(vec2(3., -3.));
                    painter.line_segment([back.left_top(), back.right_top()], stroke);
                    painter.line_segment([back.right_top(), back.right_bottom()], stroke);
                    painter.line_segment([back.left_top(), pos2(back.left(), front.top())], stroke);
                    painter.line_segment(
                        [pos2(front.right(), back.bottom()), back.right_bottom()],
                        stroke,
                    );
                    painter.rect_stroke(front, 0, stroke, StrokeKind::Inside);
                }
                1 => {
                    painter.rect_stroke(glyph, 0, stroke, StrokeKind::Inside);
                }
                _ => {
                    painter.line_segment([glyph.left_top(), glyph.right_bottom()], stroke);
                    painter.line_segment([glyph.right_top(), glyph.left_bottom()], stroke);
                }
            }
            response.on_hover_text(label);
        }
    }

    fn set_maximize_hover(&self, hovered: bool) -> bool {
        let changed = self.maximize_hovered.replace(hovered) != hovered;
        if changed {
            self.ctx.request_repaint();
        }
        changed
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let title_bar = data as *const TitleBar;
    // SAFETY: The subclass runs on the window thread while its Rc reference is live.
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(window_proc), 0);
            drop(Rc::from_raw(title_bar));
            return DefSubclassProc(hwnd, message, wparam, lparam);
        }
        let title_bar = &*title_bar;
        let over_maximize = wparam == HTMAXBUTTON as WPARAM;
        match message {
            WM_NCHITTEST => return hit_test(hwnd, lparam, title_bar) as LRESULT,
            WM_NCMOUSEMOVE => {
                if title_bar.set_maximize_hover(over_maximize) && over_maximize {
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    });
                }
            }
            WM_NCMOUSELEAVE => {
                title_bar.set_maximize_hover(false);
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if over_maximize => {
                // Win11 recognizes HTMAXBUTTON for Snap Layouts. Use capture for the
                // painted button so releasing outside it cancels the click.
                SetCapture(hwnd);
                title_bar.maximize_pressed.set(true);
                title_bar.ctx.request_repaint();
                return 0;
            }
            WM_MOUSEMOVE if title_bar.maximize_pressed.get() => {
                title_bar.set_maximize_hover(
                    title_bar
                        .maximize_button
                        .get()
                        .contains(mouse_point(lparam)),
                );
            }
            WM_LBUTTONUP if title_bar.maximize_pressed.replace(false) => {
                ReleaseCapture();
                if title_bar
                    .maximize_button
                    .get()
                    .contains(mouse_point(lparam))
                {
                    title_bar
                        .ctx
                        .send_viewport_cmd(ViewportCommand::Maximized(IsZoomed(hwnd) == 0));
                } else {
                    title_bar.ctx.request_repaint();
                }
                return 0;
            }
            WM_CAPTURECHANGED if title_bar.maximize_pressed.replace(false) => {
                title_bar.ctx.request_repaint();
            }
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

fn signed_coordinates(lparam: LPARAM) -> POINT {
    // Coordinates can be negative on monitors to the left of or above the main one.
    POINT {
        x: lparam as i16 as i32,
        y: (lparam >> 16) as i16 as i32,
    }
}

fn mouse_point(lparam: LPARAM) -> Pos2 {
    let point = signed_coordinates(lparam);
    pos2(point.x as f32, point.y as f32)
}

fn hit_test(hwnd: HWND, lparam: LPARAM, title_bar: &TitleBar) -> u32 {
    let mut point = signed_coordinates(lparam);
    let mut client = RECT::default();
    // SAFETY: The subclass receives a live HWND and supplies Win32 output storage.
    unsafe {
        if ScreenToClient(hwnd, &mut point) == 0 || GetClientRect(hwnd, &mut client) == 0 {
            return HTCLIENT;
        }
        if IsZoomed(hwnd) == 0 {
            let dpi = GetDpiForWindow(hwnd);
            let x_border = GetSystemMetricsForDpi(SM_CXFRAME, dpi);
            let y_border = GetSystemMetricsForDpi(SM_CYFRAME, dpi);
            let left = point.x < x_border;
            let right = point.x >= client.right - x_border;
            if point.y < y_border {
                return match (left, right) {
                    (true, _) => HTTOPLEFT,
                    (_, true) => HTTOPRIGHT,
                    _ => HTTOP,
                };
            }
            if point.y >= client.bottom - y_border {
                return match (left, right) {
                    (true, _) => HTBOTTOMLEFT,
                    (_, true) => HTBOTTOMRIGHT,
                    _ => HTBOTTOM,
                };
            }
            if left {
                return HTLEFT;
            }
            if right {
                return HTRIGHT;
            }
        }
    }
    let point = pos2(point.x as f32, point.y as f32);
    if title_bar.maximize_button.get().contains(point) {
        HTMAXBUTTON
    } else if title_bar.header_drag.get().contains(point)
        || title_bar.sidebar_drag.get().contains(point)
    {
        HTCAPTION
    } else {
        HTCLIENT
    }
}

const NOTIFY_ICON_ID: u32 = 1;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WINDOWS_AUMID: &str = "chat.bato.narolink";
const WINRT_TOAST_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$aumid = 'chat.bato.narolink'
$regPath = "HKCU:\Software\Classes\AppUserModelId\$aumid"
if (-not (Test-Path $regPath)) {
    New-Item -Path $regPath -Force | Out-Null
}
Set-ItemProperty -Path $regPath -Name 'DisplayName' -Value 'Naro'
if ($env:NARO_NOTIFY_ICON -and (Test-Path $env:NARO_NOTIFY_ICON)) {
    Set-ItemProperty -Path $regPath -Name 'IconUri' -Value $env:NARO_NOTIFY_ICON
    Set-ItemProperty -Path $regPath -Name 'IconBackgroundColor' -Value '00000000'
}
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.UI.Notifications.ToastNotification, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
if ($env:NARO_NOTIFY_SUBTITLE) {
    $xml.LoadXml('<toast><visual><binding template="ToastGeneric"><text/><text/><text/></binding></visual></toast>')
    $nodes = $xml.GetElementsByTagName('text')
    $nodes.Item(0).AppendChild($xml.CreateTextNode($env:NARO_NOTIFY_TITLE)) | Out-Null
    $nodes.Item(1).AppendChild($xml.CreateTextNode($env:NARO_NOTIFY_SUBTITLE)) | Out-Null
    $nodes.Item(2).AppendChild($xml.CreateTextNode($env:NARO_NOTIFY_BODY)) | Out-Null
} else {
    $xml.LoadXml('<toast><visual><binding template="ToastGeneric"><text/><text/></binding></visual></toast>')
    $nodes = $xml.GetElementsByTagName('text')
    $nodes.Item(0).AppendChild($xml.CreateTextNode($env:NARO_NOTIFY_TITLE)) | Out-Null
    $nodes.Item(1).AppendChild($xml.CreateTextNode($env:NARO_NOTIFY_BODY)) | Out-Null
}
$toast = New-Object Windows.UI.Notifications.ToastNotification $xml
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($aumid).Show($toast)
"#;

pub(super) struct DesktopNotifier {
    hwnd: Option<HWND>,
    icon_path: Option<PathBuf>,
    tray_added: Arc<AtomicBool>,
}

impl DesktopNotifier {
    pub(super) fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut wide_aumid: Vec<u16> = WINDOWS_AUMID.encode_utf16().collect();
        wide_aumid.push(0);
        // SAFETY: Passing a NUL-terminated UTF-16 AppUserModelID string.
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(wide_aumid.as_ptr());
        }
        let hwnd = cc.window_handle().ok().and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        });
        let icon_path = ensure_windows_notify_icon();
        Self {
            hwnd,
            icon_path,
            tray_added: Arc::new(AtomicBool::new(false)),
        }
    }

    #[cfg(test)]
    pub(super) fn for_test() -> Self {
        Self {
            hwnd: None,
            icon_path: None,
            tray_added: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(super) fn send(&self, title: &str, subtitle: &str, body: &str) {
        let title = title.to_owned();
        let subtitle = subtitle.to_owned();
        let body = body.to_owned();
        let icon_path = self.icon_path.clone();
        let hwnd = self.hwnd.map(|handle| handle as usize);
        let tray_added = self.tray_added.clone();
        let _ = std::thread::Builder::new()
            .name("naro-notify".into())
            .spawn(move || {
                if send_winrt_toast(&title, &subtitle, &body, icon_path.as_deref()) {
                    return;
                }
                if let Some(raw_hwnd) = hwnd {
                    let combined_title = format!("Naro · {title}");
                    let combined_body = if subtitle.is_empty() {
                        body
                    } else {
                        format!("{subtitle}\n{body}")
                    };
                    send_tray_balloon(
                        raw_hwnd as HWND,
                        &tray_added,
                        &combined_title,
                        &combined_body,
                    );
                }
            });
    }
}

impl Drop for DesktopNotifier {
    fn drop(&mut self) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        if !self.tray_added.load(Ordering::Acquire) {
            return;
        }
        // SAFETY: Removing the tray icon previously registered for this HWND.
        unsafe {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = hwnd;
            data.uID = NOTIFY_ICON_ID;
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }
}

fn ensure_windows_notify_icon() -> Option<PathBuf> {
    let dir = crate::settings::state_dir().ok()?;
    let path = dir.join("notify-icon.png");
    if !path.is_file() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&path, include_bytes!("../../assets/narolink-macos.png"));
    }
    path.is_file().then_some(path)
}

fn send_winrt_toast(
    title: &str,
    subtitle: &str,
    body: &str,
    icon_path: Option<&std::path::Path>,
) -> bool {
    let mut command = Command::new("powershell.exe");
    command
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            WINRT_TOAST_SCRIPT,
        ])
        .env("NARO_NOTIFY_TITLE", title)
        .env("NARO_NOTIFY_SUBTITLE", subtitle)
        .env("NARO_NOTIFY_BODY", body);
    if let Some(icon) = icon_path {
        command.env("NARO_NOTIFY_ICON", icon);
    } else {
        command.env("NARO_NOTIFY_ICON", "");
    }
    command
        .output()
        .is_ok_and(|output| output.status.success())
}

fn send_tray_balloon(hwnd: HWND, tray_added: &AtomicBool, title: &str, body: &str) {
    // SAFETY: NOTIFYICONDATAW is a POD Win32 struct initialized with cbSize and valid UTF-16 buffers.
    unsafe {
        if !tray_added.load(Ordering::Acquire) {
            let mut add: NOTIFYICONDATAW = std::mem::zeroed();
            add.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            add.hWnd = hwnd;
            add.uID = NOTIFY_ICON_ID;
            add.uFlags = NIF_ICON | NIF_TIP;
            add.hIcon = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
            write_wide(&mut add.szTip, "Naro");
            if Shell_NotifyIconW(NIM_ADD, &add) != 0 {
                tray_added.store(true, Ordering::Release);
                add.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &add);
            }
        }
        let mut info: NOTIFYICONDATAW = std::mem::zeroed();
        info.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        info.hWnd = hwnd;
        info.uID = NOTIFY_ICON_ID;
        info.uFlags = NIF_INFO;
        info.dwInfoFlags = NIIF_INFO;
        write_wide(&mut info.szInfoTitle, title);
        write_wide(&mut info.szInfo, body);
        let _ = Shell_NotifyIconW(NIM_MODIFY, &info);
    }
}

fn write_wide<const N: usize>(buffer: &mut [u16; N], text: &str) {
    let limit = N.saturating_sub(1);
    for (slot, unit) in buffer.iter_mut().take(limit).zip(text.encode_utf16()) {
        *slot = unit;
    }
    buffer[limit] = 0;
}
