//! Windows 实现：沿用原来的 Win32 调用，只是收拢到平台层。

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, SW_SHOWNORMAL,
};

/// 注入一个虚拟键的按下/抬起。
#[allow(dead_code)]
pub(crate) fn send_key(code: u16, down: bool) {
    let scan = unsafe { MapVirtualKeyW(code.into(), 0) as u8 };
    let flags = if down { 0 } else { KEYEVENTF_KEYUP };
    unsafe {
        keybd_event(code as u8, scan, flags, 0);
    }
}

/// 直接注入 Unicode 文字，不经过输入法。
pub(crate) fn send_text(text: &str) -> Result<(), String> {
    let mut events = Vec::new();
    for unit in text.encode_utf16() {
        events.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
        events.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    if events.is_empty() {
        return Ok(());
    }
    let sent = unsafe {
        SendInput(
            events.len() as u32,
            events.as_ptr() as *const INPUT,
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent as usize == events.len() {
        Ok(())
    } else {
        Err("SendInput 失败".into())
    }
}

/// 子进程的创建标志：**不给它分配控制台**。
///
/// 以前用 `CREATE_NO_WINDOW`（0x08000000），它只是不显示控制台窗口，系统仍会为
/// 子进程拉起 `conhost.exe`；conhost 的映像被占用时会弹
/// 「conhost.exe - 应用程序无法正常启动 (0xc0000043)」。`DETACHED_PROCESS` 干脆
/// 不创建控制台，conhost 根本不会被启动 —— stdio 走管道/文件照常工作。
pub(crate) const NO_CONSOLE: u32 = 0x0000_0008;

/// 关掉本进程（及其子进程）的硬错误弹窗。
///
/// `SEM_FAILCRITICALERRORS`：子进程启动失败时只返回错误码，不弹「应用程序无法正常启动」。
/// `SEM_NOGPFAULTERRORBOX`：未处理异常也不再弹窗。两条都只是不弹窗，不影响返回值。
pub(crate) fn suppress_hard_error_dialogs() {
    const SEM_FAILCRITICALERRORS: u32 = 0x0001;
    const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    }
}

/// 启动程序（路径或命令）。
pub(crate) fn launch(target: &str) -> Result<(), String> {
    let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        Err(format!("启动失败：{target}"))
    } else {
        Ok(())
    }
}

/// 当前前台窗口标题。
#[allow(dead_code)]
pub(crate) fn foreground_title() -> String {
    unsafe {
        let hwnd: HWND = GetForegroundWindow();
        if hwnd.is_null() {
            return String::new();
        }
        let mut buffer = [0u16; 512];
        let length = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        if length <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..length as usize])
    }
}
