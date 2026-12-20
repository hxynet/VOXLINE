//! 应用级按键映射：全局映射之外，按前台进程各存一份覆盖。
//!
//! 文件位置：`devices/<设备 id>/profiles/<进程名>.json`，例如 `deepseek harness.json`：
//! `{ "type": "app", "id", "name", "path", "process", "keys": [ { "key", "actions" } ] }`。
//! 应用允许稀疏——没写的键在派发时回落到全局映射。
//!
//! 对外的 `AppProfile` 结构保持不变（id / name / process / path / bindings），
//! 前端和派发代码不用改形状。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::profiles::{self, ProfileFile};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppProfile {
    pub id: String,
    pub name: String,
    /// 进程文件名，例如 `wechat.exe`，大小写不敏感。
    #[serde(default)]
    pub process: String,
    /// 可执行文件完整路径，用来取图标（可能为空）。
    #[serde(default)]
    pub path: String,
    /// 只用于「新建应用时继承全局映射」的旧形状；磁盘上不存在这个字段。
    #[serde(default = "empty_bindings")]
    pub bindings: Value,
}

fn empty_bindings() -> Value {
    json!({})
}

fn to_profile(file: &ProfileFile) -> AppProfile {
    AppProfile {
        id: file.id.clone(),
        name: file.name.clone(),
        process: file.process.clone(),
        path: file.path.clone(),
        bindings: json!({}),
    }
}

/// 读取全部应用配置：所有设备 profiles/ 下的 type=app 文件，按 id 去重。
pub fn list() -> Vec<AppProfile> {
    profiles::migrate_all();
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for device_id in profiles::list_device_ids() {
        for (_, file) in profiles::list_app_files(&device_id) {
            if seen.insert(file.id.clone()) {
                items.push(to_profile(&file));
            }
        }
    }
    items
}

/// 保存应用配置（新增或修改名字/进程/路径）。
///
/// 已有同 id 的文件会就地更新元数据（保留各设备自己的映射）；
/// 都没有时写到 `device` 指定设备的 profiles/ 下，`bindings` 用来给新应用播种。
pub fn save(profile: &AppProfile, device: Option<&str>) -> Result<(), String> {
    profiles::migrate_all();
    let mut updated = false;
    for device_id in profiles::list_device_ids() {
        for (_, mut file) in profiles::list_app_files(&device_id) {
            if file.id == profile.id {
                file.name = profile.name.clone();
                file.process = profile.process.clone();
                file.path = profile.path.clone();
                profiles::write_app_file(&device_id, &file)?;
                updated = true;
            }
        }
    }
    if updated {
        return Ok(());
    }
    let target = device
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .or_else(|| profiles::list_device_ids().into_iter().next())
        .ok_or_else(|| "还没有设备，无法保存应用映射".to_string())?;
    let file = ProfileFile {
        kind: "app".into(),
        id: profile.id.clone(),
        name: profile.name.clone(),
        path: profile.path.clone(),
        process: profile.process.clone(),
        keys: profiles::record_to_keys(&profile.bindings),
    };
    profiles::write_app_file(&target, &file)
}

pub fn delete(id: &str) -> Result<(), String> {
    profiles::migrate_all();
    for device_id in profiles::list_device_ids() {
        profiles::remove_app_file(&device_id, id);
    }
    Ok(())
}

/// 前台进程名（小写，带 .exe）。拿不到就返回 None。
pub fn foreground_process() -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, &mut pid);
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buffer = [0u16; 512];
        let mut size = buffer.len() as u32;
        let ok =
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        let name = path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(path.as_str())
            .to_ascii_lowercase();
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }
}

fn normalise_process(name: &str) -> String {
    let wanted = name.trim().to_ascii_lowercase();
    if wanted.is_empty() {
        String::new()
    } else if wanted.ends_with(".exe") {
        wanted
    } else {
        format!("{wanted}.exe")
    }
}

/// 前台进程是否就是这个应用：先比进程名，再比路径里的文件名。
/// 只填了应用路径时也能匹配上。
fn match_profile(profile: &ProfileFile, foreground: &str) -> bool {
    let by_name = normalise_process(&profile.process);
    if !by_name.is_empty() && by_name == foreground {
        return true;
    }
    if profile.path.trim().is_empty() {
        return false;
    }
    let base = profile
        .path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    !base.is_empty() && base == foreground
}

/// 某个进程在某个手势下的动作：先找应用配置，找不到返回 None 交回全局。
pub fn binding_for(device_id: &str, process: &str, key: &str, gesture: &str) -> Option<Value> {
    profiles::migrate_all();
    for (_, file) in profiles::list_app_files(device_id) {
        if !match_profile(&file, process) {
            continue;
        }
        let record = profiles::keys_to_record(&file.keys);
        if let Some(action) = binding_in(&record, key, gesture) {
            return Some(action);
        }
    }
    None
}

fn binding_in(record: &Value, key: &str, gesture: &str) -> Option<Value> {
    let record = record.as_object()?;
    let action = if gesture == "single_click" {
        record.get("bindings")?.as_object()?.get(key)?
    } else {
        record
            .get("secondary_bindings")?
            .as_object()?
            .get(gesture)?
            .as_object()?
            .get(key)?
    };
    if action.is_null() {
        None
    } else {
        Some(action.clone())
    }
}

/// 写一条应用级映射（trigger 与全局一致：single_click / double_click / long_press）。
/// 写进这只遥控器自己的 profiles/<进程名>.json，不影响别的设备。
pub fn set_binding(
    device_id: &str,
    app_id: &str,
    key: &str,
    trigger: &str,
    action: Value,
) -> Result<(), String> {
    profiles::migrate_all();
    let existing = profiles::list_app_files(device_id)
        .into_iter()
        .find(|(_, file)| file.id == app_id)
        .map(|(_, file)| file);
    let mut file = match existing {
        Some(file) => file,
        None => {
            // 应用在别的设备上建过：本设备补一份；完全未知的应用报错。
            let meta = list()
                .into_iter()
                .find(|entry| entry.id == app_id)
                .ok_or_else(|| "应用配置不存在".to_string())?;
            ProfileFile {
                kind: "app".into(),
                id: meta.id,
                name: meta.name,
                path: meta.path,
                process: meta.process,
                keys: Vec::new(),
            }
        }
    };
    profiles::set_key_action(&mut file.keys, key, trigger, action);
    profiles::write_app_file(device_id, &file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(process: &str, path: &str) -> ProfileFile {
        ProfileFile {
            kind: "app".into(),
            id: "t".into(),
            name: "Fiddler".into(),
            process: process.into(),
            path: path.into(),
            keys: Vec::new(),
        }
    }

    #[test]
    fn matches_by_process_name() {
        let entry = profile("Fiddler Everywhere.exe", "");
        assert!(match_profile(&entry, "fiddler everywhere.exe"));
        assert!(!match_profile(&entry, "chrome.exe"));
    }

    #[test]
    fn matches_by_path_when_process_missing() {
        let entry = profile("", r"D:\Fiddler Everywhere-5.4.0\Fiddler Everywhere.exe");
        assert!(match_profile(&entry, "fiddler everywhere.exe"));
        assert!(!match_profile(&entry, "fiddler.exe"));
    }

    #[test]
    fn tolerates_missing_exe_suffix() {
        let entry = profile("fiddler everywhere", "");
        assert!(match_profile(&entry, "fiddler everywhere.exe"));
    }
}
