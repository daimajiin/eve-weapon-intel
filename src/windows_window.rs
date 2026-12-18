//! Win32-only window corrections for eframe 0.31's OpenGL viewports.
//! All HWNDs are used only on the owning UI thread. Coordinates below are
//! physical desktop pixels (including negative multi-monitor coordinates).

use std::{mem::size_of, ptr, time::{Duration, Instant}};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT},
    Graphics::{
        Dwm::{
            DwmEnableBlurBehindWindow, DwmSetWindowAttribute, DWM_BLURBEHIND,
            DWM_BB_ENABLE, DWM_BB_BLURREGION, DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED,
        },
        Gdi::{
            ClientToScreen, CreateRectRgn, DeleteObject, GetMonitorInfoW, MonitorFromPoint,
            MonitorFromRect, MonitorFromWindow, HMONITOR, MONITORINFO,
            MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
        },
    },
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        EnumThreadWindows, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
        GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow, SetWindowLongPtrW,
        SetWindowPos, ShowWindow, GWL_EXSTYLE, SW_HIDE, SW_SHOWNA, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    },
};

const SETTLE: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PixelRect {
    fn from_rect(rect: RECT) -> Self {
        Self { x: rect.left, y: rect.top, width: rect.right.saturating_sub(rect.left),
            height: rect.bottom.saturating_sub(rect.top) }
    }

    fn rect(self) -> RECT {
        RECT { left: self.x, top: self.y, right: self.x.saturating_add(self.width),
            bottom: self.y.saturating_add(self.height) }
    }

    fn origin(self) -> [i32; 2] { [self.x, self.y] }

    fn at(self, origin: [i32; 2]) -> Self {
        Self { x: origin[0], y: origin[1], ..self }
    }
}

/// Center the actual outer rectangle, including native frame, in the work
/// area. Oversize windows start at the work-area origin instead of hiding
/// their title bar beyond a screen edge.
fn centered_origin(work: PixelRect, window: PixelRect) -> [i32; 2] {
    [
        work.x.saturating_add(work.width.saturating_sub(window.width).max(0) / 2),
        work.y.saturating_add(work.height.saturating_sub(window.height).max(0) / 2),
    ]
}

fn accessible_in(window: PixelRect, work: PixelRect) -> bool {
    let a = window.rect();
    let b = work.rect();
    let overlap_x = a.right.min(b.right).saturating_sub(a.left.max(b.left));
    let overlap_y = a.bottom.min(b.bottom).saturating_sub(a.top.max(b.top));
    // Require a useful portion (including the top of the window, so the
    // title bar is reachable), not just an invisible resize border.
    overlap_x >= window.width.min(48) && overlap_y >= window.height.min(32)
        && window.y >= work.y.saturating_sub(24) && window.y < b.bottom
}

fn owned_by_ui_thread(hwnd: HWND) -> bool {
    if hwnd.is_null() { return false; }
    // SAFETY: null process-id output is allowed; the returned thread id
    // identifies the window's owner, not another process's window.
    unsafe { IsWindow(hwnd) != 0 && GetWindowThreadProcessId(hwnd, ptr::null_mut()) == GetCurrentThreadId() }
}

pub fn root_handle(frame: &eframe::Frame) -> Option<HWND> {
    let handle = frame.window_handle().ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else { return None; };
    let hwnd = handle.hwnd.get() as HWND;
    owned_by_ui_thread(hwnd).then_some(hwnd)
}

/// eframe's immediate child callback does not expose a Frame/WindowHandle.
/// Enumerate only windows on this UI thread, requiring the exact child title.
/// This deliberately never searches or modifies another character instance.
pub fn child_handle(title: &str) -> Option<HWND> {
    struct Search { title: Vec<u16>, found: Option<HWND> }
    unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> i32 {
        // SAFETY: EnumThreadWindows is synchronous and the caller keeps the
        // Search alive for the entire enumeration.
        let search = &mut *(param as *mut Search);
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 || len as usize != search.title.len() { return 1; }
        let mut buffer = vec![0_u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, buffer.as_mut_ptr(), len + 1);
        if copied == len && buffer[..len as usize] == search.title[..] {
            search.found = Some(hwnd);
            return 0;
        }
        1
    }
    let mut search = Search { title: title.encode_utf16().collect(), found: None };
    unsafe {
        EnumThreadWindows(GetCurrentThreadId(), Some(visit), (&mut search as *mut Search) as LPARAM);
    }
    search.found.filter(|hwnd| owned_by_ui_thread(*hwnd))
}

fn work_area(monitor: HMONITOR) -> Option<PixelRect> {
    if monitor.is_null() { return None; }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        rcWork: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        dwFlags: 0,
    };
    (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0)
        .then(|| PixelRect::from_rect(info.rcWork))
        .filter(|r| r.width > 0 && r.height > 0)
}

/// Call before creating the first root viewport: once eframe opens its own
/// window the foreground HWND may no longer be the game/launcher.
pub fn active_work_area() -> Option<PixelRect> {
    unsafe {
        let foreground = GetForegroundWindow();
        if !foreground.is_null() && IsIconic(foreground) == 0 {
            if let Some(area) = work_area(MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST)) {
                return Some(area);
            }
        }
        let mut cursor = POINT { x: 0, y: 0 };
        GetCursorPos(&mut cursor);
        work_area(MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST))
    }
}

fn on_screen(rect: PixelRect) -> bool {
    let raw = rect.rect();
    let monitor = unsafe { MonitorFromRect(&raw, MONITOR_DEFAULTTONULL) };
    work_area(monitor).is_some_and(|work| accessible_in(rect, work))
}

fn outer_rect(hwnd: HWND) -> Option<PixelRect> {
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    (unsafe { GetWindowRect(hwnd, &mut rect) } != 0)
        .then(|| PixelRect::from_rect(rect))
        .filter(|r| r.width > 0 && r.height > 0)
}

fn client_rect(hwnd: HWND) -> Option<PixelRect> {
    let mut local = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let mut origin = POINT { x: 0, y: 0 };
    unsafe {
        if GetClientRect(hwnd, &mut local) == 0 || ClientToScreen(hwnd, &mut origin) == 0 {
            return None;
        }
    }
    let rect = PixelRect { x: origin.x, y: origin.y,
        width: local.right.saturating_sub(local.left),
        height: local.bottom.saturating_sub(local.top) };
    (rect.width > 0 && rect.height > 0).then_some(rect)
}

/// Derive the new outer frame from the actual current insets. We never
/// estimate the caption, invisible resize borders, or mixed-monitor DPI.
fn outer_for_client(outer: PixelRect, client: PixelRect, target: PixelRect) -> PixelRect {
    PixelRect {
        x: target.x.saturating_sub(client.x.saturating_sub(outer.x)),
        y: target.y.saturating_sub(client.y.saturating_sub(outer.y)),
        width: target.width.saturating_add(outer.width.saturating_sub(client.width)).max(1),
        height: target.height.saturating_add(outer.height.saturating_sub(client.height)).max(1),
    }
}

fn move_outer(hwnd: HWND, rect: PixelRect, resize: bool) -> bool {
    if let Some(current) = outer_rect(hwnd) {
        if current.x == rect.x && current.y == rect.y
            && (!resize || (current.width == rect.width && current.height == rect.height)) {
            return false;
        }
    }
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | if resize { 0 } else { SWP_NOSIZE };
    unsafe { SetWindowPos(hwnd, ptr::null_mut(), rect.x, rect.y, rect.width, rect.height, flags) != 0 }
}

fn place_client(hwnd: HWND, origin: [i32; 2], size: Option<[i32; 2]>) -> bool {
    let (Some(outer), Some(client)) = (outer_rect(hwnd), client_rect(hwnd)) else { return false; };
    let mut target = client.at(origin);
    if let Some([width, height]) = size {
        target.width = width.max(1);
        target.height = height.max(1);
    }
    move_outer(hwnd, outer_for_client(outer, client, target), size.is_some())
}

fn set_dwm_bool(hwnd: HWND, attribute: u32, enabled: bool) -> bool {
    let value: i32 = if enabled { 1 } else { 0 };
    unsafe {
        DwmSetWindowAttribute(hwnd, attribute, (&value as *const i32).cast(), size_of::<i32>() as u32) >= 0
    }
}

/// OpenGL's child finalization can clear the winit transparency flag on
/// Windows (egui #3632 / #8423). Enable the same DWM per-pixel composition
/// on the child HWND without changing the user alpha or tinting its text.
fn enable_child_alpha(hwnd: HWND) -> bool {
    unsafe {
        let region = CreateRectRgn(-1, -1, 0, 0);
        if region.is_null() { return false; }
        let config = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: 1,
            hRgnBlur: region,
            fTransitionOnMaximized: 0,
        };
        let success = DwmEnableBlurBehindWindow(hwnd, &config) >= 0;
        DeleteObject(region);
        success
    }
}

/// Preserve any mouse-passthrough/topmost flags set by winit. The shell
/// requires a hidden window while changing its taskbar/Alt-Tab policy.
/// DWM transitions have already been disabled before this operation.
fn ensure_tool_window(hwnd: HWND) -> bool {
    unsafe {
        let old = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new = (old | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize);
        if old == new { return false; }

        let client = client_rect(hwnd);
        let visible = IsWindowVisible(hwnd) != 0;
        let foreground = GetForegroundWindow() == hwnd;
        if visible { ShowWindow(hwnd, SW_HIDE); }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new);
        SetWindowPos(hwnd, ptr::null_mut(), 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        if let Some(client) = client {
            place_client(hwnd, client.origin(), Some([client.width, client.height]));
        }
        if visible {
            ShowWindow(hwnd, SW_SHOWNA);
            if foreground { SetForegroundWindow(hwnd); }
        }
        true
    }
}

#[derive(Clone, Copy)]
enum Placement {
    Center(PixelRect),
    Client { origin: [i32; 2], size: Option<[i32; 2]> },
}

#[derive(Clone, Copy)]
struct Pending {
    placement: Placement,
    until: Instant,
}

#[derive(Default)]
pub struct WindowsWindow {
    hwnd: Option<HWND>,
    pending: Option<Pending>,
    hidden: Option<bool>,
}

impl WindowsWindow {
    pub fn reset(&mut self) { *self = Self::default(); }

    fn handle(&self) -> Option<HWND> {
        self.hwnd.filter(|hwnd| owned_by_ui_thread(*hwnd))
    }

    pub fn origin(&self) -> Option<[i32; 2]> {
        self.handle().and_then(client_rect).map(PixelRect::origin)
    }

    pub fn is_minimized(&self) -> bool {
        self.handle().is_some_and(|hwnd| unsafe { IsIconic(hwnd) != 0 })
    }

    /// Save content position before eframe/winit changes decorations.
    /// The main window passes its preferred logical size converted at the
    /// current scale (not the temporary expanded settings height). The child
    /// simply keeps its current physical client dimensions.
    pub fn begin_transition(&mut self, preferred_size: Option<[i32; 2]>) {
        if let Some(client) = self.handle().and_then(client_rect) {
            self.pending = Some(Pending {
                placement: Placement::Client { origin: client.origin(),
                    size: preferred_size.or(Some([client.width, client.height])) },
                until: Instant::now() + SETTLE,
            });
        }
    }

    /// Attach to a newly-created handle and repair the actual frame after
    /// winit's queued style commands have been applied. Repeat only briefly
    /// during the DPI/style transition, and only if coordinates differ.
    pub fn refresh(&mut self, hwnd: HWND, saved_client: Option<[i32; 2]>,
        center_if_unsaved: bool, startup_area: Option<PixelRect>, child: bool) -> bool {
        if !owned_by_ui_thread(hwnd) || unsafe { IsIconic(hwnd) != 0 } { return false; }
        let now = Instant::now();
        let creating = self.hwnd != Some(hwnd);
        if creating {
            // A builder-triggered HWND recreation during a mode switch
            // must keep the captured client anchor, not fall back to an
            // old initial position. Explicit suspend() clears it.
            let transition = self.pending.filter(|pending| now <= pending.until);
            self.reset();
            self.pending = transition;
            self.hwnd = Some(hwnd);
            set_dwm_bool(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED as u32, true);
        }
        let restyled = ensure_tool_window(hwnd);
        if creating || restyled {
            self.hidden = None;
            set_dwm_bool(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED as u32, true);
        }
        // A style/GL surface change can reset the child composition state.
        // Retry during the bounded transition, never on every steady frame.
        // Do not touch the main viewport's already functioning GL alpha.
        if child && (creating || restyled || self.pending.is_some())
            && !enable_child_alpha(hwnd) && creating {
            eprintln!("Could not enable Windows outgoing viewport alpha");
        }

        if creating && self.pending.is_none() {
            let outer = outer_rect(hwnd);
            let client = client_rect(hwnd);
            let restored = saved_client.and_then(|origin| {
                let (outer, client) = (outer?, client?);
                let candidate = outer_for_client(outer, client, client.at(origin));
                on_screen(candidate).then_some(Placement::Client { origin, size: None })
            });
            let has_visible_legacy = saved_client.is_none() && !center_if_unsaved
                && outer.is_some_and(on_screen);
            let placement = restored.or_else(|| {
                if has_visible_legacy { None } else {
                    startup_area.or_else(active_work_area).map(Placement::Center)
                }
            });
            self.pending = placement.map(|placement| Pending { placement, until: now + SETTLE });
        }

        let mut changed = creating || restyled;
        if let Some(pending) = self.pending {
            match pending.placement {
                Placement::Center(area) => {
                    if let Some(outer) = outer_rect(hwnd) {
                        changed |= move_outer(hwnd, outer.at(centered_origin(area, outer)), false);
                    }
                }
                Placement::Client { origin, size } => {
                    changed |= place_client(hwnd, origin, size);
                }
            }
            if now >= pending.until { self.pending = None; }
        }
        changed
    }

    /// DWM cloak keeps the HWND mapped, so egui keeps polling its global
    /// hotkey and logs. No minimize, no restore, and no new child window.
    /// The caller also paints transparent content while hidden as a fallback.
    pub fn set_hidden(&mut self, hidden: bool) {
        let Some(hwnd) = self.handle() else { return; };
        if self.hidden != Some(hidden) {
            if !set_dwm_bool(hwnd, DWMWA_CLOAK as u32, hidden) {
                eprintln!("Could not change Windows overlay cloak state");
            }
            self.hidden = Some(hidden);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: i32, y: i32, width: i32, height: i32) -> PixelRect {
        PixelRect { x, y, width, height }
    }

    #[test]
    fn center_respects_negative_coordinates_and_taskbar() {
        let work = rect(-1920, -180, 1920, 1040);
        assert_eq!(centered_origin(work, rect(0, 0, 520, 500)), [-1220, 90]);
        assert_eq!(centered_origin(work, rect(0, 0, 2500, 1200)), [-1920, -180]);
        assert!(accessible_in(rect(-1200, 10, 500, 300), work));
        assert!(!accessible_in(rect(10, 10, 500, 300), work));
        assert!(!accessible_in(rect(-1200, -300, 500, 300), work));
    }

    #[test]
    fn client_position_does_not_depend_on_caption_or_invisible_borders() {
        let client = rect(-600, 200, 320, 180);
        let decorated = rect(-608, 168, 336, 220);
        let undecorated = client;
        assert_eq!(outer_for_client(decorated, client, client), decorated);
        assert_eq!(outer_for_client(undecorated, client, client), undecorated);
        // Temporary settings height and a DPI-scaled border are independent.
        let tall = rect(-600, 200, 320, 400);
        let outer = rect(-612, 152, 344, 460);
        assert_eq!(outer_for_client(outer, tall, client), rect(-612, 152, 344, 240));
    }
}
