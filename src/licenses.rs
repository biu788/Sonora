//! Both Windows applications expose their embedded notices via `--licenses`.
use std::{io::Write, ptr::null};
use windows_sys::Win32::System::LibraryLoader::*;

// MAKEINTRESOURCEW(10), the Win32 raw data resource type.
const RT_RCDATA: windows_sys::core::PCWSTR = 10usize as _;

pub fn print_if_requested() {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("--licenses")) {
        return;
    }
    let ok = notices().is_some_and(|bytes| std::io::stdout().lock().write_all(bytes).is_ok());
    std::process::exit(if ok { 0 } else { 1 });
}

fn notices() -> Option<&'static [u8]> {
    // The executable owns this read-only resource for the lifetime of the process.
    unsafe {
        let module = GetModuleHandleW(null());
        let id = FindResourceW(module, 101usize as _, RT_RCDATA);
        if id.is_null() {
            return None;
        }
        let len = SizeofResource(module, id) as usize;
        let handle = LoadResource(module, id);
        if handle.is_null() || len == 0 {
            return None;
        }
        let data = LockResource(handle).cast::<u8>();
        if data.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(data, len))
    }
}
