//! VOXLINE 命令模块：脚本运行（Node + TypeScript）与配置读取。

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub(crate) struct ScriptEntry {
    pub name: String,
}

#[derive(Serialize)]
pub(crate) struct RunResult {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// 当前正在运行的脚本子进程；停止按钮会从这里取走并 kill。
pub(crate) fn child_slot() -> &'static Mutex<Option<Child>> {
    static SLOT: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub(crate) fn local_root() -> PathBuf {
    local_app_data().join("VOXLINE")
}

fn local_app_data() -> PathBuf {
    std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}


fn scripts_root() -> PathBuf {
    local_root().join("scripts")
}

/// 只允许脚本目录下的扁平 .ts/.js 文件名。
fn script_path(name: &str) -> Result<PathBuf, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || !(trimmed.ends_with(".ts") || trimmed.ends_with(".js"))
    {
        return Err("脚本名无效".into());
    }
    Ok(scripts_root().join(trimmed))
}

const SHIM: &str = r#"// VOXLINE 脚本 API（第一阶段：日志与等待；原生接口待接入）
export function log(...values) {
  console.log(...values);
}

export function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, Number(ms) || 0));
}

function notReady(name) {
  return async () => {
    throw new Error(`voxline.${name} 还没接入原生接口`);
  };
}

export const sendKeys = notReady("sendKeys");
export const sendText = notReady("sendText");
export const launchApp = notReady("launchApp");
export const foregroundTitle = notReady("foregroundTitle");
"#;

const WELCOME: &str = r#"// 脚本是 TypeScript，在页面内解释执行（不需要 import）。
// log / sleep / sendKeys / sendText / launchApp 都是全局函数。
await sleep(200);
log("hello from VOXLINE");
"#;

fn ensure_scaffold() -> std::io::Result<()> {
    let scripts = scripts_root();
    std::fs::create_dir_all(&scripts)?;
    // 让 Node 把这些 .ts 当 ES 模块，避免 MODULE_TYPELESS_PACKAGE_JSON 警告。
    let manifest = scripts.join("package.json");
    if !manifest.is_file() {
        std::fs::write(&manifest, r#"{ "type": "module", "private": true }"#)?;
    }
    let module_dir = scripts.join("node_modules").join("voxline");
    std::fs::create_dir_all(&module_dir)?;
    std::fs::write(
        module_dir.join("package.json"),
        r#"{ "name": "voxline", "version": "0.0.0", "type": "module", "main": "index.js" }"#,
    )?;
    std::fs::write(module_dir.join("index.js"), SHIM)?;
    // 示例脚本只在脚本库为空时补一份，用户删掉后不再自动生成。
    let has_script = std::fs::read_dir(&scripts)?.flatten().any(|item| {
        let name = item.file_name().to_string_lossy().to_string();
        item.path().is_file() && (name.ends_with(".ts") || name.ends_with(".js"))
    });
    // 旧布局（custom-devices/、device.json 里的 bindings、app_profiles.json）迁移到
    // devices/ + 每只设备的 profiles/。
    crate::profiles::migrate_all();
    if !has_script {
        std::fs::write(scripts.join("welcome.ts"), WELCOME)?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_list_scripts() -> Result<Vec<ScriptEntry>, String> {
    ensure_scaffold().map_err(|error| error.to_string())?;
    let mut entries = Vec::new();
    let dir = std::fs::read_dir(scripts_root()).map_err(|error| error.to_string())?;
    for item in dir.flatten() {
        let path = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        if path.is_file() && (name.ends_with(".ts") || name.ends_with(".js")) {
            entries.push(ScriptEntry { name });
        }
    }
    // .js 是 .ts 的编译产物：同名 .ts 存在时不再单独列出来，避免脚本页出现两个同名标签。
    let stems: std::collections::HashSet<String> = entries
        .iter()
        .filter(|entry| entry.name.ends_with(".ts"))
        .map(|entry| entry.name.trim_end_matches(".ts").to_string())
        .collect();
    entries.retain(|entry| {
        !entry.name.ends_with(".js") || !stems.contains(entry.name.trim_end_matches(".js"))
    });
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

#[tauri::command]
pub(crate) fn kd_read_script(name: String) -> Result<String, String> {
    let path = script_path(&name)?;
    std::fs::read_to_string(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))
}

#[tauri::command]
pub(crate) fn kd_write_script(name: String, source: String) -> Result<(), String> {
    ensure_scaffold().map_err(|error| error.to_string())?;
    let path = script_path(&name)?;
    let mut file = std::fs::File::create(&path).map_err(|error| error.to_string())?;
    file.write_all(source.as_bytes())
        .map_err(|error| error.to_string())
}

/// 保存脚本时顺带写一份转译好的 JS（前端用 sucrase 转），后台引擎跑这份。
///
/// 后台的内置 QuickJS 只认 JS，脚本本身还是 TypeScript 给人的版本；
/// 两份文件同名不同扩展名，`<脚本名>.js` 就是 `<脚本名>.ts` 的编译产物。
#[tauri::command]
pub(crate) fn kd_write_script_compiled(name: String, source: String) -> Result<(), String> {
    ensure_scaffold().map_err(|error| error.to_string())?;
    let path = script_path(&name)?;
    let mut file = std::fs::File::create(&path).map_err(|error| error.to_string())?;
    file.write_all(source.as_bytes())
        .map_err(|error| error.to_string())
}

/// 删除脚本时把编译产物一起删掉，别留下跑不起来的孤儿。
#[tauri::command]
pub(crate) fn kd_delete_script_compiled(name: String) -> Result<(), String> {
    let path = script_path(&name)?;
    if path.exists() {
        std::fs::remove_file(&path).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_app_profiles() -> serde_json::Value {
    serde_json::to_value(crate::app_profiles::list()).unwrap_or_else(|_| serde_json::json!([]))
}

#[tauri::command]
pub(crate) fn kd_save_app_profile(
    profile: serde_json::Value,
    device: Option<String>,
) -> Result<serde_json::Value, String> {
    use crate::app_profiles::AppProfile;
    let mut entry: AppProfile = serde_json::from_value(profile).map_err(|error| error.to_string())?;
    if entry.id.trim().is_empty() {
        entry.id = format!(
            "app-{:x}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_millis())
                .unwrap_or(0)
        );
    }
    if entry.name.trim().is_empty() {
        return Err("应用名不能为空".into());
    }
    if entry.process.trim().is_empty() {
        return Err("进程名不能为空".into());
    }
    crate::app_profiles::save(&entry, device.as_deref())?;
    serde_json::to_value(entry).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn kd_delete_app_profile(id: String) -> Result<(), String> {
    crate::app_profiles::delete(&id)
}

/// 某只遥控器里某个应用的专属映射（没写过就是空记录）。
#[tauri::command]
pub(crate) fn kd_app_bindings(device: String, id: String) -> Result<serde_json::Value, String> {
    if crate::app_profiles::list().iter().all(|entry| entry.id != id) {
        return Err("应用配置不存在".into());
    }
    Ok(crate::key_bindings::app_record(&device, &id)
        .unwrap_or_else(|| serde_json::json!({ "bindings": {} })))
}

/// 由系统设备名推导型号 id（前端匹配型号配置用）。
#[tauri::command]
pub(crate) fn kd_model_id(name: String) -> String {
    crate::profiles::model_id_from_name(&name)
}

/// 最近一次录制到的原始信号来自哪只系统设备：解析路径 → 系统设备名 / 型号 id。
#[tauri::command]
pub(crate) fn kd_last_signal_device() -> Option<serde_json::Value> {
    let path = crate::voice_hid::last_device_path()?;
    let lower = path.to_ascii_lowercase();
    let hid = crate::hid_collection::list().into_iter().find(|device| {
        device.path.eq_ignore_ascii_case(&path)
    });
    let address = bluetooth_address_in(&lower);
    let name = hid
        .as_ref()
        .map(|device| device.name.clone())
        .or_else(|| address.as_deref().and_then(crate::hid_collection::bluetooth_name))
        .unwrap_or_default();
    let model_id = crate::profiles::model_id_from_name(&name);
    Some(serde_json::json!({
        "path": path,
        "name": name,
        "modelId": model_id,
        "vid": hid.as_ref().map(|d| d.vid.clone()).unwrap_or_default(),
        "pid": hid.as_ref().map(|d| d.pid.clone()).unwrap_or_default(),
        "address": address.unwrap_or_default(),
    }))
}

fn bluetooth_address_in(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    for index in 0..bytes.len() {
        let start = if bytes[index] == b'_' {
            index + 1
        } else if path[index..].starts_with("dev_") {
            index + 4
        } else {
            continue;
        };
        if start + 12 <= bytes.len()
            && bytes[start..start + 12].iter().all(|b| b.is_ascii_hexdigit())
            && bytes.get(start + 12) == Some(&b'#')
        {
            return Some(path[start..start + 12].to_string());
        }
    }
    None
}

/// 首次录到信号后把设备归到型号：更新为系统设备名，目录改成型号 id。
/// 同型号目录已存在时合并（删掉占位设备，沿用已有型号的配置）。
#[tauri::command]
pub(crate) fn kd_adopt_device_model(
    device_id: String,
    system_name: String,
) -> Result<serde_json::Value, String> {
    let devices = load_custom_devices();
    let Some(index) = devices
        .iter()
        .position(|device| device.get("id").and_then(Value::as_str) == Some(device_id.as_str()))
    else {
        return Err("设备不存在".into());
    };
    let name = system_name.trim().to_string();
    if name.is_empty() {
        return Ok(serde_json::json!({ "id": device_id }));
    }
    let desired = crate::profiles::model_id_from_name(&name);
    let mut device = devices[index].clone();
    device["name"] = serde_json::json!(name);
    let root = custom_devices_root();
    if desired.is_empty() || desired == device_id {
        std::fs::write(
            device_config_path(&device_id),
            serde_json::to_string_pretty(&device).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        return Ok(serde_json::json!({ "id": device_id }));
    }
    // 同型号可能已经存在：目录名就是型号 id，或者已有设备按名字算出的型号 id 相同
    // （例如内置的 xiaomi-rc003 目录名是 key，名字算出来是 bt-xxxx）。
    let existing = devices.iter().find_map(|other| {
        let other_id = other.get("id").and_then(Value::as_str).unwrap_or_default();
        if other_id == device_id {
            return None;
        }
        let other_name = other.get("name").and_then(Value::as_str).unwrap_or_default();
        (other_id == desired || (!other_name.trim().is_empty() && crate::profiles::model_id_from_name(other_name) == desired))
            .then(|| other_id.to_string())
    });
    let target_dir = root.join(&desired);
    if target_dir.exists() || existing.is_some() {
        let _ = std::fs::remove_dir_all(root.join(&device_id));
        let merged_id = existing.unwrap_or(desired);
        return Ok(serde_json::json!({ "id": merged_id, "merged": true }));
    }
    let old_dir = root.join(&device_id);
    if std::fs::rename(&old_dir, &target_dir).is_err() {
        return Err("重命名设备目录失败".into());
    }
    if let Some(object) = device.as_object_mut() {
        object.insert("id".into(), Value::String(desired.clone()));
        if let Some(photo) = object.get("photo").and_then(Value::as_str).map(str::to_string) {
            if !photo.is_empty() && !photo.starts_with(&desired) {
                let ext = photo
                    .rsplit('.')
                    .next()
                    .map(|ext| format!(".{ext}"))
                    .unwrap_or_default();
                let new_photo = format!("{desired}{ext}");
                if target_dir.join(&photo).is_file() && !target_dir.join(&new_photo).exists() {
                    let _ = std::fs::rename(target_dir.join(&photo), target_dir.join(&new_photo));
                }
                object.insert("photo".into(), Value::String(new_photo));
            }
        }
    }
    std::fs::write(
        target_dir.join("device.json"),
        serde_json::to_string_pretty(&device).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    Ok(serde_json::json!({ "id": desired }))
}

#[tauri::command]
pub(crate) fn kd_set_app_binding(
    device: String,
    id: String,
    key: String,
    trigger: String,
    action: serde_json::Value,
) -> Result<(), String> {
    crate::app_profiles::set_binding(&device, &id, &key, &trigger, action)
}

const AUTOSTART_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const AUTOSTART_NAME: &str = "VOXLINE";

/// 当前 exe 的完整路径（开机自启要写绝对路径）。
fn current_exe() -> Result<std::path::PathBuf, String> {
    std::env::current_exe().map_err(|error| format!("取程序路径失败：{error}"))
}

/// 启动时补发一次修饰键抬起：上次异常退出（语音会话被打断等）可能
/// 把 Ctrl/Shift/Alt/Win 留在“按下”状态，表现为输入法突然只能出英文。
pub(crate) fn release_stuck_modifiers() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP};
    // 左右各一份：只抬通用 VK 有时清不掉物理键的历史状态。
    const MODIFIERS: [u8; 8] = [0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C];
    for vk in MODIFIERS {
        unsafe {
            keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
        }
    }
    eprintln!("[voxline] released modifier keys on startup");
}

/// 开机自启状态缓存：`reg query` 要起进程，约 1 秒，启动时就先算好。
static AUTOSTART_CACHE: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

/// 启动时预热缓存，设备页首屏不用等注册表查询。
pub(crate) fn warm_autostart_cache() {
    // 旧版本可能在管理员清单生效之前只写进了 Run 键。那条启动项对
    // requireAdministrator 的 exe 无法在登录时静默启动。现在主进程已经是
    // 提升权限的，如果用户开着开机自启就补建最高权限的登录任务，并清掉
    // 旧的 Run 键；以后更新、重启都继续使用这个任务。
    let wants_autostart = kd_get_app_settings()
        .get("launchAtLogin")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if wants_autostart && !task_exists() {
        if let Ok(exe) = current_exe() {
            if create_logon_task(&exe.display().to_string()) {
                let _ = std::process::Command::new("reg")
                    .args(["delete", AUTOSTART_KEY, "/v", AUTOSTART_NAME, "/f"])
                    .creation_flags(crate::platform::NO_CONSOLE)
                    .status();
            }
        }
    }
    let value = read_autostart_state();
    if let Ok(mut cache) = AUTOSTART_CACHE.lock() {
        *cache = Some(value);
    }
}

#[tauri::command]
pub(crate) fn kd_autostart_state() -> bool {
    if let Ok(cache) = AUTOSTART_CACHE.lock() {
        if let Some(value) = *cache {
            return value;
        }
    }
    let value = read_autostart_state();
    if let Ok(mut cache) = AUTOSTART_CACHE.lock() {
        *cache = Some(value);
    }
    value
}

fn read_autostart_state() -> bool {
    let Ok(exe) = current_exe() else {
        return false;
    };
    // 计划任务优先：登录时以最高权限启动，自愈（重启 HID 节点）才不会弹 UAC。
    if task_exists() {
        // 旧版本登记的任务没有 --tray：自动补上，开机后进托盘。
        migrate_logon_task();
        return true;
    }
    let output = std::process::Command::new("reg")
        .args(["query", AUTOSTART_KEY, "/v", AUTOSTART_NAME])
        .creation_flags(crate::platform::NO_CONSOLE)
        .output();
    let Ok(output) = output else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout).to_lowercase();
    let current = exe.to_string_lossy().to_lowercase();
    if text.contains(&current) {
        if !text.contains("--tray") {
            let _ = kd_set_autostart(true);
        }
        return true;
    }
    // 已经注册过、但路径是旧版本（改名 / 换安装位置）：自动改成当前 exe。
    if text.contains("voxline") || text.contains("voxline") {
        let _ = kd_set_autostart(true);
        return true;
    }
    false
}

/// 开机自启用的计划任务名。
const AUTOSTART_TASK: &str = "VOXLINE";

/// 给旧版本登记的登录任务补上 --tray（启动进托盘），尽量保留原来的 exe 路径。
fn migrate_logon_task() {
    let Ok(output) = std::process::Command::new("schtasks.exe")
        .args(["/Query", "/TN", AUTOSTART_TASK, "/XML"])
        .creation_flags(crate::platform::NO_CONSOLE)
        .output()
    else {
        return;
    };
    if !output.status.success() {
        return;
    }
    let xml = String::from_utf8_lossy(&output.stdout).to_string();
    if xml.to_lowercase().contains("--tray") {
        return;
    }
    let registered = xml
        .split("<Command>")
        .nth(1)
        .and_then(|rest| rest.split("</Command>").next())
        .map(|value| value.trim().trim_matches('"').to_string())
        .filter(|value| !value.is_empty() && std::path::Path::new(value).exists());
    let Some(target) = registered.or_else(|| current_exe().ok().map(|p| p.display().to_string())) else {
        return;
    };
    if create_logon_task(&target) {
        let _ = std::process::Command::new("reg")
            .args(["delete", AUTOSTART_KEY, "/v", AUTOSTART_NAME, "/f"])
            .creation_flags(crate::platform::NO_CONSOLE)
            .status();
        if let Ok(mut cache) = AUTOSTART_CACHE.lock() {
            *cache = Some(true);
        }
    }
}

/// 计划任务是否存在。
fn task_exists() -> bool {
    std::process::Command::new("schtasks.exe")
        .args(["/Query", "/TN", AUTOSTART_TASK])
        .creation_flags(crate::platform::NO_CONSOLE)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// 建登录计划任务（HighestAvailable：以最高权限启动，避免自愈时弹 UAC）。
/// 需要管理员权限；失败返回 false，调用方回落到 Run 键。
fn create_logon_task(exe: &str) -> bool {
    std::process::Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            AUTOSTART_TASK,
            "/TR",
            &format!("\"{exe}\" --tray"),
            "/SC",
            "ONLOGON",
            "/RL",
            "HIGHEST",
            "/F",
        ])
        .creation_flags(crate::platform::NO_CONSOLE)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn remove_logon_task() {
    let _ = std::process::Command::new("schtasks.exe")
        .args(["/Delete", "/TN", AUTOSTART_TASK, "/F"])
        .creation_flags(crate::platform::NO_CONSOLE)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[tauri::command]
pub(crate) fn kd_set_autostart(enabled: bool) -> Result<bool, String> {
    if enabled {
        let exe = current_exe()?;
        if create_logon_task(&exe.display().to_string()) {
            // 计划任务接管后清掉旧的 Run 键，避免开机启动两次。
            let _ = std::process::Command::new("reg")
                .args(["delete", AUTOSTART_KEY, "/v", AUTOSTART_NAME, "/f"])
                .creation_flags(crate::platform::NO_CONSOLE)
                .status();
            if let Ok(mut cache) = AUTOSTART_CACHE.lock() {
                *cache = Some(true);
            }
            return Ok(true);
        }
        let status = std::process::Command::new("reg")
            .args([
                "add",
                AUTOSTART_KEY,
                "/v",
                AUTOSTART_NAME,
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\" --tray", exe.display()),
                "/f",
            ])
            .creation_flags(crate::platform::NO_CONSOLE)
            .status()
            .map_err(|error| format!("写入开机自启失败：{error}"))?;
        if !status.success() {
            return Err("写入开机自启失败：reg 返回错误".into());
        }
    } else {
        remove_logon_task();
        let _ = std::process::Command::new("reg")
            .args(["delete", AUTOSTART_KEY, "/v", AUTOSTART_NAME, "/f"])
            .creation_flags(crate::platform::NO_CONSOLE)
            .status();
    }
    if let Ok(mut cache) = AUTOSTART_CACHE.lock() {
        *cache = Some(enabled);
    }
    Ok(kd_autostart_state())
}

/// 读当前修饰键是否真的处于按下状态（GetAsyncKeyState 高位）。
#[tauri::command]
pub(crate) fn kd_modifier_state() -> serde_json::Value {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let probe = |vk: i32| unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 };
    serde_json::json!({
        "ctrl": probe(0x11) || probe(0xA2) || probe(0xA3),
        "shift": probe(0x10) || probe(0xA0) || probe(0xA1),
        "alt": probe(0x12) || probe(0xA4) || probe(0xA5),
        "win": probe(0x5B) || probe(0x5C),
    })
}

/// 手动补发一次修饰键抬起：注入的组合键如果中途被打断，会留下按住的 Ctrl/Win。
#[tauri::command]
pub(crate) fn kd_release_modifiers() {
    release_stuck_modifiers();
}

/// 系统拾音用哪只麦克风（settings.json 的 system_mic）。
fn system_mic_device() -> Option<String> {
    let name = setting_text("system_mic").trim().to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// 「开始或停止系统麦克风」：只开关**音源**，不碰输入法，也不碰本地识别。
///
/// 开了之后音频发布到总线，已开启的处理模块（输入法 / 本地识别）各自取用；
/// 一个处理模块都没开时，音频只是被采集，不做任何事。
#[tauri::command]
pub(crate) fn kd_system_mic_toggle() -> serde_json::Value {
    if crate::system_mic::running() {
        crate::system_mic::stop();
        return serde_json::json!({ "running": false });
    }
    // 配置的麦克风可能已经拔掉了：回落系统默认，别让整条链路失败。
    let target = system_mic_device();
    let mut started = crate::system_mic::start(target.clone());
    if started.is_err() && target.is_some() {
        started = crate::system_mic::start(None);
    }
    serde_json::json!({ "running": started.is_ok(), "device": started.ok() })
}

/// 「开始或停止遥控器语音」：开关遥控器语音这个音源（默认开）。
///
/// 关掉后语音键不再送音频；处理模块照旧，谁开谁取。
#[tauri::command]
pub(crate) fn kd_remote_voice_toggle() -> serde_json::Value {
    let on = !crate::audio_bus::remote_source();
    crate::audio_bus::set_remote_source(on);
    crate::voice_diagnostics::voice_trace!(
        "audio_bus_remote_source",
        serde_json::json!({ "on": on })
    );
    serde_json::json!({ "running": on })
}

/// 音频总线当前状态（音源 / 处理模块各开了哪些）。
#[tauri::command]
pub(crate) fn kd_audio_bus_state() -> serde_json::Value {
    crate::audio_bus::snapshot()
}

/// 「开始或停用语音输入法」：开关**输入法**这个处理模块。
///
/// 开启时：打开虚拟声卡播放流 → 系统默认录音设备切到虚拟声卡 → 按输入法自己的语音键
/// （按住模式下一直压着）→ 总线开始把音频写进虚拟声卡。关闭时全部反向。
#[tauri::command]
pub(crate) fn kd_voice_input_toggle() -> serde_json::Value {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    static RUNNING: AtomicBool = AtomicBool::new(false);
    /// 本次开始录音时按下的键；点按模式在结束时还要再点一次来停止。
    static ACTIVE_KEYS: Mutex<Vec<u16>> = Mutex::new(Vec::new());
    static ACTIVE_HOLD: AtomicBool = AtomicBool::new(true);

    if RUNNING.swap(false, Ordering::SeqCst) {
        let hold = ACTIVE_HOLD.swap(true, Ordering::SeqCst);
        let keys = ACTIVE_KEYS
            .lock()
            .map(|mut guard| std::mem::take(&mut *guard))
            .unwrap_or_default();
        if !keys.is_empty() {
            if hold {
                // 长按模式：结束只发弹起。
                send_voice_keys(&keys, false, true);
            } else {
                // 点按模式：结束再点一次。
                click_voice_keys(&keys);
            }
        }
        crate::audio_bus::set_ime_sink(false);
        // 录音设备切回真实麦克风。
        let _ = kd_set_default_mic(String::new());
        return serde_json::json!({ "running": false });
    }
    // 音频要有地方去：先把虚拟声卡播放流打开。
    if crate::voice_audio::prepare(false).is_err() {
        return serde_json::json!({ "running": false, "error": "虚拟声卡不可用" });
    }
    // 输入法要听到虚拟声卡：系统默认录音设备切到 CABLE Output。
    let _ = kd_use_virtual_mic();
    let hold = voice_input_holds();
    let keys = voice_action_keys();
    press_voice_keys(&keys, hold);
    // 点按模式结束时只需要再点一次语音键；切换输入法的快捷键不能重复点。
    let stop_keys = if hold {
        keys
    } else {
        let voice_only = voice_input_keys();
        if voice_only.is_empty() { keys } else { voice_only }
    };
    if let Ok(mut guard) = ACTIVE_KEYS.lock() {
        *guard = stop_keys;
    }
    ACTIVE_HOLD.store(hold, Ordering::SeqCst);
    crate::audio_bus::set_ime_sink(true);
    RUNNING.store(true, Ordering::SeqCst);
    serde_json::json!({ "running": true })
}

/// 语音动作要按的组合键：切换输入法 + 输入法自己的语音键。
/// 两边都为空时用「切换输入法快捷键」兜底——微信这类输入法的语音键本身就是它，
/// 否则会出现"按了语音键什么都不发生"。
fn voice_action_keys() -> Vec<u16> {
    let mut keys = activate_ime();
    keys.extend(voice_input_keys());
    if keys.is_empty() {
        let fallback = setting_text("voice_hotkey");
        let resolved = if fallback.trim().is_empty() {
            Vec::new()
        } else {
            resolve_voice_keys(&fallback.split('+').map(str::to_string).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        crate::voice_diagnostics::voice_trace!(
            "voice_keys_fallback",
            serde_json::json!({
                "ime_mode": setting_text("ime_mode"),
                "voice_input_hotkey": setting_text("voice_input_hotkey"),
                "voice_hotkey": fallback,
                "keys": resolved,
            })
        );
        return resolved;
    }
    keys
}

/// 输入法的语音键是「按住说话」还是「点一下开关」。微信输入法是按住。
pub(crate) fn voice_input_holds() -> bool {
    kd_get_app_settings()
        .get("voice_input_hold")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
}

/// 点按一下：按下后短暂停顿再弹起（点按开关型输入法：开始点一次，结束再点一次）。
pub(crate) fn click_voice_keys(keys: &[u16]) {
    if keys.is_empty() {
        return;
    }
    send_voice_keys(keys, true, true);
    std::thread::sleep(std::time::Duration::from_millis(40));
    send_voice_keys(keys, false, true);
}

/// 开始语音：按住模式下把键压住不放，点按模式下按一下就抬。
fn press_voice_keys(keys: &[u16], hold: bool) {
    if keys.is_empty() {
        return;
    }
    if hold {
        send_voice_keys(keys, true, true);
    } else {
        click_voice_keys(keys);
    }
}

/// 录音动效：显示在主屏正中间靠下，本地模型听音时用。
#[tauri::command]
pub(crate) fn kd_recording_overlay(show: bool) -> Result<(), String> {
    crate::overlay::set_visible(show);
    Ok(())
}

/// 模型安装状态：是否已装、是否在下载、进度。
static ASR_INSTALL: std::sync::Mutex<(bool, u64, String)> =
    std::sync::Mutex::new((false, 0, String::new()));

const ASR_MODEL_URL: &str = "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main/";
const ASR_MODEL_BYTES: u64 = 239_233_841;

/// 下载离线识别模型（model.int8.onnx + tokens.txt），后台进行。
#[tauri::command]
pub(crate) fn kd_asr_install() -> Result<(), String> {
    {
        let state = ASR_INSTALL.lock().map_err(|error| error.to_string())?;
        if state.0 {
            return Ok(());
        }
    }
    let dir = crate::asr::model_dir();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    if let Ok(mut state) = ASR_INSTALL.lock() {
        *state = (true, 0, String::new());
    }
    std::thread::spawn(move || {
        let result = download_asr_model(&dir);
        if let Ok(mut state) = ASR_INSTALL.lock() {
            state.0 = false;
            if let Err(error) = &result {
                state.2 = error.clone();
            }
        }
        let _ = crate::commands::kd_trace(
            "asr_install_done".into(),
            serde_json::json!({ "ok": result.is_ok(), "error": result.err() }),
        );
    });
    Ok(())
}

fn download_asr_model(dir: &std::path::Path) -> Result<(), String> {
    let model = dir.join("model.int8.onnx");
    let tokens = dir.join("tokens.txt");
    download_file(&format!("{ASR_MODEL_URL}model.int8.onnx"), &model, ASR_MODEL_BYTES)?;
    download_file(&format!("{ASR_MODEL_URL}tokens.txt"), &tokens, 315_894)?;
    Ok(())
}

/// 卸载已下载的识别模型：停掉常驻识别、删除模型文件，并切回输入法。
#[tauri::command]
pub(crate) fn kd_asr_uninstall() -> Result<(), String> {
    {
        let state = ASR_INSTALL.lock().map_err(|error| error.to_string())?;
        if state.0 {
            return Err("正在安装，稍后再卸载".into());
        }
    }
    crate::asr::shutdown();
    let dir = crate::asr::model_dir();
    for name in ["model.int8.onnx", "tokens.txt"] {
        let path = dir.join(name);
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|error| format!("删除 {} 失败：{error}", path.display()))?;
        }
    }
    if let Ok(mut state) = ASR_INSTALL.lock() {
        *state = (false, 0, String::new());
    }
    let _ = kd_save_app_settings(serde_json::json!({ "input_source": "ime" }));
    let _ = kd_trace("asr_uninstalled".into(), serde_json::json!({}));
    Ok(())
}

/// 用系统自带的 curl.exe 下载，边下边按文件大小报进度。
fn download_file(url: &str, target: &std::path::Path, expected: u64) -> Result<(), String> {
    let temp = target.with_extension("part");
    let _ = std::fs::remove_file(&temp);
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new("curl.exe");
    command
        .args(["-L", "--fail", "--silent", "--show-error", "-o"])
        .arg(&temp)
        .arg(url);
    #[cfg(windows)]
    command.creation_flags(crate::platform::NO_CONSOLE);
    let mut child = command
        .spawn()
        .map_err(|error| format!("启动下载失败：{error}"))?;
    loop {
        if let Ok(metadata) = std::fs::metadata(&temp) {
            let written = metadata.len();
            if let Ok(mut state) = ASR_INSTALL.lock() {
                state.1 = if expected > 0 { written * 100 / expected } else { 0 };
            }
        }
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => {
                if !status.success() {
                    let _ = std::fs::remove_file(&temp);
                    return Err(format!("下载失败（curl 退出码 {:?}）", status.code()));
                }
                break;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(300)),
        }
    }
    let written = std::fs::metadata(&temp).map(|meta| meta.len()).unwrap_or(0);
    if expected > 0 && written != expected {
        return Err(format!("下载不完整：{written}/{expected}"));
    }
    std::fs::rename(&temp, target).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn kd_asr_install_status() -> serde_json::Value {
    let (installing, progress, error) = ASR_INSTALL
        .lock()
        .map(|state| (state.0, state.1, state.2.clone()))
        .unwrap_or((false, 0, String::new()));
    serde_json::json!({
        "installed": crate::asr::installed(),
        "installing": installing,
        "progress": progress,
        "error": error,
        "input_source": crate::asr::input_source(),
        "voice_default": crate::key_dispatch::voice_key_is_default(),
        "active": crate::asr::active(),
    })
}

/// 离线识别状态：模型与 sidecar 是否就位。/// 离线识别状态：模型与 sidecar 是否就位。
#[tauri::command]
pub(crate) fn kd_asr_status() -> serde_json::Value {
    let dir = crate::asr::model_dir();
    let model = dir.join("model.int8.onnx").is_file() && dir.join("tokens.txt").is_file();
    let sidecar = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("voxline-asr.exe")))
        .map(|path| path.is_file())
        .unwrap_or(false);
    serde_json::json!({ "model": model, "sidecar": sidecar, "enabled": crate::asr::enabled() })
}

#[tauri::command]
pub(crate) fn kd_mic_inputs() -> serde_json::Value {
    serde_json::json!({
        "default": crate::audio_defaults::default_input_name(),
        "items": crate::audio_defaults::inputs(),
    })
}

/// 把默认录音设备切到虚拟声卡（CABLE Output），或切回真实麦克风。
/// `target` 为空表示「切回真实麦克风」：优先用之前记下的那个，否则用第一个非虚拟设备。
#[tauri::command]
pub(crate) fn kd_set_default_mic(target: String) -> Result<String, String> {
    let devices = crate::audio_defaults::inputs();
    if devices.is_empty() {
        return Err("没有可用的录音设备".into());
    }
    let is_virtual = |name: &str| name.to_ascii_lowercase().contains("cable output");

    if target.trim().is_empty() {
        let previous = setting_text("voice_previous_mic");
        let restored = devices
            .iter()
            .find(|item| item.name == previous && !is_virtual(&item.name))
            .or_else(|| devices.iter().find(|item| !is_virtual(&item.name)))
            .ok_or("没有找到真实麦克风")?;
        crate::audio_defaults::set_default_input(&restored.id)?;
        crate::voice_diagnostics::voice_trace!("default_mic_set",
            serde_json::json!({"target": restored.name, "now": crate::audio_defaults::default_input_name()}));
        return Ok(restored.name.clone());
    }

    let device = devices
        .iter()
        .find(|item| item.name == target)
        .ok_or_else(|| format!("没有找到录音设备：{target}"))?;
    // 切走之前记下当前的真实麦克风，方便一键切回
    if let Some(current) = crate::audio_defaults::default_input_name() {
        if !is_virtual(&current) {
            kd_save_app_settings(serde_json::json!({ "voice_previous_mic": current }))?;
        }
    }
    crate::audio_defaults::set_default_input(&device.id)?;
    crate::voice_diagnostics::voice_trace!("default_mic_set",
        serde_json::json!({"target": device.name, "now": crate::audio_defaults::default_input_name()}));
    Ok(device.name.clone())
}

/// 当前系统默认录音设备是不是已经是虚拟声卡（CABLE Output）。
pub(crate) fn default_input_is_virtual() -> bool {
    crate::audio_defaults::default_input_name()
        .map(|name| name.to_ascii_lowercase().contains("cable output"))
        .unwrap_or(false)
}

/// 把默认录音设备切到 CABLE Output（动作「虚拟麦克风为系统录音设置」用）。
#[tauri::command]
pub(crate) fn kd_use_virtual_mic() -> Result<String, String> {
    let devices = crate::audio_defaults::inputs();
    let cable = devices
        .into_iter()
        .find(|item| item.name.to_ascii_lowercase().contains("cable output"))
        .ok_or("本机没有 CABLE Output（VB-CABLE 未安装）")?;
    kd_set_default_mic(cable.name)
}

#[tauri::command]
pub(crate) fn kd_audio_endpoints() -> serde_json::Value {
    let (_both, render, capture) = crate::voice_audio::cable_endpoints();
    let (installed, active) = crate::voice_audio::virtual_cable_state();
    serde_json::json!({
        "installed": installed,
        "active": active,
        "render": render,
        "capture": capture,
    })
}

#[tauri::command]
pub(crate) fn kd_output_devices() -> serde_json::Value {
    serde_json::json!(crate::voice_audio::output_devices())
}

/// 安装器选择的默认界面语言。只读取并消费一次；应用内已有用户手动选择时前端会忽略它。
#[tauri::command]
pub(crate) fn kd_take_installer_language() -> Option<String> {
    let path = local_root().join("installer-language.txt");
    let raw = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    match raw.trim().to_ascii_lowercase().as_str() {
        "en" => Some("en".into()),
        "zh" => Some("zh".into()),
        _ => None,
    }
}

/// 在卸载表里找匹配关键字的程序，返回名字和卸载命令。
/// Windows 的「应用和功能」没有带参数的搜索接口，直接定位卸载程序更省事。
#[tauri::command]
pub(crate) fn kd_audio_install_cable() -> Result<(), String> {
    const URL: &str =
        "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip";
    let dir = local_root().join("cache").join("vbcable");
    std::fs::create_dir_all(&dir).map_err(|error| format!("创建下载目录失败：{error}"))?;
    let zip_path = dir.join("VBCABLE_Driver_Pack46.zip");
    let status = Command::new("curl.exe")
        .args([
            "-L",
            "--fail",
            "--silent",
            "--show-error",
            "--max-time",
            "180",
            "-o",
        ])
        .arg(&zip_path)
        .arg(URL)
        .creation_flags(crate::platform::NO_CONSOLE)
        .status()
        .map_err(|error| format!("启动下载失败：{error}"))?;
    if !status.success() {
        return Err(format!("下载 VB-CABLE 失败（curl 退出码 {:?}）", status.code()));
    }

    let file = std::fs::File::open(&zip_path).map_err(|error| error.to_string())?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| format!("安装包无效：{error}"))?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
        let Some(relative) = entry.enclosed_name() else {
            continue;
        };
        let target = dir.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&target).map_err(|error| error.to_string())?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut output = std::fs::File::create(&target).map_err(|error| error.to_string())?;
        std::io::copy(&mut entry, &mut output).map_err(|error| error.to_string())?;
    }

    let setup = dir.join("VBCABLE_Setup_x64.exe");
    if !setup.is_file() {
        return Err("安装包里没有找到 VBCABLE_Setup_x64.exe".into());
    }
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let verb: Vec<u16> = "runas\0".encode_utf16().collect();
        let program: Vec<u16> = setup
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let workdir: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                program.as_ptr(),
                std::ptr::null(),
                workdir.as_ptr(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize <= 32 {
            return Err("启动 VB-CABLE 安装程序失败".into());
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_find_uninstaller(keyword: String) -> serde_json::Value {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_SZ,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn read_string(key: HKEY, name: &str) -> Option<String> {
        let name = wide(name);
        let mut kind = 0u32;
        let mut size = 0u32;
        if RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) != 0
            || kind != REG_SZ
            || size == 0
        {
            return None;
        }
        let mut buffer = vec![0u8; size as usize + 2];
        if RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), &mut kind, buffer.as_mut_ptr(), &mut size) != 0 {
            return None;
        }
        let units: Vec<u16> = buffer
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|unit| *unit != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    let needle = keyword.to_lowercase();
    let roots = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ];
    for (root, path) in roots {
        let path = wide(path);
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut key) != 0 {
                continue;
            }
            let mut index = 0u32;
            loop {
                let mut buffer = [0u16; 256];
                let mut length = buffer.len() as u32;
                if RegEnumKeyExW(
                    key,
                    index,
                    buffer.as_mut_ptr(),
                    &mut length,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ) != 0
                {
                    break;
                }
                index += 1;
                let child = String::from_utf16_lossy(&buffer[..length as usize]);
                let mut child_key: HKEY = std::ptr::null_mut();
                let child_path = wide(&child);
                if RegOpenKeyExW(key, child_path.as_ptr(), 0, KEY_READ, &mut child_key) != 0 {
                    continue;
                }
                let name = read_string(child_key, "DisplayName");
                let command = read_string(child_key, "UninstallString");
                RegCloseKey(child_key);
                if let (Some(name), Some(command)) = (name, command) {
                    let lowered = name.to_lowercase();
                    if lowered.contains(&needle) && !needle.is_empty() {
                        RegCloseKey(key);
                        return serde_json::json!({ "name": name, "command": command });
                    }
                }
            }
            RegCloseKey(key);
        }
    }
    serde_json::json!({ "name": null, "command": null })
}

/// 以管理员身份启动卸载程序（会弹 UAC）。
#[tauri::command]
pub(crate) fn kd_run_uninstaller(command: String) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
    let verb: Vec<u16> = "runas".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let result = ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
        if (result as isize) <= 32 {
            return Err("启动卸载程序失败".into());
        }
    }
    Ok(())
}

/// 打开 Windows 的「应用和功能」，让用户自己卸载 VB-CABLE 之类的组件。
#[tauri::command]
pub(crate) fn kd_open_uninstall_settings() -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = "ms-settings:appsfeatures";
    let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
    Ok(())
}

/// 打开 Windows 的麦克风隐私设置页。
#[tauri::command]
pub(crate) fn kd_open_mic_privacy() -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = "ms-settings:privacy-microphone";
    let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
    Ok(())
}

/// 在系统默认浏览器中打开仓库里的预设下载地址。
/// 只允许本项目的 GitHub presets 目录，避免前端传入任意 URL。
#[tauri::command]
pub(crate) fn kd_open_preset_url(url: String) -> Result<(), String> {
    const PREFIX: &str = "https://github.com/hxynet/VOXLINE/raw/main/presets/";
    let url = url.trim();
    if !url.starts_with(PREFIX) || url[PREFIX.len()..].contains("..") {
        return Err("不支持的预设下载地址".into());
    }
    crate::platform::launch(url)
}

#[tauri::command]
pub(crate) fn kd_input_devices() -> serde_json::Value {
    serde_json::json!(crate::system_mic::input_devices())
}

#[tauri::command]
pub(crate) fn kd_system_mic_state() -> serde_json::Value {
    serde_json::json!({ "running": crate::system_mic::running() })
}

#[tauri::command]
pub(crate) fn kd_running_apps() -> serde_json::Value {
    serde_json::to_value(crate::app_icons::running_apps()).unwrap_or_else(|_| serde_json::json!([]))
}

#[tauri::command]
pub(crate) fn kd_app_icon(path: String) -> Option<String> {
    crate::app_icons::app_icon(&path)
}

/// 动作链路日志：前端每一步都往这里写一行，卡住时能看出停在哪一步。
#[tauri::command]
pub(crate) fn kd_trace(event: String, data: serde_json::Value) -> Result<(), String> {
    use std::io::Write;
    let dir = std::env::temp_dir().join("VOXLIN");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("action-trace-{}.jsonl", std::process::id()));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0);
    let line = serde_json::json!({ "ts": now, "event": event, "data": data });
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    writeln!(file, "{line}").map_err(|error| error.to_string())
}

/// 事件日志按设备分文件：每只遥控器一个 jsonl，互不干扰。
fn event_log_path(device_id: &str) -> std::path::PathBuf {
    let safe: String = device_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    std::env::temp_dir()
        .join("VOXLIN")
        .join(format!("event-log-{safe}.jsonl"))
}

/// 追加一条事件。只追加不阻塞，失败静默——日志坏了不该拖垮按键链路。
pub(crate) fn log_event(device_id: &str, event: &str, data: serde_json::Value) {
    use std::io::Write;
    let dir = std::env::temp_dir().join("VOXLIN");
    let _ = std::fs::create_dir_all(&dir);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0);
    let line = serde_json::json!({ "ts": now, "event": event, "data": data });
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(event_log_path(device_id))
    {
        let _ = writeln!(file, "{line}");
    }
}

#[tauri::command]
pub(crate) fn kd_read_event_log(device: String, limit: Option<u32>) -> serde_json::Value {
    let limit = limit.unwrap_or(200).clamp(1, 2000) as usize;
    let Ok(text) = std::fs::read_to_string(event_log_path(&device)) else {
        return serde_json::json!([]);
    };
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(limit);
    let entries: Vec<serde_json::Value> = lines[start..]
        .iter()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    serde_json::json!(entries)
}

#[tauri::command]
pub(crate) fn kd_clear_event_log(device: String) -> Result<(), String> {
    std::fs::write(event_log_path(&device), "").map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn kd_foreground_process() -> Option<String> {
    crate::app_profiles::foreground_process()
}

#[tauri::command]
pub(crate) fn kd_set_dispatch_muted(muted: bool) -> Result<(), String> {
    crate::key_dispatch::DISPATCH_MUTED.store(muted, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_delete_script(name: String) -> Result<(), String> {
    let path = script_path(&name)?;
    if !path.is_file() {
        return Err(format!("脚本 {name} 不存在"));
    }
    std::fs::remove_file(&path).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn kd_rename_script(old_name: String, new_name: String) -> Result<(), String> {
    ensure_scaffold().map_err(|error| error.to_string())?;
    let from = script_path(&old_name)?;
    let to = script_path(&new_name)?;
    if !from.is_file() {
        return Err(format!("脚本 {old_name} 不存在"));
    }
    if to.exists() {
        return Err(format!("脚本 {new_name} 已存在"));
    }
    std::fs::rename(&from, &to).map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn kd_run_script(name: String) -> Result<RunResult, String> {
    ensure_scaffold().map_err(|error| error.to_string())?;
    let path = script_path(&name)?;
    if !path.is_file() {
        return Err("脚本不存在".into());
    }
    let root = scripts_root();
    let mut command = Command::new("node");
    command
        .creation_flags(crate::platform::NO_CONSOLE)
        .arg(&path)
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1");

    let child = command
        .spawn()
        .map_err(|error| format!("启动 Node 失败（没装 Node 或不在 PATH）：{error}"))?;
    {
        *child_slot().lock().unwrap() = Some(child);
    }

    let waiting = tauri::async_runtime::spawn_blocking(|| {
        // 停止按钮会先 take 走子进程，这里就返回“已停止”。
        let taken = child_slot().lock().unwrap().take();
        match taken {
            Some(child) => child.wait_with_output().map_err(|error| error.to_string()),
            None => Err("脚本已被停止".to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?;

    match waiting {
        Ok(result) => Ok(RunResult {
            code: result.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&result.stdout).to_string(),
            stderr: String::from_utf8_lossy(&result.stderr).to_string(),
        }),
        Err(message) => Err(message),
    }
}

#[tauri::command]
pub(crate) fn kd_stop_script() -> Result<(), String> {
    let taken = child_slot().lock().unwrap().take();
    if let Some(mut child) = taken {
        let _ = child.kill();
        let _ = child.wait();
    }
    Ok(())
}

fn settings_path() -> PathBuf {
    local_root().join("settings.json")
}

/// 读取按键绑定：每只遥控器一个文件（`key-bindings/<设备 id>.json`），
/// 这里组装成前端熟悉的 `remote_settings.records` 结构。
#[tauri::command]
pub(crate) fn read_bindings() -> Result<Value, String> {
    Ok(crate::key_bindings::document())
}

// ── 原生输入：脚本调用的 sendKeys / sendText / launchApp ──────────────

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
};

fn key_vk(token: &str) -> Option<u16> {
    let lower = token.trim().to_lowercase();
    Some(match lower.as_str() {
        "ctrl" | "control" | "lctrl" => 0x11,
        "shift" | "lshift" => 0x10,
        "alt" | "lalt" => 0x12,
        "win" | "lwin" | "meta" => 0x5B,
        "enter" | "return" => 0x0D,
        "esc" | "escape" => 0x1B,
        "tab" => 0x09,
        "space" => 0x20,
        "backspace" | "back" => 0x08,
        "delete" | "del" => 0x2E,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        _ => {
            if lower.len() == 1 {
                let ch = lower.chars().next().unwrap();
                if ch.is_ascii_alphabetic() {
                    return Some(ch.to_ascii_uppercase() as u16);
                }
                if ch.is_ascii_digit() {
                    return Some(ch as u16);
                }
                return None;
            }
            if let Some(rest) = lower.strip_prefix('f') {
                if let Ok(number) = rest.parse::<u16>() {
                    if (1..=24).contains(&number) {
                        return Some(0x6F + number);
                    }
                }
            }
            return None;
        }
    })
}

fn key_event(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[tauri::command]
pub(crate) fn kd_send_keys(keys: Vec<String>) -> Result<(), String> {
    let mut codes = Vec::new();
    for token in &keys {
        match key_vk(token) {
            Some(code) => codes.push(code),
            None => return Err(format!("不认识的按键：{token}")),
        }
    }
    if codes.is_empty() {
        return Err("没有要发送的按键".into());
    }
    let mut events = Vec::new();
    for code in &codes {
        events.push(key_event(*code, false));
    }
    for code in codes.iter().rev() {
        events.push(key_event(*code, true));
    }
    let sent = unsafe {
        SendInput(
            events.len() as u32,
            events.as_ptr() as *const INPUT,
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent as usize != events.len() {
        return Err("SendInput 失败".into());
    }
    Ok(())
}
/// 退格删除已经注入的字符：流式识别后半段改口时，把之前先打上去的部分撤掉。
pub(crate) fn send_backspaces(count: usize) {
    if count == 0 {
        return;
    }
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    const VK_BACK: u16 = 0x08;
    let mut events = Vec::with_capacity(count * 2);
    for _ in 0..count {
        events.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_BACK,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
        events.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_BACK,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    unsafe {
        SendInput(
            events.len() as u32,
            events.as_ptr() as *const INPUT,
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

#[tauri::command]
pub(crate) fn kd_send_text(text: String) -> Result<(), String> {
    crate::platform::send_text(&text)
}

/// 只按下或只松开指定组合键（用于按住式语音热键）。
#[tauri::command]
pub(crate) fn kd_key_event(keys: Vec<String>, down: bool) -> Result<(), String> {
    let keys = resolve_voice_keys(&keys)?;
    send_voice_keys(&keys, down, false);
    Ok(())
}

pub(crate) fn resolve_voice_keys(keys: &[String]) -> Result<Vec<u16>, String> {
    fn vk(token: &str) -> Option<u16> {
        let t = token.trim().to_lowercase();
        Some(match t.as_str() {
            "ctrl" | "lctrl" | "control" => 0x11,
            "rctrl" => 0xA3,
            "shift" | "lshift" => 0x10,
            "alt" | "lalt" => 0x12,
            "win" | "lwin" | "meta" => 0x5B,
            "space" => 0x20,
            "enter" | "return" => 0x0D,
            "esc" | "escape" => 0x1B,
            "tab" => 0x09,
            "backspace" => 0x08,
            "delete" | "del" => 0x2E,
            "insert" | "ins" => 0x2D,
            "up" => 0x26,
            "down" => 0x28,
            "left" => 0x25,
            "right" => 0x27,
            "home" => 0x24,
            "end" => 0x23,
            "pageup" | "prior" => 0x21,
            "pagedown" | "next" => 0x22,
            other if other.len() >= 2
                && other.len() <= 3
                && other.starts_with('f')
                && other[1..].chars().all(|c| c.is_ascii_digit()) =>
            {
                let index: u16 = other[1..].parse().ok()?;
                if !(1..=24).contains(&index) {
                    return None;
                }
                0x6F + index
            }
            other if other.len() == 1 => {
                let ch = other.chars().next()?;
                let scan = unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::VkKeyScanW(ch as u16)
                };
                if scan == -1 {
                    return None;
                }
                (scan & 0xFF) as u16
            }
            _ => return None,
        })
    }
    if keys.is_empty() {
        return Err("没有可发送的键".into());
    }
    let mut resolved = Vec::with_capacity(keys.len());
    for token in keys {
        let code = vk(token).ok_or_else(|| format!("不支持的语音快捷键：{token}"))?;
        if resolved.contains(&code) {
            return Err(format!("语音快捷键有重复的键：{token}"));
        }
        resolved.push(code);
    }
    Ok(resolved)
}

fn voice_key_flags(code: u16, down: bool) -> u32 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP};
    let extended =
        matches!(code, 0x21..=0x28 | 0x2d | 0x2e | 0x5b..=0x5d | 0x6f | 0x90 | 0xa3 | 0xa5);
    (if extended { KEYEVENTF_EXTENDEDKEY } else { 0 }) | (if down { 0 } else { KEYEVENTF_KEYUP })
}

/// 单键发送：动作分发用，和语音链路共用同一套 flags 规则。
pub(crate) fn send_virtual_key(code: u16, down: bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, MapVirtualKeyW};
    let scan = unsafe { MapVirtualKeyW(code.into(), 0) as u8 };
    let flags = voice_key_flags(code, down);
    unsafe {
        keybd_event(code as u8, scan, flags, 0);
    }
}

pub(crate) fn send_voice_keys(keys: &[u16], down: bool, trace_edges: bool) {
    if keys.is_empty() {
        return;
    }
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, MapVirtualKeyW};
    #[cfg(target_pointer_width = "64")]
    const VOICE_MARKER: usize = 0x524D494300000001;
    #[cfg(target_pointer_width = "32")]
    const VOICE_MARKER: usize = 0x524D0001;
    for index in 0..keys.len() {
        let code = keys[if down { index } else { keys.len() - 1 - index }];
        // VOXLINE supplies a virtual key and scan byte, without KEYEVENTF_SCANCODE.
        let scan = unsafe { MapVirtualKeyW(code.into(), 0) as u8 };
        let flags = voice_key_flags(code, down);
        let native_trace = |phase| {
            if trace_edges {
                crate::voice_diagnostics::voice_trace!(
                    "voice_native_edge",
                    serde_json::json!({
                        "phase": phase, "down": down, "vk": code, "scan_code": scan,
                        "flags": flags, "marker": format!("{VOICE_MARKER:#x}"), "backend": "keybd_event",
                    })
                );
            }
        };
        native_trace("requested");
        unsafe {
            keybd_event(code as u8, scan, flags, VOICE_MARKER);
        }
        native_trace("native_call_returned");
    }
}

#[cfg(test)]
mod voice_key_tests {
    use super::*;

    #[test]
    fn wetype_chord_uses_virtual_key_edges() {
        let keys = resolve_voice_keys(&["ctrl".into(), "win".into()]).unwrap();
        assert_eq!(keys, [0x11, 0x5b]);
        assert_eq!(
            keys.iter()
                .map(|&key| voice_key_flags(key, true))
                .collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(
            keys.iter()
                .rev()
                .map(|&key| voice_key_flags(key, false))
                .collect::<Vec<_>>(),
            [3, 2]
        );
        assert!(resolve_voice_keys(&["ctrl".into(), "unsupported".into()]).is_err());
    }
}

/// 按下语音键 / 系统拾音键时切输入法。
/// 配置里选了具体输入法就用 TSF 系统接口切，返回空表示不需要注入按键；
/// 否则返回要注入的快捷键（用户没配置时也是空）。
pub(crate) fn activate_ime() -> Vec<u16> {
    // 关掉语音输入法时，整条输入法链路都不参与。
    if kd_get_app_settings()
        .get("ime_enabled")
        .and_then(serde_json::Value::as_bool)
        == Some(false)
    {
        return Vec::new();
    }
    // 「无须切换输入法」：什么都不发，输入法自己会在语音快捷键按下时切过去。
    if setting_text("ime_mode") == "none" {
        return Vec::new();
    }
    if setting_text("ime_mode") == "profile" {
        let profile = setting_text("ime_profile");
        if !profile.trim().is_empty() {
            match crate::ime::switch_to(&profile) {
                Ok(()) => {
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    return Vec::new();
                }
                Err(error) => eprintln!("[voxline] ime switch failed: {error}"),
            }
        }
    }
    let configured = setting_text("voice_hotkey");
    if configured.trim().is_empty() {
        return Vec::new();
    }
    resolve_voice_keys(&configured.split('+').map(str::to_string).collect::<Vec<_>>())
        .unwrap_or_default()
}

/// 输入法自带的语音输入快捷键（如搜狗的语音快捷键）：切完输入法后按它。
/// 单独一项配置，和「切换输入法」解耦。
pub(crate) fn voice_input_keys() -> Vec<u16> {
    let configured = setting_text("voice_input_hotkey");
    if configured.trim().is_empty() {
        return Vec::new();
    }
    resolve_voice_keys(&configured.split('+').map(str::to_string).collect::<Vec<_>>())
        .unwrap_or_default()
}

/// 读一个字符串设置（不存在时返回空）。
pub(crate) fn setting_text(key: &str) -> String {
    kd_get_app_settings()
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[tauri::command]
pub(crate) fn kd_launch_app(target: String) -> Result<(), String> {
    let result = crate::platform::launch(&target);
    if result.is_ok() {
        // 打开应用后把它的第一个文本框聚焦，可以直接说话/打字。
        crate::uia::focus_first_text_box_after_launch(&target);
    }
    result
}

/// 自绘标题栏拖动的兜底：前端在 mousedown 时调用。
///
/// 正常情况下拖动由 `windows_app.rs` 里 WebView 子窗口的钩子在按下那一刻接管，这里只是
/// 钩子没挂上时的后备。两边走同一个 `begin_drag`：把鼠标捕获到主窗口自己拖，
/// 不进系统的移动循环（原因见 `begin_drag` 的说明）。
#[tauri::command]
pub(crate) fn kd_start_drag(window: tauri::WebviewWindow) -> Result<(), String> {
    let hwnd = window.hwnd().map_err(|error| error.to_string())?.0 as *mut core::ffi::c_void;
    unsafe { crate::windows_app::begin_drag(hwnd) };
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_open_simulator(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;

    if let Some(existing) = app.get_webview_window("simulator") {
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }
    tauri::WebviewWindowBuilder::new(
        &app,
        "simulator",
        tauri::WebviewUrl::App("index.html?sim=1".into()),
    )
    .title("遥控器")
    .inner_size(280.0, 820.0)
    .decorations(false)
    .transparent(true)
    .resizable(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .shadow(false)
    .build()
    .map(|_| ())
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn kd_close_simulator(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    if let Some(window) = app.get_webview_window("simulator") {
        window.close().map_err(|error| error.to_string())?;
    }
    Ok(())
}

// ── 环境检测：虚拟声卡 / 输入法 / 语音插件 ───────────────────────────

/// 读取已安装程序列表。用 PowerShell 输出 UTF-8，避免 reg 的中文乱码。
fn installed_display_names() -> Vec<String> {
    let script = concat!(
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8; ",
        "$paths=@('HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',",
        "'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',",
        "'HKLM:\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'); ",
        "Get-ItemProperty $paths -ErrorAction SilentlyContinue | ",
        "ForEach-Object { $_.DisplayName } | Where-Object { $_ } | ConvertTo-Json -Compress"
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(crate::platform::NO_CONSOLE)
        .output();
    let Ok(result) = output else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&result.stdout).to_string();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| item.as_str().map(|value| value.to_string()))
            .collect(),
        Ok(Value::String(single)) => vec![single],
        _ => Vec::new(),
    }
}

#[tauri::command]
pub(crate) fn kd_check_environment() -> Value {
    // 服务名在不同安装方式下不一样，直接看音频端点更可靠。
    let (has_render, render_name, capture_name) = crate::voice::cable_endpoints();
    let service_registered = ["VBAudioVACWDM", "VBAudioVACMME", "VBAudioVAC"]
        .iter()
        .any(|name| {
            std::process::Command::new("reg")
                .args([
                    "query",
                    &format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{name}"),
                ])
                .creation_flags(crate::platform::NO_CONSOLE)
                .output()
                .map(|result| result.status.success())
                .unwrap_or(false)
        });
    let virtual_audio = has_render || service_registered;

    let names: Vec<String> = installed_display_names()
        .into_iter()
        .map(|name| name.to_lowercase())
        .collect();
    let has = |needle: &str| {
        let needle = needle.to_lowercase();
        names.iter().any(|name| name.contains(&needle))
    };

    serde_json::json!({
        "virtual_audio": virtual_audio,
        "virtual_audio_render": render_name,
        "virtual_audio_capture": capture_name,
        "wetype": has("微信输入法") || has("wetype") || has("微信键盘"),
        "doubao": has("豆包") || has("Doubao"),
        "chatterfly": has("Chatterfly"),
        "vokie": has("Vokie"),
    })
}

// ── 按键映射写回 key_bindings.json ───────────────────────────────────

fn bindings_path() -> PathBuf {
    local_root().join("key_bindings.json")
}

/// 给 HidHide 开关找要隐藏的 HID 集合实例：按 VID/PID 找，BLE(HOGP) 和经典蓝牙都认。
#[tauri::command]
pub(crate) fn kd_hidhide_instance(vid: String, pid: String) -> Option<String> {
    let vid = vid.trim().to_ascii_lowercase();
    let pid = pid.trim().to_ascii_lowercase();
    if vid.is_empty() || pid.is_empty() {
        return None;
    }
    let targets = shield_targets(&vid, &pid);
    if let Some(first) = targets.first() {
        return Some(first.clone());
    }
    crate::hid_collection::instances(&vid, &pid).into_iter().next()
}

/// HidHide 到底要不要用：按设备实际的蓝牙传输类型判断，不写死型号。
#[tauri::command]
pub(crate) fn kd_hidhide_needed() -> serde_json::Value {
    let device = kd_get_app_settings()
        .get("hid_device")
        .cloned()
        .unwrap_or(Value::Null);
    let vid = device.get("vid").and_then(Value::as_str).unwrap_or_default();
    let pid = device.get("pid").and_then(Value::as_str).unwrap_or_default();
    let transport = crate::hid_collection::transport(vid, pid);
    serde_json::json!({
        "transport": transport.unwrap_or("unknown"),
        // 经典蓝牙会额外产生系统按键（音量等），需要 HidHide；BLE 走 HOGP，钩子够用。
        "needed": match transport { Some("classic") => Value::Bool(true), Some(_) => Value::Bool(false), None => Value::Null },
        "vid": vid,
        "pid": pid,
    })
}

#[tauri::command]
pub(crate) fn kd_install_hidhide() -> Result<String, String> {
    let dir = std::env::temp_dir().join("VOXLINE");
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;

    // 先问 GitHub API 要最新 release 里 x64 安装包的直链。
    let api = "https://api.github.com/repos/nefarius/HidHide/releases/latest";
    let listing = std::process::Command::new("curl.exe")
        .args(["-L", "--fail", "--silent", "--show-error", "-H", "Accept: application/vnd.github+json", api])
        .creation_flags(crate::platform::NO_CONSOLE)
        .output()
        .map_err(|error| format!("调用 curl 失败：{error}"))?;
    if !listing.status.success() {
        return Err("读取 HidHide 发布信息失败（网络或代理问题）".into());
    }
    let text = String::from_utf8_lossy(&listing.stdout);
    let url = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| value.get("assets").and_then(Value::as_array).cloned())
        .and_then(|assets| {
            assets.iter().find_map(|asset| {
                let name = asset.get("name").and_then(Value::as_str).unwrap_or("");
                let lower = name.to_ascii_lowercase();
                if lower.contains("x64") && (lower.ends_with(".exe") || lower.ends_with(".msi")) {
                    asset
                        .get("browser_download_url")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                } else {
                    None
                }
            })
        })
        .ok_or_else(|| "没有找到 x64 安装包".to_string())?;

    let file_name = url.rsplit('/').next().unwrap_or("HidHide_x64.exe").to_string();
    let target = dir.join(&file_name);
    let status = std::process::Command::new("curl.exe")
        .args(["-L", "--fail", "--silent", "--show-error", "-o"])
        .arg(&target)
        .arg(&url)
        .creation_flags(crate::platform::NO_CONSOLE)
        .status()
        .map_err(|error| format!("下载失败：{error}"))?;
    if !status.success() {
        return Err("下载安装包失败".into());
    }

    // 启动安装程序：ShellExecute 会触发 UAC，让系统去提权。
    let target_text = target.display().to_string();
    crate::platform::launch(&target_text).map_err(|error| format!("启动安装程序失败：{error}"))?;
    Ok(target_text)
}

#[tauri::command]
pub(crate) fn kd_clear_binding(device: String, key: String, trigger: String) -> Result<(), String> {
    let device = device.trim().to_string();
    if device.is_empty() {
        return Err("缺少设备 id".into());
    }
    let Some(mut record) = crate::key_bindings::record(&device).filter(Value::is_object) else {
        return Ok(());
    };
    let Some(root) = record.as_object_mut() else {
        return Ok(());
    };
    if trigger == "single_click" {
        if let Some(bindings) = root.get_mut("bindings").and_then(Value::as_object_mut) {
            bindings.remove(&key);
        }
    } else if let Some(secondary) = root.get_mut("secondary_bindings").and_then(Value::as_object_mut) {
        if let Some(group) = secondary.get_mut(&trigger).and_then(Value::as_object_mut) {
            group.remove(&key);
            if group.is_empty() {
                secondary.remove(&trigger);
            }
        }
    }
    crate::key_bindings::write_record(&device, &record)
}

#[tauri::command]
pub(crate) fn kd_set_binding(
    app: tauri::AppHandle,
    device: String,
    key: String,
    trigger: String,
    action: Value,
) -> Result<(), String> {
    let device = device.trim().to_string();
    if device.is_empty() {
        return Err("缺少设备 id".into());
    }
    let mut record = crate::key_bindings::record(&device)
        .filter(Value::is_object)
        .unwrap_or_else(|| serde_json::json!({ "bindings": {} }));
    let binding = record
        .as_object_mut()
        .ok_or_else(|| "record 结构无效".to_string())?;

    if trigger == "single_click" {
        let bindings = binding
            .entry("bindings".to_string())
            .or_insert_with(|| serde_json::json!({}));
        bindings
            .as_object_mut()
            .ok_or_else(|| "bindings 结构无效".to_string())?
            .insert(key, action);
    } else {
        // 读的时候是按手势分组：secondary_bindings[gesture][key]
        let secondary = binding
            .entry("secondary_bindings".to_string())
            .or_insert_with(|| serde_json::json!({}));
        let secondary_object = secondary
            .as_object_mut()
            .ok_or_else(|| "secondary_bindings 结构无效".to_string())?;
        let entry = secondary_object
            .entry(trigger.clone())
            .or_insert_with(|| serde_json::json!({}));
        entry
            .as_object_mut()
            .ok_or_else(|| "secondary_bindings 条目结构无效".to_string())?
            .insert(key, action);
    }

    crate::key_bindings::write_record(&device, &record)?;
    // 改的正是当前分发的那只设备：内存里的动作表立刻刷新。
    if crate::key_dispatch::current_device_id().as_deref() == Some(device.as_str()) {
        crate::key_dispatch::reload(record);
    }
    // 当前接管的 HID 设备重新装配一次：它的记录刚改过，上面的固定路径刷不到。
    refresh_dispatch(&app);
    Ok(())
}

// ── 应用设置：settings.json 合并读写 ────────────────────────────────

#[tauri::command]
pub(crate) fn kd_ime_list() -> Vec<crate::ime::ImeInfo> {
    crate::ime::list()
}

#[tauri::command]
pub(crate) fn kd_ime_current() -> Option<String> {
    crate::ime::current()
}

#[tauri::command]
pub(crate) fn kd_ime_switch(id: String) -> Result<(), String> {
    crate::ime::switch_to(&id)
}

#[tauri::command]
pub(crate) fn kd_get_app_settings() -> Value {
    let Ok(text) = std::fs::read_to_string(settings_path()) else {
        return serde_json::json!({});
    };
    serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({}))
}

#[tauri::command]
pub(crate) fn kd_save_app_settings(patch: Value) -> Result<(), String> {
    let mut document = kd_get_app_settings();
    let Some(target) = document.as_object_mut() else {
        return Err("settings.json 结构无效".into());
    };
    if let Some(source) = patch.as_object() {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    std::fs::create_dir_all(local_root()).map_err(|error| error.to_string())?;
    std::fs::write(
        settings_path(),
        serde_json::to_string_pretty(&document).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

// ── 配置备份 / 恢复（zip） ──────────────────────────────────────────

/// 备份范围：设置、按键（全局 + 应用级）、宏、脚本、自定义遥控器（含图片与热点）。
/// 模型下载、备份快照和脚本依赖不纳入。
fn backup_allowed(name: &str) -> bool {
    if matches!(
        name,
        "settings.json" | "key_bindings.json" | "app_profiles.json"
    ) {
        return true;
    }
    if name.starts_with("devices/") || name.starts_with("custom-devices/") {
        return name.ends_with(".json") || name.ends_with(".png")
            || name.ends_with(".jpg") || name.ends_with(".jpeg")
            || name.ends_with(".webp") || name.ends_with(".svg");
    }
    // 每只遥控器一份按键绑定。
    if name.starts_with("key-bindings/") {
        return name.ends_with(".json");
    }
    if name.starts_with("scripts/") {
        return !name.starts_with("scripts/node_modules/")
            && (name.ends_with(".ts") || name.ends_with(".js"));
    }
    false
}

fn backup_members() -> Vec<(String, PathBuf)> {
    let root = local_root();
    let mut members = Vec::new();
    let mut pending = vec![root.clone()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(relative) = path.strip_prefix(&root) else {
                continue;
            };
            let name = relative.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                // 模型有几百 MB，脚本依赖能自动生成，都不进备份。
                if name != "models" && name != "scripts/node_modules" {
                    pending.push(path);
                }
                continue;
            }
            if name.ends_with(".bak") || name.contains(".bak-") || name.ends_with(".part") {
                continue;
            }
            if backup_allowed(&name) {
                members.push((name, path));
            }
        }
    }
    members.sort_by(|left, right| left.0.cmp(&right.0));
    members
}

#[tauri::command]
pub(crate) fn kd_backup_config(destination: String) -> Result<String, String> {
    use std::io::Write;
    let path = PathBuf::from(destination);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let file = std::fs::File::create(&path).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, source) in backup_members() {
        let data = std::fs::read(&source).map_err(|error| error.to_string())?;
        zip.start_file(name, options)
            .map_err(|error| error.to_string())?;
        zip.write_all(&data).map_err(|error| error.to_string())?;
    }
    zip.finish().map_err(|error| error.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
pub(crate) fn kd_restore_config(source: String) -> Result<usize, String> {
    let path = PathBuf::from(source);
    let file = std::fs::File::open(&path).map_err(|error| error.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let root = local_root();
    let mut restored = 0;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
        let Some(name) = entry
            .enclosed_name()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
        else {
            continue;
        };
        if !backup_allowed(&name) {
            continue;
        }
        let target = root.join(&name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut data).map_err(|error| error.to_string())?;
        std::fs::write(&target, data).map_err(|error| error.to_string())?;
        restored += 1;
    }
    // 旧备份里可能还是 custom-devices/ 或带 custom- 前缀的目录/图片名：恢复后立刻迁移成新布局。
    crate::profiles::migrate_all_forced();
    Ok(restored)
}

// ── 自定义遥控器：一只设备一个文件夹 ────────────────────────────────
// custom-devices/<id>/device.json + 同目录的图片；配置里只记图片文件名。

fn custom_devices_root() -> PathBuf {
    local_root().join("devices")
}

fn legacy_devices_path() -> PathBuf {
    local_root().join("custom-devices.json")
}

fn valid_device_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub(crate) fn device_dir(id: &str) -> PathBuf {
    custom_devices_root().join(id)
}

pub(crate) fn device_config_path(id: &str) -> PathBuf {
    device_dir(id).join("device.json")
}

fn device_photo_path(id: &str, file: &str) -> PathBuf {
    device_dir(id).join(file)
}

/// 把一份设备记录写进它自己的文件夹；图片只记文件名。
pub(crate) fn write_device_folder(device: &Value, adopt_photo: bool) -> Result<(), String> {
    let id = device
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "设备缺少 id".to_string())?;
    if !valid_device_id(id) {
        return Err("设备 id 非法".into());
    }
    let dir = device_dir(id);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    if adopt_photo {
        if let Some(file) = device.get("photo").and_then(Value::as_str) {
            if !file.is_empty() {
                // 旧布局把图片直接放在 custom-devices/ 下，迁移时搬进设备目录。
                let legacy = custom_devices_root().join(file);
                let target = dir.join(file);
                if legacy.is_file() && !target.exists() {
                    let _ = std::fs::rename(&legacy, &target);
                }
            }
        }
    }
    let mut record = device.clone();
    if let Some(object) = record.as_object_mut() {
        object.remove("photo_data");
    }
    let text = serde_json::to_string_pretty(&record).map_err(|error| error.to_string())?;
    let path = device_config_path(id);
    if path.exists() {
        let _ = std::fs::copy(&path, device_dir(id).join("device.previous.json"));
    }
    let temporary = device_dir(id).join("device.json.tmp");
    std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, &path).map_err(|error| error.to_string())
}

/// 旧版本把全部设备塞在一个 json 里；第一次运行时拆成文件夹。
fn migrate_legacy_devices() {
    let root = custom_devices_root();
    // 旧布局把图片直接放在 custom-devices/ 下，所以不能拿目录是否存在来判断；
    // 只有真的存在设备子目录才认为已经迁移过。
    let already = std::fs::read_dir(&root)
        .map(|entries| {
            entries.flatten().any(|entry| {
                entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false)
                    && entry.path().join("device.json").is_file()
            })
        })
        .unwrap_or(false);
    if already {
        return;
    }
    let Ok(text) = std::fs::read_to_string(legacy_devices_path()) else {
        return;
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let Some(devices) = document.get("devices").and_then(Value::as_array) else {
        return;
    };
    std::fs::create_dir_all(&root).ok();
    let mut migrated = true;
    for device in devices {
        if write_device_folder(device, true).is_err() {
            migrated = false;
        }
    }
    // 只有全部写成功才把旧文件改名，避免半途失败后重复迁移。
    if migrated {
        let _ = std::fs::rename(
            legacy_devices_path(),
            local_root().join("custom-devices.migrated.json"),
        );
        crate::profiles::migrate_all_forced();
    }
}

pub(crate) fn load_custom_devices() -> Vec<Value> {
    migrate_legacy_devices();
    let Ok(entries) = std::fs::read_dir(custom_devices_root()) else {
        return Vec::new();
    };
    let mut found: Vec<(String, Value)> = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        let Some(id) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(device_config_path(&id)) else {
            continue;
        };
        let Ok(mut device) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if device.get("id").and_then(Value::as_str) != Some(id.as_str()) {
            device["id"] = Value::String(id.clone());
        }
        found.push((id, device));
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    found.into_iter().map(|(_, device)| device).collect()
}

pub(crate) fn save_custom_devices(devices: &[Value]) -> Result<(), String> {
    std::fs::create_dir_all(custom_devices_root()).map_err(|error| error.to_string())?;
    let mut keep = std::collections::HashSet::new();
    for device in devices {
        let id = device
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "设备缺少 id".to_string())?;
        keep.insert(id.to_string());
        write_device_folder(device, false)?;
    }
    if let Ok(entries) = std::fs::read_dir(custom_devices_root()) {
        for entry in entries.flatten() {
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            if let Some(id) = entry.file_name().to_str() {
                if !keep.contains(id) {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_list_custom_devices() -> Vec<Value> {
    load_custom_devices()
}

#[tauri::command]
pub(crate) fn kd_add_custom_device(name: String, photo: String) -> Result<Value, String> {
    let source = PathBuf::from(&photo);
    if !source.is_file() {
        return Err("图片文件不存在".into());
    }
    let suffix = source
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !matches!(suffix.as_str(), "png" | "jpg" | "jpeg") {
        return Err("只支持 PNG / JPG".into());
    }
    // 设备 id 就是随机十六进制串（全是自定义设备，不再加 custom- 前缀）。
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut id = format!("{:08x}", now & 0xffff_ffff);
    let mut salt = 1u64;
    while custom_devices_root().join(&id).exists() {
        id = format!("{:08x}", now.wrapping_add(salt) & 0xffff_ffff);
        salt += 1;
    }
    std::fs::create_dir_all(device_dir(&id)).map_err(|error| error.to_string())?;
    let file_name = format!("{id}.{suffix}");
    std::fs::copy(&source, device_photo_path(&id, &file_name))
        .map_err(|error| error.to_string())?;
    let device = serde_json::json!({
        "id": id,
        "name": name.trim(),
        "photo": file_name,
        "buttons": [],
    });
    let mut devices = load_custom_devices();
    devices.push(device.clone());
    save_custom_devices(&devices)?;
    Ok(device)
}

#[tauri::command]
pub(crate) fn kd_delete_custom_device(id: String) -> Result<(), String> {
    let devices: Vec<Value> = load_custom_devices()
        .into_iter()
        .filter(|device| device.get("id").and_then(Value::as_str) != Some(id.as_str()))
        .collect();
    save_custom_devices(&devices)
}

/// 把本地图片路径读成 data URL（添加设备对话框里的预览用）。
#[tauri::command]
pub(crate) fn kd_image_data_url(path: String) -> Result<String, String> {
    use base64::Engine;
    let source = PathBuf::from(&path);
    let bytes = std::fs::read(&source).map_err(|error| error.to_string())?;
    let ext = source
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        _ => "application/octet-stream",
    };
    Ok(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

#[tauri::command]
pub(crate) fn kd_device_photo(id: String) -> Result<String, String> {
    use base64::Engine;
    let device = load_custom_devices()
        .into_iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .ok_or_else(|| "设备不存在".to_string())?;
    let file = device
        .get("photo")
        .and_then(Value::as_str)
        .ok_or_else(|| "设备没有照片".to_string())?;
    let path = device_photo_path(&id, file);
    let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
    let mime = if file.ends_with(".png") {
        "png"
    } else {
        "jpeg"
    };
    Ok(format!(
        "data:image/{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

#[tauri::command]
pub(crate) fn kd_set_custom_device_buttons(
    app: tauri::AppHandle,
    id: String,
    buttons: Vec<Value>,
) -> Result<(), String> {
    let mut devices = load_custom_devices();
    let mut found = false;
    let mut renames: Vec<(String, String)> = Vec::new();
    for device in devices.iter_mut() {
        if device.get("id").and_then(Value::as_str) != Some(id.as_str()) {
            continue;
        }
        // 重新录制会让按钮的 key 名跟着信号变（hid-<usage>）：旧键名下的绑定一起搬过去。
        let old_buttons = device
            .get("buttons")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for (index, button) in buttons.iter().enumerate() {
            let button_id = button.get("id").and_then(Value::as_str).unwrap_or_default();
            let old = old_buttons
                .iter()
                .find(|item| {
                    !button_id.is_empty()
                        && item.get("id").and_then(Value::as_str) == Some(button_id)
                })
                .or_else(|| old_buttons.get(index));
            let Some(old) = old else { continue };
            let old_key = old.get("key").and_then(Value::as_str).unwrap_or_default();
            let new_key = button.get("key").and_then(Value::as_str).unwrap_or_default();
            if !old_key.is_empty() && !new_key.is_empty() && old_key != new_key {
                renames.push((old_key.to_string(), new_key.to_string()));
            }
        }
        device["buttons"] = Value::Array(buttons);
        found = true;
        break;
    }
    if !found {
        return Err("设备不存在".into());
    }
    save_custom_devices(&devices)?;
    if !renames.is_empty() {
        crate::profiles::rename_button_bindings(&id, &renames);
    }
    // 录完信号保存了按钮：内存里 usage → 键名的映射要跟着刷新，否则得重连一次才生效。
    refresh_dispatch(&app);
    refresh_active_dispatch(&app);
    Ok(())
}

/// 按设备按钮表生成 usage / VK → 键名的分发映射。
fn dispatch_map_for_device(device: Option<&Value>) -> Vec<(u16, String)> {
    let mut map = Vec::new();
    let Some(device) = device else {
        return map;
    };
    for button in device
        .get("buttons")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let usage = button.get("usage").and_then(Value::as_u64).unwrap_or(0);
        let key = button
            .get("key")
            .and_then(Value::as_str)
            .or_else(|| button.get("id").and_then(Value::as_str));
        let signal = button
            .get("signal")
            .and_then(Value::as_str)
            .unwrap_or("auto");
        if let (Some(key), true) = (key, (1..=0xffff).contains(&usage)) {
            if signal != "atvv" {
                map.push((usage as u16, key.to_string()));
                // 档案里存的是 HID usage，键盘事件给的是 VK，两种都要能命中。
                if let Some(vk) = hid_usage_to_vk(usage as u16) {
                    if vk != usage as u16 {
                        map.push((vk, key.to_string()));
                    }
                }
            }
        }
    }
    map
}

/// 这只设备自己的绑定记录（没有就是 Null，不借用别的设备）。
fn dispatch_bindings_for_device(device_id: &str) -> Value {
    read_bindings()
        .ok()
        .and_then(|document| {
            let records = document
                .pointer("/remote_settings/records")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            records.get(device_id).cloned()
        })
        .unwrap_or(Value::Null)
}

/// 设备档案 / 绑定改完后刷新当前正在分发的设备（BLE 语音链路连接期间也立即生效）。
pub(crate) fn refresh_active_dispatch(app: &tauri::AppHandle) {
    let Some(device_id) = crate::key_dispatch::current_device_id() else {
        return;
    };
    let Some(device) = load_custom_devices()
        .into_iter()
        .find(|device| device.get("id").and_then(Value::as_str) == Some(device_id.as_str()))
    else {
        return;
    };
    let map = dispatch_map_for_device(Some(&device));
    let bindings = dispatch_bindings_for_device(&device_id);
    crate::key_dispatch::configure(app.clone(), device_id, map, bindings);
}

/// 设备档案改完后重新装配分发（当前接管的 HID 设备）。
pub(crate) fn refresh_dispatch(app: &tauri::AppHandle) {
    let settings = kd_get_app_settings();
    let Some(device) = settings.get("hid_device") else {
        return;
    };
    let vid = device.get("vid").and_then(Value::as_str).unwrap_or_default();
    let pid = device.get("pid").and_then(Value::as_str).unwrap_or_default();
    if vid.is_empty() || pid.is_empty() {
        return;
    }
    let name = device.get("name").and_then(Value::as_str).unwrap_or_default();
    configure_hid_dispatch(app, vid, pid, name);
}

/// 按蓝牙地址找设备档案；没绑定过就用 ATVV 档案，不套用别的型号布局。
pub(crate) fn device_input_for_address(
    address: &str,
    name: Option<&str>,
) -> Result<crate::device_input::Input, String> {
    let wanted = address.trim().to_ascii_lowercase();
    let wanted_model = name.map(crate::profiles::model_id_from_name).unwrap_or_default();
    let wanted_name = name.unwrap_or("").trim().to_lowercase();
    for device in load_custom_devices() {
        let Ok(input) = crate::device_input::Input::from_device(&device) else {
            continue;
        };
        let id = device.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        let device_name = device.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        // 配置按型号共享：按系统设备名算出的型号 id 匹配；旧档案里残留的地址也兼容。
        let by_model = !wanted_model.is_empty()
            && (id == wanted_model
                || crate::profiles::model_id_from_name(&device_name) == wanted_model
                || (!wanted_name.is_empty() && device_name.trim().to_lowercase() == wanted_name));
        let by_address = !wanted.is_empty() && !input.address.is_empty() && input.address == wanted;
        if by_model || by_address {
            let mut input = input;
            // 档案按型号共享后不再保存 input.address，但 tap 过滤组件要靠连接的实际地址才能挂上：
            // 这里用当前连上的蓝牙地址补上，否则 taps_reports() 为 false，整条 usage 上报链路（音量键、
            // 返回键这类 Windows 不翻译成 VK 的键）都不会启动。
            if !wanted.is_empty() {
                input.address = wanted.clone();
            }
            if let Some(mode) = crate::device_input::voice_mode_from_hotspots(&device) {
                input.voice_mode = mode;
            }
            return Ok(input);
        }
    }
    Ok(crate::device_input::Input::atvv_only())
}

/// 读取设备档案里的输入参数；没填过就返回小米默认值。
#[tauri::command]
pub(crate) fn kd_device_input(id: String) -> Result<Value, String> {
    let device = load_custom_devices()
        .into_iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .ok_or_else(|| "设备不存在".to_string())?;
    Ok(crate::device_input::Input::from_device(&device)?.to_json())
}

/// 写回输入参数。先整份校验，任何一项不合法都拒绝，不做静默修正。
#[tauri::command]
pub(crate) fn kd_set_device_input(id: String, input: Value) -> Result<Value, String> {
    let parsed = crate::device_input::Input::parse(&input)?;
    let canonical = parsed.to_json();
    let mut devices = load_custom_devices();
    let mut found = false;
    for device in devices.iter_mut() {
        if device.get("id").and_then(Value::as_str) != Some(id.as_str()) {
            continue;
        }
        device["input"] = canonical.clone();
        found = true;
        break;
    }
    if !found {
        return Err("设备不存在".into());
    }
    save_custom_devices(&devices)?;
    Ok(canonical)
}

/// HID usage → Windows 虚拟键：键盘页和消费者控制页里系统会翻译的那些。
pub(crate) fn hid_usage_to_vk(usage: u16) -> Option<u16> {
    Some(match usage {
        0x28 => 0x0D,
        0x29 => 0x1B,
        0x2A => 0x08,
        0x2B => 0x09,
        0x2C => 0x20,
        0x4F => 0x27,
        0x50 => 0x25,
        0x51 => 0x28,
        0x52 => 0x26,
        0x65 => 0x5D,
        // 遥控器语音键在键盘页是 0x3E，Windows 把它翻译成 F5。
        0x3E => 0x74,
        0x80 => 0xAF,
        0x81 => 0xAE,
        0x6F => 0xB3,
        // RC003 的返回键虽然落在键盘页 usage 0xF1，Windows 实际给出浏览器返回。
        0xF1 => 0xA6,
        // 消费者控制页（0x0C）：音量、播放这类系统会直接处理的键。
        0xE2 => 0xAD,
        0xE9 => 0xAF,
        0xEA => 0xAE,
        0x224 => 0xA6,
        0x223 => 0xAC,
        0xCD => 0xB3,
        0xB5 => 0xB0,
        0xB6 => 0xB1,
        0xB7 => 0xB2,
        _ => return None,
    })
}

#[cfg(test)]
mod signal_mapping_tests {
    use super::{hid_usage_to_vk, is_system_record_vk};

    #[test]
    fn remote_back_and_volume_translations_are_mapped_both_ways() {
        // RC003 Back / Volume Up / Volume Down raw usages ↔ Windows VKs.
        assert_eq!(hid_usage_to_vk(0x00f1), Some(0xa6));
        assert_eq!(hid_usage_to_vk(0x0080), Some(0xaf));
        assert_eq!(hid_usage_to_vk(0x0081), Some(0xae));
        // Consumer controls: Mute, Volume and AC Back.
        assert_eq!(hid_usage_to_vk(0x00e2), Some(0xad));
        assert_eq!(hid_usage_to_vk(0x00e9), Some(0xaf));
        assert_eq!(hid_usage_to_vk(0x00ea), Some(0xae));
        assert_eq!(hid_usage_to_vk(0x0224), Some(0xa6));
        assert_eq!(hid_usage_to_vk(0x0041), None);
    }

    #[test]
    fn hook_observer_covers_back_and_media_keys_only() {
        for vk in [0x08, 0xa6, 0xad, 0xae, 0xaf, 0xb3] {
            assert!(is_system_record_vk(vk), "0x{vk:02x} should be observed");
        }
        for vk in [0x41, 0x09, 0xa5, 0xb4] {
            assert!(!is_system_record_vk(vk), "0x{vk:02x} should not be observed");
        }
    }

}

/// 选择器里可以选的 HID 设备（经典蓝牙键盘类遥控器不在 BLE 配对列表里）。
#[tauri::command]
pub(crate) fn kd_hid_devices() -> serde_json::Value {
    if hidhide_enabled() {
        if let Ok(guard) = SHIELD_TARGET.lock() {
            if let Some((vid, pid)) = guard.as_ref() {
                hide_matching_instances(vid, pid);
            }
        }
    }
    serde_json::json!(crate::hid_collection::list())
}

/// 直接使用一只系统 HID 设备：不建立 GATT，只把它的按键交给分发器。
#[tauri::command]
pub(crate) fn kd_hid_connect(
    app: tauri::AppHandle,
    vid: String,
    pid: String,
    name: String,
) -> Result<(), String> {
    let vid = vid.to_ascii_lowercase();
    let pid = pid.to_ascii_lowercase();
    if vid.is_empty() || pid.is_empty() {
        return Err("缺少设备的 VID/PID".into());
    }
    crate::voice::shutdown();
    // 接管 HID 设备后不再走 BLE 待命。
    crate::voice::stop_standby();
    // 设备档案里没写硬件 VID/PID 时按名字补上，否则按键映射是空的。
    adopt_hardware(&vid, &pid, &name);
    crate::voice_hid::set_dispatch_target("", &vid, &pid);
    configure_hid_dispatch(&app, &vid, &pid, &name);
    // 按键拦截默认就开：钩子吞掉这只设备自己的按键（我们能直读到的集合）。
    crate::key_shield::arm(&vid, &pid, profile_vks(&vid, &pid));
    // HidHide 不再自动启用：它对「系统仍收到按键」无效（内核那条链路拦不到），
    // 反而会在我们直读之前把集合藏起来，导致读不到报告、动作不触发。
    // 需要时只能在设备页手动开启（kd_hidhide_* 命令）。
    crate::hid_collection::start(String::new(), vid.clone(), pid.clone());
    crate::voice::set_hid_status(&app, &name);
    let _ = crate::commands::kd_save_app_settings(serde_json::json!({
        "hid_device": { "name": name, "vid": vid, "pid": pid }
    }));
    Ok(())
}

/// HID 接管状态：当前选中的 HID 设备，以及直读链路是否真的连着它。
#[tauri::command]
pub(crate) fn kd_hid_status() -> serde_json::Value {
    let device = kd_get_app_settings()
        .get("hid_device")
        .cloned()
        .unwrap_or(Value::Null);
    let vid = device.get("vid").and_then(Value::as_str).unwrap_or_default();
    let pid = device.get("pid").and_then(Value::as_str).unwrap_or_default();
    // 配对状态看设备节点（DEV_），不看 HID 服务节点：刚重配的设备 HID 档还没起来，
    // 用 HID 节点判断会误报「未配对」。
    let address = crate::hid_collection::device_address(vid, pid)
        .or_else(|| crate::hid_collection::service_address(vid, pid));
    serde_json::json!({
        "device": if device.is_null() { Value::Null } else { device },
        "connected": crate::hid_collection::connected(),
        "paired": address.is_some(),
        "address": address,
    })
}

/// 主动请求系统连接选中的经典蓝牙 HID 设备：打开 HID 服务会触发一次连接尝试。
#[tauri::command]
pub(crate) fn kd_hid_reconnect() -> Result<(), String> {
    let device = kd_get_app_settings()
        .get("hid_device")
        .cloned()
        .unwrap_or(Value::Null);
    let vid = device.get("vid").and_then(Value::as_str).unwrap_or_default();
    let pid = device.get("pid").and_then(Value::as_str).unwrap_or_default();
    if vid.is_empty() || pid.is_empty() {
        return Err("没有选中的 HID 设备".into());
    }
    // 系统已经起了 HID 接口就别碰蓝牙服务：我们的直读刚被踢开时去重置服务只会把设备弄断，
    // 更糟的是 DISABLE 会把配对注销掉（踩过）。
    if !crate::hid_collection::instances(&vid, &pid).is_empty() {
        return Ok(());
    }
    let address = crate::hid_collection::service_address(vid, pid).ok_or("设备没有配对")?;
    let result = crate::hid_collection::request_connect(&address);
    crate::voice_diagnostics::voice_trace!(
        "hid_reconnect",
        serde_json::json!({
            "address": address,
            "ok": result.is_ok(),
            "detail": match &result {
                Ok(state) => state.clone(),
                Err(detail) => detail.clone(),
            },
        })
    );
    result.map(|_| ())
}

/// 停止侦听是总开关：按键拦截钩子、HID 直读、分发目标和 HidHide 隐藏全部摘掉。
fn stop_interception() {
    crate::key_shield::disarm();
    crate::hid_collection::stop();
    crate::voice_hid::clear_dispatch_target();
    stop_hidhide_cloak();
}

/// 把 HidHide 这一层关掉（如果正开着）：取消隐藏、关 cloak，设置里记为关闭。
fn stop_hidhide_cloak() {
    let target = SHIELD_TARGET.lock().ok().and_then(|guard| guard.clone());
    let has_hidden = HIDDEN_INSTANCES
        .lock()
        .map(|hidden| !hidden.is_empty())
        .unwrap_or(false);
    if !hidhide_enabled() && target.is_none() && !has_hidden {
        return;
    }
    if hidhide_cli().is_some() {
        let mut targets: Vec<String> = HIDDEN_INSTANCES
            .lock()
            .map(|hidden| hidden.clone())
            .unwrap_or_default();
        if let Some((vid, pid)) = &target {
            for item in crate::hid_collection::instances(vid, pid) {
                if !targets.iter().any(|known| known.eq_ignore_ascii_case(&item)) {
                    targets.push(item);
                }
            }
        }
        for instance in &targets {
            let _ = run_hidhide(&["--dev-unhide", instance]);
        }
        let _ = run_hidhide(&["--cloak-off"]);
        if let Some((vid, pid)) = &target {
            unhide_all_nodes(vid, pid);
        }
    }
    SHIELD_WATCHER.store(false, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut guard) = SHIELD_TARGET.lock() {
        *guard = None;
    }
    if let Ok(mut hidden) = HIDDEN_INSTANCES.lock() {
        hidden.clear();
    }
    let _ = kd_save_app_settings(serde_json::json!({ "hidhide_enabled": false }));
}

/// 停止 HID 直读（保留选中的设备）；停止侦听是总开关，按键拦截一并停掉。
#[tauri::command]
pub(crate) fn kd_hid_stop() {
    stop_interception();
}

/// 停止侦听的总开关（BLE 遥控器点「停止」时也会调）：按键拦截、HID 直读、HidHide 隐藏全停。
#[tauri::command]
pub(crate) fn kd_stop_listening() {
    stop_interception();
    // 语音待命也停：不再自动重连。
    crate::voice::stop_standby();
}

/// 取消接管 HID 设备：改用 BLE 遥控器时先把这一头断掉。
#[tauri::command]
pub(crate) fn kd_hid_disconnect() {
    stop_interception();
    let _ = kd_save_app_settings(serde_json::json!({ "hid_device": Value::Null }));
}

/// 启动时恢复上次接管的 HID 设备：只连它，不回退到别的设备。
pub(crate) fn restore_hid_device(app: &tauri::AppHandle) {
    let settings = kd_get_app_settings();
    // 用户上次关了「按键侦听」（或关了「启动时自动运行服务」）：保持停止状态。
    if settings.get("autoStartService") == Some(&Value::Bool(false))
        || settings.get("keyListening") == Some(&Value::Bool(false))
    {
        return;
    }
    let Some(device) = settings.get("hid_device") else {
        return;
    };
    if device.is_null() {
        return;
    }
    let vid = device
        .get("vid")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let pid = device
        .get("pid")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if vid.is_empty() || pid.is_empty() {
        return;
    }
    let name = device.get("name").and_then(Value::as_str).unwrap_or_default();
    crate::voice_hid::set_dispatch_target("", &vid, &pid);
    configure_hid_dispatch(app, &vid, &pid, name);
    // 按键拦截默认就开。
    crate::key_shield::arm(&vid, &pid, profile_vks(&vid, &pid));
    crate::hid_collection::start(String::new(), vid, pid);
}

/// 前端动作组合里调用：开关本地模型识别。
#[tauri::command]
pub(crate) fn kd_local_asr_toggle() -> serde_json::Value {
    let running = crate::audio_bus::asr_sink();
    if running {
        crate::audio_bus::set_asr_sink(false);
        crate::overlay::set_visible(false);
        crate::asr::capture_finish_remote();
    } else {
        // 只开处理模块：音源（系统麦克风 / 遥控器语音）谁开着就吃谁的音频。
        crate::audio_bus::set_asr_sink(true);
        crate::asr::capture_start_remote();
        crate::overlay::set_visible(true);
    }
    serde_json::json!({ "running": !running })
}


/// 当前要屏蔽的设备（vid, pid）；设备唤醒后新出现的 HID 子实例要补藏。
static SHIELD_TARGET: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);
/// 已经交给 HidHide 隐藏的实例路径：重连后实例 ID 会变，新出现的要补藏。
static HIDDEN_INSTANCES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// 上一次看到的设备节点：只在变化时记日志，用来确认集合节点到底有没有出现。
static LAST_INSTANCES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static SHIELD_WATCHER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 清掉不该藏的节点：历史上误藏的父服务节点、键盘/鼠标类集合。
fn unhide_unshieldable_nodes(vid: &str, pid: &str) {
    let Ok(list) = run_hidhide(&["--dev-list"]) else {
        return;
    };
    let present = crate::hid_collection::instances_with_class(vid, pid);
    for line in list.lines() {
        let Some(rest) = line.trim().strip_prefix("--dev-hide") else {
            continue;
        };
        let instance = rest.trim().trim_matches('"');
        if instance.is_empty() || !crate::hid_collection::ids_match(instance, vid, pid) {
            continue;
        }
        let is_collection = instance.to_ascii_uppercase().starts_with("HID\\");
        // 不在场的集合先留着（出现后守护线程会按安装类重新判断），在场的按安装类判断。
        let keep = is_collection
            && present
                .iter()
                .find(|(id, _)| id.eq_ignore_ascii_case(instance))
                .map(|(_, class)| class.eq_ignore_ascii_case("HIDClass"))
                .unwrap_or(true);
        if keep {
            continue;
        }
        let _ = run_hidhide(&["--dev-unhide", instance]);
        crate::voice_diagnostics::voice_trace!(
            "hidhide_unhidden",
            serde_json::json!({ "instance": instance })
        );
    }
}

/// 要交给 HidHide 隐藏的设备节点：只藏 HIDClass 的集合节点。
///
/// - 父服务节点（`BTHENUM\…`）不能藏：藏了 hidclass 自己打不开它，蓝牙 HID 连接直接失败
///   （系统日志 HidBth 报「超出范围或不响应」，集合节点根本不出现）。
/// - 键盘/鼠标类集合也不藏：HidHide 本来就拦不住系统，藏了反而可能把我们自己也挡在外面
///   （实测打开键盘集合报「拒绝访问」）。
fn shield_targets(vid: &str, pid: &str) -> Vec<String> {
    crate::hid_collection::instances_with_class(vid, pid)
        .into_iter()
        .filter(|(instance, class)| {
            instance.to_ascii_uppercase().starts_with("HID\\")
                && class.eq_ignore_ascii_case("HIDClass")
        })
        .map(|(instance, _)| instance)
        .collect()
}

/// 把同 VID/PID 的现有集合全部加入隐藏列表（可重复调用），返回这次新藏的实例。
///
/// HidHide 按设备实例路径隐藏，而经典蓝牙遥控器每次重连的实例 ID 都会变，
/// 所以要按 VID/PID 现查现藏。
pub(crate) fn hide_matching_instances(vid: &str, pid: &str) -> Vec<String> {
    let mut fresh: Vec<String> = Vec::new();
    if hidhide_cli().is_none() {
        return fresh;
    }
    let present = crate::hid_collection::instances(vid, pid);
    // 集合节点出现/消失都要记：设备没唤醒、驱动没起来都能从这里看出来。
    if let Ok(mut last) = LAST_INSTANCES.lock() {
        if *last != present {
            *last = present.clone();
            crate::voice_diagnostics::voice_trace!(
                "hid_instances",
                serde_json::json!({ "vid": vid, "pid": pid, "present": present })
            );
        }
    }
    let known = HIDDEN_INSTANCES
        .lock()
        .map(|hidden| hidden.clone())
        .unwrap_or_default();
    // 正在直读的集合绝不能隐藏：HidHide 一隐藏，我们握着的句柄立刻失效（1167 断线）。
    let in_use = crate::hid_collection::open_instances();
    for instance in shield_targets(vid, pid) {
        if in_use.iter().any(|item| item.eq_ignore_ascii_case(&instance)) {
            continue;
        }
        if !known.iter().any(|item| item.eq_ignore_ascii_case(&instance)) {
            fresh.push(instance);
        }
    }
    if fresh.is_empty() {
        return fresh;
    }
    let exe = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let mut args: Vec<String> = Vec::new();
    if !exe.is_empty() {
        args.push("--app-reg".into());
        args.push(exe);
    }
    for instance in &fresh {
        args.push("--dev-hide".into());
        args.push(instance.clone());
    }
    let refs: Vec<&str> = args.iter().map(|item| item.as_str()).collect();
    let _ = run_hidhide(&refs);
    let _ = run_hidhide(&["--cloak-on"]);
    if let Ok(mut hidden) = HIDDEN_INSTANCES.lock() {
        for instance in &fresh {
            if !hidden.iter().any(|item| item.eq_ignore_ascii_case(instance)) {
                hidden.push(instance.clone());
            }
        }
    }
    crate::voice_diagnostics::voice_trace!(
        "hidhide_hidden",
        serde_json::json!({ "vid": vid, "pid": pid, "instances": fresh })
    );
    fresh
}

/// 设备唤醒后 HID 集合会以新的实例 ID 重新出现：后台轮询补藏。
///
/// 轮询要密一点：集合出现到被藏起来之间的按键会漏进系统。
fn spawn_shield_watcher() {
    use std::sync::atomic::Ordering;
    if SHIELD_WATCHER.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("voxline-hid-shield".into())
        .spawn(|| {
            while SHIELD_WATCHER.load(Ordering::SeqCst) {
                let target = SHIELD_TARGET.lock().ok().and_then(|guard| guard.clone());
                if let Some((vid, pid)) = target {
                    hide_matching_instances(&vid, &pid);
                }
                for _ in 0..5 {
                    if !SHIELD_WATCHER.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        })
        .ok();
}

/// 设备档案里这只设备会产生的虚拟键（钩子据此判断哪些键值得等边沿）。
fn profile_vks(vid: &str, pid: &str) -> Vec<u16> {
    let mut vks = Vec::new();
    for device in load_custom_devices() {
        let hardware = device.get("input").and_then(|input| input.get("hardware"));
        let same = |field: &str, wanted: &str| {
            hardware
                .and_then(|value| value.get(field))
                .and_then(Value::as_str)
                .map(|value| value.eq_ignore_ascii_case(wanted))
                .unwrap_or(false)
        };
        if !(same("vid", vid) && same("pid", pid)) {
            continue;
        }
        for button in device
            .get("buttons")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let usage = button.get("usage").and_then(Value::as_u64).unwrap_or(0);
            if let Some(vk) = hid_usage_to_vk(usage as u16) {
                vks.push(vk);
            }
            // 录制来源是 VK 的按键（如 AB Shutter3 的回车键）usage 本身就是虚拟键，
            // hid_usage_to_vk 认不出它，这里直接进候选集，否则钩子永远拦不到。
            if (1..=0xff).contains(&usage) {
                vks.push(usage as u16);
            }
        }
    }
    vks
}

/// HidHide 命令行位置（通用 HID 隐藏驱动，按设备隐藏，不认型号）。
fn hidhide_cli() -> Option<std::path::PathBuf> {
    // ProgramFiles 不一定在进程环境里（某些启动方式会丢），按名字找不到就退回标准安装盘。
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    for var in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(value) = std::env::var(var) {
            if !value.is_empty() {
                roots.push(std::path::PathBuf::from(value));
            }
        }
    }
    for fallback in [r"C:\Program Files", r"C:\Program Files (x86)"] {
        let path = std::path::PathBuf::from(fallback);
        if !roots.contains(&path) {
            roots.push(path);
        }
    }
    // 不同安装方式路径不一样：带 x64 子目录、带 e.U.、或不带。
    for root in &roots {
        for relative in [
            ["Nefarius Software Solutions", "HidHide", "x64", "HidHideCLI.exe"].as_slice(),
            ["Nefarius Software Solutions", "HidHide", "HidHideCLI.exe"].as_slice(),
            ["Nefarius Software Solutions e.U", "HidHide", "x64", "HidHideCLI.exe"].as_slice(),
            ["Nefarius Software Solutions e.U", "HidHide", "HidHideCLI.exe"].as_slice(),
        ] {
            let mut path = root.clone();
            for part in relative {
                path.push(part);
            }
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn run_hidhide(args: &[&str]) -> Result<String, String> {
    let cli = hidhide_cli().ok_or_else(|| "未安装 HidHide".to_string())?;
    let mut command = std::process::Command::new(cli);
    command.args(args).creation_flags(crate::platform::NO_CONSOLE);
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// HidHide 是可选项（默认关）：打开时才隐藏集合、开 cloak、起守护线程。
/// 按键拦截（钩子）跟它无关，随设备连接自动布防。
fn hidhide_enabled() -> bool {
    kd_get_app_settings()
        .get("hidhide_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// HidHide 状态：是否安装、是否启用、是否已开启隐藏；以及钩子是否布防。
#[tauri::command]
pub(crate) fn kd_hidhide_status() -> serde_json::Value {
    let installed = hidhide_cli().is_some();
    let cloaked = if installed {
        run_hidhide(&["--cloak-state"]).map(|text| text.contains("--cloak-on")).unwrap_or(false)
    } else {
        false
    };
    let target = SHIELD_TARGET.lock().ok().and_then(|guard| guard.clone());
    serde_json::json!({
        "installed": installed,
        "enabled": hidhide_enabled(),
        "cloaked": cloaked,
        "cli": hidhide_cli().map(|path| path.display().to_string()),
        "shielded": target
            .as_ref()
            .map(|(vid, pid)| serde_json::json!({ "vid": vid, "pid": pid })),
        "hidden": HIDDEN_INSTANCES.lock().map(|hidden| hidden.clone()).unwrap_or_default(),
        "keyboard_shield": crate::key_shield::armed(),
    })
}

/// HidHide 开关：打开时把这只设备的 HIDClass 集合对其它进程隐藏（只放行 VOXLINE）。
///
/// 只管 HidHide 这一层：按键拦截（钩子）和 HID 直读由设备连接负责，不受这里影响。
#[tauri::command]
pub(crate) fn kd_hidhide_shield(instance: String, hide: bool) -> Result<(), String> {
    let instance = instance.trim().to_string();
    if instance.is_empty() {
        return Err("缺少设备实例路径".into());
    }
    let vid = crate::hid_collection::id_from_path(&instance, "vid");
    let pid = crate::hid_collection::id_from_path(&instance, "pid");
    if vid.is_empty() || pid.is_empty() {
        return Err("设备实例路径里没有 VID/PID".into());
    }
    if hide {
        let exe = std::env::current_exe()
            .map_err(|error| error.to_string())?
            .display()
            .to_string();
        // HidHide 只放行登记过的程序：先把自己登记上，否则藏完我们也读不到。
        run_hidhide(&["--app-reg", &exe])?;
        unhide_unshieldable_nodes(&vid, &pid);
        // 只藏集合节点：父服务节点藏了会让 hidclass 自己打不开，蓝牙 HID 连不上。
        let mut targets = shield_targets(&vid, &pid);
        if instance.to_ascii_uppercase().starts_with("HID\\")
            && !targets
                .iter()
                .any(|target| target.eq_ignore_ascii_case(&instance))
        {
            targets.push(instance.clone());
        }
        let mut args: Vec<String> = Vec::new();
        for target in &targets {
            args.push("--dev-hide".into());
            args.push(target.clone());
        }
        let refs: Vec<&str> = args.iter().map(|item| item.as_str()).collect();
        // BLE 遥控器的 HID 集合是 Keyboard 类，没有可交给 HidHide 隐藏的 HIDClass 集合：
        // 仍然允许打开开关（只开 cloak），但不能拿空参数去调 CLI。
        if !refs.is_empty() {
            run_hidhide(&refs)?;
        }
        run_hidhide(&["--cloak-on"])?;
        if let Ok(mut guard) = SHIELD_TARGET.lock() {
            *guard = Some((vid.clone(), pid.clone()));
        }
        if let Ok(mut hidden) = HIDDEN_INSTANCES.lock() {
            *hidden = targets;
        }
        hide_matching_instances(&vid, &pid);
        spawn_shield_watcher();
        kd_save_app_settings(serde_json::json!({ "hidhide_enabled": true }))?;
    } else {
        let mut targets: Vec<String> = HIDDEN_INSTANCES
            .lock()
            .map(|hidden| hidden.clone())
            .unwrap_or_default();
        for item in std::iter::once(instance.clone())
            .chain(crate::hid_collection::instances(&vid, &pid))
        {
            if !targets.iter().any(|target| target.eq_ignore_ascii_case(&item)) {
                targets.push(item);
            }
        }
        let mut args: Vec<String> = Vec::new();
        for target in &targets {
            args.push("--dev-unhide".into());
            args.push(target.clone());
        }
        let refs: Vec<&str> = args.iter().map(|item| item.as_str()).collect();
        if !refs.is_empty() {
            run_hidhide(&refs)?;
        }
        if let Ok(mut guard) = SHIELD_TARGET.lock() {
            *guard = None;
        }
        if let Ok(mut hidden) = HIDDEN_INSTANCES.lock() {
            hidden.clear();
        }
        SHIELD_WATCHER.store(false, std::sync::atomic::Ordering::SeqCst);
        kd_save_app_settings(serde_json::json!({ "hidhide_enabled": false }))?;
    }
    Ok(())
}

/// 卸载 HidHide：关 cloak、取消所有隐藏、清空白名单、写回设置。
/// 只做「从我们这边摘干净」，驱动本体的卸载需要管理员 + 重启，由用户自行处理。
#[tauri::command]
pub(crate) fn kd_hidhide_uninstall() -> Result<(), String> {
    if hidhide_cli().is_some() {
        let _ = run_hidhide(&["--cloak-off"]);
        if let Ok(list) = run_hidhide(&["--dev-list"]) {
            for line in list.lines() {
                if let Some(rest) = line.trim().strip_prefix("--dev-hide") {
                    let instance = rest.trim().trim_matches('"');
                    if !instance.is_empty() {
                        let _ = run_hidhide(&["--dev-unhide", instance]);
                    }
                }
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = run_hidhide(&["--app-unreg", &exe.display().to_string()]);
        }
    }
    if let Ok(mut guard) = SHIELD_TARGET.lock() {
        *guard = None;
    }
    if let Ok(mut hidden) = HIDDEN_INSTANCES.lock() {
        hidden.clear();
    }
    SHIELD_WATCHER.store(false, std::sync::atomic::Ordering::SeqCst);
    kd_save_app_settings(serde_json::json!({ "hidhide_enabled": false }))?;
    Ok(())
}

/// 把这只设备在 HidHide 里藏过的节点全部取消隐藏。
fn unhide_all_nodes(vid: &str, pid: &str) {
    let Ok(list) = run_hidhide(&["--dev-list"]) else {
        return;
    };
    for line in list.lines() {
        let Some(rest) = line.trim().strip_prefix("--dev-hide") else {
            continue;
        };
        let instance = rest.trim().trim_matches('"');
        if instance.is_empty() || !crate::hid_collection::ids_match(instance, vid, pid) {
            continue;
        }
        let _ = run_hidhide(&["--dev-unhide", instance]);
        crate::voice_diagnostics::voice_trace!(
            "hidhide_unhidden",
            serde_json::json!({ "instance": instance })
        );
    }
}

/// 启动时按开关恢复 HidHide 这一层（默认关）。
pub(crate) fn restore_hidhide() {
    let settings = kd_get_app_settings();
    // 停止侦听时 HidHide 这一层也不生效。
    if settings.get("autoStartService") == Some(&Value::Bool(false))
        || settings.get("keyListening") == Some(&Value::Bool(false))
    {
        stop_hidhide_cloak();
        return;
    }
    let Some(device) = settings.get("hid_device") else {
        return;
    };
    let vid = device
        .get("vid")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let pid = device
        .get("pid")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if vid.is_empty() || pid.is_empty() {
        return;
    }
    if !hidhide_enabled() {
        // 没启用：把历史上藏过的节点清掉，免得以后有人手动开 cloak 时意外生效。
        unhide_all_nodes(&vid, &pid);
        return;
    }
    if let Ok(mut guard) = SHIELD_TARGET.lock() {
        *guard = Some((vid.clone(), pid.clone()));
    }
    unhide_unshieldable_nodes(&vid, &pid);
    hide_matching_instances(&vid, &pid);
    spawn_shield_watcher();
}

/// 给同名设备档案补上硬件 VID/PID（只补空缺，不改已有配置）。
fn adopt_hardware(vid: &str, pid: &str, name: &str) {
    let mut devices = load_custom_devices();
    let has = devices.iter().any(|device| {
        let hardware = device.get("input").and_then(|input| input.get("hardware"));
        let same = |field: &str, wanted: &str| {
            hardware
                .and_then(|value| value.get(field))
                .and_then(Value::as_str)
                .map(|value| value.eq_ignore_ascii_case(wanted))
                .unwrap_or(false)
        };
        same("vid", vid) && same("pid", pid)
    });
    if has {
        return;
    }
    let normalize = |text: &str| -> String {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let wanted = normalize(name);
    if wanted.is_empty() {
        return;
    }
    let mut changed = false;
    if let Some(device) = devices.iter_mut().find(|device| {
        let current = normalize(device.get("name").and_then(Value::as_str).unwrap_or(""));
        !current.is_empty() && (current == wanted || current.contains(&wanted) || wanted.contains(&current))
    }) {
        if let Some(input) = device.get_mut("input").and_then(Value::as_object_mut) {
            input.insert(
                "hardware".into(),
                serde_json::json!({ "vid": vid, "pid": pid, "rev": "0000", "service": "" }),
            );
            changed = true;
        }
    }
    if changed {
        let _ = save_custom_devices(&devices);
        crate::voice_diagnostics::voice_trace!(
            "hid_hardware_adopted",
            serde_json::json!({ "vid": vid, "pid": pid, "name": name })
        );
    }
}

/// 按硬件 VID/PID 找设备档案，装配按键分发（经典蓝牙遥控器没有 GATT 地址）。
pub(crate) fn configure_hid_dispatch(app: &tauri::AppHandle, vid: &str, pid: &str, name: &str) {
    let wanted_model = crate::profiles::model_id_from_name(name);
    let device = load_custom_devices().into_iter().find(|device| {
        let id = device.get("id").and_then(Value::as_str).unwrap_or_default();
        if !wanted_model.is_empty() && id == wanted_model {
            return true;
        }
        let hardware = device.get("input").and_then(|input| input.get("hardware"));
        let same = |field: &str, wanted: &str| {
            hardware
                .and_then(|value| value.get(field))
                .and_then(Value::as_str)
                .map(|value| value.eq_ignore_ascii_case(wanted))
                .unwrap_or(false)
        };
        same("vid", vid) && same("pid", pid)
    });
    let mut map = Vec::new();
    if let Some(device) = device.as_ref() {
        for button in device
            .get("buttons")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let usage = button.get("usage").and_then(Value::as_u64).unwrap_or(0);
            let key = button
                .get("key")
                .and_then(Value::as_str)
                .or_else(|| button.get("id").and_then(Value::as_str));
            if let (Some(key), true) = (key, (1..=0xffff).contains(&usage)) {
                if button.get("signal").and_then(Value::as_str) != Some("atvv") {
                    map.push((usage as u16, key.to_string()));
                    if let Some(vk) = hid_usage_to_vk(usage as u16) {
                        if vk != usage as u16 {
                            map.push((vk, key.to_string()));
                        }
                    }
                }
            }
        }
    }
    let device_id = device
        .as_ref()
        .and_then(|device| device.get("id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let bindings = read_bindings()
        .ok()
        .and_then(|document| {
            let records = document
                .pointer("/remote_settings/records")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            records.get(&device_id).cloned()
        })
        .unwrap_or(Value::Null);
    crate::voice_diagnostics::voice_trace!(
        "dispatch_configure_hid",
        serde_json::json!({
            "vid": vid, "pid": pid, "device": device.is_some(), "keys": map.len(),
            "bound": !bindings.is_null(),
        })
    );
    crate::key_dispatch::configure(app.clone(), device_id, map, bindings);
}

/// 给指定地址的设备装配按键分发：usage → 键名 + 该遥控器的动作表。
pub(crate) fn configure_key_dispatch(app: &tauri::AppHandle, address: u64, name: Option<&str>) {
    let wanted = format!("{address:012x}");
    let wanted_model = name.map(crate::profiles::model_id_from_name).unwrap_or_default();
    let wanted_name = name.unwrap_or("").trim().to_lowercase();
    let device = load_custom_devices().into_iter().find(|device| {
        let id = device.get("id").and_then(Value::as_str).unwrap_or_default();
        let device_name = device.get("name").and_then(Value::as_str).unwrap_or_default();
        let by_model = !wanted_model.is_empty()
            && (id == wanted_model
                || crate::profiles::model_id_from_name(device_name) == wanted_model
                || (!wanted_name.is_empty() && device_name.trim().to_lowercase() == wanted_name));
        let by_address = device
            .get("input")
            .and_then(|input| input.get("address"))
            .and_then(Value::as_str)
            == Some(wanted.as_str());
        by_model || by_address
    });
    let map = dispatch_map_for_device(device.as_ref());
    // 绑定只按设备档案走：没有它自己的记录就是没有动作，不借用别的设备。
    let device_id = device
        .as_ref()
        .and_then(|device| device.get("id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let bindings = dispatch_bindings_for_device(&device_id);
    crate::voice_diagnostics::voice_trace!(
        "dispatch_configure",
        serde_json::json!({
            "address": wanted.clone(), "device_id": device_id, "device": device.is_some(), "keys": map.len(),
            "bound": !bindings.is_null(),
        })
    );
    crate::key_dispatch::configure(app.clone(), device_id, map, bindings);
    // 信号来源是可叠加的：键盘、原始输入、HID 集合直读、ATVV 同时监听，
    // 谁的报文先到就用谁；某个来源找不到设备时自己退出，不影响其它来源。
    match device
        .as_ref()
        .and_then(|device| crate::device_input::Input::from_device(device).ok())
    {
        Some(profile) => {
            // 键盘原始输入只认这只遥控器，实体键盘的按键不进分发器
            crate::voice_hid::set_dispatch_target(
                &wanted,
                &profile.vid,
                &profile.pid,
            );
            // 语音/蓝牙遥控器也布防低层钩子：tap 上报的 usage 边沿会喂给钩子，
            // 系统翻译出的按键（语音键 = F5、菜单键 = VK 93 等）被认领吞掉，不再漏到前台。
            crate::key_shield::arm(&profile.vid, &profile.pid, profile_vks(&profile.vid, &profile.pid));
            crate::hid_collection::start(wanted.clone(), profile.vid.clone(), profile.pid.clone())
        }
        None => {
            crate::key_shield::disarm();
            crate::voice_hid::clear_dispatch_target();
            crate::hid_collection::stop()
        }
    }
}

// ── 信号录制：轮询按键状态 ────────────────────────────────────────────────────
// 蓝牙遥控器在系统里就是 HID 键盘/消费者设备，按下会产生全局按键状态，
// 录制期间轮询 GetAsyncKeyState 就能拿到第一个按下的 VK 值。

static WATCH_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 录制信号时挂上的低层键盘钩子观察者：系统媒体键、浏览器返回键轮询不到，从钩子里补。
static SIGNAL_OBSERVER: std::sync::Mutex<Option<tauri::AppHandle>> = std::sync::Mutex::new(None);
/// 钩子观察者已经上报按下的虚拟键：用来过滤自动重复，并把对应的抬起也送给录制。
static SIGNAL_OBSERVER_VK: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// 低层键盘钩子每条按键都会调：录制中补报系统媒体键与浏览器返回键的完整按下/抬起。
/// `kd-signal` 保留给旧录制流程；统一录制还需要 raw 通道的抬起边沿才能及时结算。
pub(crate) fn observe_signal_key(vk: u16, down: bool) {
    if !is_system_record_vk(vk) {
        return;
    }
    let app = SIGNAL_OBSERVER
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().cloned());
    let Some(app) = app else {
        return;
    };
    use std::sync::atomic::Ordering;
    use tauri::Emitter;
    if down {
        // WM_KEYDOWN repeats while held; only the first edge is a new press.
        if SIGNAL_OBSERVER_VK.swap(vk, Ordering::SeqCst) == vk {
            return;
        }
        WATCH_RUNNING.store(false, Ordering::SeqCst);
        crate::voice_diagnostics::voice_trace!(
            "hook_media_key",
            serde_json::json!({ "vk": vk, "watching": true })
        );
        let _ = app.emit("kd-signal", vk as u32);
    } else if SIGNAL_OBSERVER_VK.swap(0, Ordering::SeqCst) != vk {
        return;
    }
    let _ = app.emit(
        "kd-signal-raw",
        serde_json::json!({ "vk": vk, "down": down, "source": "hook" }),
    );
}

/// 轮询/原始输入拿不到的系统按键：媒体控制、浏览器返回，以及部分遥控器的返回 VK。
fn is_system_record_vk(vk: u16) -> bool {
    vk == 0x08 || (0xA6..=0xB3).contains(&vk)
}

fn clear_signal_observer() {
    if let Ok(mut slot) = SIGNAL_OBSERVER.lock() {
        *slot = None;
    }
    SIGNAL_OBSERVER_VK.store(0, std::sync::atomic::Ordering::SeqCst);
}

/// 开始录制信号：轮询到第一个按键就通过 `kd-signal` 事件推给前端并自动停止。
#[tauri::command]
pub(crate) fn kd_start_signal_watch(app: tauri::AppHandle) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    if WATCH_RUNNING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    // 录制期间屏蔽钩子不拦：吞掉按键的话原始输入到不了录制链路。
    crate::key_shield::set_recording(true);
    if let Ok(mut slot) = SIGNAL_OBSERVER.lock() {
        *slot = Some(app.clone());
    }
    SIGNAL_OBSERVER_VK.store(0, Ordering::SeqCst);
    std::thread::spawn(move || {
        use tauri::Emitter;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        // 录制开始时已经按下的键不算，避免把上一次的按键当成遥控器信号。
        // 跳过 1..=6 的鼠标虚拟键：麦克风/音量录制时用户点一下鼠标不该被当成按键。
        let mut held = [false; 256];
        for vk in 7..256usize {
            held[vk] = unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
        }
        while WATCH_RUNNING.load(Ordering::SeqCst) {
            for vk in 7..256usize {
                let down = unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
                if down && !held[vk] {
                    if WATCH_RUNNING.swap(false, Ordering::SeqCst) {
                        clear_signal_observer();
                        crate::voice_diagnostics::voice_trace!(
                            "signal_poll_vk",
                            serde_json::json!({ "vk": vk })
                        );
                        let _ = app.emit("kd-signal", vk as u32);
                        eprintln!("[voxline] signal vk={}", vk);
                    }
                    return;
                }
                held[vk] = down;
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
    });
    Ok(())
}

/// 录制期间的原始输入监听：按选中设备上报，不依赖 Windows 的按键翻译。
#[tauri::command]
pub(crate) fn kd_start_raw_signal_watch(
    app: tauri::AppHandle,
    address: Option<String>,
) -> Result<(), String> {
    crate::voice_hid::start_watch(app, address);
    // Raw Input 之外，同时从所有标准 HID usage 集合直读。录制信号类型由描述符
    // 和实际报告决定（usage page / usage / 边沿），不依赖遥控器型号或已存配置。
    crate::hid_collection::start_recording();
    crate::voice::set_signal_capture(true);
    crate::key_dispatch::set_recording(true);
    crate::key_shield::set_recording(true);
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_stop_raw_signal_watch() -> Result<(), String> {
    crate::voice_hid::stop_watch();
    crate::hid_collection::stop_recording();
    crate::voice::set_signal_capture(false);
    crate::key_dispatch::set_recording(false);
    crate::key_shield::set_recording(false);
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_stop_signal_watch() -> Result<(), String> {
    WATCH_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    clear_signal_observer();
    crate::key_shield::set_recording(false);
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_rename_custom_device(id: String, name: String) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("名称不能为空".into());
    }
    let mut devices = load_custom_devices();
    let mut found = false;
    for device in devices.iter_mut() {
        if device.get("id").and_then(Value::as_str) == Some(id.as_str()) {
            device["name"] = Value::String(trimmed.to_string());
            found = true;
            break;
        }
    }
    if !found {
        return Err("设备不存在".into());
    }
    save_custom_devices(&devices)
}

/// 给还没有图片的设备挂一张遥控器照片。
#[tauri::command]
pub(crate) fn kd_set_device_photo(id: String, photo: String) -> Result<String, String> {
    let source = PathBuf::from(&photo);
    if !source.is_file() {
        return Err("图片文件不存在".into());
    }
    let suffix = source
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !matches!(suffix.as_str(), "png" | "jpg" | "jpeg") {
        return Err("只支持 PNG / JPG".into());
    }
    let mut devices = load_custom_devices();
    let mut file_name = String::new();
    let mut found = false;
    for device in devices.iter_mut() {
        if device.get("id").and_then(Value::as_str) != Some(id.as_str()) {
            continue;
        }
        std::fs::create_dir_all(device_dir(&id)).map_err(|error| error.to_string())?;
        file_name = format!("{id}.{suffix}");
        std::fs::copy(&source, device_photo_path(&id, &file_name))
            .map_err(|error| error.to_string())?;
        device["photo"] = Value::String(file_name.clone());
        found = true;
        break;
    }
    if !found {
        return Err("设备不存在".into());
    }
    save_custom_devices(&devices)?;
    Ok(file_name)
}

/// 用 data URL 直接给设备设置图片（内置机型的图片打包在前端里）。
#[tauri::command]
pub(crate) fn kd_set_device_photo_data(id: String, photo_data: String) -> Result<String, String> {
    use base64::Engine;
    let encoded = photo_data
        .split(',')
        .nth(1)
        .ok_or_else(|| "图片数据无效".to_string())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| format!("图片解码失败：{error}"))?;
    let suffix = if photo_data.starts_with("data:image/jpeg") {
        "jpg"
    } else {
        "png"
    };
    let mut devices = load_custom_devices();
    let mut file_name = String::new();
    let mut found = false;
    for device in devices.iter_mut() {
        if device.get("id").and_then(Value::as_str) != Some(id.as_str()) {
            continue;
        }
        std::fs::create_dir_all(device_dir(&id)).map_err(|error| error.to_string())?;
        file_name = format!("{id}.{suffix}");
        std::fs::write(device_photo_path(&id, &file_name), &bytes)
            .map_err(|error| error.to_string())?;
        device["photo"] = Value::String(file_name.clone());
        found = true;
        break;
    }
    if !found {
        return Err("设备不存在".into());
    }
    save_custom_devices(&devices)?;
    Ok(file_name)
}
