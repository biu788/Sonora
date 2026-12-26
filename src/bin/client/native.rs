use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    ptr::null,
    sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
    },
    Graphics::Gdi::ScreenToClient,
    System::Threading::CreateMutexW,
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Input::KeyboardAndMouse::*,
        Shell::*,
        WindowsAndMessaging::*,
    },
};

const TRAY: u32 = WM_APP + 0x431;
const SHOW_CLIENT: u32 = WM_APP + 0x432;
#[cfg(not(test))]
const CLIENT_WINDOW: *const u16 = windows_sys::w!("Sonora.Client.MainWindow");
#[cfg(test)]
const CLIENT_WINDOW: *const u16 = windows_sys::w!("Sonora.Client.MainWindow.Test");

pub(super) fn single_instance() -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::FromRawHandle;
    unsafe extern "system" fn activate(h: HWND, _: LPARAM) -> i32 {
        unsafe {
            if !GetPropW(h, CLIENT_WINDOW).is_null() {
                PostMessageW(h, SHOW_CLIENT, 0, 0);
                return 0;
            }
        }
        1
    }
    unsafe {
        #[cfg(not(test))]
        let name = windows_sys::w!("Local\\Sonora.Client.SingleInstance");
        #[cfg(test)]
        let name = windows_sys::w!("Local\\Sonora.Client.SingleInstance.Test");
        let handle = CreateMutexW(null(), 0, name);
        if handle.is_null() {
            let error = std::io::Error::last_os_error();
            let _ = std::fs::write(sonora::beside("client-error.txt"), error.to_string());
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(handle);
            EnumWindows(Some(activate), 0);
            return None;
        }
        Some(std::os::windows::io::OwnedHandle::from_raw_handle(handle))
    }
}
const TRAY_RETRY: usize = TRAY as usize;
static EXIT: AtomicBool = AtomicBool::new(false);
// One GPUI window. Capture only the next key event delivered to this window.
const ARMED: i32 = -1;
static BIND: AtomicI32 = AtomicI32::new(0);
pub(super) fn listen() {
    BIND.store(ARMED, SeqCst)
}
pub(super) fn cancel() {
    BIND.store(0, SeqCst)
}
pub(super) fn captured() -> Option<i32> {
    let key = BIND.load(SeqCst);
    // A held binding key must not open the microphone as soon as capture ends.
    if key == ARMED || (key > 0 && unsafe { GetAsyncKeyState(key) } < 0) {
        return None;
    }
    cancel();
    Some(key)
}
fn hwnd(w: &gpui::Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(w).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}
pub(super) fn install(w: &gpui::Window) -> bool {
    hwnd(w).is_some_and(|h| {
        unsafe {
            sonora::windows_icon::install(h);
        }
        attach(h)
    })
}

// Use the actual rendered caption rectangle, in client device pixels. Windows
// asks for hit tests before GPUI receives a mouse move, including after resize.
thread_local! {
    static CAPTION: std::cell::Cell<RECT> = std::cell::Cell::new(RECT::default());
}
pub(super) fn set_caption(bounds: gpui::Bounds<gpui::Pixels>, scale: f32) {
    let device = |v: gpui::Pixels| (f32::from(v) * scale).round() as i32;
    CAPTION.set(RECT {
        left: device(bounds.left()),
        top: device(bounds.top()),
        right: device(bounds.right()),
        bottom: device(bounds.bottom()),
    })
}
// GPUI extends the client area into the top frame. Give Windows the top edge
// before treating the rest of the custom title bar as a drag target.
fn title_hit(h: HWND, pt: POINT, caption: RECT) -> LRESULT {
    if !(caption.top..caption.bottom).contains(&pt.y) {
        return HTCLIENT as _;
    }
    let draggable = (caption.left..caption.right).contains(&pt.x);
    unsafe {
        if IsZoomed(h) == 0 && GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME != 0 {
            let dpi = GetDpiForWindow(h);
            let frame = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi);
            let padding = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            // Keep the padded portion clear of the window control buttons.
            let height = if draggable { frame + padding } else { frame };
            if pt.y < height {
                let mut client = RECT::default();
                if GetClientRect(h, &mut client) != 0 {
                    let corner = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + padding;
                    if pt.x < corner {
                        return HTTOPLEFT as _;
                    }
                    if pt.x >= client.right - corner {
                        return HTTOPRIGHT as _;
                    }
                }
                return HTTOP as _;
            }
        }
    }
    if draggable {
        HTCAPTION as _
    } else {
        HTCLIENT as _
    }
}
pub(super) fn toggle_maximize(w: &gpui::Window) {
    if let Some(h) = hwnd(w) {
        unsafe {
            let state = if IsZoomed(h) != 0 {
                SW_RESTORE
            } else {
                SW_MAXIMIZE
            };
            ShowWindowAsync(h, state);
        }
    }
}
pub(super) fn close(w: &gpui::Window) {
    if let Some(h) = hwnd(w) {
        // Same path as Alt+F4, including the user's close-to-tray preference.
        unsafe {
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
    }
}
fn attach(h: HWND) -> bool {
    unsafe {
        let restart = RegisterWindowMessageW(windows_sys::w!("TaskbarCreated"));
        if SetWindowSubclass(h, Some(callback), TRAY as usize, restart as usize) == 0 {
            return false;
        }
        SetPropW(h, CLIENT_WINDOW, h);
    }
    // The notification icon belongs to the window for its entire lifetime.
    ensure_icon(h);
    true
}
fn icon(h: HWND, op: u32) -> bool {
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: h,
            uID: 2,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: sonora::windows_icon::tray_icon(),
            ..Default::default()
        };
        for (dst, src) in data.szTip.iter_mut().zip("Sonora".encode_utf16()) {
            *dst = src
        }
        Shell_NotifyIconW(op, &data) != 0
    }
}
pub(super) fn exiting() -> bool {
    EXIT.load(SeqCst)
}
fn ensure_icon(h: HWND) -> bool {
    let ready = icon(h, NIM_MODIFY) || icon(h, NIM_ADD);
    unsafe {
        if ready {
            KillTimer(h, TRAY_RETRY);
        } else {
            // Explorer can still be starting when the window receives TaskbarCreated.
            SetTimer(h, TRAY_RETRY, 1500, None);
        }
    }
    ready
}
pub(super) fn hidden(w: &gpui::Window) -> bool {
    hwnd(w).is_some_and(|h| unsafe { IsIconic(h) != 0 || IsWindowVisible(h) == 0 })
}
pub(super) fn hide(w: &gpui::Window) -> bool {
    let Some(h) = hwnd(w) else { return false };
    if !ensure_icon(h) {
        return false;
    }
    unsafe { ShowWindowAsync(h, SW_HIDE) != 0 }
}
fn restore(h: HWND) {
    unsafe {
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        } else if IsWindowVisible(h) == 0 {
            ShowWindow(h, SW_SHOW);
        }
        SetForegroundWindow(h);
    }
}
fn request_exit(h: HWND) {
    EXIT.store(true, SeqCst);
    if unsafe { PostMessageW(h, WM_CLOSE, 0, 0) } == 0 {
        EXIT.store(false, SeqCst);
    }
}
unsafe extern "system" fn callback(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    restart: usize,
) -> LRESULT {
    unsafe {
        if BIND.load(SeqCst) == ARMED {
            let key = match msg {
                WM_KILLFOCUS => Some(0),
                WM_MBUTTONDOWN => Some(4),
                WM_XBUTTONDOWN => Some(if wp >> 16 == 1 { 5 } else { 6 }),
                WM_SYSKEYDOWN | WM_KEYDOWN => {
                    let extended = lp & (1 << 24) != 0;
                    Some(match wp {
                        0x1b => 0,
                        0x10 => {
                            MapVirtualKeyW(((lp >> 16) & 255) as u32, MAPVK_VSC_TO_VK_EX) as i32
                        }
                        0x11 => {
                            if extended {
                                0xa3
                            } else {
                                0xa2
                            }
                        }
                        0x12 => {
                            if extended {
                                0xa5
                            } else {
                                0xa4
                            }
                        }
                        _ => wp as i32,
                    })
                }
                _ => None,
            };
            if let Some(k) = key {
                BIND.store(k, SeqCst);
                if msg != WM_KILLFOCUS {
                    return 0;
                }
            }
        }
        if restart != 0 && msg as usize == restart && !ensure_icon(h) && IsWindowVisible(h) == 0 {
            restore(h);
        }
        match msg {
            SHOW_CLIENT => {
                restore(h);
                return 0;
            }
            WM_NCHITTEST => {
                let hit = DefSubclassProc(h, msg, wp, lp);
                if matches!(hit as u32, HTCLIENT | HTTOP) {
                    let mut pt = POINT {
                        x: lp as i16 as i32,
                        y: (lp >> 16) as i16 as i32,
                    };
                    if ScreenToClient(h, &mut pt) != 0 {
                        let title = title_hit(h, pt, CAPTION.get());
                        if hit == HTCLIENT as isize
                            || matches!(title as u32, HTTOPLEFT | HTTOPRIGHT)
                        {
                            return title;
                        }
                    }
                }
                return hit;
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK
                if matches!(wp as u32, HTCAPTION | HTTOP | HTTOPLEFT | HTTOPRIGHT) =>
            {
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_TIMER if wp == TRAY_RETRY => {
                ensure_icon(h);
                return 0;
            }
            TRAY => {
                match lp as u32 {
                    WM_LBUTTONUP => restore(h),
                    WM_RBUTTONUP => {
                        let menu = CreatePopupMenu();
                        AppendMenuW(
                            menu,
                            MF_STRING,
                            1,
                            if crate::i18n::english() {
                                windows_sys::w!("Show Sonora")
                            } else {
                                windows_sys::w!("显示主窗口")
                            },
                        );
                        AppendMenuW(
                            menu,
                            MF_STRING,
                            2,
                            if crate::i18n::english() {
                                windows_sys::w!("Quit")
                            } else {
                                windows_sys::w!("退出")
                            },
                        );
                        let mut p = POINT::default();
                        GetCursorPos(&mut p);
                        SetForegroundWindow(h);
                        let choice = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_RIGHTBUTTON,
                            p.x,
                            p.y,
                            0,
                            h,
                            null(),
                        );
                        DestroyMenu(menu);
                        PostMessageW(h, WM_NULL, 0, 0);
                        if choice == 1 {
                            restore(h)
                        } else if choice == 2 {
                            request_exit(h);
                        }
                    }
                    _ => {}
                }
                return 0;
            }
            WM_DESTROY => {
                RemovePropW(h, CLIENT_WINDOW);
                KillTimer(h, TRAY_RETRY);
                icon(h, NIM_DELETE);
                RemoveWindowSubclass(h, Some(callback), TRAY as usize);
            }
            _ => {}
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}
pub(super) fn key_name(k: i32) -> String {
    match k {
        4 => crate::i18n::tr("鼠标中键").into(),
        5 => crate::i18n::tr("鼠标侧键 1").into(),
        6 => crate::i18n::tr("鼠标侧键 2").into(),
        0xa0 => crate::i18n::tr("左 Shift").into(),
        0xa1 => crate::i18n::tr("右 Shift").into(),
        0xa2 => crate::i18n::tr("左 Ctrl").into(),
        0xa3 => crate::i18n::tr("右 Ctrl").into(),
        0xa4 => crate::i18n::tr("左 Alt").into(),
        0xa5 => crate::i18n::tr("右 Alt").into(),
        0x41..=0x5a | 0x30..=0x39 => (k as u8 as char).to_string(),
        _ => unsafe {
            let scan = MapVirtualKeyW(k as u32, MAPVK_VK_TO_VSC_EX);
            let lp = (((scan & 255) << 16) | if scan > 255 { 1 << 24 } else { 0 }) as i32;
            let mut buf = [0; 64];
            let n = GetKeyNameTextW(lp, buf.as_mut_ptr(), 64);
            if n > 0 {
                String::from_utf16_lossy(&buf[..n as usize])
            } else {
                format!("VK {k:02X}")
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    #[test]
    fn caption_follows_layout_and_dpi() {
        use gpui::{Bounds, point, px, size};
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(900.), px(40.)));
        for scale in [1., 1.25, 1.5, 2.] {
            set_caption(bounds, scale);
            let rect = CAPTION.get();
            assert_eq!(rect.right, (900. * scale) as i32);
            assert_eq!(rect.bottom, (40. * scale) as i32);
        }
    }

    #[test]
    fn resize_strip_precedes_caption_and_keeps_controls_clickable() {
        use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
        unsafe {
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                windows_sys::w!("BUTTON"),
                windows_sys::w!("Sonora frame test"),
                WS_POPUP | WS_THICKFRAME,
                -2000,
                -1000,
                900,
                600,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!h.is_null());
            assert_ne!(SetWindowSubclass(h, Some(callback), TRAY as usize, 0), 0);
            let mut origin = POINT::default();
            let mut client = RECT::default();
            assert_ne!(ClientToScreen(h, &mut origin), 0);
            assert_ne!(GetClientRect(h, &mut client), 0);
            let caption = RECT {
                right: client.right - 150,
                bottom: 40,
                ..Default::default()
            };
            CAPTION.set(caption);
            let hit = |x: i32, y: i32| {
                let lp = ((origin.y + y) as u16 as isize) << 16 | (origin.x + x) as u16 as isize;
                SendMessageW(h, WM_NCHITTEST, 0, lp) as u32
            };
            assert_eq!(hit(1, 1), HTTOPLEFT);
            assert_eq!(hit(client.right / 2, 1), HTTOP);
            assert_eq!(hit(client.right - 2, 1), HTTOPRIGHT);
            assert_eq!(hit(client.right / 2, 30), HTCAPTION);
            assert_eq!(hit(client.right - 30, 30), HTCLIENT);
            assert_eq!(hit(client.right / 2, 41), HTCLIENT);
            DestroyWindow(h);
        }
    }

    #[test]
    #[ignore = "requires the Windows notification area"]
    fn tray_tracks_window_lifetime() {
        // Exercise the actual subclass and shell icon on a test-owned window.
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    if IsWindow(self.0) != 0 {
                        DestroyWindow(self.0);
                    }
                }
                EXIT.store(false, SeqCst);
            }
        }
        unsafe {
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                // STATIC reports HTTRANSPARENT. Use a class with a client area.
                windows_sys::w!("BUTTON"),
                windows_sys::w!("Sonora tray test"),
                WS_POPUP,
                -32000,
                -32000,
                200,
                100,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!h.is_null());
            let _window = TestWindow(h);
            assert!(attach(h));
            let instance = single_instance().expect("first instance");
            assert!(single_instance().is_none());
            let mut wake = MSG::default();
            assert_ne!(
                PeekMessageW(&mut wake, h, SHOW_CLIENT, SHOW_CLIENT, PM_REMOVE),
                0
            );
            DispatchMessageW(&wake);
            assert_ne!(IsWindowVisible(h), 0);
            drop(instance);
            assert!(single_instance().is_some());
            // Exercise WM_NCHITTEST at negative screen coordinates. The native
            // caption must end before the window controls and the toolbar.
            use gpui::{Bounds, point, px, size};
            set_caption(
                Bounds::new(point(px(0.), px(0.)), size(px(100.), px(40.))),
                1.5,
            );
            let hit = |x: i32, y: i32| {
                let pos = ((y - 32000) as u16 as isize) << 16 | (x - 32000) as u16 as isize;
                SendMessageW(h, WM_NCHITTEST, 0, pos)
            };
            assert_eq!(hit(0, 0), HTCAPTION as isize);
            assert_eq!(hit(149, 59), HTCAPTION as isize);
            assert_eq!(hit(150, 30), HTCLIENT as isize);
            assert_eq!(hit(75, 60), HTCLIENT as isize);
            assert!(icon(h, NIM_MODIFY), "missing at startup");
            ShowWindow(h, SW_SHOWNOACTIVATE);
            assert!(icon(h, NIM_MODIFY), "missing while visible");
            ShowWindow(h, SW_SHOWMINNOACTIVE);
            assert!(icon(h, NIM_MODIFY), "missing while minimized");
            SendMessageW(h, TRAY, 0, WM_LBUTTONUP as isize);
            assert_eq!(IsIconic(h), 0);
            assert!(icon(h, NIM_MODIFY), "removed on restore");
            let restart = RegisterWindowMessageW(windows_sys::w!("TaskbarCreated"));
            for visible in [true, false] {
                if !visible {
                    ShowWindow(h, SW_HIDE);
                }
                assert!(icon(h, NIM_DELETE));
                SendMessageW(h, restart, 0, 0);
                assert!(icon(h, NIM_MODIFY), "missing after taskbar recreation");
                assert_eq!(IsWindowVisible(h) != 0, visible);
            }
            SendMessageW(h, TRAY, 0, WM_LBUTTONUP as isize);
            assert_ne!(IsWindowVisible(h), 0);
            assert!(icon(h, NIM_MODIFY));
            request_exit(h);
            assert!(exiting());
            let mut msg = MSG::default();
            assert_ne!(PeekMessageW(&mut msg, h, WM_CLOSE, WM_CLOSE, PM_REMOVE), 0);
            DispatchMessageW(&msg);
            assert_eq!(IsWindow(h), 0);
            assert!(!icon(h, NIM_MODIFY), "still registered after exit");
        }
    }
}
