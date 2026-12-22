//! The client and server each embed their own logo as icon group 1.
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::HWND, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};

fn load(small: bool) -> HICON {
    let (width, height) = if small {
        (SM_CXSMICON, SM_CYSMICON)
    } else {
        (SM_CXICON, SM_CYICON)
    };
    // LR_SHARED keeps these handles valid across tray and window recreation.
    unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            1usize as _,
            IMAGE_ICON,
            GetSystemMetrics(width),
            GetSystemMetrics(height),
            LR_SHARED,
        )
    }
}

pub fn tray_icon() -> HICON {
    load(true)
}

/// Install both sizes on the application's own top-level window.
/// # Safety
/// The caller must supply a live window owned by the current process.
pub unsafe fn install(hwnd: HWND) {
    for (kind, small) in [(ICON_SMALL, true), (ICON_BIG, false)] {
        let icon = load(small);
        if !icon.is_null() {
            unsafe {
                PostMessageW(hwnd, WM_SETICON, kind as usize, icon as isize);
            }
        }
    }
}
