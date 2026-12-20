//! Push-to-talk over RC003 keyboard edges and ATVV audio.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use crate::commands::send_voice_keys;
use crate::device_input::VoiceMode;
use crate::voice_audio::{self as audio, Health};
use crate::voice_diagnostics::voice_trace;
use crate::voice_gatt::{self as gatt, GattCommand, GattEvent};
use crate::voice_hid;
use crate::tap::{Controller, FilterEvent};

pub use audio::cable_endpoints;

const GET_CAPS: [u8; 6] = [0x0a, 1, 0, 0, 3, 3];
const OPEN_TIMEOUT: Duration = Duration::from_secs(4);
const HOLD_TIMEOUT: Duration = Duration::from_secs(125);
// 点按式遥控器（如 Google G9N9N）由 ATVV 停流结束会话，说多久都不该被截断。
const AUDIO_HOLD_TIMEOUT: Duration = Duration::from_secs(1800);
const LATE_AUDIO: Duration = Duration::from_millis(300);

#[derive(Default)]
struct Status {
    state: String,
    detail: String,
    device: String,
    /// 已连接设备的蓝牙地址，用来和自定义设备档案里的 input.address 对应。
    address: String,
    sample_rate: u32,
    frames: u64,
    connected: bool,
}

impl Status {
    fn snapshot(&self) -> Value {
        json!({ "state": self.state, "detail": self.detail, "device": self.device,
                "address": self.address,
                "sample_rate": self.sample_rate, "frames": self.frames, "connected": self.connected })
    }
}

static STATUS: Mutex<Option<Status>> = Mutex::new(None);
// 录制期间把 ATVV 控制通道的每一条报文都当信号上报。
static CAPTURE_SIGNALS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_signal_capture(on: bool) {
    CAPTURE_SIGNALS.store(on, std::sync::atomic::Ordering::Relaxed);
}
// The owner of a Bluetooth link and the voice thread are replaced together.
static TRANSITION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
/// 语音待命：按设置连选中的 BLE 遥控器，断了退避重试，遥控器按醒立刻抢连。
/// 全部在 Rust 侧跑 —— 窗口只是配置界面，运行时不能依赖它。
static STANDBY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 遥控器被按醒：待命下一轮立刻抢连，不等退避。
static WAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 待命线程是否在跑（线程自己置位和清位）：待命被关掉后线程会退出，之后再启用要重新起一个。
static STANDBY_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 托盘加载动效要不要等语音链路：启动时按设置决定（开了自动运行服务且选了 BLE 语音遥控器）。
static VOICE_EXPECTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 上面的判断是否已经做过（还没判断时托盘要继续等）。
static VOICE_DECIDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 语音链路和 tap 过滤都已就绪（现在按语音键就能说话）。
static VOICE_SESSION_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 托盘加载动效能否结束：语音待命的设置已经判断完，且不需要等语音链路，或链路+tap 已经就绪。
pub fn startup_voice_ready() -> bool {
    use std::sync::atomic::Ordering;
    if !VOICE_DECIDED.load(Ordering::SeqCst) {
        return false;
    }
    if !VOICE_EXPECTED.load(Ordering::SeqCst) {
        return true;
    }
    VOICE_SESSION_READY.load(Ordering::SeqCst)
}

struct Session {
    tx: Sender<GattEvent>,
    worker: std::thread::JoinHandle<()>,
}

fn publish(app: &AppHandle, state: &str, detail: &str, rate: u32, connected: bool) {
    let snapshot = {
        let mut slot = STATUS.lock().unwrap();
        let status = slot.get_or_insert_with(Status::default);
        status.state = state.into();
        status.detail = detail.into();
        status.sample_rate = rate;
        status.connected = connected;
        status.snapshot()
    };
    let _ = app.emit("kd-voice", snapshot);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Trigger {
    Physical,
    Control,
    AudioFallback,
    Manual,
}

impl Trigger {
    fn ends_on_audio_stop(self) -> bool {
        self != Trigger::Physical
    }
}

struct Hold {
    keys: Vec<u16>,
    /// 输入法自己的语音输入快捷键（可为空）
    extra: Vec<u16>,
    /// 长按模式（输入法语音键按住说话）还是点按模式（开始点一次，结束再点一次）。
    hold_mode: bool,
    /// 这次按住临时把系统默认录音设备切到了虚拟声卡，结束时切回原来的麦克风。
    restore_mic: bool,
    trigger: Trigger,
    started: Instant,
    health: Health,
    frames: u64,
}

impl Drop for Hold {
    fn drop(&mut self) {
        if self.hold_mode {
            // 长按模式：开始时只发按下，结束录音发弹起。
            if !self.extra.is_empty() {
                send_voice_keys(&self.extra, false, true);
            }
            if !self.keys.is_empty() {
                send_voice_keys(&self.keys, false, true);
            }
        } else if !self.extra.is_empty() {
            // 点按模式：结束时再点一次输入法语音键，通知它停止。
            crate::commands::click_voice_keys(&self.extra);
        }
        if self.restore_mic {
            let _ = crate::commands::kd_set_default_mic(String::new());
        }
        crate::key_shield::set_holding(false);
        eprintln!(
            "[voxline] voice shortcut up ({:?}; native call returned)",
            self.trigger
        );
    }
}

/// 点按模式的状态：未开始 / 正在录 / 松手后已续录。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToggleState {
    Idle,
    Recording,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TapRoute {
    Legacy,
    Waiting,
    Ready { down: bool },
    Failed,
}

impl TapRoute {
    fn edge(&mut self, down: bool) -> bool {
        let Self::Ready { down: held } = self else {
            return false;
        };
        if *held == down {
            return false;
        }
        *held = down;
        true
    }

    fn pause(&mut self) -> bool {
        let held = matches!(self, Self::Ready { down: true });
        *self = Self::Waiting;
        held
    }

    fn uses_legacy_triggers(self) -> bool {
        self == Self::Legacy
    }
}

struct Voice {
    app: AppHandle,
    tx: Sender<GattEvent>,
    attempt: u64,
    rate: u32,
    version: u16,
    stream: Option<u8>,
    hold: Option<Hold>,
    block_audio_until: Option<Instant>,
    decoder: Decoder,
    tap: TapRoute,
    controller: Option<Controller>,
    address: u64,
    mode: VoiceMode,
    trigger: crate::device_input::VoiceTrigger,
    toggle: ToggleState,
    /// 设备档案：tap 过滤组件启动失败时要拿它重试。
    profile: crate::device_input::Input,
    /// 下次重试启动 tap 过滤组件的时间。
    tap_retry_at: Option<Instant>,
}

impl Voice {
    fn begin(&mut self, trigger: Trigger) -> Result<(), String> {
        voice_trace!(watch "voice_trigger", json!({"source": format!("{trigger:?}"), "stream": self.stream, "held_by": self.hold.as_ref().map(|hold| format!("{:?}", hold.trigger))}));
        if let Some(hold) = self.hold.as_mut() {
            voice_trace!(
                "voice_trigger_merged",
                json!({"attempt": self.attempt, "existing_source": format!("{:?}", hold.trigger), "new_source": format!("{trigger:?}")})
            );
            if trigger == Trigger::Physical {
                hold.trigger = Trigger::Physical;
            }
            return Ok(());
        }
        if trigger == Trigger::AudioFallback
            && self
                .block_audio_until
                .is_some_and(|until| Instant::now() < until)
        {
            voice_trace!(
                "voice_trigger_ignored",
                json!({"source": "AudioFallback", "reason": "late_audio_after_release"})
            );
            return Ok(());
        }
        // 切输入法：设置里选了具体输入法就走 TSF 系统接口（不发按键），
        // 否则退回快捷键；两者都没配就一个字都不发。
        // 本地模型接管时：完全不碰输入法，音频交给离线识别
        let local_model = crate::asr::active();
        // 音源被关掉时，语音键什么都不做。
        if !crate::audio_bus::remote_source() {
            voice_trace!("voice_source_disabled", json!({"trigger": format!("{trigger:?}")}));
            return Ok(());
        }
        let keys = if local_model {
            Vec::new()
        } else {
            crate::commands::activate_ime()
        };
        let extra = if local_model {
            Vec::new()
        } else {
            crate::commands::voice_input_keys()
        };
        publish(&self.app, "opening", "正在准备虚拟声卡…", self.rate, true);
        voice_trace!("voice_audio_prepare", json!({"attempt": self.attempt + 1}));
        let (_, health) = audio::prepare(true)?;
        voice_trace!(
            "voice_audio_prepared",
            json!({"attempt": self.attempt + 1, "healthy": health.load(std::sync::atomic::Ordering::Relaxed)})
        );
        if !health.load(std::sync::atomic::Ordering::Relaxed) {
            audio::finish(false);
            return Err("虚拟声卡播放流不可用".into());
        }
        // 输入法要从虚拟声卡（CABLE Output）录到遥控器语音：默认录音设备不是它时，
        // 按住期间临时切过去，松开后切回原来的麦克风（用户已长期设为虚拟声卡就不动）。
        let mut restore_mic = false;
        if !local_model && !crate::commands::default_input_is_virtual() {
            if crate::commands::kd_use_virtual_mic().is_ok() {
                restore_mic = true;
                voice_trace!("voice_mic_switched", json!({"to": crate::audio_defaults::default_input_name()}));
            }
        }
        let hold_mode = crate::commands::voice_input_holds();
        voice_trace!(watch "voice_shortcut_down", json!({"attempt": self.attempt + 1, "source": format!("{trigger:?}"), "hold": hold_mode}));
        if !keys.is_empty() {
            if hold_mode {
                send_voice_keys(&keys, true, true);
            } else {
                crate::commands::click_voice_keys(&keys);
            }
        }
        if !extra.is_empty() {
            // 输入法刚被切过来，稍等一下再按它自己的语音键。
            std::thread::sleep(std::time::Duration::from_millis(60));
            if hold_mode {
                send_voice_keys(&extra, true, true);
            } else {
                crate::commands::click_voice_keys(&extra);
            }
            if !local_model {
                // 排查：发完语音快捷键后输入法的语音窗口有没有弹出来（微信输入法窗口类名）。
                std::thread::spawn(|| {
                    let class: Vec<u16> = "wetype.flutter.setting"
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect();
                    let title: Vec<u16> = "语音输入"
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect();
                    let mut ever_visible = false;
                    let mut seen_at = 0u64;
                    let mut ctrl_down = false;
                    let mut win_down = false;
                    let started = Instant::now();
                    let mut hwnd: windows_sys::Win32::Foundation::HWND = std::ptr::null_mut();
                    while started.elapsed() < Duration::from_millis(900) {
                        if hwnd.is_null() {
                            hwnd = unsafe {
                                windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(
                                    class.as_ptr(),
                                    title.as_ptr(),
                                )
                            };
                        }
                        let visible = !hwnd.is_null()
                            && unsafe {
                                windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd)
                            } != 0;
                        if visible && !ever_visible {
                            ever_visible = true;
                            seen_at = started.elapsed().as_millis() as u64;
                        }
                        unsafe {
                            use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
                            ctrl_down |= GetAsyncKeyState(0x11) & 0x8000u16 as i16 != 0;
                            win_down |= GetAsyncKeyState(0x5B) & 0x8000u16 as i16 != 0;
                        }
                        std::thread::sleep(Duration::from_millis(30));
                        if ever_visible {
                            break;
                        }
                    }
                    let foreground = unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
                    };
                    crate::voice_diagnostics::voice_trace!(
                        "ime_voice_window",
                        json!({
                            "found": !hwnd.is_null(),
                            "visible": ever_visible,
                            "seen_ms": seen_at,
                            "ctrl_down_seen": ctrl_down,
                            "win_down_seen": win_down,
                            "foreground_is_voice": !hwnd.is_null() && foreground == hwnd,
                            "voice_hwnd": hwnd as usize,
                            "foreground": foreground as usize,
                        })
                    );
                });
            }
        }
        crate::asr::capture_start();
        // 这次按住用哪个处理模块：本地模型接管时走识别，否则走输入法。
        if local_model {
            crate::audio_bus::set_asr_hold(true);
        } else {
            crate::audio_bus::set_ime_hold(true);
        }
        let started = Instant::now();
        self.attempt += 1;
        // 按住期间不要换键盘钩子（钩子链顺序靠「后装先调用」，换了会断掉这次组合键）。
        crate::key_shield::set_holding(true);
        self.hold = Some(Hold {
            keys,
            extra,
            hold_mode,
            restore_mic,
            trigger,
            started,
            health,
            frames: 0,
        });
        self.block_audio_until = None;
        eprintln!(
            "[voxline] voice shortcut down ({trigger:?}; native call returned, IME unconfirmed)"
        );
        if local_model {
            let _ = crate::commands::kd_recording_overlay(true);
        }
        // 语音键的「按下」动作（例如点开程小帮的语音输入、切虚拟麦克风）
        crate::key_dispatch::run_voice_hook("start");
        publish(
            &self.app,
            "opening",
            "已请求听写，等待遥控器音频",
            self.rate,
            true,
        );
        if trigger != Trigger::AudioFallback && self.stream.is_none() {
            let mut command = vec![0x0c, 0];
            if self.version < 0x0100 {
                command.push(0);
            }
            gatt::send(GattCommand::MicOpen(command, self.attempt, self.tx.clone()))?;
        }
        Ok(())
    }

    fn end(&mut self, drain: bool) {
        let had_session = self.hold.is_some();
        let ended_physical = self
            .hold
            .as_ref()
            .is_some_and(|hold| hold.trigger == Trigger::Physical);
        if let Some(hold) = self.hold.as_ref() {
            voice_trace!(
                "voice_hold_ending",
                json!({"attempt": self.attempt, "source": format!("{:?}", hold.trigger), "frames": hold.frames, "stream": self.stream, "drain": drain})
            );
            audio::finish(drain);
            voice_trace!(watch "voice_shortcut_up", json!({"attempt": self.attempt}));
            self.hold = None;
        }
        self.stream = None;
        // 语音键的「弹起」动作
        if had_session {
            let _ = crate::commands::kd_recording_overlay(false);
            crate::key_dispatch::run_voice_hook("end");
            crate::asr::capture_finish(self.rate);
        }
        // 按住期间临时打开的处理模块到此为止（显式打开的不受影响）。
        crate::audio_bus::set_ime_hold(false);
        crate::audio_bus::set_asr_hold(false);
        // 物理松手后，遥控器可能还会补一个 ATVV 开流；点按式的下一次开流是用户主动行为。
        self.block_audio_until = ended_physical.then(|| Instant::now() + LATE_AUDIO);
        self.decoder = Decoder::default();
        self.toggle = ToggleState::Idle;
    }

    fn request_mic_open(&mut self) -> Result<(), String> {
        let mut command = vec![0x0c, 0];
        if self.version < 0x0100 {
            command.push(0);
        }
        gatt::send(GattCommand::MicOpen(command, self.attempt, self.tx.clone()))
    }

    /// 点按模式的结束：松快捷、关远端麦克风、清状态。
    fn toggle_finish(&mut self) -> Result<(), String> {
        let id = self.stream.unwrap_or(0);
        self.end(true);
        self.close_remote(id)?;
        self.ready("已结束听写请求");
        Ok(())
    }

    fn close_remote(&self, stream_id: u8) -> Result<(), String> {
        let mut bytes = vec![0x0d];
        if self.version >= 0x0100 {
            bytes.push(stream_id);
        }
        gatt::send(GattCommand::MicClose(bytes))
    }

    fn ready(&self, detail: &str) {
        publish(&self.app, "ready", detail, self.rate, true);
        Self::warm_audio_sink();
    }

    /// 连接就绪后先把虚拟声卡播放流打开：首次打开约 1 秒，
    /// 放在这里预热，按语音键时就能立刻回应遥控器，避免它提前结束会话。
    fn warm_audio_sink() {
        use std::sync::OnceLock;
        static WARMED: OnceLock<()> = OnceLock::new();
        if WARMED.get().is_some() {
            return;
        }
        let _ = WARMED.set(());
        std::thread::spawn(|| {
            match audio::prepare(false) {
                Ok((name, health)) => voice_trace!(
                    "voice_sink_prewarmed",
                    json!({"device": name, "healthy": health.load(std::sync::atomic::Ordering::Relaxed)})
                ),
                Err(error) => voice_trace!("voice_sink_prewarm_failed", json!({"error": error})),
            }
            audio::finish(false);
        });
    }

    fn release(&mut self, source: &str, drain: bool) -> Result<(), String> {
        voice_trace!(
            "voice_release_trigger",
            json!({"source": source, "has_hold": self.hold.is_some()})
        );
        let id = self.stream.unwrap_or(0);
        if self.hold.is_some() {
            self.end(drain);
            self.close_remote(id)?;
        }
        Ok(())
    }

    fn process_filter(&mut self, event: FilterEvent) -> Result<(), String> {
        if matches!(self.tap, TapRoute::Legacy | TapRoute::Failed) {
            return Ok(());
        }
        voice_trace!("tap_filter", json!({"event": format!("{event:?}")}));
        match event {
            FilterEvent::Probe { ioctl, input_length, output_length } => {
                crate::voice_diagnostics::voice_trace!(
                    "usage_probe",
                    json!({ "ioctl": ioctl, "in_len": input_length, "out_len": output_length })
                );
            }
            FilterEvent::Usage { usage, down } => {
                crate::voice_detect::note_usage(usage, down);
                // 遥控器刚发过键：usage 对不上边的键没有边沿可认领，
                // 靠这个时间窗口让钩子把紧随其后的系统按键吞掉。
                if down {
                    crate::key_shield::note_tap_press();
                }
                // 这个 usage 对应哪个虚拟键：运行时学到的优先，静态对照表兜底。
                let vk = crate::key_shield::note_tap_usage(usage, down)
                    .or_else(|| crate::commands::hid_usage_to_vk(usage));
                // 换算出的虚拟键喂给低层键盘钩子认领并吞掉：否则语音键（usage 0x3E = F5）
                // 之类会漏到前台窗口，刷新页面。
                if let Some(vk) = vk {
                    crate::key_shield::note_tap_edge(vk, down);
                }
                crate::voice_diagnostics::voice_trace!(
                    "usage_edge",
                    json!({ "usage": usage, "down": down, "vk": vk })
                );
                // usage 边沿同时喂给录制和单击/双击/长按分发。
                if let Some(app) = crate::key_dispatch::app_handle() {
                    use tauri::Emitter;
                    let _ = app.emit(
                        "kd-signal-raw",
                        json!({ "kind": "usage", "usage": usage, "down": down }),
                    );
                }
                crate::key_dispatch::handle(usage, down);
                // 档案里有些键是按虚拟键录的（菜单键 = VK 93、电源键 = VK 255），tap 报的是 HID usage。
                // 系统那份按键已经被钩子吞掉，原始输入到不了分发器，所以把虚拟键也喂一遍，
                // 否则这些键的绑定永远不触发。
                if let Some(vk) = vk {
                    if vk != usage {
                        crate::key_dispatch::handle(vk, down);
                    }
                }
            }
            FilterEvent::Waiting => {
                VOICE_SESSION_READY.store(false, std::sync::atomic::Ordering::SeqCst);
                if self.tap.pause() {
                    self.release("TapFilterUnavailable", false)?;
                }
                if self.hold.is_none() {
                    self.ready("ATVV 已就绪；等待语音键过滤组件确认所选遥控器");
                }
            }
            FilterEvent::Ready if self.tap == TapRoute::Waiting => {
                self.tap = TapRoute::Ready { down: false };
                VOICE_SESSION_READY.store(true, std::sync::atomic::Ordering::SeqCst);
                if self.hold.is_none() {
                    self.ready("已确认所选遥控器的语音键过滤，可按住语音键");
                }
            }
            FilterEvent::Edge { down } if self.tap.edge(down) => {
                if down {
                    self.begin(Trigger::Physical)?;
                } else {
                    self.release("TapFilter", true)?;
                    self.ready("语音键已松开，已结束听写请求");
                }
            }
            FilterEvent::Failed { detail } => {
                let held = self.tap.pause();
                self.controller = None;
                // 档案里的型号对不上这台设备时，退回 ATVV 触发，而不是把按键彻底关掉。
                let mismatched = matches!(
                    detail.as_str(),
                    "device_service_not_found" | "device_host_not_found"
                );
                self.tap = if mismatched {
                    voice_hid::route(Some(self.address), self.tx.clone());
                    TapRoute::Legacy
                } else {
                    TapRoute::Failed
                };
                // 退回 ATVV 触发算就绪；其余情况等 tap 重试成功（Ready）才算。
                VOICE_SESSION_READY.store(mismatched, std::sync::atomic::Ordering::SeqCst);
                let released = if held {
                    self.release("TapFilterFailed", false)
                } else {
                    Ok(())
                };
                if self.hold.is_none() {
                    self.ready(&if mismatched {
                        "这台遥控器与档案里的型号不符，已按 ATVV 触发".to_string()
                    } else {
                        format!("ATVV 已连接；遥控器语音键过滤未启用（{detail}）")
                    });
                }
                released?;
            }
            _ => {}
        }
        Ok(())
    }

    fn process(&mut self, event: GattEvent) -> Result<(), String> {
        match event {
            GattEvent::TapFilter(event) => self.process_filter(event)?,
            GattEvent::PhysicalMic(true) if self.trigger == crate::device_input::VoiceTrigger::Atvv => {
                self.begin(Trigger::Physical)?
            }
            GattEvent::PhysicalMic(false) if self.trigger == crate::device_input::VoiceTrigger::Atvv => {
                self.release("Physical", true)?;
                self.ready("语音键已松开，已结束听写请求");
            }
            GattEvent::PhysicalMic(_) => {}
            GattEvent::ManualClose => {
                self.release("Manual", true)?;
                self.ready("已结束听写请求");
            }
            GattEvent::ManualOpen => self.begin(Trigger::Manual)?,
            GattEvent::MicOpenFailed(attempt, error) => {
                // 点按模式下补发续流可能被拒；会话本身不受影响。
                voice_trace!(
                    "voice_mic_open_failed",
                    json!({"attempt": attempt, "reason": error, "mode": format!("{:?}", self.mode)})
                );
                if self.mode == VoiceMode::Hold && self.hold.is_some() && self.attempt == attempt {
                    return Err(error);
                }
            }
            GattEvent::Extend => {
                if let Some(id) = self.stream {
                    gatt::write(vec![0x0e, id])?;
                }
            }
            GattEvent::Notify { audio: true, data } => {
                // 录制语音键靠真实的音频帧认键：那时还没有语音会话（hold 为 None），
                // 帧也要算进去，否则没配成语音键的遥控器永远识别不出来。没在识别时是空操作。
                crate::voice_detect::note_audio();
                if let (Some(stream), Some(hold)) = (self.stream, self.hold.as_mut()) {
                    let samples = self.decoder.decode(&data, self.rate);
                    // 音源只负责发布：写虚拟声卡（输入法）还是喂识别，由处理模块自己决定。
                    crate::audio_bus::publish(&samples, self.rate);
                    if hold.frames == 0 {
                        voice_trace!(
                            "voice_first_audio",
                            json!({"attempt": self.attempt, "stream": stream, "source": format!("{:?}", hold.trigger)})
                        );
                    }
                    hold.frames += 1;
                    let mut slot = STATUS.lock().unwrap();
                    if let Some(status) = slot.as_mut() {
                        status.frames += 1;
                    }
                }
            }
            GattEvent::Notify { audio: false, data } => {
                if CAPTURE_SIGNALS.load(std::sync::atomic::Ordering::Relaxed) {
                    let hex: String = data.iter().map(|b| format!("{b:02x}")).collect();
                    let _ = self
                        .app
                        .emit("kd-signal-raw", json!({ "kind": "atvv", "hex": hex }));
                }
                match data.as_slice() {
                    [0x08, ..] if self.trigger == crate::device_input::VoiceTrigger::Atvv => {
                        // 语音键的真实按下边沿：录制时单独上报一条，别靠 1.2 秒静默去猜。
                        if CAPTURE_SIGNALS.load(std::sync::atomic::Ordering::Relaxed) {
                            let _ = self.app.emit(
                                "kd-signal-raw",
                                json!({ "kind": "voice", "down": true }),
                            );
                        }
                        // 点按模式下这也是「用户按了一下」：有会话就结束，没有就开始。
                        if matches!(self.mode, VoiceMode::Toggle | VoiceMode::Both) {
                            if self.hold.is_some() {
                                self.toggle_finish()?;
                            } else {
                                self.begin(Trigger::Control)?;
                                self.request_mic_open()?;
                                self.toggle = ToggleState::Recording;
                            }
                        } else {
                            self.begin(Trigger::Control)?;
                        }
                    }
                    [0x04, reason, _, id, ..] => {
                        // RC003 can start streaming before either of the press notifications.
                        if self.trigger != crate::device_input::VoiceTrigger::Atvv
                            && self.hold.is_none()
                            && self
                                .block_audio_until
                                .is_some_and(|until| Instant::now() < until)
                        {
                            return Ok(());
                        }
                        // reason 0 是对主机 MIC_OPEN 的回声，不是用户又按了一次。
                        if self.mode == VoiceMode::Both && *reason != 0 {
                            let short = self
                                .hold
                                .as_ref()
                                .map(|hold| hold.started.elapsed() < std::time::Duration::from_millis(700))
                                .unwrap_or(false);
                            if short {
                                // 短按：当作「点了一下」，继续保持录音，等第二次按下再停。
                                return Ok(());
                            }
                        }
                        if matches!(self.mode, VoiceMode::Toggle | VoiceMode::Both) && *reason == 0 {
                            if self.stream.is_none() {
                                self.stream = Some(*id);
                                self.decoder = Decoder::default();
                            }
                            return Ok(());
                        }
                        if self.stream != Some(*id) {
                            self.stream = Some(*id);
                            self.decoder = Decoder::default();
                        }
                        if self.trigger == crate::device_input::VoiceTrigger::Atvv {
                            if self.mode == VoiceMode::Toggle && self.hold.is_some() {
                                self.toggle_finish()?;
                                return Ok(());
                            }
                            self.begin(Trigger::AudioFallback)?;
                            if self.mode == VoiceMode::Toggle {
                                // 立刻由主机接管收音：松手就不会把流停掉。
                                self.request_mic_open()?;
                                self.toggle = ToggleState::Recording;
                            }
                        }
                        if self.hold.is_some() {
                            publish(
                                &self.app,
                                "streaming",
                                "正在转发遥控器语音；输入法状态未确认",
                                self.rate,
                                true,
                            );
                        } else if self.trigger == crate::device_input::VoiceTrigger::Atvv {
                            self.stream = None;
                        }
                    }
                    [0x0a, _, _, _, hi, lo, index, ..] if self.stream.is_some() => {
                        self.decoder.sync(i16::from_be_bytes([*hi, *lo]), *index);
                    }
                    [0x00, reason, ..] => {
                        // reason != 0 是用户松手（0 是主机 MIC_CLOSE 的回声）。
                        if *reason != 0
                            && CAPTURE_SIGNALS.load(std::sync::atomic::Ordering::Relaxed)
                        {
                            let _ = self.app.emit(
                                "kd-signal-raw",
                                json!({ "kind": "voice", "down": false }),
                            );
                        }
                        voice_trace!(
                            "voice_audio_stop_dispatch",
                            json!({"stream": self.stream, "reason": reason, "held_by": self.hold.as_ref().map(|hold| format!("{:?}", hold.trigger))})
                        );
                        // 主机发 MIC_CLOSE 之后的回声停流，不代表用户松开。
                        if self.mode == VoiceMode::Both && *reason != 0 {
                            let short = self
                                .hold
                                .as_ref()
                                .map(|hold| hold.started.elapsed() < std::time::Duration::from_millis(700))
                                .unwrap_or(false);
                            if short {
                                // 短按：当作「点了一下」，继续保持录音，等第二次按下再停。
                                return Ok(());
                            }
                        }
                        if matches!(self.mode, VoiceMode::Toggle | VoiceMode::Both) && *reason == 0 {
                            return Ok(());
                        }
                        self.stream = None;
                        let owned = self
                            .hold
                            .as_ref()
                            .is_some_and(|hold| hold.trigger.ends_on_audio_stop());
                        if owned && self.mode == VoiceMode::Toggle {
                            // 用户松手：收音已由主机接管，只记状态，不结束会话。
                            if self.toggle == ToggleState::Recording {
                                self.toggle = ToggleState::Paused;
                                self.ready("持续听写中；再按一次语音键结束");
                            }
                        } else if owned {
                            self.end(true);
                            self.ready("ATVV 音频停止，已松开听写快捷键");
                        }
                    }
                    _ => {}
                }
            }
            GattEvent::Shutdown | GattEvent::Disconnected => unreachable!(),
        }
        Ok(())
    }

    /// tap 过滤组件启动失败时定时重试。常见原因是遥控器休眠时它的 WUDFHost 已经退出
    /// （控制端报 `host pid N is gone`）：链路本身是好的，但拿不到 usage 边沿，
    /// 语音键、主页键、返回键都会没反应。遥控器被按醒后宿主会重新起来，这时就能连上。
    fn retry_tap(&mut self) {
        if !matches!(self.tap, TapRoute::Failed) || self.controller.is_some() {
            return;
        }
        if self.tap_retry_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        self.tap_retry_at = Some(Instant::now() + Duration::from_secs(5));
        let Some(path) = Controller::configured_path() else {
            return;
        };
        match Controller::start(path, self.address, &self.profile, self.tx.clone()) {
            Ok(controller) => {
                self.controller = Some(controller);
                self.tap = TapRoute::Waiting;
                voice_trace!(
                    "tap_retry_started",
                    json!({"address": format!("{:012x}", self.address)})
                );
                self.ready("语音键过滤组件已启动");
            }
            Err(error) => {
                voice_trace!("tap_retry_failed", json!({"error": error.to_string()}));
            }
        }
    }

    fn tick(&mut self) -> Result<(), String> {
        self.retry_tap();
        let Some(hold) = self.hold.as_mut() else {
            return Ok(());
        };
        let now = Instant::now();
        if !hold.health.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("虚拟声卡播放中断".into());
        }
        let limit = match hold.trigger {
            Trigger::Physical | Trigger::Manual => HOLD_TIMEOUT,
            // 按住式和点按式共用同一条音频链路：点按的结束信号是 AUDIO_STOP。
            Trigger::Control | Trigger::AudioFallback => AUDIO_HOLD_TIMEOUT,
        };
        if now.duration_since(hold.started) >= limit {
            return Err("语音会话超时，已释放快捷键".into());
        }
        if self.stream.is_none()
            && hold.trigger != Trigger::Physical
            && now.duration_since(hold.started) >= OPEN_TIMEOUT
        {
            return Err("没有收到遥控器音频，已释放快捷键".into());
        }
        // 长按期间只发一次按下、结束发弹起，不再自动重发 Win 键：
        // 组合快捷键（Ctrl+Win）收到重复的 Win 按下会被输入法当成连续按键，语音窗口反而不弹。
        Ok(())
    }
}

fn event_loop(mut voice: Voice, events: Receiver<GattEvent>) {
    let detail = loop {
        let result = match events.recv_timeout(Duration::from_millis(10)) {
            Ok(GattEvent::Shutdown) => break "已断开",
            Ok(GattEvent::Disconnected) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                break "语音通道已断开"
            }
            Ok(event) => voice.process(event),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(()),
        }
        .and_then(|()| voice.tick());
        if let Err(error) = result {
            let id = voice.stream.unwrap_or(0);
            voice_trace!(
                "voice_failure",
                json!({"attempt": voice.attempt, "stream": voice.stream, "reason": error})
            );
            voice.end(false);
            eprintln!("[voxline] voice session error: {error}");
            if let Err(error) = voice.close_remote(id) {
                eprintln!("[voxline] voice close after error: {error}");
            }
            publish(&voice.app, "error", &error, voice.rate, true);
        }
    };
    voice.end(false);
    let _ = gatt::send(GattCommand::Disconnect);
    // 链路断了（遥控器休眠）：撤防低层钩子，避免实体键盘的候选键每次白等认领超时。
    crate::key_shield::disarm();
    voice_trace!("voice_link_closed", json!({"reason": detail}));
    VOICE_SESSION_READY.store(false, std::sync::atomic::Ordering::SeqCst);
    publish(&voice.app, "idle", detail, 0, false);
    // 链路断了：待命下一轮立刻重连，不等退避（用户明确停过时待命已关，这里是空操作）。
    standby_wake();
}

/// 经典蓝牙 HID 遥控器：没有 GATT/语音通道，只接管按键。
pub fn set_hid_status(app: &AppHandle, name: &str) {
    {
        let mut slot = STATUS.lock().unwrap();
        let status = slot.get_or_insert_with(Status::default);
        status.device = name.to_string();
        status.address = String::new();
    }
    publish(app, "connected", "HID 设备已接管按键", 0, true);
}

pub fn shutdown() {
    VOICE_SESSION_READY.store(false, std::sync::atomic::Ordering::SeqCst);
    // 语音链路断开后把按键屏蔽钩子撤防：否则候选键在实体键盘上每次都要白等认领超时。
    crate::key_shield::disarm();
    voice_hid::clear();
    if let Some(session) = SESSION.lock().unwrap().take() {
        let _ = session.tx.send(GattEvent::Shutdown);
        // 有界等待：语音线程如果卡在声卡或蓝牙里，界面不能被它拖死。
        let deadline = Instant::now() + Duration::from_secs(2);
        while !session.worker.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if session.worker.is_finished() && session.worker.join().is_err() {
            eprintln!("[voxline] voice worker stopped unexpectedly");
        }
    }
}

// ── 待命：连接、退避重试、按醒抢连都在 Rust 侧，窗口只是配置界面 ──────

/// 启动时按设置决定要不要待命：关了「启动时自动运行服务」或「按键侦听」就保持停止，
/// 接管 HID 设备时也不走 BLE 待命。
pub fn start_standby_if_allowed(app: AppHandle) {
    use std::sync::atomic::Ordering;
    let settings = crate::commands::kd_get_app_settings();
    let disabled = settings.get("autoStartService") == Some(&Value::Bool(false))
        || settings.get("keyListening") == Some(&Value::Bool(false))
        || hid_device_selected(&settings);
    // 托盘加载动效要等语音链路和 tap 过滤真正就绪再结束；没配 BLE 语音遥控器或服务被关掉时不等。
    VOICE_EXPECTED.store(!disabled && selected_ble(&settings).is_some(), Ordering::SeqCst);
    VOICE_DECIDED.store(true, Ordering::SeqCst);
    if disabled {
        return;
    }
    start_standby(app);
}

/// 启用待命（用户点「启用」或连了一只 BLE 遥控器时也走这里）。
pub fn start_standby(app: AppHandle) {
    STANDBY.store(true, std::sync::atomic::Ordering::SeqCst);
    if STANDBY_RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("voxline-voice-standby".into())
        .spawn(move || {
            standby_loop(app);
            STANDBY_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
        });
}

/// 停掉待命：链路可以留着，但不再自动重连。
pub fn stop_standby() {
    STANDBY.store(false, std::sync::atomic::Ordering::SeqCst);
    WAKE.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// 遥控器被按醒（原始输入看到它的按键，或它的 HID 集合重新出现）：下一轮立刻抢连。
pub fn standby_wake() {
    if STANDBY.load(std::sync::atomic::Ordering::Relaxed) {
        WAKE.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

pub fn standby() -> bool {
    STANDBY.load(std::sync::atomic::Ordering::Relaxed)
}

fn hid_device_selected(settings: &Value) -> bool {
    let device = settings.get("hid_device");
    device
        .and_then(|value| value.get("vid"))
        .and_then(Value::as_str)
        .is_some()
        && device
            .and_then(|value| value.get("pid"))
            .and_then(Value::as_str)
            .is_some()
}

fn selected_ble(settings: &Value) -> Option<(String, String)> {
    let device = settings.get("voice_device")?;
    let id = device.get("id")?.as_str()?.to_string();
    if id.is_empty() {
        return None;
    }
    let name = device
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Some((id, name))
}

/// 等到退避时间到、遥控器按醒或待命被停。
fn standby_wait(delay: Duration) {
    let deadline = Instant::now() + delay;
    while STANDBY.load(std::sync::atomic::Ordering::Relaxed) && Instant::now() < deadline {
        if WAKE.swap(false, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// 语音链路现在的状态：（已连上，正在连）。
fn link_state() -> (bool, bool) {
    let status = STATUS.lock().unwrap();
    let status = status.as_ref();
    (
        status.map(|status| status.connected).unwrap_or(false),
        status.map(|status| status.state == "connecting").unwrap_or(false),
    )
}

fn standby_loop(app: AppHandle) {
    let mut failures = 0u32;
    let mut first = true;
    while STANDBY.load(std::sync::atomic::Ordering::Relaxed) {
        if !first {
            standby_wait(Duration::from_millis((4000u64 << failures.min(3)).min(20_000)));
        }
        first = false;
        if !STANDBY.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let (connected, connecting) = link_state();
        if connected || connecting {
            // 链路在就只轮询；断线事件会直接唤醒，不用等这一轮。
            failures = 0;
            standby_wait(Duration::from_millis(1000));
            continue;
        }
        match standby_connect(&app) {
            Ok(true) => failures = 0,
            Ok(false) => {
                voice_trace!("standby_skipped", json!({"failures": failures}));
                failures = failures.saturating_add(1);
            }
            Err(error) => {
                voice_trace!("standby_connect_failed", json!({"error": error}));
                failures = failures.saturating_add(1);
            }
        }
    }
}

/// 只连设置里选中的那只：配对列表里找不到它就停手，不换别的设备。
fn standby_connect(app: &AppHandle) -> Result<bool, String> {
    let settings = crate::commands::kd_get_app_settings();
    if hid_device_selected(&settings) {
        return Ok(false);
    }
    let Some((id, name)) = selected_ble(&settings) else {
        return Ok(false);
    };
    let (reply, receiver) = mpsc::channel();
    gatt::send(GattCommand::ListPaired(reply))?;
    let paired = receiver
        .recv_timeout(Duration::from_secs(8))
        .map_err(|_| "读取已配对设备超时".to_string())??;
    let Some(target) = paired.iter().find(|device| device.id == id).or_else(|| {
        paired
            .iter()
            .find(|device| !name.is_empty() && device.name == name)
    }) else {
        voice_trace!(
            "standby_target_missing",
            json!({
                "wanted_id": id,
                "wanted_name": name,
                "paired": paired
                    .iter()
                    .map(|device| json!({"id": device.id, "name": device.name}))
                    .collect::<Vec<_>>(),
            })
        );
        return Ok(false);
    };
    let _transition = TRANSITION.blocking_lock();
    // 拿到链路所有权后再看一次：界面可能刚刚连上，别把人家的链路拆了重连。
    let (connected, connecting) = link_state();
    if connected || connecting {
        return Ok(true);
    }
    voice_trace!("standby_connecting", json!({"id": target.id, "name": target.name}));
    start_link(app.clone(), target.id.clone(), Some(target.name.clone()))?;
    Ok(true)
}

/// 建一条新的语音链路（界面连接和待命重连共用）。
fn start_link(
    app: AppHandle,
    device_id: String,
    device_name: Option<String>,
) -> Result<(), String> {
    shutdown();
    let display_name = device_name.unwrap_or_else(|| "遥控器".into());
    *STATUS.lock().unwrap() = Some(Status {
        device: display_name.clone(),
        address: device_id.clone(),
        ..Status::default()
    });
    publish(&app, "connecting", "正在连接遥控器…", 0, false);
    let result = connect(app.clone(), device_id, Some(display_name));
    if let Err(error) = &result {
        let _ = gatt::send(GattCommand::Disconnect);
        publish(&app, "error", error, 0, false);
    }
    result
}

#[tauri::command]
pub fn kd_voice_standby() -> bool {
    standby()
}

/// 界面上的「启用」：交给 Rust 侧待命去连和重试。
#[tauri::command]
pub fn kd_voice_standby_start(app: AppHandle) {
    start_standby(app);
}

#[tauri::command]
pub async fn kd_voice_devices() -> Result<Value, String> {
    let (reply, receiver) = mpsc::channel();
    gatt::send(GattCommand::ListPaired(reply))?;
    let devices =
        tauri::async_runtime::spawn_blocking(move || receiver.recv_timeout(Duration::from_secs(8)))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|_| "读取已配对设备超时".to_string())??;
    serde_json::to_value(devices).map_err(|error| error.to_string())
}

/// Explicit Bluetooth radio reset; reconnecting does not reset the entire adapter.
#[tauri::command]
pub async fn kd_bluetooth_cycle() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        use windows::Devices::Radios::{Radio, RadioKind, RadioState};
        let radios = Radio::GetRadiosAsync()
            .and_then(|op| op.get())
            .map_err(|e| e.message().to_string())?;
        for index in 0..radios.Size().unwrap_or(0) {
            let Ok(radio) = radios.GetAt(index) else {
                continue;
            };
            if radio.Kind().map_err(|e| e.message().to_string())? != RadioKind::Bluetooth {
                continue;
            }
            let before = radio.State().map_err(|e| e.message().to_string())?;
            radio
                .SetStateAsync(RadioState::Off)
                .and_then(|op| op.get())
                .map_err(|e| e.message().to_string())?;
            std::thread::sleep(Duration::from_secs(2));
            radio
                .SetStateAsync(RadioState::On)
                .and_then(|op| op.get())
                .map_err(|e| e.message().to_string())?;
            for _ in 0..20 {
                if radio.State().ok() == Some(RadioState::On) {
                    return Ok(format!("{before:?} → On"));
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            return Err("蓝牙无线电未能恢复".into());
        }
        Err("没有找到蓝牙无线电".into())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn kd_voice_start(
    app: AppHandle,
    device_id: String,
    device_name: Option<String>,
    force: Option<bool>,
) -> Result<(), String> {
    let _transition = TRANSITION.lock().await;
    // Every explicit connection starts a fresh link without disturbing other Bluetooth devices.
    let _ = force;
    // 用户明确要连这只：之后断了由待命自动重连。
    start_standby(app.clone());
    tauri::async_runtime::spawn_blocking(move || start_link(app, device_id, device_name))
        .await
        .map_err(|e| e.to_string())?
}

fn connect(app: AppHandle, device_id: String, device_name: Option<String>) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let (reply, result) = mpsc::channel();
    gatt::send(GattCommand::Connect {
        device_id,
        events: tx.clone(),
        reply,
    })?;
    let address = result
        .recv_timeout(Duration::from_secs(20))
        .map_err(|_| "连接超时：确认遥控器在附近且已配对".to_string())??;
    gatt::write(GET_CAPS.to_vec())?;
    publish(
        &app,
        "connecting",
        "GATT 已连接，等待 ATVV 能力响应…",
        0,
        false,
    );
    let (version, rate) = wait_for_caps(&rx)?;
    let address = address.ok_or_else(|| "无法确认所选设备的蓝牙地址".to_string())?;
    let profile = crate::commands::device_input_for_address(
        &format!("{address:012x}"),
        device_name.as_deref(),
    )?;
    crate::voice_diagnostics::voice_trace!(
        "profile_resolved",
        json!({
            "address": format!("{address:012x}"),
            "profile_address": profile.address.clone(),
            "kind": format!("{:?}", profile.kind),
            "watch_usages": profile.watch_usages,
            "report_len": profile.report.length,
        })
    );
    // 无论哪种输入类型，都装配按键分发；各信号来源并行监听。
    crate::commands::configure_key_dispatch(&app, address, device_name.as_deref());
    // 是否挂 tap 只看档案：声明了报告布局就挂，与厂商/型号无关。
    let use_tap = profile.taps_reports();
    let (tap, controller, detail) = if !use_tap {
        voice_hid::route(Some(address), tx.clone());
        (
            TapRoute::Legacy,
            None,
            "ATVV 已就绪；该型号不需要按键过滤".into(),
        )
    } else {
        match Controller::configured_path() {
            Some(path) => match Controller::start(path, address, &profile, tx.clone()) {
                Ok(controller) => (
                    // 只要有控制器在跑，事件就必须进入处理；usage 模式与
                    // 小米的过滤模式都走 Tap 语义，不能再标成 Legacy。
                    TapRoute::Waiting,
                    Some(controller),
                    "ATVV 已就绪；等待语音键过滤组件授权和设备确认".into(),
                ),
                Err(error) => (
                    TapRoute::Failed,
                    None,
                    format!("ATVV 已连接；无法启动语音键过滤组件：{error}"),
                ),
            },
            None => {
                voice_hid::route(Some(address), tx.clone());
                (
                    TapRoute::Legacy,
                    None,
                    "ATVV 已就绪；未启用遥控器语音键过滤".into(),
                )
            }
        }
    };
    let input_kind = format!("{:?}", profile.kind);
    let voice_mode = format!("{:?}", profile.voice_mode);
    let voice = Voice {
        app,
        tx: tx.clone(),
        attempt: 0,
        rate,
        version,
        stream: None,
        hold: None,
        block_audio_until: None,
        decoder: Decoder::default(),
        tap,
        controller,
        address,
        mode: profile.voice_mode,
        trigger: profile.voice_trigger,
        toggle: ToggleState::Idle,
        profile,
        tap_retry_at: None,
    };
    voice_trace!(
        "voice_link_ready",
        json!({"atvv_version": version, "sample_rate": rate, "hid_route_configured": address != 0, "tap_route": format!("{tap:?}"), "input_kind": input_kind, "voice_mode": voice_mode})
    );
    voice.ready(&detail);
    // 不走 tap（Legacy）的型号链路就绪即可；走 tap 的等 FilterEvent::Ready 再置位。
    if matches!(tap, TapRoute::Legacy) {
        VOICE_SESSION_READY.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let worker = std::thread::spawn(move || event_loop(voice, rx));
    *SESSION.lock().unwrap() = Some(Session { tx, worker });
    Ok(())
}

fn wait_for_caps(events: &Receiver<GattEvent>) -> Result<(u16, u32), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(GattEvent::Notify { audio: false, data }) if data.first() == Some(&0x0b) => {
                return parse_caps(&data)
            }
            Ok(GattEvent::Disconnected) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("ATVV 协商前遥控器已断开".into())
            }
            Err(mpsc::RecvTimeoutError::Timeout) => return Err("遥控器未回应 ATVV 能力协商".into()),
            _ if Instant::now() >= deadline => return Err("遥控器未回应 ATVV 能力协商".into()),
            _ => {}
        }
    }
}

fn parse_caps(data: &[u8]) -> Result<(u16, u32), String> {
    let [0x0b, major, minor, codecs, modes, _, _, ..] = data else {
        return Err("无效的 ATVV 能力响应".into());
    };
    let version = u16::from_be_bytes([*major, *minor]);
    if version < 0x0100 && data.len() < 9 {
        return Err("无效的 ATVV 旧版能力响应".into());
    }
    let codecs = if version < 0x0100 || (*codecs == 0 && data.len() >= 9) {
        *modes
    } else {
        *codecs
    };
    match codecs & 3 {
        2 | 3 => Ok((version, 16000)),
        1 => Ok((version, 8000)),
        _ => Err("遥控器未协商出可用 ATVV 音频格式".into()),
    }
}

#[tauri::command]
pub async fn kd_voice_stop(app: AppHandle) -> Result<(), String> {
    // 用户明确停：不再自动重连。
    stop_standby();
    let _transition = TRANSITION.lock().await;
    tauri::async_runtime::spawn_blocking(shutdown)
        .await
        .map_err(|e| e.to_string())?;
    publish(&app, "idle", "已断开", 0, false);
    Ok(())
}

fn send_session(event: GattEvent) -> Result<(), String> {
    let guard = SESSION.lock().unwrap();
    guard
        .as_ref()
        .ok_or("语音通道未连接")?
        .tx
        .send(event)
        .map_err(|_| "语音通道已断开".into())
}

#[tauri::command]
pub async fn kd_voice_open_mic() -> Result<(), String> {
    send_session(GattEvent::ManualOpen)
}

#[tauri::command]
pub async fn kd_voice_close_mic() -> Result<(), String> {
    send_session(GattEvent::ManualClose)
}

#[tauri::command]
pub async fn kd_voice_extend() -> Result<(), String> {
    send_session(GattEvent::Extend)
}

#[tauri::command]
pub fn kd_voice_status() -> Value {
    STATUS
        .lock()
        .unwrap()
        .as_ref()
        .map(Status::snapshot)
        .unwrap_or_else(|| Status::default().snapshot())
}

#[tauri::command]
pub fn kd_voice_selftest() -> Result<Value, String> {
    if matches!(
        kd_voice_status()["state"].as_str(),
        Some("opening" | "streaming")
    ) {
        return Err("请先结束听写，再测试虚拟声卡".into());
    }
    let (device, _) = audio::prepare(false)?;
    let rate = 16000u32;
    let tone = (0..rate * 6 / 10)
        .map(|index| {
            let phase = 2.0 * std::f32::consts::PI * 440.0 * index as f32 / rate as f32;
            (phase.sin() * 8000.0) as i16
        })
        .collect();
    audio::push(tone, rate)?;
    Ok(json!({ "device": device, "seconds": 0.6 }))
}

#[derive(Default)]
struct Decoder {
    predictor: i32,
    step_index: i32,
    previous: Option<(f32, f32)>,
}

impl Decoder {
    fn sync(&mut self, predictor: i16, index: u8) {
        self.predictor = predictor as i32;
        self.step_index = i32::from(index.min(88));
        self.previous = None;
    }

    fn decode(&mut self, data: &[u8], rate: u32) -> Vec<i16> {
        let mut samples = Vec::with_capacity(data.len() * 2);
        let alpha = (-2.0 * std::f32::consts::PI * 20.0 / rate as f32).exp();
        for nibble in data.iter().flat_map(|byte| [byte >> 4, byte & 0x0f]) {
            let step = STEP_TABLE[self.step_index as usize];
            let diff = (step >> 3)
                + if nibble & 1 != 0 { step >> 2 } else { 0 }
                + if nibble & 2 != 0 { step >> 1 } else { 0 }
                + if nibble & 4 != 0 { step } else { 0 };
            self.predictor =
                (self.predictor + if nibble & 8 != 0 { -diff } else { diff }).clamp(-32768, 32767);
            self.step_index = (self.step_index + INDEX_TABLE[(nibble & 7) as usize]).clamp(0, 88);
            let input = self.predictor as f32;
            let (last_input, last_output) = self.previous.unwrap_or((input, 0.0));
            let output = input - last_input + alpha * last_output;
            self.previous = Some((input, output));
            samples.push(output.round().clamp(-32768.0, 32767.0) as i16);
        }
        samples
    }
}

pub(crate) fn postprocess(samples: &[i16]) -> Vec<i16> {
    // The RC003 transport applies 10 dB of base gain, independent of the voice slot gain.
    const BASE_GAIN: f32 = 3.162_277_7;
    samples
        .iter()
        .enumerate()
        .map(|(index, &sample)| {
            let mut centered = i32::from(sample);
            if index > 0 && index + 1 < samples.len() {
                centered =
                    (i32::from(samples[index - 1]) + 2 * centered + i32::from(samples[index + 1]))
                        >> 2;
            }
            (centered as f32 * BASE_GAIN)
                .round()
                .clamp(-32768.0, 32767.0) as i16
        })
        .collect()
}

const STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX_TABLE: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_stop_only_releases_a_hold_without_a_physical_owner() {
        assert!(!Trigger::Physical.ends_on_audio_stop());
        assert!(Trigger::Control.ends_on_audio_stop());
        assert!(Trigger::AudioFallback.ends_on_audio_stop());
        assert!(Trigger::Manual.ends_on_audio_stop());
    }

    #[test]
    fn tap_filter_owns_one_hold_only_after_ready() {
        let mut route = TapRoute::Waiting;
        assert!(!route.uses_legacy_triggers());
        assert!(!route.edge(true));
        route = TapRoute::Ready { down: false };
        assert!(!route.edge(false));
        assert!(route.edge(true));
        assert!(!route.edge(true));
        assert!(route.edge(false));
        assert!(!route.edge(false));
        assert!(route.edge(true));
        assert!(route.pause());
        assert!(!route.pause());
        assert!(!route.edge(false));
        assert!(!TapRoute::Failed.uses_legacy_triggers());
        assert!(TapRoute::Legacy.uses_legacy_triggers());
    }

    #[test]
    fn tap_caps_select_16khz_only_after_valid_response() {
        assert_eq!(
            parse_caps(&[0x0b, 1, 0, 2, 3, 0, 120, 0, 0]).unwrap(),
            (0x0100, 16000)
        );
        assert!(parse_caps(&[0x0b, 1, 0]).is_err());
        assert!(parse_caps(&[0x0b, 1, 0, 0, 0, 0, 120]).is_err());
    }

    #[test]
    fn tap_gain_smooths_and_clamps_without_overflow() {
        assert_eq!(postprocess(&[0, 1000, 0]), [0, 1581, 0]);
        assert_eq!(postprocess(&[-32768, 32767]), [-32768, 32767]);
    }

    #[test]
    fn audio_sync_resets_decoder_and_each_byte_produces_two_samples() {
        let mut decoder = Decoder::default();
        decoder.sync(0, 0);
        assert_eq!(decoder.decode(&[0x17], 16000), [0, 11]);
        decoder.sync(0, 0);
        assert_eq!(decoder.decode(&[0x17], 16000), [0, 11]);
    }
}
