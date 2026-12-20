//! 离线语音识别：边收音频边喂给常驻的 sidecar（`voxline-asr.exe`，内部是 SenseVoice +
//! sherpa-onnx），松手后立刻拿到识别结果，用「发送文本」注入前台窗口，完全不经过输入法。
//!
//! sidecar 以 `--serve` 常驻：模型只加载一次，录音期间音频按帧推过去，
//! 并周期性做一次部分识别（留作兜底），松手时再识别一次完整音频。
//! sidecar 不可用时回落到「写 WAV → 一次性识别」的旧路径。

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const FRAME_AUDIO: u8 = 1;
const FRAME_DECODE: u8 = 2;
const FRAME_RESET: u8 = 3;
const FRAME_QUIT: u8 = 4;

/// 本轮语音已经注入前台窗口的文字，以及上一次部分识别的结果。
/// 边识别边输入靠这两个值：只注入两次结果里稳定不变的前缀。
struct Typed {
    injected: String,
    last_partial: String,
}

static TYPED: Mutex<Typed> = Mutex::new(Typed {
    injected: String::new(),
    last_partial: String::new(),
});

/// 采集缓冲：16k 单声道，最多 60 秒（同时也是回落到一次性识别时的数据源）。
static CAPTURE: Mutex<Vec<f32>> = Mutex::new(Vec::new());
/// 还没推给 sidecar 的原始采样。
static PENDING: Mutex<Vec<i16>> = Mutex::new(Vec::new());
/// 最近一次部分识别的文本：完整识别失败时的兜底。
static PARTIAL: Mutex<String> = Mutex::new(String::new());
static SESSION: AtomicBool = AtomicBool::new(false);
/// 本轮是否听到过人声：没声音时模型会「幻听」，不能把幻听结果打出去。
static VOICE_SEEN: AtomicBool = AtomicBool::new(false);
/// 松手后进入收尾：后台线程不再往窗口里打字，避免和最终结果打架。
static FINALIZED: AtomicBool = AtomicBool::new(false);

/// 两段文字的公共前缀（按字符）。
fn common_prefix(a: &str, b: &str) -> String {
    a.chars()
        .zip(b.chars())
        .take_while(|(left, right)| left == right)
        .map(|(left, _)| left)
        .collect()
}

/// 把已经稳定的部分打出去：只补 `injected` 之后的内容。
fn inject_stable(state: &mut Typed, current: &str) {
    let stable = common_prefix(&state.last_partial, current);
    state.last_partial = current.to_string();
    let typed_chars = state.injected.chars().count();
    let stable_chars = stable.chars().count();
    if stable_chars <= typed_chars {
        return;
    }
    let addition: String = stable.chars().skip(typed_chars).collect();
    if let Err(error) = crate::commands::kd_send_text(addition.clone()) {
        eprintln!("[voxline] asr stream send failed: {error}");
        return;
    }
    state.injected = stable;
}

/// 常驻 sidecar：模型只加载一次，省掉每次语音的加载时间。
struct Sidecar {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

static SIDECAR: Mutex<Option<Sidecar>> = Mutex::new(None);

pub fn model_dir() -> PathBuf {
    crate::commands::local_root().join("models").join("sensevoice")
}

/// 输入来源：`ime`（默认，走输入法）或 `local`（本地模型直接输入）。
pub fn input_source() -> String {
    crate::commands::kd_get_app_settings()
        .get("input_source")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("ime")
        .to_string()
}

/// 本地模型只接管语音键的「默认行为」；自定义事件模式保持用户配置的动作。
pub fn active() -> bool {
    input_source() == "local" && crate::key_dispatch::voice_key_is_default()
}

/// 由「本地识别（系统麦克风）」动作强制开启的识别会话。
static FORCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn enabled() -> bool {
    FORCED.load(std::sync::atomic::Ordering::SeqCst) || active()
}

/// 普通键触发：不受「语音键默认行为」的限制，直接用本地模型。
pub fn capture_start_forced() {
    FORCED.store(true, std::sync::atomic::Ordering::SeqCst);
    capture_start();
}

pub fn capture_finish_forced(rate: u32) {
    capture_finish(rate);
    FORCED.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// 遥控器麦克风（ATVV）发起的强制会话：音频已经由语音链路送进来。
pub fn capture_start_remote() {
    capture_start_forced();
}

pub fn capture_finish_remote() {
    capture_finish_forced(16000);
}

pub fn forced_active() -> bool {
    FORCED.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn installed() -> bool {
    let dir = model_dir();
    dir.join("model.int8.onnx").is_file() && dir.join("tokens.txt").is_file()
}

/// sidecar 可执行文件：应用目录下的 `voxline-asr.exe`。
fn sidecar_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    let candidate = dir.join("voxline-asr.exe");
    candidate.is_file().then_some(candidate)
}

fn spawn_sidecar() -> Option<Sidecar> {
    let path = sidecar_path()?;
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(path);
    command.arg("--serve").arg(model_dir());
    command.stdin(std::process::Stdio::piped());
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::null());
    #[cfg(windows)]
    command.creation_flags(crate::platform::NO_CONSOLE);
    let mut child = command.spawn().ok()?;
    let stdin = child.stdin.take()?;
    let stdout = BufReader::new(child.stdout.take()?);
    Some(Sidecar {
        child,
        stdin,
        stdout,
    })
}

fn write_frame(stdin: &mut std::process::ChildStdin, kind: u8, payload: &[u8]) -> std::io::Result<()> {
    stdin.write_all(&[kind])?;
    stdin.write_all(&(payload.len() as u32).to_le_bytes())?;
    if !payload.is_empty() {
        stdin.write_all(payload)?;
    }
    stdin.flush()
}

fn read_line(stdout: &mut BufReader<std::process::ChildStdout>) -> std::io::Result<String> {
    let mut line = String::new();
    stdout.read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// 把待推的采样推给 sidecar；`decode` 为真时顺带请求一次识别。
fn pump(decode: bool) -> Option<String> {
    let mut guard = SIDECAR.lock().ok()?;
    if guard.is_none() {
        *guard = spawn_sidecar();
    }
    let sidecar = guard.as_mut()?;
    let chunk: Vec<i16> = PENDING
        .lock()
        .map(|mut pending| std::mem::take(&mut *pending))
        .unwrap_or_default();
    if !chunk.is_empty() {
        let mut bytes = Vec::with_capacity(chunk.len() * 2);
        for sample in chunk {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        if write_frame(&mut sidecar.stdin, FRAME_AUDIO, &bytes).is_err() {
            *guard = None;
            return None;
        }
    }
    if !decode {
        return Some(String::new());
    }
    if write_frame(&mut sidecar.stdin, FRAME_DECODE, &[]).is_err() {
        *guard = None;
        return None;
    }
    match read_line(&mut sidecar.stdout) {
        Ok(text) => Some(text),
        Err(_) => {
            *guard = None;
            None
        }
    }
}

/// 音量（0..100）：给录音动效用，峰值越大越高。
fn level_of(samples: &[i16]) -> u32 {
    if samples.is_empty() {
        return 0;
    }
    let peak = samples
        .iter()
        .map(|sample| (*sample as i32).abs())
        .max()
        .unwrap_or(0);
    ((peak as f32 / 32768.0).sqrt() * 140.0).min(100.0) as u32
}

pub fn capture_start() {
    if let Ok(mut buffer) = CAPTURE.lock() {
        buffer.clear();
    }
    if let Ok(mut pending) = PENDING.lock() {
        pending.clear();
    }
    if let Ok(mut partial) = PARTIAL.lock() {
        partial.clear();
    }
    if let Ok(mut typed) = TYPED.lock() {
        typed.injected.clear();
        typed.last_partial.clear();
    }
    VOICE_SEEN.store(false, Ordering::SeqCst);
    FINALIZED.store(false, Ordering::SeqCst);
    if !enabled() {
        return;
    }
    SESSION.store(true, Ordering::SeqCst);
    std::thread::spawn(|| {
        // 清掉上一轮残留的音频
        let mut guard = SIDECAR.lock().ok();
        if let Some(sidecar) = guard.as_mut().and_then(|slot| slot.as_mut()) {
            let _ = write_frame(&mut sidecar.stdin, FRAME_RESET, &[]);
        }
        drop(guard);
        let mut last_decode = std::time::Instant::now();
        while SESSION.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(90));
            let decode = last_decode.elapsed() >= std::time::Duration::from_millis(1000);
            if decode {
                last_decode = std::time::Instant::now();
            }
            if let Some(text) = pump(decode) {
                if !decode || text.is_empty() {
                    continue;
                }
                if let Ok(mut partial) = PARTIAL.lock() {
                    *partial = text.clone();
                }
                // 边识别边输入：只打两次结果里稳定不变的前缀
                if VOICE_SEEN.load(Ordering::SeqCst) && !FINALIZED.load(Ordering::SeqCst) {
                    if let Ok(mut typed) = TYPED.lock() {
                        inject_stable(&mut typed, &text);
                    }
                }
            }
        }
    });
}

pub fn capture_append(samples: &[i16], rate: u32) {
    if !enabled() {
        return;
    }
    let level = level_of(samples);
    crate::overlay::set_level(level);
    if level > 8 {
        VOICE_SEEN.store(true, Ordering::SeqCst);
    }
    if let Ok(mut buffer) = CAPTURE.lock() {
        if buffer.len() >= (rate as usize) * 60 {
            return;
        }
        buffer.extend(samples.iter().map(|&sample| f32::from(sample) / 32768.0));
    }
    if let Ok(mut pending) = PENDING.lock() {
        if pending.len() < (rate as usize) * 60 {
            pending.extend_from_slice(samples);
        }
    }
}

/// 语音键松开：把剩余音频推给 sidecar、识别、把文字发给前台窗口。
pub fn capture_finish(rate: u32) {
    SESSION.store(false, Ordering::SeqCst);
    FINALIZED.store(true, Ordering::SeqCst);
    crate::overlay::set_level(0);
    let samples = CAPTURE
        .lock()
        .map(|mut buffer| std::mem::take(&mut *buffer))
        .unwrap_or_default();
    if samples.len() < (rate as usize) / 5 {
        return;
    }
    let dir = model_dir();
    if !dir.join("model.int8.onnx").is_file() {
        eprintln!("[voxline] asr model missing: {}", dir.display());
        return;
    }
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        // 常驻 sidecar：模型已在内存里，只需要再识别一次。
        // 只有 sidecar 不可用（None）才回落到部分识别/一次性识别；
        // 完整识别正常返回空文本时说明确实没说话，不能拿部分结果顶替。
        let text = match pump(true) {
            Some(text) => text,
            None => PARTIAL
                .lock()
                .ok()
                .map(|partial| partial.clone())
                .filter(|partial| !partial.is_empty())
                .or_else(|| recognize_once(&samples, rate))
                .unwrap_or_default(),
        };
        let mut typed = TYPED.lock().unwrap();
        let injected_chars = typed.injected.chars().count();
        if text.is_empty() {
            // 完整识别没结果：把边识别时先打出去的字撤掉
            if injected_chars > 0 {
                crate::commands::send_backspaces(injected_chars);
                typed.injected.clear();
            }
            eprintln!("[voxline] asr: empty");
            return;
        }
        // 和已经打出去的前缀对齐：一致就补剩下的，改口就退格删掉分歧部分再补
        let shared = common_prefix(&typed.injected, &text);
        let shared_chars = shared.chars().count();
        if injected_chars > shared_chars {
            crate::commands::send_backspaces(injected_chars - shared_chars);
        }
        let rest: String = text.chars().skip(shared_chars).collect();
        if !rest.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(80));
            if let Err(error) = crate::commands::kd_send_text(rest) {
                eprintln!("[voxline] asr send_text failed: {error}");
            }
        }
        eprintln!(
            "[voxline] asr {} ms (streamed {} chars): {}",
            started.elapsed().as_millis(),
            injected_chars,
            text
        );
        typed.injected = text.clone();
        typed.last_partial.clear();
        let _ = crate::commands::kd_trace(
            "asr_done".into(),
            serde_json::json!({
                "ms": started.elapsed().as_millis(),
                "chars": text.chars().count(),
                "streamed": injected_chars,
            }),
        );
    });
}

/// 回落路径：写临时 WAV，一次性识别。
fn recognize_once(samples: &[f32], rate: u32) -> Option<String> {
    let sidecar = sidecar_path()?;
    let wav_path = std::env::temp_dir().join(format!("voxline-asr-{}.wav", std::process::id()));
    if let Err(error) = write_wav(&wav_path, samples, rate) {
        eprintln!("[voxline] asr wav failed: {error}");
        return None;
    }
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(&sidecar);
    command.arg(model_dir()).arg(&wav_path);
    #[cfg(windows)]
    command.creation_flags(crate::platform::NO_CONSOLE);
    let output = command.output();
    let _ = std::fs::remove_file(&wav_path);
    match output {
        Ok(result) => {
            let text = String::from_utf8_lossy(&result.stdout).trim().to_string();
            (!text.is_empty()).then_some(text)
        }
        Err(error) => {
            eprintln!("[voxline] asr run failed: {error}");
            None
        }
    }
}

/// 应用退出前让 sidecar 正常结束。
pub fn shutdown() {
    if let Ok(mut guard) = SIDECAR.lock() {
        if let Some(sidecar) = guard.as_mut() {
            let _ = write_frame(&mut sidecar.stdin, FRAME_QUIT, &[]);
            let _ = sidecar.child.wait();
        }
        *guard = None;
    }
}

fn write_wav(path: &std::path::Path, samples: &[f32], rate: u32) -> Result<(), String> {
    let data_len = (samples.len() * 2) as u32;
    let mut file = std::fs::File::create(path).map_err(|error| error.to_string())?;
    file.write_all(b"RIFF").map_err(|e| e.to_string())?;
    file.write_all(&(36 + data_len).to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(b"WAVEfmt ").map_err(|e| e.to_string())?;
    file.write_all(&16u32.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&1u16.to_le_bytes()).map_err(|e| e.to_string())?; // PCM
    file.write_all(&1u16.to_le_bytes()).map_err(|e| e.to_string())?; // mono
    file.write_all(&rate.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&(rate * 2).to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&2u16.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&16u16.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(b"data").map_err(|e| e.to_string())?;
    file.write_all(&data_len.to_le_bytes()).map_err(|e| e.to_string())?;
    for &sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        file.write_all(&value.to_le_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}
