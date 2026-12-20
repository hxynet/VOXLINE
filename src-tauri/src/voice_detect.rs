//! 语音键识别：用「按键边沿 + 真的来了音频」反推哪个键是语音键。
//!
//! 判断不依赖型号：语音键一定同时留下两类痕迹——控制通道开流、音频通道来帧；
//! 再看哪个按键边沿正好把这段音频包住。没有 HID 边沿（设备自己发起收音）
//! 就按 ATVV 通道记录，usage 留 0。

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// 收到多少帧才算「真的说了话」：ADPCM 每帧约 20ms。
const MIN_FRAMES: usize = 4;
/// 最后一次音频之后静默这么久就结算。
const QUIET: Duration = Duration::from_millis(1200);
/// 整轮识别的最长等待。
const LIMIT: Duration = Duration::from_secs(25);

struct Detect {
    device_id: String,
    started: Instant,
    first_audio: Option<Instant>,
    last_audio: Option<Instant>,
    frames: usize,
    /// 最近一次按下的 usage（可能还没松开）。
    pressed: Option<(u16, Instant)>,
    /// 已经松开、并且完全包住音频窗口的 usage。
    bracket: Option<(u16, Duration)>,
    finished: bool,
}

static STATE: OnceLock<Mutex<Option<Detect>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Detect>> {
    STATE.get_or_init(|| Mutex::new(None))
}

pub fn start(device_id: String) {
    let mut guard = slot().lock().unwrap();
    *guard = Some(Detect {
        device_id,
        started: Instant::now(),
        first_audio: None,
        last_audio: None,
        frames: 0,
        pressed: None,
        bracket: None,
        finished: false,
    });
}

pub fn cancel() {
    *slot().lock().unwrap() = None;
}

pub fn active() -> bool {
    slot().lock().unwrap().is_some()
}

/// 音频帧到达（由 ATVV 音频分支调用）。
pub fn note_audio() {
    let mut guard = slot().lock().unwrap();
    let Some(detect) = guard.as_mut() else { return };
    if detect.finished {
        return;
    }
    let now = Instant::now();
    detect.first_audio.get_or_insert(now);
    detect.last_audio = Some(now);
    detect.frames += 1;
}

/// 按键边沿到达（usage 模式的 tap 事件）。
pub fn note_usage(usage: u16, down: bool) {
    let mut guard = slot().lock().unwrap();
    let Some(detect) = guard.as_mut() else { return };
    if detect.finished {
        return;
    }
    if down {
        detect.pressed = Some((usage, Instant::now()));
        return;
    }
    let Some((held, since)) = detect.pressed.take() else { return };
    if held != usage {
        return;
    }
    // 这条边沿必须完整包住音频窗口才算数。
    let covers = match (detect.first_audio, detect.last_audio) {
        (Some(first), Some(last)) => since <= first && Instant::now() >= last,
        _ => false,
    };
    if covers {
        detect.bracket = Some((usage, since.elapsed()));
    }
}

/// 当前状态（前端轮询）。
pub fn status() -> Value {
    let mut guard = slot().lock().unwrap();
    let Some(detect) = guard.as_mut() else {
        return json!({ "state": "idle" });
    };
    let now = Instant::now();
    let quiet = detect
        .last_audio
        .map(|last| now.duration_since(last) >= QUIET)
        .unwrap_or(false);
    let expired = now.duration_since(detect.started) >= LIMIT;

    if !detect.finished && detect.frames >= MIN_FRAMES && (quiet || expired) {
        detect.finished = true;
    }

    let state = if detect.finished {
        "done"
    } else if expired {
        "failed"
    } else {
        "listening"
    };

    let channel = if !detect.finished {
        ""
    } else if detect.bracket.is_some() {
        "usage"
    } else if detect.frames >= MIN_FRAMES {
        "atvv"
    } else {
        ""
    };

    json!({
        "state": state,
        "device": detect.device_id,
        "frames": detect.frames,
        "usage": detect.bracket.map(|(usage, _)| usage),
        "held_ms": detect.bracket.map(|(_, held)| held.as_millis() as u64),
        "channel": channel,
        "elapsed_ms": now.duration_since(detect.started).as_millis() as u64,
    })
}
