//! macOS 入口（空壳阶段）。
//!
//! 这一版先把窗口、设置、按键绑定、脚本文件这几块跑起来，语音链路、HID、
//! 界面自动化等模块仍是 Windows 独占，后续按模块补 macOS 实现。
//!
//! 说明：macOS 的代码在 Windows 上不会参与编译，必须到 Mac 上
//! `cargo check --target aarch64-apple-darwin` 才能验证。

use std::path::PathBuf;

use serde_json::{json, Value};
use tauri::Manager;

/// macOS 的配置目录：~/Library/Application Support/VOXLINE
fn local_root() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("VOXLINE")
}

fn settings_path() -> PathBuf {
    local_root().join("settings.json")
}

fn read_json(path: PathBuf, fallback: Value) -> Value {
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(fallback)
}

fn write_json(path: PathBuf, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(
        &path,
        serde_json::to_string_pretty(value).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

// ── 设置 ─────────────────────────────────────────────────────────────



/// UI 树依赖 Windows UI Automation，macOS 上没有对应实现。
#[tauri::command]
fn kd_uia_tree(_window: String, _max_nodes: Option<u32>) -> Result<serde_json::Value, String> {
    Err("macOS 不支持 UI Automation".into())
}

#[tauri::command]
fn kd_uia_from_point(_x: i32, _y: i32) -> Result<serde_json::Value, String> {
    Err("macOS 不支持 UI Automation".into())
}

/// 控件探针依赖 Windows UI Automation，macOS 上没有对应实现。
#[tauri::command]
fn kd_probe_start(_app: tauri::AppHandle) {}

#[tauri::command]
fn kd_probe_stop() {}

#[tauri::command]
fn kd_get_app_settings() -> Value {
    read_json(settings_path(), json!({}))
}

#[tauri::command]
fn kd_save_app_settings(patch: Value) -> Result<(), String> {
    let mut document = kd_get_app_settings();
    let Some(target) = document.as_object_mut() else {
        return Err("settings.json 结构无效".into());
    };
    if let Some(source) = patch.as_object() {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    write_json(settings_path(), &document)
}

// ── 按键绑定 ─────────────────────────────────────────────────────────

#[tauri::command]
fn read_bindings() -> Result<Value, String> {
    let path = local_root().join("key_bindings.json");
    std::fs::read_to_string(&path)
        .map_err(|error| format!("读取 {} 失败：{error}", path.display()))
        .and_then(|text| serde_json::from_str(&text).map_err(|error| error.to_string()))
}

#[tauri::command]
fn kd_set_binding(key: String, trigger: String, action: Value) -> Result<(), String> {
    let path = local_root().join("key_bindings.json");
    let mut document = read_json(
        path.clone(),
        json!({
            "format": "RemoteMic.key-bindings",
            "schema_version": 1,
            "remote_settings": { "records": {} }
        }),
    );
    let record = document
        .pointer_mut("/remote_settings/records/xiaomi-rc003")
        .ok_or_else(|| "key_bindings.json 结构不完整".to_string())?;
    let binding = record
        .as_object_mut()
        .ok_or_else(|| "record 结构无效".to_string())?;
    if trigger == "single_click" {
        binding
            .entry("bindings".to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| "bindings 结构无效".to_string())?
            .insert(key, action);
    } else {
        binding
            .entry("secondary_bindings".to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| "secondary_bindings 结构无效".to_string())?
            .entry(trigger)
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| "手势条目结构无效".to_string())?
            .insert(key, action);
    }
    write_json(path, &document)
}

// ── 脚本 ─────────────────────────────────────────────────────────────

fn scripts_dir() -> PathBuf {
    local_root().join("scripts")
}

#[tauri::command]
fn kd_list_scripts() -> Value {
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(scripts_dir()) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".ts") {
                names.push(json!({ "name": name }));
            }
        }
    }
    names.sort_by(|left, right| left.to_string().cmp(&right.to_string()));
    Value::Array(names)
}

#[tauri::command]
fn kd_read_script(name: String) -> Result<String, String> {
    std::fs::read_to_string(scripts_dir().join(&name)).map_err(|error| error.to_string())
}

#[tauri::command]
fn kd_write_script(name: String, content: String) -> Result<(), String> {
    let dir = scripts_dir();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    std::fs::write(dir.join(&name), content).map_err(|error| error.to_string())
}

#[tauri::command]
fn kd_delete_script(name: String) -> Result<(), String> {
    std::fs::remove_file(scripts_dir().join(&name)).map_err(|error| error.to_string())
}

// ── 基础输入（平台层） ──────────────────────────────────────────────

#[tauri::command]
fn kd_send_text(text: String) -> Result<(), String> {
    crate::platform::send_text(&text)
}

#[tauri::command]
fn kd_launch_app(target: String) -> Result<(), String> {
    crate::platform::launch(&target)
}

#[tauri::command]
fn kd_foreground_title() -> String {
    crate::platform::foreground_title()
}

// ── 尚未实现的模块：先返回空值，前端会按"未就绪"处理 ────────────────

#[tauri::command]
fn kd_voice_status() -> Value {
    json!({ "state": "disconnected", "connected": false })
}

#[tauri::command]
fn kd_asr_status() -> Value {
    json!({ "installed": false, "enabled": false })
}

#[tauri::command]
fn kd_recording_overlay(_show: bool) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
fn kd_set_dispatch_muted(_muted: bool) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
fn voice_detect_start(_device_id: Option<String>) -> Result<(), String> {
    Err("macOS 版尚未接入语音链路".into())
}

#[tauri::command]
fn voice_detect_status() -> Value {
    json!({ "frames": 0 })
}

#[tauri::command]
fn kd_list_custom_devices() -> Value {
    read_json(local_root().join("custom-devices.json"), json!([]))
}

#[tauri::command]
fn kd_autostart_state() -> bool {
    false
}

#[tauri::command]
fn kd_set_autostart(_enabled: bool) -> Result<(), String> {
    Err("macOS 版尚未接入开机启动".into())
}

// ── 入口 ─────────────────────────────────────────────────────────────

pub fn run_voice_diagnostics() {
    run();
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let _ = app.get_webview_window("main");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            kd_get_app_settings,
            kd_save_app_settings,
            read_bindings,
            kd_set_binding,
            kd_list_scripts,
            kd_read_script,
            kd_write_script,
            kd_delete_script,
            kd_send_text,
            kd_launch_app,
            kd_foreground_title,
            kd_voice_status,
            kd_asr_status,
            kd_recording_overlay,
            kd_set_dispatch_muted,
            voice_detect_start,
            voice_detect_status,
            kd_list_custom_devices,
            kd_autostart_state,
            kd_set_autostart,
            kd_probe_start,
            kd_probe_stop,
            kd_uia_tree,
            kd_uia_from_point,
        ])
        .run(tauri::generate_context!())
        .expect("error while running VOXLINE");
}
