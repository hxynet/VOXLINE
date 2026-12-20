//! 进程内音频总线：音源发布采样，已开启的处理模块各自订阅。
//!
//! 音源（系统麦克风 / 遥控器语音）和处理（输入法 / 本地模型识别）互相独立，
//! 谁先开都行：总线把每一帧分发给所有已开启的处理模块。
//!
//! ```text
//! 音源                          总线                       处理
//! 系统麦克风 ─┐                                      ┌─ 输入法（写进虚拟声卡）
//! 遥控器语音 ─┼─→ audio_bus::publish(采样, 采样率) ─→ ┼─ 本地模型识别（+ 动效）
//! （可再加）  ─┘                                      └─ （可再加）
//! ```
//!
//! 每个处理模块有两级开关：动作显式打开的（一直开着，直到再按一次）和语音键按住期间
//! 临时打开的（松手就关）。两者互不覆盖——按住语音键不会把显式打开的模块关掉。

use std::sync::atomic::{AtomicBool, Ordering};

static IME_EXPLICIT: AtomicBool = AtomicBool::new(false);
static IME_HOLD: AtomicBool = AtomicBool::new(false);
static ASR_EXPLICIT: AtomicBool = AtomicBool::new(false);
static ASR_HOLD: AtomicBool = AtomicBool::new(false);
/// 音源：遥控器语音（ATVV）。默认开，关掉后语音键不再送音频。
static SOURCE_REMOTE: AtomicBool = AtomicBool::new(true);

/// 动作显式开关「输入法」处理模块。
pub fn set_ime_sink(on: bool) {
    IME_EXPLICIT.store(on, Ordering::SeqCst);
}

/// 语音键按住期间临时打开「输入法」处理模块。
pub fn set_ime_hold(on: bool) {
    IME_HOLD.store(on, Ordering::SeqCst);
}

pub fn ime_sink() -> bool {
    IME_EXPLICIT.load(Ordering::SeqCst) || IME_HOLD.load(Ordering::SeqCst)
}

/// 动作显式开关「本地模型识别」处理模块。
pub fn set_asr_sink(on: bool) {
    ASR_EXPLICIT.store(on, Ordering::SeqCst);
}

/// 语音键按住期间临时打开「本地模型识别」处理模块。
pub fn set_asr_hold(on: bool) {
    ASR_HOLD.store(on, Ordering::SeqCst);
}

pub fn asr_sink() -> bool {
    ASR_EXPLICIT.load(Ordering::SeqCst) || ASR_HOLD.load(Ordering::SeqCst)
}

/// 音源：遥控器语音。
pub fn set_remote_source(on: bool) {
    SOURCE_REMOTE.store(on, Ordering::SeqCst);
}

pub fn remote_source() -> bool {
    SOURCE_REMOTE.load(Ordering::SeqCst)
}

/// 音源发布一帧音频（16 位单声道）。
pub fn publish(samples: &[i16], rate: u32) {
    if ime_sink() {
        let _ = crate::voice_audio::push(crate::voice::postprocess(samples), rate);
    }
    if asr_sink() {
        // 识别端只吃 16k：音源可能是 48k 的系统麦克风，必须先降采样。
        // （不降的话 sidecar 会把 48k 当 16k 解，等于音频被快放 3 倍，识别基本出不来。）
        let samples = crate::asr_mic::resample_16k(samples, rate);
        crate::asr::capture_append(&samples, 16000);
    }
}

/// 当前总线状态（给设置页和日志用）。
pub fn snapshot() -> serde_json::Value {
    serde_json::json!({
        "source_remote": remote_source(),
        "sink_ime": ime_sink(),
        "sink_asr": asr_sink(),
    })
}
