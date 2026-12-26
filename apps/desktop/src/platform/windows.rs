static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LAUNCH: std::sync::OnceLock<(Option<std::path::PathBuf>, Vec<std::ffi::OsString>)> =
    std::sync::OnceLock::new();

pub fn request_restart() {
    RESTART.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn restart_requested() -> bool {
    RESTART.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn remember_launch(executable: Option<std::path::PathBuf>, arguments: Vec<std::ffi::OsString>) {
    let _ = LAUNCH.set((executable, arguments));
}

pub fn run_requested_restart() -> std::io::Result<()> {
    if !RESTART.swap(false, std::sync::atomic::Ordering::SeqCst) {
        return Ok(());
    }
    let (executable, arguments) = LAUNCH.get().cloned().unwrap_or_default();
    let mut command = super::process::command(match executable {
        Some(executable) => executable,
        None => std::env::current_exe()?,
    });
    command.args(arguments);
    command.spawn().map(drop)
}

use desktop_runtime::{Result, ServiceError, SessionId};
use gpui::{
    App, Bounds, Pixels, TitlebarOptions, Window, WindowBounds, WindowDecorations, WindowKind,
    WindowOptions, point, px, size,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WindowIdentity {
    Main,
    Note(SessionId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Frame {
    fn valid(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|v| v.is_finite())
            && self.width > 0.0
            && self.height > 0.0
    }

    fn overlap(self, other: Self) -> (f32, f32) {
        (
            ((self.x + self.width).min(other.x + other.width) - self.x.max(other.x)).max(0.0),
            ((self.y + self.height).min(other.y + other.height) - self.y.max(other.y)).max(0.0),
        )
    }

    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.x), px(self.y)),
            size(px(self.width), px(self.height)),
        )
    }
}

pub fn restore(
    saved: Frame,
    old_scale: f32,
    new_scale: f32,
    work_areas: &[Frame],
) -> Result<Frame> {
    if !saved.valid()
        || !old_scale.is_finite()
        || !new_scale.is_finite()
        || old_scale <= 0.0
        || new_scale <= 0.0
        || work_areas.is_empty()
        || work_areas.iter().any(|area| !area.valid())
    {
        return Err(ServiceError::Failed(
            "Invalid saved window geometry or display configuration".into(),
        ));
    }
    let mut frame = Frame {
        width: saved.width / old_scale * new_scale,
        height: saved.height / old_scale * new_scale,
        ..saved
    };
    let titlebar = Frame {
        height: frame.height.min(32.0 * new_scale),
        ..frame
    };
    if work_areas.iter().any(|area| {
        let (width, height) = titlebar.overlap(*area);
        width >= titlebar.width.min(128.0 * new_scale)
            && height >= titlebar.height.min(16.0 * new_scale)
    }) {
        return Ok(frame);
    }
    let area = work_areas
        .iter()
        .max_by(|a, b| {
            let (aw, ah) = frame.overlap(**a);
            let (bw, bh) = frame.overlap(**b);
            (aw * ah).total_cmp(&(bw * bh))
        })
        .filter(|area| {
            let (w, h) = frame.overlap(**area);
            w * h > 0.0
        })
        .unwrap_or(&work_areas[0]);
    frame.x = area.x + (area.width - frame.width).max(0.0) / 2.0;
    frame.y = area.y + (area.height - frame.height).max(0.0) / 2.0;
    Ok(frame)
}

impl WindowIdentity {
    pub fn options(&self, restored_logical: Option<Frame>, cx: &App) -> Result<WindowOptions> {
        let (width, height, minimum) = match self {
            Self::Main => (910.0, 600.0, (500.0, 500.0)),
            Self::Note(_) => (720.0, 820.0, (420.0, 500.0)),
        };
        let bounds = match restored_logical {
            Some(frame) if frame.valid() => frame.bounds(),
            Some(_) => return Err(ServiceError::Failed("Invalid window bounds".into())),
            None => Bounds::centered(None, size(px(width), px(height)), cx),
        };
        Ok(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(minimum.0), px(minimum.1))),
            window_decorations: matches!(self, Self::Main).then_some(WindowDecorations::Client),
            kind: WindowKind::Normal,
            focus: true,
            is_resizable: true,
            is_minimizable: true,
            titlebar: match self {
                Self::Main => None,
                Self::Note(_) => Some(TitlebarOptions::default()),
            },
            app_id: crate::platform::package::window_app_id(),
            ..Default::default()
        })
    }
}

pub fn configure_floating_panel(window: &Window) {
    win32::configure_floating_panel(window);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingDragPoll {
    Wait,
    Move(i32, i32),
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatingDragAnchor {
    pointer_x: f64,
    pointer_y: f64,
    origin_x: f64,
    origin_y: f64,
}

impl FloatingDragAnchor {
    #[cfg(test)]
    pub(crate) fn new(pointer_x: f64, pointer_y: f64, origin_x: f64, origin_y: f64) -> Self {
        Self {
            pointer_x,
            pointer_y,
            origin_x,
            origin_y,
        }
    }

    pub(crate) fn pointer(self) -> (f64, f64) {
        (self.pointer_x, self.pointer_y)
    }

    pub(crate) fn next_origin(self, pointer_x: f64, pointer_y: f64) -> (f64, f64) {
        (
            self.origin_x + (pointer_x - self.pointer_x),
            self.origin_y + (pointer_y - self.pointer_y),
        )
    }
}

pub fn floating_drag_anchor(window: &Window) -> Option<FloatingDragAnchor> {
    win32::floating_drag_anchor(window)
}

pub fn move_floating_panel(window: &Window, anchor: FloatingDragAnchor, cx: &App) -> bool {
    win32::move_floating_panel(window, anchor, cx)
}

pub fn start_floating_drag_poll<F>(window: &Window, cx: &App, on_tick: F) -> Option<gpui::Task<()>>
where
    F: FnMut(Option<(f64, f64)>) -> FloatingDragPoll + 'static,
{
    win32::start_floating_drag_poll(window, cx, on_tick)
}

pub fn hide_main(window: &Window, cx: &App) -> Result<()> {
    if window.is_fullscreen() {
        window.toggle_fullscreen();
    }
    win32::hide_main(window, cx)
}

pub fn show_main(window: &Window, cx: &App) -> Result<()> {
    win32::show_main(window, cx)
}

pub fn start_window_move(window: &Window) {
    if let Err(error) = win32::start_window_move(window) {
        tracing::warn!(%error, "Could not start moving the window");
    }
}

pub fn attach_parent_console() {
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    if unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }.is_err() {
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

pub fn title_area() -> gpui::Div {
    use gpui::prelude::*;
    gpui::div().flex_1().min_w_0().h_full()
}

pub fn toggle_maximize(window: &Window) {
    if let Err(error) = win32::toggle_maximize(window) {
        tracing::warn!(%error, "Could not toggle window maximization");
    }
}

pub(crate) fn is_hidden(window: &Window) -> bool {
    win32::is_hidden(window)
}

pub(crate) fn apply_dark_mode(hwnd: windows::Win32::Foundation::HWND, dark: bool) {
    win32::apply_dark_mode(hwnd, dark);
}

pub(crate) use win32::{
    prepare_floating_panel, raise_floating_panel, resize_floating_panel, show_floating_panel,
};

fn fit_floating_panel(
    (x, y): (i32, i32),
    size: gpui::Size<gpui::DevicePixels>,
    [left, top, right, bottom]: [i32; 4],
) -> (i32, i32) {
    (
        x.min(right - size.width.0).max(left),
        y.min(bottom - size.height.0).max(top),
    )
}

pub fn set_min_size(window: &Window, minimum: gpui::Size<Pixels>) -> Result<()> {
    win32::set_min_size(window, minimum)
}

mod win32 {
    use std::{
        collections::HashMap,
        sync::{Mutex, OnceLock},
        time::Duration,
    };

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
            Graphics::{
                Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
                Gdi::{
                    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
                    MonitorFromWindow, UpdateWindow,
                },
            },
            UI::{
                HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
                Input::KeyboardAndMouse::{
                    GetAsyncKeyState, ReleaseCapture, VK_LBUTTON, VK_RBUTTON,
                },
                Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
                WindowsAndMessaging::{
                    GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetCursorPos, GetSystemMetrics,
                    GetWindowLongPtrW, GetWindowRect, HTCAPTION, HWND_TOPMOST, IsIconic, IsWindow,
                    IsWindowVisible, IsZoomed, MA_NOACTIVATE, MINMAXINFO, PostMessageW, SC_MOVE,
                    SHOW_WINDOW_CMD, SM_SWAPBUTTON, SW_HIDE, SW_MAXIMIZE, SW_RESTORE, SW_SHOW,
                    SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
                    SWP_NOZORDER, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
                    ShowWindow, ShowWindowAsync, WDA_EXCLUDEFROMCAPTURE, WM_GETMINMAXINFO,
                    WM_MOUSEACTIVATE, WM_NCDESTROY, WM_SYSCOMMAND, WS_CAPTION, WS_EX_NOACTIVATE,
                    WS_POPUP,
                },
            },
        },
        core::BOOL,
    };

    use super::{App, FloatingDragAnchor, FloatingDragPoll, Pixels, Result, ServiceError, Window};

    const MIN_SIZE_SUBCLASS_ID: usize = 0x414E_4C47;
    const FLOATING_NOACTIVATE_SUBCLASS_ID: usize = 0x414E_4C48;

    fn min_sizes() -> &'static Mutex<HashMap<isize, (f32, f32)>> {
        static MIN_SIZES: OnceLock<Mutex<HashMap<isize, (f32, f32)>>> = OnceLock::new();
        MIN_SIZES.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn hwnd(window: &Window) -> Result<HWND> {
        let unavailable = || ServiceError::Unsupported("The native window is unavailable".into());
        let handle = HasWindowHandle::window_handle(window).map_err(|_| unavailable())?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(unavailable());
        };
        Ok(HWND(handle.hwnd.get() as *mut _))
    }

    fn panel_origin(
        monitor: HMONITOR,
        origin: (i32, i32),
        size: gpui::Size<gpui::DevicePixels>,
    ) -> (i32, i32) {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return origin;
        }
        let work = info.rcWork;
        super::fit_floating_panel(origin, size, [work.left, work.top, work.right, work.bottom])
    }

    pub(crate) fn prepare_floating_panel(
        native: HWND,
        bounds: gpui::Bounds<Pixels>,
        display: Option<gpui::DisplayId>,
    ) -> windows::core::Result<()> {
        unsafe {
            let mut dpi = GetDpiForWindow(native);
            let monitor = if let Some(display) = display {
                let monitor = HMONITOR(u64::from(display) as _);
                let mut dpi_y = 0;
                GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y)?;
                monitor
            } else {
                MonitorFromWindow(native, MONITOR_DEFAULTTONEAREST)
            };
            let bounds = bounds.to_device_pixels(dpi as f32 / 96.);
            let (left, top) =
                panel_origin(monitor, (bounds.origin.x.0, bounds.origin.y.0), bounds.size);
            let style = GetWindowLongPtrW(native, GWL_STYLE);
            SetWindowLongPtrW(
                native,
                GWL_STYLE,
                (style & !(WS_CAPTION.0 as isize)) | WS_POPUP.0 as isize,
            );
            SetWindowPos(
                native,
                Some(HWND_TOPMOST),
                left,
                top,
                bounds.size.width.0,
                bounds.size.height.0,
                SWP_FRAMECHANGED | SWP_NOACTIVATE,
            )
        }
    }

    pub(crate) fn show_floating_panel(native: HWND) {
        unsafe {
            let _ = ShowWindow(native, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(native);
        }
    }

    pub(crate) fn raise_floating_panel(native: HWND) {
        if let Err(error) = unsafe {
            SetWindowPos(
                native,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        } {
            tracing::warn!(%error, "Could not raise floating panel");
        }
    }

    pub(crate) fn resize_floating_panel(native: HWND, size: gpui::Size<gpui::DevicePixels>) {
        let mut rect = RECT::default();
        unsafe {
            if GetWindowRect(native, &mut rect).is_err() {
                return;
            }
            let left = rect.left + (rect.right - rect.left - size.width.0) / 2;
            let top = rect.bottom - size.height.0;
            let monitor = MonitorFromWindow(native, MONITOR_DEFAULTTONEAREST);
            let (left, top) = panel_origin(monitor, (left, top), size);
            if let Err(error) = SetWindowPos(
                native,
                None,
                left,
                top,
                size.width.0,
                size.height.0,
                SWP_NOACTIVATE | SWP_NOZORDER,
            ) {
                tracing::warn!(%error, "Could not resize floating panel");
            }
        }
    }

    pub fn configure_floating_panel(window: &Window) {
        exclude_from_capture(window);
        keep_focus_elsewhere(window);
    }

    pub fn exclude_from_capture(window: &Window) {
        let Ok(native) = hwnd(window) else {
            return;
        };
        if let Err(error) = unsafe { SetWindowDisplayAffinity(native, WDA_EXCLUDEFROMCAPTURE) } {
            tracing::warn!(%error, "Could not exclude floating panel from screen capture");
        }
    }

    pub fn keep_focus_elsewhere(window: &Window) {
        let Ok(native) = hwnd(window) else {
            return;
        };
        unsafe {
            let style = GetWindowLongPtrW(native, GWL_EXSTYLE);
            SetWindowLongPtrW(native, GWL_EXSTYLE, style | WS_EX_NOACTIVATE.0 as isize);
            if !SetWindowSubclass(
                native,
                Some(floating_noactivate_subclass_proc),
                FLOATING_NOACTIVATE_SUBCLASS_ID,
                0,
            )
            .as_bool()
            {
                tracing::warn!("Could not prevent floating panel clicks from taking focus");
            }
        }
    }

    unsafe extern "system" fn floating_noactivate_subclass_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        if message == WM_MOUSEACTIVATE {
            return LRESULT(MA_NOACTIVATE as isize);
        }
        unsafe {
            if message == WM_NCDESTROY {
                let _ = RemoveWindowSubclass(hwnd, Some(floating_noactivate_subclass_proc), id);
            }
            DefSubclassProc(hwnd, message, wparam, lparam)
        }
    }

    pub fn floating_drag_anchor(window: &Window) -> Option<FloatingDragAnchor> {
        let native = hwnd(window).ok()?;
        let mut pointer = POINT::default();
        let mut rect = RECT::default();
        unsafe {
            GetCursorPos(&mut pointer).ok()?;
            GetWindowRect(native, &mut rect).ok()?;
        }
        Some(FloatingDragAnchor {
            pointer_x: f64::from(pointer.x),
            pointer_y: f64::from(pointer.y),
            origin_x: f64::from(rect.left),
            origin_y: f64::from(rect.top),
        })
    }

    pub fn move_floating_panel(window: &Window, anchor: FloatingDragAnchor, cx: &App) -> bool {
        let Ok(native) = hwnd(window) else {
            return false;
        };
        let mut pointer = POINT::default();
        if unsafe { GetCursorPos(&mut pointer) }.is_err() {
            return false;
        }
        let (x, y) = anchor.next_origin(f64::from(pointer.x), f64::from(pointer.y));
        let (x, y) = (x.round() as i32, y.round() as i32);
        cx.foreground_executor()
            .spawn(async move {
                if unsafe { IsWindow(Some(native)) }.as_bool() {
                    let _ = unsafe {
                        SetWindowPos(
                            native,
                            None,
                            x,
                            y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        )
                    };
                }
            })
            .detach();
        true
    }

    pub fn start_floating_drag_poll<F>(
        window: &Window,
        cx: &App,
        mut on_tick: F,
    ) -> Option<gpui::Task<()>>
    where
        F: FnMut(Option<(f64, f64)>) -> FloatingDragPoll + 'static,
    {
        let native = hwnd(window).ok()?;
        let background = cx.background_executor().clone();
        Some(cx.foreground_executor().spawn(async move {
            let mut last_origin: Option<(i32, i32)> = None;
            loop {
                background.timer(Duration::from_millis(8)).await;
                if !unsafe { IsWindow(Some(native)) }.as_bool() {
                    on_tick(None);
                    break;
                }
                let primary = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
                    VK_RBUTTON
                } else {
                    VK_LBUTTON
                };
                let pressed = unsafe { GetAsyncKeyState(i32::from(primary.0)) } < 0;
                if !pressed {
                    on_tick(None);
                    break;
                }
                let mut pointer = POINT::default();
                if unsafe { GetCursorPos(&mut pointer) }.is_err() {
                    continue;
                }
                match on_tick(Some((f64::from(pointer.x), f64::from(pointer.y)))) {
                    FloatingDragPoll::Wait => {}
                    FloatingDragPoll::Move(x, y) => {
                        if last_origin != Some((x, y)) {
                            last_origin = Some((x, y));
                            let _ = unsafe {
                                SetWindowPos(
                                    native,
                                    None,
                                    x,
                                    y,
                                    0,
                                    0,
                                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                                )
                            };
                        }
                    }
                    FloatingDragPoll::Stop => break,
                }
            }
        }))
    }

    pub fn hide_main(window: &Window, cx: &App) -> Result<()> {
        let native = hwnd(window)?;
        cx.foreground_executor()
            .spawn(async move {
                if unsafe { IsWindow(Some(native)) }.as_bool() {
                    unsafe {
                        let _ = ShowWindow(native, SW_HIDE);
                    }
                }
            })
            .detach();
        Ok(())
    }

    pub fn show_main(window: &Window, cx: &App) -> Result<()> {
        let native = hwnd(window)?;
        cx.foreground_executor()
            .spawn(async move {
                if unsafe { IsWindow(Some(native)) }.as_bool() {
                    let command = if unsafe { GetWindowLongPtrW(native, GWL_EXSTYLE) }
                        & WS_EX_NOACTIVATE.0 as isize
                        != 0
                    {
                        SW_SHOWNOACTIVATE
                    } else if unsafe { IsIconic(native) }.as_bool() {
                        SW_RESTORE
                    } else {
                        SW_SHOW
                    };
                    unsafe {
                        let _ = ShowWindow(native, command);
                    }
                }
            })
            .detach();
        Ok(())
    }

    pub fn is_hidden(window: &Window) -> bool {
        let Ok(native) = hwnd(window) else {
            return false;
        };
        unsafe { !IsWindowVisible(native).as_bool() && !IsIconic(native).as_bool() }
    }

    pub fn apply_dark_mode(hwnd: HWND, dark: bool) {
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return;
        }
        let enabled: BOOL = dark.into();
        if let Err(error) = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &enabled as *const BOOL as *const _,
                std::mem::size_of::<BOOL>() as u32,
            )
        } {
            tracing::debug!(%error, "Could not update DWM dark mode attribute");
        }
    }

    pub fn set_min_size(window: &Window, minimum: gpui::Size<Pixels>) -> Result<()> {
        let native = hwnd(window)?;
        min_sizes()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                native.0 as isize,
                (f32::from(minimum.width), f32::from(minimum.height)),
            );
        if !unsafe {
            SetWindowSubclass(
                native,
                Some(min_size_subclass_proc),
                MIN_SIZE_SUBCLASS_ID,
                0,
            )
        }
        .as_bool()
        {
            return Err(ServiceError::Failed(
                "Could not install minimum-size window subclass".into(),
            ));
        }
        Ok(())
    }

    unsafe extern "system" fn min_size_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        uid_subclass: usize,
        _dw_ref_data: usize,
    ) -> LRESULT {
        if msg == WM_NCDESTROY {
            min_sizes()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&(hwnd.0 as isize));
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(min_size_subclass_proc), uid_subclass);
            }
            return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        }
        if msg == WM_GETMINMAXINFO {
            let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            let target = min_sizes()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&(hwnd.0 as isize))
                .copied();
            if let Some((min_w, min_h)) = target
                && lparam.0 != 0
                && !unsafe { IsIconic(hwnd) }.as_bool()
            {
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
                let (mut border_w, mut border_h) = (0, 0);
                let mut window_rect = RECT::default();
                let mut client_rect = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut window_rect) }.is_ok()
                    && unsafe { GetClientRect(hwnd, &mut client_rect) }.is_ok()
                {
                    border_w = ((window_rect.right - window_rect.left)
                        - (client_rect.right - client_rect.left))
                        .max(0);
                    border_h = ((window_rect.bottom - window_rect.top)
                        - (client_rect.bottom - client_rect.top))
                        .max(0);
                }
                unsafe {
                    let info = &mut *(lparam.0 as *mut MINMAXINFO);
                    info.ptMinTrackSize.x = (min_w * scale).round() as i32 + border_w;
                    info.ptMinTrackSize.y = (min_h * scale).round() as i32 + border_h;
                }
            }
            return result;
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    pub fn show(window: &Window, command: SHOW_WINDOW_CMD) -> Result<()> {
        let native = hwnd(window)?;
        if !unsafe { ShowWindowAsync(native, command) }.as_bool() {
            return Err(ServiceError::Failed(
                "Could not change native window visibility".into(),
            ));
        }
        Ok(())
    }

    pub fn start_window_move(window: &Window) -> Result<()> {
        let native = hwnd(window)?;
        unsafe {
            let _ = ReleaseCapture();
            PostMessageW(
                Some(native),
                WM_SYSCOMMAND,
                WPARAM((SC_MOVE | HTCAPTION) as usize),
                LPARAM(0),
            )
        }
        .map_err(|error| ServiceError::Failed(error.to_string().into()))
    }

    pub fn toggle_maximize(window: &Window) -> Result<()> {
        let maximized = unsafe { IsZoomed(hwnd(window)?) }.as_bool();
        show(window, if maximized { SW_RESTORE } else { SW_MAXIMIZE })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_respects_titlebar_scale_and_offscreen_recovery() {
        let screen = Frame {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1050.0,
        };
        let saved = Frame {
            x: 4000.0,
            y: 300.0,
            width: 1800.0,
            height: 1200.0,
        };
        assert_eq!(
            restore(saved, 2.0, 1.0, &[screen]).unwrap(),
            Frame {
                x: 510.0,
                y: 225.0,
                width: 900.0,
                height: 600.0
            }
        );
        let visible = Frame {
            x: 1792.0,
            y: 100.0,
            width: 900.0,
            height: 600.0,
        };
        assert_eq!(restore(visible, 1.0, 1.0, &[screen]).unwrap(), visible);
        assert_ne!(
            restore(
                Frame {
                    x: 1800.0,
                    ..visible
                },
                1.0,
                1.0,
                &[screen]
            )
            .unwrap()
            .x,
            1800.0
        );
        assert!(restore(saved, 0.0, 1.0, &[screen]).is_err());
    }

    #[test]
    fn restored_recording_controls_stay_visible_after_a_display_shrinks() {
        let bar = size(px(108.), px(67.)).to_device_pixels(1.25);
        let saved = (1852, 2045);
        assert_eq!(fit_floating_panel(saved, bar, [0, 0, 3840, 2140]), saved);
        assert_eq!(
            fit_floating_panel(saved, bar, [0, 0, 1920, 1040]),
            (1785, 956)
        );
    }

    #[test]
    fn floating_drag_anchor_computes_origin_from_pointer_delta() {
        let anchor = FloatingDragAnchor {
            pointer_x: 500.0,
            pointer_y: 300.0,
            origin_x: 450.0,
            origin_y: 280.0,
        };
        assert_eq!(anchor.next_origin(560.0, 255.0), (510.0, 235.0));
        assert_eq!(anchor.next_origin(500.0, 300.0), (450.0, 280.0));
    }
}
