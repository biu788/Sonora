//! Both Windows applications expose their embedded notices via `--licenses`.
use std::io::Write;

pub fn print_if_requested() {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("--licenses")) {
        return;
    }
    const RT_RCDATA: u16 = 10;
    let ok = crate::windows_resource(RT_RCDATA, 101)
        .is_some_and(|bytes| std::io::stdout().lock().write_all(bytes).is_ok());
    std::process::exit(if ok { 0 } else { 1 });
}
