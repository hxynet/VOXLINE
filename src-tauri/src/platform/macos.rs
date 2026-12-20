//! macOS 实现：CoreGraphics 事件注入 + `open` 启动程序。
//!
//! 说明：
//! - 注入到其它应用需要用户在「系统设置 → 隐私与安全性 → 辅助功能」里授权本程序，
//!   否则 `CGEventPost` 只会把事件发给本进程。
//! - `send_key` 接收的是 Windows 虚拟键码（业务层一直用 VK），这里查表换成 macOS 的
//!   CGKeyCode。表里只覆盖遥控器会用到的键；缺的键先忽略并返回错误。
//! - 前台窗口标题用 `osascript` 读取（需要「自动化」授权），后续可换成 NSWorkspace。

use std::process::Command;

use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

/// Windows VK → macOS CGKeyCode。
///
/// 只收录遥控器配置里实际会用到的键：字母、数字、方向键、回车/退格/空格等。
fn vk_to_keycode(vk: u16) -> Option<u16> {
    Some(match vk {
        0x08 => 51,  // Backspace
        0x09 => 48,  // Tab
        0x0D => 36,  // Return
        0x1B => 53,  // Escape
        0x20 => 49,  // Space
        0x23 => 119, // End
        0x24 => 115, // Home
        0x25 => 123, // Left
        0x26 => 126, // Up
        0x27 => 124, // Right
        0x28 => 125, // Down
        0x21 => 116, // PageUp
        0x22 => 121, // PageDown
        0x2E => 117, // Delete
        0x5B => 55,  // Win/Meta → Command
        // 字母 A-Z
        0x41..=0x5A => 0, // 下面单独算
        // 数字 0-9
        0x30..=0x39 => 0,
        // 功能键 F1-F12
        0x70..=0x7B => 0,
        _ => return None,
    })
}

/// 字母、数字、功能键的 CGKeyCode 与 VK 不是线性关系，单独查表。
fn vk_to_keycode_ext(vk: u16) -> Option<u16> {
    if let Some(code) = vk_to_keycode(vk) {
        if code != 0 {
            return Some(code);
        }
    }
    // 字母：A→0(A) 依次到 0x5A
    if (0x41..=0x5A).contains(&vk) {
        const LETTERS: [u16; 26] = [
            0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13,
            7, 16, 6,
        ];
        return Some(LETTERS[(vk - 0x41) as usize]);
    }
    // 数字 0-9
    if (0x30..=0x39).contains(&vk) {
        const DIGITS: [u16; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
        return Some(DIGITS[(vk - 0x30) as usize]);
    }
    // 功能键 F1-F12
    if (0x70..=0x7B).contains(&vk) {
        const FUNC: [u16; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];
        return Some(FUNC[(vk - 0x70) as usize]);
    }
    None
}

/// 修饰键对应的 CGEventFlags。
#[allow(dead_code)]
fn flags_for(vk: u16) -> Option<CGEventFlags> {
    match vk {
        0x10 | 0xA0 | 0xA1 => Some(CGEventFlags::CGEventFlagShift),
        0x11 | 0xA2 | 0xA3 => Some(CGEventFlags::CGEventFlagControl),
        0x12 | 0xA4 | 0xA5 => Some(CGEventFlags::CGEventFlagAlternate),
        0x5B | 0x5C => Some(CGEventFlags::CGEventFlagCommand),
        _ => None,
    }
}

pub(crate) #[allow(dead_code)]
fn send_key(code: u16, down: bool) {
    let Some(keycode) = vk_to_keycode_ext(code) else {
        eprintln!("[voxline] macos: unsupported vk {code:#x}");
        return;
    };
    let Ok(source) = CGEventSource::new(CGEventSourceStateID::HIDSystemState) else {
        return;
    };
    if let Ok(event) = CGEvent::new_keyboard_event(source, keycode as u16, down) {
        event.post(CGEventTapLocation::HID);
    }
}

/// 直接输入文字：用一个不映射任何键码的事件携带 Unicode 字符串。
pub(crate) fn send_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|error| format!("创建事件源失败：{error}"))?;
    let event = CGEvent::new_keyboard_event(source, 0, true)
        .map_err(|error| format!("创建键盘事件失败：{error}"))?;
    event.set_string(text);
    event.post(CGEventTapLocation::HID);
    let up = CGEvent::new_keyboard_event(
        CGEventSource::new(CGEventSourceStateID::HIDSystemState).unwrap(),
        0,
        false,
    )
    .map_err(|error| format!("创建键盘事件失败：{error}"))?;
    up.post(CGEventTapLocation::HID);
    Ok(())
}

/// 启动程序：先用 `open -a` 按应用名，失败再按路径 `open`。
pub(crate) fn launch(target: &str) -> Result<(), String> {
    let by_name = Command::new("/usr/bin/open").args(["-a", target]).status();
    if matches!(by_name, Ok(status) if status.success()) {
        return Ok(());
    }
    let by_path = Command::new("/usr/bin/open").arg(target).status();
    match by_path {
        Ok(status) if status.success() => Ok(()),
        _ => Err(format!("启动失败：{target}")),
    }
}

/// 当前前台应用标题/名称。macOS 没有统一的窗口标题接口，这里取前台应用名。
pub(crate) #[allow(dead_code)]
fn foreground_title() -> String {
    let script = r#"tell application "System Events" to get name of first application process whose frontmost is true"#;
    match Command::new("/usr/bin/osascript").args(["-e", script]).output() {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
        _ => String::new(),
    }
}
