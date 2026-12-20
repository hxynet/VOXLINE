//! 控制端 → 应用的协议：stdout 每行一个 JSON，对应应用侧的 `FilterEvent`。
//!
//! 字段必须严格匹配（应用侧 `deny_unknown_fields` + 长度/字符校验）：
//! `waiting` / `usage` / `probe` / `ready` / `edge` / `failed`。

use std::io::Write;
use std::sync::Mutex;

use serde_json::{json, Value};

/// 打印锁：消息回调在 frida 的线程里，写 stdout 要串行。
static PRINT_LOCK: Mutex<()> = Mutex::new(());

fn emit(event: Value) {
    let _guard = PRINT_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{event}");
    let _ = out.flush();
}

pub fn waiting() {
    emit(json!({ "kind": "waiting" }));
}

pub fn ready() {
    emit(json!({ "kind": "ready" }));
}

pub fn edge(down: bool) {
    emit(json!({ "kind": "edge", "down": down }));
}

pub fn usage(usage: u16, down: bool) {
    if usage == 0 {
        return;
    }
    emit(json!({ "kind": "usage", "usage": usage, "down": down }));
}

pub fn probe(ioctl: u32, input_length: u32, output_length: u32) {
    emit(json!({
        "kind": "probe",
        "ioctl": ioctl,
        "input_length": input_length,
        "output_length": output_length,
    }));
}

/// 失败原因：应用只接受 `[A-Za-z0-9_]`、长度 ≤80。
pub fn failed(detail: &str) {
    let cleaned: String = detail
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(80)
        .collect();
    let detail = if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    };
    emit(json!({ "kind": "failed", "detail": detail }));
}

/// agent 发来的消息（`send()` 的负载）→ 协议事件。
pub fn from_agent(payload: &Value) {
    match payload.get("kind").and_then(Value::as_str) {
        Some("usage") => {
            let code = payload.get("usage").and_then(Value::as_u64).unwrap_or(0) as u16;
            let down = payload.get("down").and_then(Value::as_bool).unwrap_or(false);
            usage(code, down);
        }
        Some("usage_probe") | Some("probe") => {
            let ioctl = payload.get("ioctl").and_then(Value::as_u64).unwrap_or(0) as u32;
            let input = payload.get("input_length").and_then(Value::as_u64).unwrap_or(0) as u32;
            let output = payload.get("output_length").and_then(Value::as_u64).unwrap_or(0) as u32;
            probe(ioctl, input, output);
        }
        Some("mic_ready") => ready(),
        Some("mic_edge") => {
            let down = payload.get("down").and_then(Value::as_bool).unwrap_or(false);
            edge(down);
        }
        Some("mic_unavailable") => failed("mic_unavailable"),
        Some("intercept_expired") => failed("intercept_expired"),
        // 调试事件只进控制端日志：钩子有没有命中 IOCTL、来源绑定和报文解析成没成。
        Some("debug") => eprintln!("[tap] agent debug: {payload}"),
        Some("error") => {
            // agent 的拒绝/报错原因直接透出去，别一律吞成 agent_error。
            let reason = payload.get("reason").and_then(Value::as_str).unwrap_or("agent_error");
            failed(reason);
        }
        _ => {}
    }
}
