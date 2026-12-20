//! 语音键识别的命令层：开始识别、轮询结果、写回设备档案。

use serde_json::{json, Value};

#[tauri::command]
pub(crate) fn voice_detect_start(device_id: String) -> Result<(), String> {
    if device_id.trim().is_empty() {
        return Err("设备 id 不能为空".into());
    }
    crate::voice_detect::start(device_id);
    Ok(())
}

#[tauri::command]
pub(crate) fn voice_detect_status() -> Value {
    crate::voice_detect::status()
}

#[tauri::command]
pub(crate) fn voice_detect_cancel() {
    crate::voice_detect::cancel();
}

/// 把识别结果写进设备档案：语音通道 + usage，并给对应热点标上「语音键」。
#[tauri::command]
pub(crate) fn voice_key_apply(
    device_id: String,
    usage: Option<u16>,
    trigger: String,
) -> Result<Value, String> {
    let trigger = match trigger.as_str() {
        "usage" | "atvv" => trigger,
        other => return Err(format!("未知的语音通道：{other}")),
    };
    let mut devices = crate::commands::load_custom_devices();
    let Some(position) = devices
        .iter()
        .position(|device| device.get("id").and_then(Value::as_str) == Some(device_id.as_str()))
    else {
        return Err("设备不存在".into());
    };

    let device = &mut devices[position];
    if !device.get("input").is_some_and(Value::is_object) {
        device["input"] = json!({});
    }
    device["input"]["voice_usage"] = json!(usage.unwrap_or(0));
    device["input"]["voice_trigger"] = json!(trigger);

    // 有 usage 就认这个热点；没有（设备自己发起收音）就认 id/键名是 mic 的那个。
    if let Some(buttons) = device.get_mut("buttons").and_then(Value::as_array_mut) {
        for button in buttons.iter_mut() {
            let matches_usage = match usage {
                Some(wanted) => button.get("usage").and_then(Value::as_u64) == Some(wanted as u64),
                None => {
                    let id = button.get("id").and_then(Value::as_str).unwrap_or_default();
                    let key = button.get("key").and_then(Value::as_str).unwrap_or_default();
                    id == "mic" || key == "mic"
                }
            };
            if matches_usage {
                button["role"] = json!("voice");
                button["signal"] = json!(if trigger == "atvv" { "atvv" } else { "hid" });
            }
        }
    }

    let updated = devices[position].clone();
    crate::commands::save_custom_devices(&devices)?;
    Ok(updated)
}
