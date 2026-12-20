//! 设备的按键映射文件：`devices/<设备 id>/profiles/`。
//!
//! - `default.json`：全局映射
//!   `{ "type": "default", "keys": [ { "key": "ok", "actions": { "single_click": {...} } } ] }`
//! - `<进程名>.json`：应用专属映射（例如 `deepseek harness.json`）
//!   `{ "type": "app", "id", "name", "path", "process", "keys": [...] }`
//!
//! 设备自己的 `device.json` 只放设备本身（名字、图片、热点…），不再混按键映射。
//! 旧的 `custom-devices/` 目录与 device.json 里的 bindings 字段在首次运行时迁移过来。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// 一个按键的所有手势动作：`actions` 的键是手势名（single_click / long_press …）。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct KeyEntry {
    pub key: String,
    #[serde(default)]
    pub actions: Map<String, Value>,
}

/// profiles/ 下的一个 json 文件。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileFile {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub process: String,
    #[serde(default)]
    pub keys: Vec<KeyEntry>,
}

static MIGRATED: AtomicBool = AtomicBool::new(false);

/// 按钮对应的映射键名：atvv 或 hid-<usage 4 位十六进制>。
fn derived_button_key(button: &Value) -> Option<String> {
    if button.get("signal").and_then(Value::as_str) == Some("atvv") {
        return Some("atvv".to_string());
    }
    let usage = button.get("usage").and_then(Value::as_u64).unwrap_or(0);
    (usage > 0 && usage <= 0xffff).then(|| format!("hid-{usage:04x}"))
}

/// 这只设备现在还在用的按钮键名（小写）。
fn current_button_keys(device_id: &str) -> std::collections::HashSet<String> {
    let Ok(text) = std::fs::read_to_string(crate::commands::device_config_path(device_id)) else {
        return Default::default();
    };
    let Ok(device) = serde_json::from_str::<Value>(&text) else {
        return Default::default();
    };
    device
        .get("buttons")
        .and_then(Value::as_array)
        .map(|buttons| {
            buttons
                .iter()
                .filter_map(|button| button.get("key").and_then(Value::as_str))
                .map(|key| key.to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

/// 把设备各 profile（default + 应用）里旧键名下的绑定搬到新键名。
/// 一次映射里所有旧键同时改名：旧键 A 的新名字碰巧是另一个旧键 B 时不会互相覆盖。
pub(crate) fn rename_button_bindings(device_id: &str, renames: &[(String, String)]) {
    let renames: std::collections::HashMap<String, String> = renames
        .iter()
        .filter(|(old, new)| !old.is_empty() && !new.is_empty() && old != new)
        .map(|(old, new)| (old.to_ascii_lowercase(), new.to_ascii_lowercase()))
        .collect();
    // 现在还在用的按钮键名不能被当成「旧键名」搬走：别名（hid-<vk>）可能正好撞上另一个按钮自己的
    // 键名（确定键 hid-0028 = 下键 usage 0x51 的 VK 别名），撞上时搬走的是那个按钮的绑定。
    let current = current_button_keys(device_id);
    let renames: std::collections::HashMap<String, String> = renames
        .into_iter()
        .filter(|(old, _)| !current.contains(old))
        .collect();
    if renames.is_empty() {
        return;
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    let default_path = default_profile_path(device_id);
    if default_path.is_file() {
        paths.push(default_path);
    }
    for (path, _) in list_app_files(device_id) {
        paths.push(path);
    }
    for path in paths {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(mut file) = serde_json::from_str::<ProfileFile>(&text) else { continue };
        let mut changed = false;
        let mut merged: Vec<KeyEntry> = Vec::new();
        for mut entry in file.keys.drain(..) {
            if let Some(new) = renames.get(&entry.key.to_ascii_lowercase()) {
                if &entry.key != new {
                    entry.key = new.clone();
                    changed = true;
                }
            }
            if let Some(existing) = merged.iter_mut().find(|item| item.key == entry.key) {
                for (gesture, action) in entry.actions {
                    existing.actions.entry(gesture).or_insert(action);
                }
                changed = true;
            } else {
                merged.push(entry);
            }
        }
        if changed {
            file.keys = merged;
            let _ = write_profile(&path, &file);
        }
    }
}

pub(crate) fn devices_root() -> PathBuf {
    crate::commands::local_root().join("devices")
}

pub(crate) fn device_profiles_dir(device_id: &str) -> PathBuf {
    devices_root().join(device_id).join("profiles")
}

pub(crate) fn default_profile_path(device_id: &str) -> PathBuf {
    device_profiles_dir(device_id).join("default.json")
}

/// 设备目录下的设备 id 列表（只算含 device.json 的目录）。
pub(crate) fn list_device_ids() -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(devices_root()) {
        for entry in entries.flatten() {
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            if !entry.path().join("device.json").is_file() {
                continue;
            }
            if let Some(id) = entry.file_name().to_str() {
                ids.push(id.to_string());
            }
        }
    }
    ids.sort();
    ids
}

fn write_text(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

/// 按结构体字段顺序序列化（type 在最前，接着元数据，最后 keys），不经过 Value 打乱顺序。
fn write_profile(path: &Path, file: &ProfileFile) -> Result<(), String> {
    let text = serde_json::to_string_pretty(file).map_err(|error| error.to_string())?;
    write_text(path, &text)
}

/// 应用映射文件名：进程名去掉 `.exe`，清掉 Windows 文件名非法字符。
pub(crate) fn app_file_stem(process: &str, id: &str) -> String {
    let trimmed = process.trim();
    let stem = trimmed
        .strip_suffix(".exe")
        .or_else(|| trimmed.strip_suffix(".EXE"))
        .or_else(|| trimmed.strip_suffix(".Exe"))
        .unwrap_or(trimmed);
    let cleaned: String = stem
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').to_string();
    if cleaned.is_empty() {
        id.to_string()
    } else {
        cleaned
    }
}

/// 由系统设备名推导型号 id：ASCII 名字做 slug（"Chromecast Remote" → "chromecast-remote"），
/// 非 ASCII 中文名用稳定短哈希（bt-xxxxxxxx）。同型号所有设备得到同一个 id，共享配置。
pub(crate) fn model_id_from_name(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    if lower.is_empty() {
        return String::new();
    }
    let slug: String = lower
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if !slug.is_empty() {
        return slug;
    }
    let mut hash: u64 = 0xcbf29ce4_84222325;
    for byte in lower.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("bt-{:08x}", (hash & 0xffff_ffff) as u32)
}

// ── 新旧结构互转（对外仍用旧的 bindings / secondary_bindings 形状） ──────────

/// 旧形状 → keys 数组：单击放 single_click，其余手势从 secondary_bindings 取。
pub(crate) fn record_to_keys(record: &Value) -> Vec<KeyEntry> {
    let mut entries: Vec<KeyEntry> = Vec::new();
    let mut insert = |entries: &mut Vec<KeyEntry>, key: &str, gesture: &str, action: &Value| {
        let index = match entries.iter().position(|entry| entry.key == key) {
            Some(index) => index,
            None => {
                entries.push(KeyEntry { key: key.to_string(), actions: Map::new() });
                entries.len() - 1
            }
        };
        entries[index].actions.insert(gesture.to_string(), action.clone());
    };
    if let Some(bindings) = record.get("bindings").and_then(Value::as_object) {
        for (key, action) in bindings {
            insert(&mut entries, key, "single_click", action);
        }
    }
    if let Some(secondary) = record.get("secondary_bindings").and_then(Value::as_object) {
        for (gesture, group) in secondary {
            if let Some(group) = group.as_object() {
                for (key, action) in group {
                    insert(&mut entries, key, gesture, action);
                }
            }
        }
    }
    entries
}

/// keys 数组 → 旧形状 `{ bindings, secondary_bindings }`。
pub(crate) fn keys_to_record(keys: &[KeyEntry]) -> Value {
    let mut bindings = Map::new();
    let mut secondary: Map<String, Value> = Map::new();
    for entry in keys {
        for (gesture, action) in &entry.actions {
            if gesture == "single_click" {
                bindings.insert(entry.key.clone(), action.clone());
            } else {
                let group = secondary
                    .entry(gesture.clone())
                    .or_insert_with(|| json!({}));
                if let Some(object) = group.as_object_mut() {
                    object.insert(entry.key.clone(), action.clone());
                }
            }
        }
    }
    json!({ "bindings": bindings, "secondary_bindings": secondary })
}

/// 往 keys 数组里写一条动作。
pub(crate) fn set_key_action(keys: &mut Vec<KeyEntry>, key: &str, gesture: &str, action: Value) {
    let index = match keys.iter().position(|entry| entry.key == key) {
        Some(index) => index,
        None => {
            keys.push(KeyEntry { key: key.to_string(), actions: Map::new() });
            keys.len() - 1
        }
    };
    keys[index].actions.insert(gesture.to_string(), action);
}

// ── default.json ──────────────────────────────────────────────────────────

pub(crate) fn read_default_keys(device_id: &str) -> Vec<KeyEntry> {
    let path = default_profile_path(device_id);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str::<ProfileFile>(&text)
        .map(|file| file.keys)
        .unwrap_or_default()
}

pub(crate) fn write_default_keys(device_id: &str, keys: Vec<KeyEntry>) -> Result<(), String> {
    if !devices_root().join(device_id).is_dir() {
        return Err(format!("设备 {device_id} 不存在"));
    }
    let file = ProfileFile {
        kind: "default".into(),
        id: String::new(),
        name: String::new(),
        path: String::new(),
        process: String::new(),
        keys,
    };
    write_profile(&default_profile_path(device_id), &file)
}

// ── 应用映射文件（<进程名>.json） ─────────────────────────────────────────

pub(crate) fn list_app_files(device_id: &str) -> Vec<(PathBuf, ProfileFile)> {
    let dir = device_profiles_dir(device_id);
    let mut found: Vec<(PathBuf, ProfileFile)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if path.file_name().and_then(|name| name.to_str()) == Some("default.json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(file) = serde_json::from_str::<ProfileFile>(&text) else {
            continue;
        };
        if file.kind == "app" {
            found.push((path, file));
        }
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    found
}

/// 写一份应用映射文件；同 id 但文件名不同的旧文件（改过进程名）会被清掉。
pub(crate) fn write_app_file(device_id: &str, file: &ProfileFile) -> Result<(), String> {
    if !devices_root().join(device_id).is_dir() {
        return Err(format!("设备 {device_id} 不存在"));
    }
    let dir = device_profiles_dir(device_id);
    let target = dir.join(format!("{}.json", app_file_stem(&file.process, &file.id)));
    for (path, existing) in list_app_files(device_id) {
        if existing.id == file.id && path != target {
            let _ = std::fs::remove_file(&path);
        }
    }
    write_profile(&target, file)
}

/// 删掉某只设备里指定 id 的应用映射文件。
pub(crate) fn remove_app_file(device_id: &str, app_id: &str) -> bool {
    let mut removed = false;
    for (path, file) in list_app_files(device_id) {
        if file.id == app_id {
            removed |= std::fs::remove_file(&path).is_ok();
        }
    }
    removed
}

// ── 迁移：旧布局 → devices/ + profiles/ ───────────────────────────────────

/// 首次运行迁移；之后是空操作。
pub(crate) fn migrate_all() {
    if MIGRATED.load(Ordering::SeqCst) {
        return;
    }
    migrate_all_forced();
}

pub(crate) fn migrate_all_forced() {
    let root = crate::commands::local_root();
    let devices = devices_root();
    let legacy_dir = root.join("custom-devices");

    // 1) custom-devices/ → devices/
    if legacy_dir.is_dir() {
        if !devices.exists() {
            let _ = std::fs::rename(&legacy_dir, &devices);
        } else if let Ok(entries) = std::fs::read_dir(&legacy_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                if !path.is_dir() || devices.join(&name).exists() {
                    continue;
                }
                let _ = std::fs::rename(&path, devices.join(&name));
            }
        }
    }

    // 1b) 设备 id 去掉 custom- 前缀：目录名、device.json 的 id、图片文件名一起改
    if let Ok(entries) = std::fs::read_dir(&devices) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(stripped) = name.strip_prefix("custom-") else {
                continue;
            };
            if stripped.is_empty() {
                continue;
            }
            let target = devices.join(stripped);
            if target.exists() {
                continue;
            }
            if std::fs::rename(&path, &target).is_err() {
                continue;
            }
            let config_path = target.join("device.json");
            let Ok(text) = std::fs::read_to_string(&config_path) else {
                continue;
            };
            let Ok(mut device) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if let Some(object) = device.as_object_mut() {
                object.insert("id".into(), Value::String(stripped.to_string()));
                if let Some(photo) = object.get("photo").and_then(Value::as_str).map(str::to_string) {
                    if let Some(new_photo) = photo.strip_prefix("custom-") {
                        let old_photo = target.join(&photo);
                        let new_photo_path = target.join(new_photo);
                        if old_photo.is_file() && !new_photo_path.exists() {
                            let _ = std::fs::rename(&old_photo, &new_photo_path);
                        }
                        object.insert("photo".into(), Value::String(new_photo.to_string()));
                    }
                }
            }
            if let Ok(pretty) = serde_json::to_string_pretty(&device) {
                let _ = crate::profiles::write_text(&config_path, &pretty);
            }
        }
    }

    // 1c) 设备 id 按型号：纯 ASCII 设备名改成名字 slug（d16328c4 → ab-shutter-3）；
    //      同时把单只设备的蓝牙地址（input.address）从配置里剥离。
    for device_id in list_device_ids() {
        let config_path = crate::commands::device_config_path(&device_id);
        let Ok(text) = std::fs::read_to_string(&config_path) else {
            continue;
        };
        let Ok(mut device) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let mut changed = false;
        // 去掉 input.address
        if let Some(input) = device.get_mut("input").and_then(Value::as_object_mut) {
            if input.remove("address").is_some() {
                changed = true;
            }
        }
        let name = device.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let ascii_only = !name.trim().is_empty() && name.is_ascii() && name.chars().any(|c| c.is_ascii_alphabetic());
        let model_id = if ascii_only { model_id_from_name(&name) } else { String::new() };
        if changed {
            if let Ok(pretty) = serde_json::to_string_pretty(&device) {
                let _ = write_text(&config_path, &pretty);
            }
        }
        if !model_id.is_empty() && model_id != device_id && !devices.join(&model_id).exists() {
            let old_dir = devices.join(&device_id);
            let new_dir = devices.join(&model_id);
            if std::fs::rename(&old_dir, &new_dir).is_ok() {
                if let Some(object) = device.as_object_mut() {
                    object.insert("id".into(), Value::String(model_id.clone()));
                    let photo = object.get("photo").and_then(Value::as_str).map(str::to_string);
                    if let Some(photo) = photo {
                        if !photo.is_empty() && !photo.starts_with(&model_id) {
                            let new_photo = format!("{model_id}{}", photo.rsplit('.').map(|ext| format!(".{ext}")).next().unwrap_or_default());
                            if new_dir.join(&photo).is_file() && !new_dir.join(&new_photo).exists() {
                                let _ = std::fs::rename(new_dir.join(&photo), new_dir.join(&new_photo));
                            }
                            object.insert("photo".into(), Value::String(new_photo));
                        }
                    }
                }
                if let Ok(pretty) = serde_json::to_string_pretty(&device) {
                    let _ = write_text(&new_dir.join("device.json"), &pretty);
                }
            }
        }
    }

    // 2) 旧全局应用列表（应用名 / 进程 / 路径）
    let legacy_apps: Vec<Value> = std::fs::read_to_string(root.join("app_profiles.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
        .unwrap_or_default();

    // 3) 每只设备：把 device.json 里的 bindings / app_bindings 拆进 profiles/
    for device_id in list_device_ids() {
        let config_path = crate::commands::device_config_path(&device_id);
        let Ok(text) = std::fs::read_to_string(&config_path) else {
            continue;
        };
        let Ok(mut device) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let has_binding_fields = ["bindings", "secondary_bindings", "app_bindings"]
            .iter()
            .any(|field| device.get(*field).is_some());
        let app_records: Map<String, Value> = device
            .get("app_bindings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        if has_binding_fields {
            let default_keys = record_to_keys(&device);
            if !default_profile_path(&device_id).exists() {
                let _ = write_default_keys(&device_id, default_keys);
            }
            // 旧应用列表里的每个应用：本设备都补一份文件（有记录就带动作，没有就空）
            for app in &legacy_apps {
                let app_id = app.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                if app_id.is_empty() {
                    continue;
                }
                let keys = app_records
                    .get(&app_id)
                    .map(record_to_keys)
                    .unwrap_or_default();
                let file = ProfileFile {
                    kind: "app".into(),
                    id: app_id.clone(),
                    name: app.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                    path: app.get("path").and_then(Value::as_str).unwrap_or_default().to_string(),
                    process: app.get("process").and_then(Value::as_str).unwrap_or_default().to_string(),
                    keys,
                };
                if list_app_files(&device_id).iter().all(|(_, existing)| existing.id != app_id) {
                    let _ = write_app_file(&device_id, &file);
                }
            }
            // 应用列表里没有、但有专属记录的应用也保留下来
            for (app_id, record) in &app_records {
                if list_app_files(&device_id).iter().any(|(_, existing)| &existing.id == app_id) {
                    continue;
                }
                let file = ProfileFile {
                    kind: "app".into(),
                    id: app_id.clone(),
                    name: app_id.clone(),
                    path: String::new(),
                    process: String::new(),
                    keys: record_to_keys(record),
                };
                let _ = write_app_file(&device_id, &file);
            }
            if let Some(object) = device.as_object_mut() {
                for field in ["bindings", "secondary_bindings", "app_bindings"] {
                    object.remove(field);
                }
            }
            // 写回设备档案（会顺带把旧版本留在 device.previous.json 里）
            let _ = crate::commands::write_device_folder(&device, false);
        }

        if !default_profile_path(&device_id).exists() {
            let _ = write_default_keys(&device_id, Vec::new());
        }
        // 已经拆分过但应用文件还不全的设备：补齐旧应用列表（空映射）
        for app in &legacy_apps {
            let app_id = app.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            if app_id.is_empty() || list_app_files(&device_id).iter().any(|(_, existing)| existing.id == app_id) {
                continue;
            }
            let file = ProfileFile {
                kind: "app".into(),
                id: app_id.clone(),
                name: app.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                path: app.get("path").and_then(Value::as_str).unwrap_or_default().to_string(),
                process: app.get("process").and_then(Value::as_str).unwrap_or_default().to_string(),
                keys: Vec::new(),
            };
            let _ = write_app_file(&device_id, &file);
        }
    }

    // 3b) 映射键改由录制信息派生：hid-<usage 4 位十六进制> / atvv。
    //     设备 buttons 里的 key 与 profiles/*.json 的 keys[].key 一起改；去掉 builtin_key。
    for device_id in list_device_ids() {
        let config_path = crate::commands::device_config_path(&device_id);
        let Ok(text) = std::fs::read_to_string(&config_path) else {
            continue;
        };
        let Ok(mut device) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let mut renames: Vec<(String, String)> = Vec::new();
        let mut changed = false;
        if let Some(object) = device.as_object_mut() {
            if object.remove("builtin_key").is_some() {
                changed = true;
            }
            if let Some(buttons) = object.get_mut("buttons").and_then(Value::as_array_mut) {
                for button in buttons {
                    let old = button
                        .get("key")
                        .and_then(Value::as_str)
                        .or_else(|| button.get("id").and_then(Value::as_str))
                        .unwrap_or_default()
                        .to_string();
                    let derived = {
                        let signal = button.get("signal").and_then(Value::as_str).unwrap_or("");
                        if signal == "atvv" {
                            Some("atvv".to_string())
                        } else {
                            let usage = button.get("usage").and_then(Value::as_u64).unwrap_or(0);
                            (usage > 0).then(|| format!("hid-{usage:04x}"))
                        }
                    };
                    let Some(new_key) = derived else { continue };
                    if let Some(object) = button.as_object_mut() {
                        if object.get("key").and_then(Value::as_str) != Some(new_key.as_str()) {
                            object.insert("key".into(), Value::String(new_key.clone()));
                            changed = true;
                        }
                    }
                    if !old.is_empty() && old != new_key {
                        renames.push((old, new_key));
                    }
                }
            }
        }
        if changed {
            if let Ok(pretty) = serde_json::to_string_pretty(&device) {
                let _ = write_text(&config_path, &pretty);
            }
        }
        if renames.is_empty() {
            continue;
        }
        // 改 profiles 文件里的 key
        let mut paths: Vec<PathBuf> = Vec::new();
        if default_profile_path(&device_id).is_file() {
            paths.push(default_profile_path(&device_id));
        }
        for (path, _) in list_app_files(&device_id) {
            paths.push(path);
        }
        for path in paths {
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let Ok(mut file) = serde_json::from_str::<ProfileFile>(&text) else { continue };
            let mut mutated = false;
            for (old, new) in &renames {
                let Some(index) = file.keys.iter().position(|entry| &entry.key == old) else {
                    continue;
                };
                if let Some(target) = file.keys.iter().position(|entry| &entry.key == new) {
                    if target != index {
                        let moved = file.keys.remove(index);
                        let target = if target > index { target - 1 } else { target };
                        for (gesture, action) in moved.actions {
                            file.keys[target].actions.entry(gesture).or_insert(action);
                        }
                        mutated = true;
                    }
                } else {
                    file.keys[index].key = new.clone();
                    mutated = true;
                }
            }
            if mutated {
                let _ = write_profile(&path, &file);
            }
        }
    }

    // 3c) 设备按钮重新录制后信号值会变，按钮 key 应按 usage 派生（hid-<usage> / atvv）；
    //     同时把 profiles 里挂在旧键名（旧按钮 key 或 VK 形态的 hid-<vk>）下的绑定搬到新键名，
    //     否则已绑定的动作会丢失或串到别的键上。
    for device_id in list_device_ids() {
        let config_path = crate::commands::device_config_path(&device_id);
        let Ok(text) = std::fs::read_to_string(&config_path) else { continue };
        let Ok(mut device) = serde_json::from_str::<Value>(&text) else { continue };
        let mut renames: Vec<(String, String)> = Vec::new();
        let mut changed = false;
        if let Some(buttons) = device.get_mut("buttons").and_then(Value::as_array_mut) {
            for button in buttons {
                let Some(desired) = derived_button_key(button) else { continue };
                let old = button.get("key").and_then(Value::as_str).unwrap_or_default().to_string();
                if old != desired {
                    if !old.is_empty() {
                        renames.push((old, desired.clone()));
                    }
                    button["key"] = Value::String(desired.clone());
                    changed = true;
                }
                if let Some(usage) = button.get("usage").and_then(Value::as_u64) {
                    if let Some(vk) = crate::commands::hid_usage_to_vk(usage as u16) {
                        if vk != usage as u16 {
                            let alias = format!("hid-{vk:04x}");
                            if alias != desired {
                                renames.push((alias, desired.clone()));
                            }
                        }
                    }
                }
            }
        }
        if changed {
            if let Ok(pretty) = serde_json::to_string_pretty(&device) {
                let _ = write_text(&config_path, &pretty);
            }
        }
        rename_button_bindings(&device_id, &renames);
    }

    // 4) 旧全局应用列表改名留底
    let legacy_apps_path = root.join("app_profiles.json");
    if legacy_apps_path.is_file() {
        let _ = std::fs::rename(&legacy_apps_path, root.join("app_profiles.migrated.json"));
    }

    MIGRATED.store(true, Ordering::SeqCst);
}
