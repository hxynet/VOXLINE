//! 按键映射读写：实际落在每只设备的 `profiles/` 目录（见 `profiles.rs`）。
//!
//! 对外仍返回旧结构（`bindings` / `secondary_bindings`），调用方（派发、前端命令）
//! 不需要改形状；只有磁盘布局换成了按设备分文件的 profiles json。

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::profiles;

/// 这只遥控器的全局映射（`default.json`）；设备不存在返回 None —— 绝不借用别的设备。
pub fn record(id: &str) -> Option<Value> {
    profiles::migrate_all();
    if !crate::commands::device_config_path(id).is_file() {
        return None;
    }
    let keys = profiles::read_default_keys(id);
    Some(profiles::keys_to_record(&keys))
}

/// 把全局映射写回这只设备的 `profiles/default.json`。
pub fn write_record(id: &str, record: &Value) -> Result<(), String> {
    profiles::migrate_all();
    profiles::write_default_keys(id, profiles::record_to_keys(record))
}

/// 全部设备的映射记录（按 id 排序）。
pub fn all_records() -> BTreeMap<String, Value> {
    profiles::migrate_all();
    let mut found = BTreeMap::new();
    for id in profiles::list_device_ids() {
        if let Some(record) = record(&id) {
            found.insert(id, record);
        }
    }
    found
}

/// 兼容旧结构：前端按 `remote_settings.records[设备 id]` 读。
pub fn document() -> Value {
    let mut records = Map::new();
    for (id, record) in all_records() {
        records.insert(id, record);
    }
    json!({
        "format": "RemoteMic.key-bindings",
        "schema_version": 1,
        "remote_settings": { "records": Value::Object(records) },
    })
}

/// 这只遥控器里某个应用的专属映射；没写过返回 None（派发时回落到全局）。
pub fn app_record(device_id: &str, app_id: &str) -> Option<Value> {
    profiles::migrate_all();
    profiles::list_app_files(device_id)
        .into_iter()
        .find(|(_, file)| file.id == app_id)
        .map(|(_, file)| profiles::keys_to_record(&file.keys))
}
