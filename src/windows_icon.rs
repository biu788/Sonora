//! The client and server each embed their own logo as icon group 1.
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::HWND,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

/// Use the same PNGs as the Windows icon, choosing the closest physical size.
pub fn logo_png(pixels: u32) -> Option<&'static [u8]> {
    const RT_GROUP_ICON: u16 = 14;
    const RT_ICON: u16 = 3;
    let group = crate::windows_resource(RT_GROUP_ICON, 1)?;
    let count = u16::from_le_bytes(group.get(4..6)?.try_into().ok()?) as usize;
    // A 14-byte GRPICONDIRENTRY ends in a resource ID instead of a file offset.
    let entry = group
        .get(6..6 + 14 * count)?
        .as_chunks::<14>()
        .0
        .iter()
        .min_by_key(|e| {
            let size = if e[0] == 0 { 256 } else { u32::from(e[0]) };
            size.abs_diff(pixels)
        })?;
    crate::windows_resource(RT_ICON, u16::from_le_bytes([entry[12], entry[13]]))
}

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

/// Add, update or remove one notification area icon.
/// # Safety
/// The caller must supply its own window handle and callback message.
pub unsafe fn notify_tray(hwnd: HWND, op: u32, id: u32, callback: u32, tip: &str) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: id,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: callback,
        hIcon: load(true),
        ..Default::default()
    };
    let limit = data.szTip.len() - 1;
    for (dst, src) in data.szTip.iter_mut().take(limit).zip(tip.encode_utf16()) {
        *dst = src;
    }
    unsafe { Shell_NotifyIconW(op, &data) != 0 }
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
