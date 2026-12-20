//! 从设备按键到动作的分发：单击 / 双击 / 长按 + 动作执行。
//!
//! 数据来源是设备档案（哪个 usage 对应哪个键）和 `key_bindings.json`（这个键
//! 在每种手势下做什么）。判定与执行都在独立线程里，不阻塞原始输入回调。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::Emitter;

const DOUBLE_MS: u128 = 320;
const LONG_MS: u128 = 650;
/// 一次物理按下可能连发好几个键（AB Shutter3 的安卓键：消费者 usage 233 → 右键菜单，
/// 外加键盘类的回车）。同一只遥控器在这个窗口内出现的另一个键，算同一次按下。
const GROUP_MS: u128 = 250;
/// 被并入同一次按下的附带键多久后清掉（正常几毫秒内就抬起，留着防漏抬）。
const GROUP_KEEP: Duration = Duration::from_secs(10);

#[derive(Clone)]
struct Config {
    app: tauri::AppHandle,
    /// 这只遥控器的档案 id：绑定按它取自己的文件，不借用别的设备。
    device_id: String,
    /// 设备上报的 usage / VK → 设备档案里的键名
    map: Vec<(u16, String)>,
    /// 这只遥控器自己的绑定记录
    bindings: Value,
}

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);
static RECORDING: AtomicBool = AtomicBool::new(false);
static CHANNEL: Mutex<Option<Sender<Event>>> = Mutex::new(None);

#[derive(Clone, Copy, Debug)]
enum Event {
    Down(u16),
    Up(u16),
}

pub fn set_recording(on: bool) {
    RECORDING.store(on, Ordering::Relaxed);
}

/// 当前会话的 AppHandle；HID 直读上报事件时要用。
pub fn app_handle() -> Option<tauri::AppHandle> {
    CONFIG
        .lock()
        .ok()?
        .as_ref()
        .map(|config| config.app.clone())
}

pub fn clear() {
    *CONFIG.lock().unwrap() = None;
}

/// 绑定文件改了之后刷新内存里的配置（否则语音钩子读到旧动作）。
pub fn reload(bindings: Value) {
    if let Some(config) = CONFIG.lock().unwrap().as_mut() {
        config.bindings = bindings;
    }
}

/// 当前分发的是哪只遥控器（档案 id）。
pub fn current_device_id() -> Option<String> {
    CONFIG
        .lock()
        .ok()?
        .as_ref()
        .map(|config| config.device_id.clone())
}

pub fn configure(
    app: tauri::AppHandle,
    device_id: String,
    map: Vec<(u16, String)>,
    bindings: Value,
) {
    *CONFIG.lock().unwrap() = Some(Config {
        app,
        device_id,
        map,
        bindings,
    });
    let mut channel = CHANNEL.lock().unwrap();
    if channel.is_none() {
        let (tx, rx) = mpsc::channel();
        *channel = Some(tx);
        std::thread::Builder::new()
            .name("voxline-key-dispatch".into())
            .spawn(move || run(rx))
            .expect("spawn key dispatch");
    }
}

/// 原始输入回调里调用：只投递事件，不做判定。
pub fn handle(code: u16, down: bool) {
    if RECORDING.load(Ordering::Relaxed) {
        if down {
            crate::voice_diagnostics::voice_trace!(
                "dispatch_skipped_recording",
                serde_json::json!({ "code": code })
            );
        }
        return;
    }
    if let Ok(channel) = CHANNEL.lock() {
        if let Some(tx) = channel.as_ref() {
            let _ = tx.send(if down {
                Event::Down(code)
            } else {
                Event::Up(code)
            });
        }
    }
}

fn binding_for<'a>(config: &'a Config, key: &str, gesture: &str) -> Option<&'a Value> {
    let record = config.bindings.as_object()?;
    if gesture == "single_click" {
        record.get("bindings")?.as_object()?.get(key)
    } else {
        record
            .get("secondary_bindings")?
            .as_object()?
            .get(gesture)?
            .as_object()?
            .get(key)
    }
}

/// 这个动作是不是「什么都没做」：空序列、空按键、空/禁用 kind。
/// 空动作等于没绑定——事件不响应，也不记 action 日志。
fn is_noop(action: &Value) -> bool {
    match action.get("kind").and_then(Value::as_str) {
        Some("sequence") => action
            .get("steps")
            .and_then(Value::as_array)
            .map(|steps| steps.is_empty())
            .unwrap_or(true),
        Some("keys") | Some("key_combo") => action
            .get("keys")
            .and_then(Value::as_array)
            .map(|keys| keys.is_empty())
            .unwrap_or(true),
        Some("") | Some("disabled") | None => true,
        _ => false,
    }
}

fn run(rx: Receiver<Event>) {
    let mut held: HashMap<u16, Instant> = HashMap::new();
    let mut fired_long: HashSet<u16> = HashSet::new();
    let mut consumed: HashSet<u16> = HashSet::new();
    let mut pending_single: Option<(u16, Instant)> = None;
    // 正在按住拾音的按键（松开时要停掉采集）。
    let mut mic_codes: HashSet<u16> = HashSet::new();
    // 本次系统拾音发出的语音快捷键（松开时要按相反顺序抬起）。
    let mut mic_hotkey: Vec<u16> = Vec::new();
    let mut mic_voice_keys: Vec<u16> = Vec::new();
    // 点按模式的输入法：结束时还要再点一次语音键来停止。
    let mut mic_click_stop: Vec<u16> = Vec::new();
    // 一次物理按下的「代表键」和被并入的附带键（见 GROUP_MS）。
    let mut press_group: Option<(u16, Instant)> = None;
    let mut grouped: HashMap<u16, Instant> = HashMap::new();

    loop {
        let now = Instant::now();

        // 长按：按住超过阈值立刻触发一次
        let long_candidates: Vec<u16> = held
            .iter()
            .filter(|(code, start)| {
                now.duration_since(**start).as_millis() >= LONG_MS && !fired_long.contains(code)
            })
            .map(|(code, _)| *code)
            .collect();
        for code in long_candidates {
            if mic_codes.contains(&code) {
                continue;
            }
            fired_long.insert(code);
            fire(code, "long_press");
        }

        // 单击：等双击窗口过去
        if let Some((code, at)) = pending_single {
            if now.duration_since(at).as_millis() >= DOUBLE_MS {
                pending_single = None;
                fire(code, "single_click");
            }
        }

        let mut wait = Duration::from_millis(20);
        if let Some((_, at)) = pending_single {
            let left =
                (at + Duration::from_millis(DOUBLE_MS as u64)).saturating_duration_since(now);
            wait = wait.min(left.max(Duration::from_millis(1)));
        }
        if let Some(start) = held.values().min() {
            let left =
                (*start + Duration::from_millis(LONG_MS as u64)).saturating_duration_since(now);
            wait = wait.min(left.max(Duration::from_millis(1)));
        }

        match rx.recv_timeout(wait) {
            Ok(Event::Down(code)) => {
                if grouped.contains_key(&code) {
                    continue;
                }
                let at = Instant::now();
                grouped.retain(|_, since| at.duration_since(*since) < GROUP_KEEP);
                if let Some((owner, owner_at)) = press_group {
                    if code != owner && at.duration_since(owner_at).as_millis() < GROUP_MS {
                        if mapped_key(owner).is_some() || mapped_key(code).is_none() {
                            // 先到的键有动作（或两个都没配动作）：以先到的为准，这个键整段忽略。
                            grouped.insert(code, at);
                            crate::voice_diagnostics::voice_trace!(
                                "dispatch_grouped",
                                json!({ "code": code, "owner": owner, "ms": at.duration_since(owner_at).as_millis() })
                            );
                            continue;
                        }
                        // 先到的没配动作、后到的配了：换成后到的，前一个整段忽略。
                        grouped.insert(owner, at);
                        held.remove(&owner);
                        fired_long.remove(&owner);
                        consumed.remove(&owner);
                        if matches!(pending_single, Some((pending, _)) if pending == owner) {
                            pending_single = None;
                        }
                        crate::voice_diagnostics::voice_trace!(
                            "dispatch_group_reassigned",
                            json!({ "from": owner, "to": code })
                        );
                    }
                }
                press_group = Some((code, at));
                if held.contains_key(&code) {
                    continue;
                }
                // 「启动系统拾音」：按下就开始录音，键本身不再当作普通按键处理。
                if !DISPATCH_MUTED.load(std::sync::atomic::Ordering::Relaxed)
                    && is_system_mic(code)
                {
                    // 先切输入法（和按语音键一样），再开始拾音。
                    let hotkey = crate::commands::activate_ime();
                    let voice_keys = crate::commands::voice_input_keys();
                    let hold_mode = crate::commands::voice_input_holds();
                    if hotkey.is_empty() {
                        crate::voice_diagnostics::voice_trace!(
                            "system_mic_no_hotkey",
                            serde_json::json!({ "code": code })
                        );
                    } else if hold_mode {
                        crate::commands::send_voice_keys(&hotkey, true, true);
                        // 给输入法一点时间切到语音输入，再开麦克风。
                        std::thread::sleep(std::time::Duration::from_millis(120));
                    } else {
                        crate::commands::click_voice_keys(&hotkey);
                        std::thread::sleep(std::time::Duration::from_millis(120));
                    }
                    if !voice_keys.is_empty() {
                        if hold_mode {
                            crate::commands::send_voice_keys(&voice_keys, true, true);
                        } else {
                            crate::commands::click_voice_keys(&voice_keys);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(60));
                    }
                    if hold_mode {
                        mic_hotkey = hotkey;
                        mic_voice_keys = voice_keys;
                        mic_click_stop.clear();
                    } else {
                        mic_hotkey.clear();
                        mic_voice_keys.clear();
                        mic_click_stop = voice_keys;
                    }
                    match crate::system_mic::start(system_mic_device()) {
                        Ok(name) => crate::voice_diagnostics::voice_trace!(
                            "system_mic_start",
                            serde_json::json!({ "code": code, "device": name })
                        ),
                        Err(error) => crate::voice_diagnostics::voice_trace!(
                            "system_mic_failed",
                            serde_json::json!({ "code": code, "error": error })
                        ),
                    }
                    mic_codes.insert(code);
                    held.insert(code, Instant::now());
                    continue;
                }
                // 「按下」动作：按下就执行，和单击/双击/长按互不影响
                fire(code, "press");
                if matches!(pending_single, Some((pending, _)) if pending == code) {
                    // 双击：第二次按下即触发，随后的抬起不再算单击
                    pending_single = None;
                    consumed.insert(code);
                    fire(code, "double_click");
                    held.insert(code, Instant::now());
                    continue;
                }
                if pending_single.is_some() {
                    // 换了一个键：先把上一个的单击结算掉
                    if let Some((other, _)) = pending_single.take() {
                        fire(other, "single_click");
                    }
                }
                fired_long.remove(&code);
                held.insert(code, Instant::now());
            }
            Ok(Event::Up(code)) => {
                // 被并入同一次按下的附带键：抬起也不处理，否则会多出一个「弹起」动作。
                if grouped.remove(&code).is_some() {
                    continue;
                }
                held.remove(&code);
                if mic_codes.remove(&code) {
                    crate::system_mic::stop();
                    if !mic_click_stop.is_empty() {
                        let keys = std::mem::take(&mut mic_click_stop);
                        crate::commands::click_voice_keys(&keys);
                    }
                    if !mic_voice_keys.is_empty() {
                        let keys = std::mem::take(&mut mic_voice_keys);
                        crate::commands::send_voice_keys(&keys, false, true);
                    }
                    if !mic_hotkey.is_empty() {
                        let keys = std::mem::take(&mut mic_hotkey);
                        crate::commands::send_voice_keys(&keys, false, true);
                    }
                    crate::voice_diagnostics::voice_trace!(
                        "system_mic_stop",
                        serde_json::json!({ "code": code })
                    );
                    continue;
                }
                // 「弹起」动作
                fire(code, "release");
                if fired_long.remove(&code) {
                    continue;
                }
                if consumed.remove(&code) {
                    continue;
                }
                pending_single = Some((code, Instant::now()));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// 录制按键期间置位：只观察，不把动作注入到前台程序（否则会误触发微信等应用）。
pub(crate) static DISPATCH_MUTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 这个 code 在设备档案里有没有对应的键名（没配动作的附带键不该抢走主导权）。
fn mapped_key(code: u16) -> Option<String> {
    let guard = CONFIG.lock().ok()?;
    let config = guard.as_ref()?;
    config
        .map
        .iter()
        .find(|(mapped, _)| *mapped == code)
        .map(|(_, name)| name.clone())
}

/// 解析这个按键在某个手势下的动作：应用配置优先，其次全局。
fn resolve(code: u16, gesture: &str) -> Option<(tauri::AppHandle, String, Value)> {
    let guard = CONFIG.lock().unwrap();
    let config = guard.as_ref()?;
    let (_, key) = config.map.iter().find(|(mapped, _)| *mapped == code)?;
    let foreground = crate::app_profiles::foreground_process();
    if let Some(action) = foreground
        .as_ref()
        .and_then(|process| {
            crate::app_profiles::binding_for(&config.device_id, process, key, gesture)
        })
    {
        return Some((config.app.clone(), key.clone(), action));
    }
    let action = binding_for(config, key, gesture)?.clone();
    Some((config.app.clone(), key.clone(), action))
}

/// 这个键是不是绑成了「启动系统拾音」，是就按下开始、松开结束。
fn is_system_mic(code: u16) -> bool {
    resolve(code, "single_click")
        .map(|(_, _, action)| action.get("kind").and_then(Value::as_str) == Some("system_mic_hold"))
        .unwrap_or(false)
}

fn system_mic_device() -> Option<String> {
    let path = crate::commands::local_root().join("settings.json");
    let text = std::fs::read_to_string(path).ok()?;
    let document: Value = serde_json::from_str(&text).ok()?;
    document
        .get("system_mic")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|name| !name.trim().is_empty())
}

/// 「绑定键值」按住时的重复发送开关（SendInput 不会像物理键盘那样自动重复）。
static BIND_REPEAT: std::sync::Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> =
    std::sync::Mutex::new(None);

fn stop_bind_repeat() {
    if let Some(flag) = BIND_REPEAT.lock().unwrap().take() {
        flag.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// 长按手势里按下的键：一直压着（系统连续重复），遥控器松开时抬起。
static HELD_KEYS: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());

fn release_held_keys() {
    let keys = HELD_KEYS
        .lock()
        .map(|mut guard| std::mem::take(&mut *guard))
        .unwrap_or_default();
    for code in keys.iter().rev() {
        crate::commands::send_virtual_key(*code, false);
    }
}

/// 语音键的「按下 / 弹起」动作：语音键不走 HID 派发，由语音链路在开始/结束时调用。
/// 从磁盘直接读语音键的动作：不依赖内存配置，保存后立即生效。
/// 旧数据用 mic；新录制的 ATVV 语音键派生为 atvv，带 HID usage 的语音键派生为
/// hid-xxxx。以设备档案里标成 voice 的按钮键名为准，同时兼容两个历史键名。
fn voice_binding_keys(device_id: &str) -> Vec<String> {
    let mut keys = vec!["mic".to_string(), "atvv".to_string()];
    for device in crate::commands::load_custom_devices() {
        if device.get("id").and_then(Value::as_str) != Some(device_id) {
            continue;
        }
        let Some(buttons) = device.get("buttons").and_then(Value::as_array) else {
            break;
        };
        for button in buttons {
            if button.get("role").and_then(Value::as_str) != Some("voice") {
                continue;
            }
            let Some(key) = button.get("key").and_then(Value::as_str) else {
                continue;
            };
            if !key.is_empty() && !keys.iter().any(|known| known == key) {
                keys.push(key.to_string());
            }
        }
        break;
    }
    keys
}

fn voice_action_from_disk(gesture: &str) -> Option<Value> {
    // 只看当前这只遥控器自己的绑定，不扫别的设备。
    let device_id = current_device_id()?;
    let record = crate::key_bindings::record(&device_id)?;
    let keys = voice_binding_keys(&device_id);
    let found = keys.iter().find_map(|key| {
        if gesture == "single_click" {
            record.get("bindings").and_then(|b| b.get(key.as_str()))
        } else {
            record
                .get("secondary_bindings")
                .and_then(|b| b.get(gesture))
                .and_then(|b| b.get(key.as_str()))
        }
    });
    found.cloned()
}

/// 语音键当前是不是「默认行为」模式（没有自定义动作）。
///
/// 前台应用有覆盖时以应用的为准：应用把语音键配成自定义事件时，
/// 既不做本地识别，也不弹录音动效。
pub fn voice_key_is_default() -> bool {
    let gesture = "single_click";
    let foreground = crate::app_profiles::foreground_process();
    if let Some(device_id) = current_device_id() {
        let keys = voice_binding_keys(&device_id);
        if let Some(action) = foreground.as_ref().and_then(|process| {
            keys.iter().find_map(|key| {
                crate::app_profiles::binding_for(&device_id, process, key, gesture)
            })
        }) {
            return action.get("kind").and_then(Value::as_str) == Some("voice_default");
        }
    }
    voice_action_from_disk(gesture)
        .map(|action| action.get("kind").and_then(Value::as_str) == Some("voice_default"))
        .unwrap_or(true)
}

pub fn run_voice_hook(phase: &str) {
    // 录制信号期间只观察，不执行语音键绑定的动作（切虚拟麦克风、触发输入法等）。
    if DISPATCH_MUTED.load(std::sync::atomic::Ordering::Relaxed) {
        crate::voice_diagnostics::voice_trace!(
            "voice_hook_muted",
            json!({ "phase": phase })
        );
        return;
    }
    let gesture = if phase == "start" { "press" } else { "release" };
    // 前台应用有覆盖就用应用的，否则用全局。
    let foreground = crate::app_profiles::foreground_process();
    let keys = current_device_id()
        .map(|device_id| voice_binding_keys(&device_id))
        .unwrap_or_else(|| vec!["mic".to_string(), "atvv".to_string()]);
    let app_action = current_device_id().and_then(|device_id| {
        foreground.as_ref().and_then(|process| {
            keys.iter().find_map(|key| {
                crate::app_profiles::binding_for(&device_id, process, key, gesture)
            })
        })
    });
    let action = match app_action {
        Some(action) => action,
        None => match voice_action_from_disk(gesture) {
            Some(action) => action,
            None => {
                let guard = CONFIG.lock().unwrap();
                let Some(config) = guard.as_ref() else {
                    crate::voice_diagnostics::voice_trace!("voice_hook_none", json!({"phase": phase}));
                    return;
                };
                match keys
                    .iter()
                    .find_map(|key| binding_for(config, key, gesture))
                {
                    Some(action) => action.clone(),
                    None => {
                        crate::voice_diagnostics::voice_trace!("voice_hook_none", json!({"phase": phase}));
                        return;
                    }
                }
            }
        }
    };
    if action.get("kind").and_then(Value::as_str) == Some("voice_default") {
        crate::voice_diagnostics::voice_trace!("voice_hook_skip", json!({"phase": phase}));
        return;
    }
    crate::voice_diagnostics::voice_trace!(
        "voice_hook",
        json!({"phase": phase, "kind": action.get("kind").and_then(Value::as_str)})
    );
    if let Some(app) = app_handle() {
        execute(&app, "mic", &action, gesture);
    }
}

fn fire(code: u16, gesture: &str) {
    // 同一个物理按键可能同时从两条路进来（Windows 翻译的 VK + 滤镜上报的 usage），
    // 按「键名 + 手势」在几十毫秒内去重，避免动作被触发两次。
    {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        static RECENT: Mutex<Option<Vec<((String, String), Instant)>>> = Mutex::new(None);
        let now = Instant::now();
        let mut guard = match RECENT.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        let entries = guard.get_or_insert_with(Vec::new);
        entries.retain(|(_, at)| now.duration_since(*at) < Duration::from_millis(80));
        // 只有解析出键名时才去重；解析不到就走正常流程（后续会记 unmapped）。
        let key_name = resolve(code, gesture).map(|(_, key, _)| key);
        if let Some(key) = key_name {
            let entry = (key.clone(), gesture.to_string());
            if entries.iter().any(|(existing, _)| *existing == entry) {
                crate::voice_diagnostics::voice_trace!(
                    "dispatch_deduped",
                    serde_json::json!({ "code": code, "key": key, "gesture": gesture })
                );
                return;
            }
            entries.push((entry, now));
        }
    }
    // 事件日志：去重后每个真实手势都记一笔，按设备分文件保存。
    crate::commands::log_event(
        &current_device_id().unwrap_or_default(),
        "gesture",
        serde_json::json!({
            "code": code,
            "key": mapped_key(code).unwrap_or_default(),
            "gesture": gesture,
        }),
    );
    // 遥控器一松开，先把长按压着的键抬起来。
    if gesture == "release" {
        release_held_keys();
    }
    // 「绑定键值」：整个键当成键盘上的那个键——按下就压住、松开就抬起，
    // 单击/双击/长按都由系统按真实按键的节奏自然产生。
    if let Some((_, _, action)) = resolve(code, "single_click") {
        if action.get("kind").and_then(Value::as_str) == Some("bind_key") {
            let vk = action
                .get("keys")
                .and_then(Value::as_array)
                .and_then(|keys| keys.first())
                .and_then(Value::as_str)
                .and_then(key_code);
            if let Some(vk) = vk {
                if gesture == "press" {
                    release_held_keys();
                    stop_bind_repeat();
                    crate::commands::send_virtual_key(vk, true);
                    // 合成按键不会自动重复：按住期间自己按系统节奏补发 keydown。
                    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
                    if let Ok(mut guard) = BIND_REPEAT.lock() {
                        *guard = Some(flag.clone());
                    }
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(450));
                        while flag.load(std::sync::atomic::Ordering::SeqCst) {
                            crate::commands::send_virtual_key(vk, true);
                            std::thread::sleep(std::time::Duration::from_millis(40));
                        }
                    });
                } else if gesture == "release" {
                    stop_bind_repeat();
                    crate::commands::send_virtual_key(vk, false);
                }
                crate::voice_diagnostics::voice_trace!(watch "action_bind_key",
                    json!({"code": code, "gesture": gesture, "vk": vk}));
            }
            return;
        }
    }
    if DISPATCH_MUTED.load(std::sync::atomic::Ordering::Relaxed) {
        crate::voice_diagnostics::voice_trace!(
            "dispatch_muted",
            serde_json::json!({ "code": code, "gesture": gesture })
        );
        return;
    }
    let action = {
        let guard = CONFIG.lock().unwrap();
        let Some(config) = guard.as_ref() else {
            crate::voice_diagnostics::voice_trace!(
                "dispatch_no_config",
                serde_json::json!({ "code": code, "gesture": gesture })
            );
            return;
        };
        let Some((_, key)) = config.map.iter().find(|(mapped, _)| *mapped == code) else {
            crate::voice_diagnostics::voice_trace!(
                "dispatch_unmapped",
                serde_json::json!({ "code": code, "gesture": gesture })
            );
            return;
        };
        // 应用级映射优先：前台进程命中应用配置时用它的动作，否则回落到全局。
        let foreground = crate::app_profiles::foreground_process();
        let app_action = foreground.as_ref().and_then(|process| {
            crate::app_profiles::binding_for(&config.device_id, process, key, gesture)
        });
        if let Some(action) = app_action {
            crate::voice_diagnostics::voice_trace!(
                "dispatch_fire_app",
                serde_json::json!({
                    "code": code,
                    "key": key,
                    "gesture": gesture,
                    "process": foreground
                })
            );
            (config.app.clone(), key.clone(), action)
        } else {
            let Some(action) = binding_for(config, key, gesture) else {
                crate::voice_diagnostics::voice_trace!(
                    "dispatch_unbound",
                    serde_json::json!({ "code": code, "key": key, "gesture": gesture })
                );
                return;
            };
            crate::voice_diagnostics::voice_trace!(
                "dispatch_fire",
                serde_json::json!({ "code": code, "key": key, "gesture": gesture })
            );
            (config.app.clone(), key.clone(), action.clone())
        }
    };
    let (app, key, action) = action;
    // 空动作等于没绑定：不执行、不记日志，事件不响应。
    if is_noop(&action) {
        crate::voice_diagnostics::voice_trace!(
            "dispatch_unbound",
            serde_json::json!({ "code": code, "key": key, "gesture": gesture })
        );
        return;
    }
    let kind = action.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
    let started = std::time::Instant::now();
    let _ = crate::commands::kd_trace(
        "action_begin".into(),
        serde_json::json!({ "key": key, "gesture": gesture, "kind": kind }),
    );
    execute(&app, &key, &action, gesture);
    let _ = crate::commands::kd_trace(
        "action_done".into(),
        serde_json::json!({ "key": key, "gesture": gesture, "kind": kind, "ms": started.elapsed().as_millis() }),
    );
}

fn execute(app: &tauri::AppHandle, key: &str, action: &Value, gesture: &str) {
    let kind = action.get("kind").and_then(Value::as_str).unwrap_or("");
    let combo: Vec<u16> = match kind {
        "return" => vec![0x0D],
        "escape" => vec![0x1B],
        "delete_backward" => vec![0x08],
        "arrow_up" => vec![0x26],
        "arrow_down" => vec![0x28],
        "arrow_left" => vec![0x25],
        "arrow_right" => vec![0x27],
        "context_menu" => vec![0x5D],
        "play_pause" => vec![0xB3],
        "system_volume_up" => vec![0xAF],
        "system_volume_down" => vec![0xAE],
        "system_volume_mute" => vec![0xAD],
        "show_desktop" => vec![0x5B, 0x44],
        "app_switcher" => vec![0x12, 0x09],
        "keys" | "key_combo" => action
            .get("keys")
            .and_then(Value::as_array)
            .map(|keys| keys.iter().filter_map(|k| key_code(k.as_str()?)).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    // 长按手势里的按键 = 持续发送：按下不放，等遥控器松开再抬。
    if gesture == "long_press" && matches!(kind, "keys" | "key_combo") && !combo.is_empty() {
        release_held_keys();
        for code in &combo {
            crate::commands::send_virtual_key(*code, true);
        }
        if let Ok(mut guard) = HELD_KEYS.lock() {
            *guard = combo.clone();
        }
        crate::voice_diagnostics::voice_trace!(watch "action_hold_keys",
            json!({"key": key, "keys": combo}));
        return;
    }

    if !combo.is_empty() {
        for code in &combo {
            crate::commands::send_virtual_key(*code, true);
        }
        std::thread::sleep(Duration::from_millis(12));
        for code in combo.iter().rev() {
            crate::commands::send_virtual_key(*code, false);
        }
        crate::voice_diagnostics::voice_trace!(watch "action_keys",
            json!({"key": key, "kind": kind, "keys": combo}));
        return;
    }

    match kind {
        "open_application" => {
            if let Some(target) = action.get("target").and_then(Value::as_str) {
                // 走 ShellExecuteW：不经过 cmd，也就不会拉起 conhost。
                if crate::platform::launch(target).is_ok() {
                    crate::uia::focus_first_text_box_after_launch(target);
                }
                crate::voice_diagnostics::voice_trace!(watch "action_launch",
                    json!({"key": key, "kind": kind}));
            }
        }
        "send_text" => {
            if let Some(text) = action.get("text").and_then(Value::as_str) {
                if !text.is_empty() {
                    let _ = crate::commands::kd_send_text(text.to_string());
                    crate::voice_diagnostics::voice_trace!(watch "action_send_text",
                        json!({"key": key, "len": text.chars().count()}));
                }
            }
        }
        "local_asr_toggle" => {
            // 一个开关：开 → 开始本地识别会话；关 → 收尾并上屏。
            // 音频来源由别的动作决定：遥控器语音键（ATVV）或「系统麦克风」。
            let running = crate::asr::forced_active();
            if running {
                crate::audio_bus::set_asr_sink(false);
                crate::overlay::set_visible(false);
                crate::asr::capture_finish_remote();
            } else {
                // 总线要显式打开这一路，否则麦克风的采样根本不会送到识别端。
                crate::audio_bus::set_asr_sink(true);
                crate::asr::capture_start_remote();
                crate::overlay::set_visible(true);
            }
            crate::voice_diagnostics::voice_trace!(watch "action_local_asr_toggle",
                json!({"key": key, "was_running": running}));
        }
        "system_mic_toggle" => {
            // 按下即切换：开 → 关，关 → 开（切输入法 + 开麦）
            let state = crate::commands::kd_system_mic_toggle();
            crate::voice_diagnostics::voice_trace!(watch "action_system_mic_toggle",
                json!({"key": key, "state": state}));
        }
        "voice_input_toggle" => {
            // 按下即切换：开 → 关，关 → 开（切输入法 + 点一下语音输入键）
            let state = crate::commands::kd_voice_input_toggle();
            crate::voice_diagnostics::voice_trace!(watch "action_voice_input_toggle",
                json!({"key": key, "state": state}));
        }
        "set_virtual_mic" => {
            let result = crate::commands::kd_use_virtual_mic();
            crate::voice_diagnostics::voice_trace!(watch "action_virtual_mic",
                json!({"key": key, "ok": result.is_ok()}));
        }
        "restore_mic" => {
            let result = crate::commands::kd_set_default_mic(String::new());
            crate::voice_diagnostics::voice_trace!(watch "action_restore_mic",
                json!({"key": key, "ok": result.is_ok()}));
        }
        "ui_click" => {
            let window = action.get("window").and_then(Value::as_str).unwrap_or("");
            let name = action.get("name").and_then(Value::as_str).unwrap_or("");
            let timeout = action.get("timeoutMs").and_then(Value::as_u64);
            if !window.is_empty() && !name.is_empty() {
                let result = crate::uia::kd_ui_click(
                    window.to_string(),
                    name.to_string(),
                    false,
                    timeout,
                    action.get("foregroundOnly").and_then(Value::as_bool),
                );
                crate::voice_diagnostics::voice_trace!(watch "action_ui_click",
                    json!({"key": key, "window": window, "name": name, "ok": result.is_ok()}));
            }
        }
        "sequence" => {
            // 原生步骤（切麦克风、开关识别、按键……）直接在后台执行。以前整段丢给前端，
            // 窗口没准备好或不在前台时等于什么都没做 —— 语音键按了没反应就是这么来的。
            // 只有脚本步骤才需要前端 Worker。
            let steps = action
                .get("steps")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for step in &steps {
                execute(app, key, step, gesture);
            }
            crate::voice_diagnostics::voice_trace!(watch "action_sequence",
                json!({"key": key, "steps": steps.len()}));
        }
        "run_script" => {
            // 脚本在后台用内置 QuickJS 执行（不依赖用户装 Node，也不依赖前端窗口是否活着）。
            // 放到独立线程：脚本里可能有 sleep，不能卡住按键分发。
            let target = action
                .get("fn")
                .or_else(|| action.get("script"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !target.is_empty() {
                let label = key.to_string();
                std::thread::Builder::new()
                    .name("voxline-script".into())
                    .spawn(move || {
                        let result = crate::script_engine::run_exported(&target);
                        crate::voice_diagnostics::voice_trace!(
                            "script_done",
                            json!({
                                "key": label,
                                "fn": target,
                                "ok": result.is_ok(),
                                "detail": result.err().unwrap_or_default(),
                            })
                        );
                    })
                    .ok();
            }
        }
        "disabled" | "" => {}
        other => {
            crate::voice_diagnostics::voice_trace!(watch "action_unsupported",
                json!({"key": key, "kind": other}));
        }
    }
}

fn key_code(name: &str) -> Option<u16> {
    let upper = name.trim().to_ascii_uppercase();
    let code = match upper.as_str() {
        "CTRL" | "CONTROL" => 0x11,
        "SHIFT" => 0x10,
        "ALT" => 0x12,
        "WIN" | "META" => 0x5B,
        "ENTER" | "RETURN" => 0x0D,
        "ESC" | "ESCAPE" => 0x1B,
        "SPACE" | " " => 0x20,
        "TAB" => 0x09,
        "BACKSPACE" => 0x08,
        "DELETE" => 0x2E,
        "UP" => 0x26,
        "DOWN" => 0x28,
        "LEFT" => 0x25,
        "RIGHT" => 0x27,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" | "PGUP" => 0x21,
        "PAGEDOWN" | "PGDN" => 0x22,
        _ if upper.len() == 1 && upper.as_bytes()[0].is_ascii_uppercase() => {
            upper.as_bytes()[0] as u16
        }
        _ if upper.len() == 1 && upper.as_bytes()[0].is_ascii_digit() => upper.as_bytes()[0] as u16,
        _ if upper.starts_with('F') && upper[1..].parse::<u16>().is_ok() => {
            let number: u16 = upper[1..].parse().unwrap_or(0);
            if (1..=24).contains(&number) {
                0x70 + number - 1
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_resolve_to_virtual_keys() {
        assert_eq!(key_code("Ctrl"), Some(0x11));
        assert_eq!(key_code("win"), Some(0x5B));
        assert_eq!(key_code("A"), Some(0x41));
        assert_eq!(key_code("F5"), Some(0x74));
        assert_eq!(key_code("Enter"), Some(0x0D));
        assert_eq!(key_code("那不存在的键"), None);
    }

    #[test]
    fn secondary_gestures_read_from_the_same_record() {
        let bindings = json!({
            "bindings": { "ok": { "kind": "return" } },
            "secondary_bindings": { "long_press": { "ok": { "kind": "escape" } } }
        });
        assert_eq!(
            bindings
                .get("bindings")
                .and_then(|v| v.get("ok"))
                .and_then(|v| v.get("kind"))
                .and_then(Value::as_str),
            Some("return")
        );
        assert_eq!(
            bindings
                .get("secondary_bindings")
                .and_then(|v| v.get("long_press"))
                .and_then(|v| v.get("ok"))
                .and_then(|v| v.get("kind"))
                .and_then(Value::as_str),
            Some("escape")
        );
    }
}
