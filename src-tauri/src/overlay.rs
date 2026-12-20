//! 录音动效浮层。
//!
//! 浮层窗口跑在独立进程 `voxline-overlay.exe` 里：它自己声明 DPI 感知、
//! 自己算位置和绘制，主程序只负责把它拉起来并发送显示/隐藏/音量指令。
//! 这样主进程的 DPI 上下文、窗口生命周期（主窗体关闭、隐藏到托盘）都不影响浮层。

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindow, PostMessageW};

const SHOW_MSG: u32 = 0x8001;
const HIDE_MSG: u32 = 0x8002;
const LEVEL_MSG: u32 = 0x8003;

static SPAWNED: AtomicBool = AtomicBool::new(false);
/// 浮层窗口句柄缓存：音量上报很频繁，避免每次都 FindWindow。
static HOST: AtomicIsize = AtomicIsize::new(0);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 浮层程序与应用放在同一目录；开发时主程序和它在同一个 target 目录。
fn overlay_exe() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidate = dir.join("voxline-overlay.exe");
    candidate.is_file().then_some(candidate)
}

fn host_window() -> HWND {
    let cached = HOST.load(Ordering::Relaxed);
    if cached != 0 {
        let hwnd = cached as HWND;
        // 浮层进程可能已被关掉（用户手动结束、崩溃、被杀毒清掉）：
        // 缓存的句柄会变成悬空指针，必须校验还活着，否则永远不会再拉起新进程。
        if unsafe { IsWindow(hwnd) } != 0 {
            return hwnd;
        }
        HOST.store(0, Ordering::Relaxed);
    }
    let hwnd = unsafe { FindWindowW(wide("VoxlineOverlayHost").as_ptr(), std::ptr::null()) };
    if !hwnd.is_null() {
        HOST.store(hwnd as isize, Ordering::Relaxed);
    }
    hwnd
}

fn spawn_overlay() -> bool {
    let Some(exe) = overlay_exe() else {
        eprintln!("[overlay] voxline-overlay.exe missing");
        return false;
    };
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(exe);
    command.env("VOXLINE_OVERLAY_PARENT", std::process::id().to_string());
    #[cfg(windows)]
    command.creation_flags(crate::platform::NO_CONSOLE);
    match command.spawn() {
        Ok(_) => true,
        Err(error) => {
            eprintln!("[overlay] spawn failed: {error}");
            false
        }
    }
}

/// 应用启动时调用：提前把常驻的浮层进程拉起来，第一次显示就没有启动延迟。
pub fn start() {
    if SPAWNED.swap(true, Ordering::SeqCst) {
        return;
    }
    if host_window().is_null() && !spawn_overlay() {
        SPAWNED.store(false, Ordering::SeqCst);
    }
}

fn post(message: u32, lparam: isize) -> bool {
    let mut hwnd = host_window();
    if hwnd.is_null() {
        HOST.store(0, Ordering::Relaxed);
        if !spawn_overlay() {
            return false;
        }
        // 新进程注册窗口类需要一点时间
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            hwnd = host_window();
            if !hwnd.is_null() {
                break;
            }
        }
    }
    if hwnd.is_null() {
        eprintln!("[overlay] host window not found");
        return false;
    }
    unsafe { PostMessageW(hwnd, message, 0, lparam) };
    true
}

/// 显示/隐藏浮层。等待浮层进程起来可能耗时，放到后台线程，不阻塞语音链路。
pub fn set_visible(show: bool) {
    std::thread::spawn(move || {
        post(if show { SHOW_MSG } else { HIDE_MSG }, 0);
    });
}

/// 上报当前音量（0..100），浮层的竖条高度跟着变。找不到窗口就静默忽略。
pub fn set_level(level: u32) {
    let hwnd = host_window();
    if hwnd.is_null() {
        return;
    }
    unsafe { PostMessageW(hwnd, LEVEL_MSG, 0, level.min(100) as isize) };
}
