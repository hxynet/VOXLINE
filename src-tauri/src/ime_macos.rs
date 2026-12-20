//! macOS 上的输入法枚举与切换：走 TIS（Text Input Sources）系统接口。
//!
//! 与 Windows 版的 `ime.rs` 保持同一套对外函数签名，前端只认
//! `kd_ime_list` / `kd_ime_current` / `kd_ime_switch` 三个命令。

use std::ffi::{c_char, c_void};

type CfIndex = isize;
type Boolean = u8;
type OSStatus = i32;
type CfStringEncoding = u32;
type CfStringRef = *const c_void;
type CfArrayRef = *const c_void;
type TisInputSourceRef = *const c_void;

const K_CF_STRING_ENCODING_UTF8: CfStringEncoding = 0x0800_0100;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(value: *const c_void);
    fn CFArrayGetCount(array: CfArrayRef) -> CfIndex;
    fn CFArrayGetValueAtIndex(array: CfArrayRef, index: CfIndex) -> *const c_void;
    fn CFStringGetCString(
        value: CfStringRef,
        buffer: *mut c_char,
        size: CfIndex,
        encoding: CfStringEncoding,
    ) -> Boolean;
    fn CFEqual(left: *const c_void, right: *const c_void) -> Boolean;
    fn CFBooleanGetValue(value: *const c_void) -> Boolean;
}

#[link(name = "HIToolbox", kind = "framework")]
extern "C" {
    fn TISCreateInputSourceList(filter: *const c_void, include_all: u8) -> CfArrayRef;
    fn TISCopyCurrentKeyboardInputSource() -> TisInputSourceRef;
    fn TISSelectInputSource(source: TisInputSourceRef) -> OSStatus;
    fn TISEnableInputSource(source: TisInputSourceRef) -> OSStatus;
    fn TISGetInputSourceProperty(source: TisInputSourceRef, key: CfStringRef) -> *const c_void;

    static kTISPropertyInputSourceID: CfStringRef;
    static kTISPropertyLocalizedName: CfStringRef;
    static kTISPropertyCategory: CfStringRef;
    static kTISCategoryKeyboardInputSource: CfStringRef;
    static kTISPropertyIsSelectCapable: CfStringRef;
}

#[derive(serde::Serialize, Clone)]
pub struct ImeInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub active: bool,
}

unsafe fn cfstr_to_string(value: CfStringRef) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let mut buffer = [0u8; 1024];
    let ok = CFStringGetCString(
        value,
        buffer.as_mut_ptr() as *mut c_char,
        buffer.len() as CfIndex,
        K_CF_STRING_ENCODING_UTF8,
    );
    if ok == 0 {
        return None;
    }
    let len = buffer.iter().position(|byte| *byte == 0).unwrap_or(buffer.len());
    Some(String::from_utf8_lossy(&buffer[..len]).into_owned())
}

unsafe fn prop_str(source: TisInputSourceRef, key: CfStringRef) -> Option<String> {
    cfstr_to_string(TISGetInputSourceProperty(source, key))
}

unsafe fn is_selectable_keyboard(source: TisInputSourceRef) -> bool {
    let category = TISGetInputSourceProperty(source, kTISPropertyCategory);
    if category.is_null() || CFEqual(category, kTISCategoryKeyboardInputSource) == 0 {
        return false;
    }
    let selectable = TISGetInputSourceProperty(source, kTISPropertyIsSelectCapable);
    !(!selectable.is_null() && CFBooleanGetValue(selectable) == 0)
}

pub fn list() -> Vec<ImeInfo> {
    let mut out = Vec::new();
    unsafe {
        // filter = NULL 且 include_all = true：先拿全部输入源，再筛键盘类
        let array = TISCreateInputSourceList(std::ptr::null(), 1);
        if array.is_null() {
            return out;
        }
        let current = TISCopyCurrentKeyboardInputSource();
        let current_id = if current.is_null() {
            None
        } else {
            prop_str(current, kTISPropertyInputSourceID)
        };
        let count = CFArrayGetCount(array);
        for index in 0..count {
            let source = CFArrayGetValueAtIndex(array, index);
            if !is_selectable_keyboard(source) {
                continue;
            }
            let Some(id) = prop_str(source, kTISPropertyInputSourceID) else {
                continue;
            };
            let name = prop_str(source, kTISPropertyLocalizedName).unwrap_or_else(|| id.clone());
            out.push(ImeInfo {
                active: current_id.as_deref() == Some(id.as_str()),
                id,
                name,
                kind: "tis".into(),
            });
        }
        if !current.is_null() {
            CFRelease(current);
        }
        CFRelease(array);
    }
    out
}

pub fn current() -> Option<String> {
    unsafe {
        let current = TISCopyCurrentKeyboardInputSource();
        if current.is_null() {
            return None;
        }
        let id = prop_str(current, kTISPropertyInputSourceID);
        CFRelease(current);
        id
    }
}

pub fn switch_to(id: &str) -> Result<(), String> {
    unsafe {
        let array = TISCreateInputSourceList(std::ptr::null(), 1);
        if array.is_null() {
            return Err("TISCreateInputSourceList 失败".into());
        }
        let count = CFArrayGetCount(array);
        for index in 0..count {
            let source = CFArrayGetValueAtIndex(array, index);
            if prop_str(source, kTISPropertyInputSourceID).as_deref() != Some(id) {
                continue;
            }
            // 未启用的输入源要先 enable；已启用会返回错误，忽略即可
            let _ = TISEnableInputSource(source);
            let status = TISSelectInputSource(source);
            CFRelease(array);
            if status != 0 {
                return Err(format!("TISSelectInputSource 失败, OSStatus={status}"));
            }
            return Ok(());
        }
        CFRelease(array);
        Err(format!("找不到输入源 {id}"))
    }
}
