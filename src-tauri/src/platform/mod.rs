//! 平台相关的基础能力：按键注入、文本注入、启动程序、前台窗口标题。
//!
//! Windows 走 Win32（`platform::windows`），macOS 走 CoreGraphics（`platform::macos`）。
//! 业务代码只调用这里的函数，不再直接引用平台 API——这是 macOS 移植的第一层。

// 平台层正在逐步接管调用点：暂时没用到的导出先允许未使用。
#[allow(unused_imports)]
#[cfg(windows)]
mod windows;
#[allow(unused_imports)]
#[cfg(windows)]
pub(crate) use windows::{
    foreground_title, launch, send_key, send_text, suppress_hard_error_dialogs, NO_CONSOLE,
};

#[allow(unused_imports)]
#[cfg(target_os = "macos")]
mod macos;
#[allow(unused_imports)]
#[cfg(target_os = "macos")]
pub(crate) use macos::{foreground_title, launch, send_key, send_text};

/// 当前平台是否支持按键注入（macOS 版需要用户在系统设置里授予辅助功能权限）。
#[allow(dead_code)]
pub(crate) const SUPPORTS_INJECTION: bool = cfg!(any(windows, target_os = "macos"));
