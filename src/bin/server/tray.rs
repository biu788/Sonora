use anyhow::{Result, ensure};
use sonora::Language;
use std::{
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const CALLBACK: u32 = WM_APP + 7;
static RESTART: OnceLock<u32> = OnceLock::new();
static PORT: OnceLock<u16> = OnceLock::new();
static INFO: OnceLock<(String, String)> = OnceLock::new();
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct TraySettings {
    language: Language,
}
thread_local! {
    static LANGUAGE: std::cell::Cell<Language> = std::cell::Cell::new(
        sonora::load::<TraySettings>(&sonora::beside("server-ui.json")).unwrap_or_default().language
    );
}
pub(super) fn text<'a>(zh: &'a str, en: &'a str) -> &'a str {
    if LANGUAGE.get() == Language::English {
        en
    } else {
        zh
    }
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub(super) fn error(message: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide(text("Sonora 服务器", "Sonora Server")).as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
fn icon(hwnd: HWND, op: u32) -> bool {
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: CALLBACK,
            hIcon: sonora::windows_icon::tray_icon(),
            ..Default::default()
        };
        let tip = wide(&format!(
            "{} · UDP {} · {}",
            text("Sonora 服务器", "Sonora Server"),
            PORT.get().copied().unwrap_or_default(),
            text("运行中", "Running")
        ));
        data.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(op, &data) != 0
    }
}
fn menu(hwnd: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        AppendMenuW(
            menu,
            MF_STRING,
            1,
            wide(text("服务器信息", "Server info")).as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            2,
            wide(text("打开日志文件夹", "Open logs folder")).as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            3,
            wide(text("打开服务器目录", "Open server folder")).as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            5,
            wide(text("English", "简体中文")).as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(
            menu,
            MF_STRING,
            4,
            wide(text("停止服务器并退出", "Stop server and exit")).as_ptr(),
        );
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        SetForegroundWindow(hwnd);
        let action = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match action {
            1 => {
                let Some((addr, hash)) = INFO.get() else {
                    return;
                };
                let info = format!(
                    "Sonora Server {}\n{}  {addr}  UDP\n{} SHA-256\n{hash}",
                    env!("CARGO_PKG_VERSION"),
                    text("监听地址", "Listening on"),
                    text("证书", "Certificate")
                );
                MessageBoxW(
                    hwnd,
                    wide(&info).as_ptr(),
                    wide(text("Sonora 服务器", "Sonora Server")).as_ptr(),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
            2 | 3 => {
                let mut path = sonora::beside("logs");
                if action == 3 {
                    path.pop();
                }
                ShellExecuteW(
                    hwnd,
                    wide("open").as_ptr(),
                    wide(&path.to_string_lossy()).as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                );
            }
            4 => {
                DestroyWindow(hwnd);
            }
            5 => {
                let language = match LANGUAGE.get() {
                    Language::Chinese => Language::English,
                    Language::English => Language::Chinese,
                };
                if sonora::save(
                    &sonora::beside("server-ui.json"),
                    &TraySettings { language },
                )
                .is_ok()
                {
                    LANGUAGE.set(language);
                    icon(hwnd, NIM_MODIFY);
                } else {
                    error(text(
                        "无法保存语言设置",
                        "Could not save language preference",
                    ));
                }
            }
            _ => {}
        }
    }
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        CALLBACK => {
            if matches!(lp as u32, WM_RBUTTONUP | WM_LBUTTONUP) {
                menu(hwnd)
            }
            0
        }
        WM_DESTROY => {
            icon(hwnd, NIM_DELETE);
            unsafe { PostQuitMessage(0) };
            0
        }
        n if RESTART.get() == Some(&n) && n != 0 => {
            icon(hwnd, NIM_ADD);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
// The invisible top-level window receives shell notifications after Explorer restarts.
pub(super) fn run(addr: std::net::SocketAddr, hash: String) -> Result<()> {
    unsafe {
        let _ = INFO.set((addr.to_string(), hash));
        let _ = PORT.set(addr.port());
        let _ = RESTART.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        let instance = GetModuleHandleW(null());
        let class = wide("SonoraServerTray");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        ensure!(RegisterClassW(&wc) != 0, "无法注册托盘窗口");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Sonora Server").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        ensure!(!hwnd.is_null(), "无法创建托盘窗口");
        sonora::windows_icon::install(hwnd);
        ensure!(icon(hwnd, NIM_ADD), "无法注册托盘图标");
        let mut msg = MSG::default();
        loop {
            let result = GetMessageW(&mut msg, null_mut(), 0, 0);
            if result == 0 {
                break;
            }
            ensure!(result > 0, "托盘消息循环失败");
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}
