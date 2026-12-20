//! 键盘集合屏蔽。
//!
//! HidHide 只能拦 HIDClass 设备节点，官方文档明确说键盘/鼠标输入拦不住；而
//! AB Shutter3 这类遥控器的键盘集合是 Keyboard 类，按键照样进系统。这里用低层键盘
//! 钩子把目标设备自己的按键吞掉：HID 直读线程先记一条边沿，钩子在系统按键到达时
//! 认领它，认领到就返回 1。
//!
//! 两条约束（都是实测踩出来的）：
//! - **认领不到边沿就放行**。钩子吞掉按键后原始输入（WM_INPUT）不会到达，
//!   我们自己也收不到这个键，录制信号也会录不到。所以只在能确认是目标设备时才吞。
//! - **录制期间一律不拦**，否则录制链路看不到任何信号。
//!
//! 唯一的例外是「遥控器刚发过键」的窗口：tap 过滤组件报了按下边沿后的 TAP_WINDOW 内，
//! 到达的系统按键认领不到边沿也吞掉 —— usage 不在对照表里（主页、菜单这类）、或
//! Windows 翻译出的键和对照表不一致时没有边沿可认领。窗口里吞掉的键连发和抬起一起吞，
//! 不让任何一下漏进系统（漏出去的抬起会被分发器当成一次单击）。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_LOWER_IL_INJECTED, MSG,
    PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
};

/// 直读线程记下边沿后，钩子最多等这么久。
const WAIT: Duration = Duration::from_millis(20);
/// 超过这个时间还没被认领的边沿丢弃。
const EDGE_TTL: Duration = Duration::from_millis(500);
/// 伴随键窗口：一次物理按下可能同时发「直读得到的键」和「键盘类的键」
/// （AB Shutter3 的安卓键：消费者 usage 233 + 回车）。直读边沿证明我们的设备刚发过键，
/// 这个窗口内到达的候选键几乎肯定是它发的 —— 键盘类集合我们直读不到，没有同名边沿可认领。
const COMPANION_WINDOW: Duration = Duration::from_millis(150);
/// 遥控器刚发过键的窗口（tap 过滤组件报了任意 usage 的按下边沿）：窗口内到达的系统按键
/// 认领不到边沿也吞掉。实体键盘只有在这个窗口里才会被误吞。
const TAP_WINDOW: Duration = Duration::from_millis(150);
/// 遥控器最近按过键的判定时长：这段时间内，钩子才为认不出的键多等一会儿。
const RECENT_TAP: Duration = Duration::from_millis(2500);
/// tap 报的 usage 和系统按键按时间配对的窗口：两边相隔不超过这么久才算同一次按下。
const PAIR_WINDOW: Duration = Duration::from_millis(80);

static ARMED: AtomicBool = AtomicBool::new(false);
/// 直读线程当前是否握着目标设备的集合；没连上就不拦，避免白等。
static CONNECTED: AtomicBool = AtomicBool::new(false);
/// 正在录制信号：钩子不拦，否则原始输入到不了录制链路。
static RECORDING: AtomicBool = AtomicBool::new(false);
static HOOK: AtomicIsize = AtomicIsize::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
static HOOK_READY: AtomicU32 = AtomicU32::new(0);
/// 正在按住语音键说话：暂停重装钩子，避免组合键按住期间切换钩子把输入法弄断。
static HOLDING: AtomicBool = AtomicBool::new(false);
static REFRESH_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

static TARGET: LazyLock<Mutex<(String, String)>> =
    LazyLock::new(|| Mutex::new((String::new(), String::new())));
/// 目标设备可能产生的虚拟键：档案里的键 + 实际见过的键。
static CANDIDATES: LazyLock<Mutex<HashSet<u16>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
/// 按下已被吞掉的键：它的重复和抬起一起吞，直到直读线程报抬起。
static HELD: LazyLock<Mutex<HashSet<u16>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
/// (vk, down, 时间, 是否来自 tap 过滤组件)。tap 边沿录制期间也能认领：tap 链路独立于系统按键，吞掉系统那份不影响录制。
static EDGES: LazyLock<Mutex<VecDeque<(u16, bool, Instant, bool)>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));
/// 直读线程最近一次上报「本设备按下」的时间：伴随键窗口靠它判断设备刚发过键。
static LAST_DEVICE_DOWN: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));
/// tap 过滤组件最近一次上报边沿的时间：刚按过遥控器时不要换钩子，免得把这次按键弄断。
static LAST_TAP_EDGE: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));
/// tap 过滤组件最近一次上报「按下」的时间（任意 usage）：窗口吞键靠它判断遥控器刚发过键。
static LAST_TAP_PRESS: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));
/// 钩子见过的、当前按着的真实按键：用来分辨这次按下是第一次按下还是系统的连发。
static DOWN: LazyLock<Mutex<HashSet<u16>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
/// 学到的 usage → 虚拟键：tap 报的 usage 和确认是遥控器按下的系统按键按时间配对。
/// 静态对照表覆盖不到的键（每只遥控器、每个 Windows 版本都可能不一样）靠它。
static USAGE_VK: LazyLock<Mutex<HashMap<u16, u16>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// 确认是遥控器按下的系统按键（虚拟键 + 时间），等 tap 的 usage 边沿来配对。
static REMOTE_DOWNS: LazyLock<Mutex<VecDeque<(u16, Instant)>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));
/// 还没学到虚拟键的 tap 按下（usage + 时间），等系统按键来配对。
static TAP_DOWNS: LazyLock<Mutex<VecDeque<(u16, Instant)>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

/// 装上低层键盘钩子（进程内只装一次，没屏蔽目标时钩子直接放行）。
pub fn install() {
    if HOOK.load(Ordering::SeqCst) != 0 {
        return;
    }
    if std::env::var_os("VOXLINE_NO_REFRESH").is_some() {
        let _ = spawn_hook_thread();
        return;
    }
    if spawn_hook_thread() {
        // 低层钩子在钩子链里的顺序是「后装先调用」。输入法（微信输入法）可能在
        // 我们之后装钩子，它会先看到遥控器语音键顺带产生的 F5 自动重复，导致
        // Ctrl+Win 不生效。定时用新线程重装钩子，保持我们排在钩子链最前面。
        std::thread::Builder::new()
            .name("voxline-key-shield-refresh".into())
            .spawn(|| loop {
                std::thread::sleep(Duration::from_millis(400));
                if HOOK.load(Ordering::SeqCst) == 0 {
                    return;
                }
                if refresh_allowed() {
                    refresh_order();
                }
            })
            .ok();
    }
}

pub fn set_holding(on: bool) {
    HOLDING.store(on, Ordering::SeqCst);
}

/// 现在换钩子会不会打断正在进行的按键：按住语音键、刚按过遥控器、修饰键还按着都不换。
fn refresh_allowed() -> bool {
    if !ARMED.load(Ordering::Relaxed) || HOLDING.load(Ordering::Relaxed) {
        return false;
    }
    if LAST_TAP_EDGE
        .lock()
        .ok()
        .and_then(|last| *last)
        .is_some_and(|at| at.elapsed() < Duration::from_millis(2500))
    {
        return false;
    }
    let modifier_down = unsafe {
        [0x11, 0x10, 0x12, 0x5B, 0x5C]
            .iter()
            .any(|vk| GetAsyncKeyState(*vk) & 0x8000u16 as i16 != 0)
    };
    !modifier_down
}

fn spawn_hook_thread() -> bool {
    let target = HOOK_READY.load(Ordering::SeqCst) + 1;
    let spawned = std::thread::Builder::new()
        .name("voxline-key-shield".into())
        .spawn(hook_thread)
        .is_ok();
    if !spawned {
        return false;
    }
    let deadline = Instant::now() + Duration::from_millis(150);
    while HOOK_READY.load(Ordering::SeqCst) < target && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    HOOK_READY.load(Ordering::SeqCst) >= target
}

fn hook_thread() {
    unsafe {
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), std::ptr::null_mut(), 0);
        if hook.is_null() {
            crate::voice_diagnostics::voice_trace!("key_shield_hook_failed", serde_json::json!({}));
            return;
        }
        let tid = GetCurrentThreadId();
        HOOK.store(hook as isize, Ordering::SeqCst);
        THREAD.store(tid, Ordering::SeqCst);
        // 低层钩子要求安装线程有消息循环；先把消息队列建好再宣告就绪。
        let mut message: MSG = std::mem::zeroed();
        PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        HOOK_READY.fetch_add(1, Ordering::SeqCst);
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {}
        // 被新线程的钩子顶替后收到 WM_QUIT：只卸掉自己这只钩子。
        let _ = HOOK.compare_exchange(hook as isize, 0, Ordering::SeqCst, Ordering::SeqCst);
        let _ = THREAD.compare_exchange(tid, 0, Ordering::SeqCst, Ordering::SeqCst);
        UnhookWindowsHookEx(hook);
    }
}

/// 用新线程重装键盘钩子，排到钩子链最前面；旧线程收到 WM_QUIT 后自行卸钩退出。
pub fn refresh_order() {
    let Ok(_guard) = REFRESH_LOCK.lock() else {
        return;
    };
    let old_thread = THREAD.load(Ordering::SeqCst);
    if old_thread == 0 || HOOK.load(Ordering::SeqCst) == 0 {
        return;
    }
    if !spawn_hook_thread() {
        return;
    }
    std::thread::sleep(Duration::from_millis(20));
    let new_thread = THREAD.load(Ordering::SeqCst);
    if old_thread != new_thread {
        unsafe {
            PostThreadMessageW(old_thread, WM_QUIT, 0, 0);
        }
    }
}

/// 开始屏蔽这只设备；`vks` 是档案里已知它会产生的虚拟键。
pub fn arm(vid: &str, pid: &str, vks: Vec<u16>) {
    if let Ok(mut target) = TARGET.lock() {
        *target = (vid.to_ascii_lowercase(), pid.to_ascii_lowercase());
    }
    if let Ok(mut candidates) = CANDIDATES.lock() {
        candidates.clear();
        candidates.extend(vks);
    }
    if let Ok(mut held) = HELD.lock() {
        held.clear();
    }
    if let Ok(mut edges) = EDGES.lock() {
        edges.clear();
    }
    ARMED.store(true, Ordering::SeqCst);
    if refresh_allowed() {
        refresh_order();
    }
    crate::voice_diagnostics::voice_trace!(
        "key_shield_armed",
        serde_json::json!({ "vid": vid, "pid": pid })
    );
}

pub fn disarm() {
    ARMED.store(false, Ordering::SeqCst);
    if let Ok(mut held) = HELD.lock() {
        held.clear();
    }
    if let Ok(mut edges) = EDGES.lock() {
        edges.clear();
    }
}

pub fn armed() -> bool {
    ARMED.load(Ordering::Relaxed)
}

/// 录制信号期间不拦：吞掉按键会让原始输入到不了录制链路。
pub fn set_recording(on: bool) {
    RECORDING.store(on, Ordering::Relaxed);
    if on {
        if let Ok(mut held) = HELD.lock() {
            held.clear();
        }
    }
}

/// 直读线程握到 / 放开设备集合。
pub fn set_connected(connected: bool) {
    CONNECTED.store(connected, Ordering::Relaxed);
}

/// HID 直读线程上报一条边沿（已经是虚拟键）。
pub fn note_edge(vk: u16, down: bool) {
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(mut candidates) = CANDIDATES.lock() {
        candidates.insert(vk);
    }
    if !down {
        if let Ok(mut held) = HELD.lock() {
            held.remove(&vk);
        }
    }
    if let Ok(mut edges) = EDGES.lock() {
        edges.push_back((vk, down, Instant::now(), false));
        while edges.len() > 64 {
            edges.pop_front();
        }
    }
    if down {
        if let Ok(mut last) = LAST_DEVICE_DOWN.lock() {
            *last = Some(Instant::now());
        }
        // 原始输入确认这颗键来自遥控器：拿去和 tap 报的 usage 配对。
        note_remote_down(vk);
    }
}

/// tap 过滤组件上报的 usage 换算出的虚拟键边沿。
/// 和 `note_edge` 不同：不算「直读见过设备」（不开伴随键窗口，避免误吞实体键盘），
/// 并且录制期间也允许钩子认领吞掉——tap 自己还能收到这次按键，录制不受影响。
pub fn note_tap_edge(vk: u16, down: bool) {
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(mut last) = LAST_TAP_EDGE.lock() {
        *last = Some(Instant::now());
    }
    if let Ok(mut candidates) = CANDIDATES.lock() {
        candidates.insert(vk);
    }
    // 抬起交给钩子按 HELD 收尾并清掉：tap 的抬起通常比系统 keyup 先到，
    // 这里提前清 HELD 会让系统那份 keyup 漏出去。
    if let Ok(mut edges) = EDGES.lock() {
        edges.push_back((vk, down, Instant::now(), true));
        while edges.len() > 64 {
            edges.pop_front();
        }
    }
}

/// 伴随键窗口开着吗：直读线程刚刚（COMPANION_WINDOW 内）见过本设备按下。
fn companion_window_open() -> bool {
    LAST_DEVICE_DOWN
        .lock()
        .ok()
        .and_then(|last| *last)
        .is_some_and(|at| at.elapsed() <= COMPANION_WINDOW)
}

/// tap 过滤组件上报了任意 usage 的按下边沿（不一定能换算成虚拟键）：
/// 只记时间，用来在遥控器刚发过键的窗口里吞掉认领不到边沿的键。
/// 同时记进 LAST_TAP_EDGE：刚按过遥控器时不要换钩子，免得把这次按键弄断。
pub fn note_tap_press() {
    let now = Instant::now();
    if let Ok(mut last) = LAST_TAP_PRESS.lock() {
        *last = Some(now);
    }
    if let Ok(mut last) = LAST_TAP_EDGE.lock() {
        *last = Some(now);
    }
}

/// 记下一次确认是遥控器按下的系统按键（被钩子吞掉的，或原始输入确认来自遥控器的）。
/// 刚好有还没配对的 tap usage 就直接学会，否则留着等 tap 的 usage 边沿。
fn note_remote_down(vk: u16) {
    let now = Instant::now();
    let usage = TAP_DOWNS.lock().ok().and_then(|mut downs| {
        while downs
            .front()
            .is_some_and(|(_, at)| now.duration_since(*at) > PAIR_WINDOW)
        {
            downs.pop_front();
        }
        let index = downs
            .iter()
            .rposition(|(_, at)| now.duration_since(*at) <= PAIR_WINDOW)?;
        downs.remove(index).map(|(usage, _)| usage)
    });
    if let Some(usage) = usage {
        learn_usage(usage, vk);
        return;
    }
    if let Ok(mut downs) = REMOTE_DOWNS.lock() {
        downs.push_back((vk, now));
        while downs.len() > 8 {
            downs.pop_front();
        }
    }
}

/// 学会一个 usage 对应哪个虚拟键；这个虚拟键已经配给别的 usage 时不学（配对有歧义）。
fn learn_usage(usage: u16, vk: u16) {
    let Ok(mut learned) = USAGE_VK.lock() else {
        return;
    };
    if learned.get(&usage) == Some(&vk) {
        return;
    }
    if learned
        .iter()
        .any(|(other, mapped)| *other != usage && *mapped == vk)
    {
        return;
    }
    learned.insert(usage, vk);
    drop(learned);
    if let Ok(mut candidates) = CANDIDATES.lock() {
        candidates.insert(vk);
    }
    crate::voice_diagnostics::voice_trace!(
        "key_shield_usage_learned",
        serde_json::json!({ "usage": usage, "vk": vk })
    );
}

/// tap 过滤组件上报一条 usage 边沿，返回这个 usage 学到的虚拟键（还没学到就是 None）。
/// 按下时先看有没有刚确认的遥控器按键可以配对；配不上就记下来，等系统按键来了再配。
pub fn note_tap_usage(usage: u16, down: bool) -> Option<u16> {
    if let Ok(learned) = USAGE_VK.lock() {
        if let Some(vk) = learned.get(&usage).copied() {
            return Some(vk);
        }
    }
    if !down {
        return None;
    }
    let now = Instant::now();
    let vk = REMOTE_DOWNS.lock().ok().and_then(|mut downs| {
        while downs
            .front()
            .is_some_and(|(_, at)| now.duration_since(*at) > PAIR_WINDOW)
        {
            downs.pop_front();
        }
        let index = downs
            .iter()
            .rposition(|(_, at)| now.duration_since(*at) <= PAIR_WINDOW)?;
        downs.remove(index).map(|(vk, _)| vk)
    });
    if let Some(vk) = vk {
        learn_usage(usage, vk);
        if let Ok(learned) = USAGE_VK.lock() {
            if let Some(vk) = learned.get(&usage).copied() {
                return Some(vk);
            }
        }
    }
    if let Ok(mut downs) = TAP_DOWNS.lock() {
        downs.push_back((usage, now));
        while downs.len() > 8 {
            downs.pop_front();
        }
    }
    None
}

/// 遥控器刚发过键的窗口开着吗：tap 过滤组件刚刚（TAP_WINDOW 内）见过按下。
fn tap_window_open() -> bool {
    LAST_TAP_PRESS
        .lock()
        .ok()
        .and_then(|last| *last)
        .is_some_and(|at| at.elapsed() <= TAP_WINDOW)
}

/// 遥控器最近按过键吗（RECENT_TAP 内）。平时实体键盘的按键完全不等，
/// 只有刚用过遥控器时钩子才为认不出的键多等一会儿。
fn tap_recently_active() -> bool {
    LAST_TAP_PRESS
        .lock()
        .ok()
        .and_then(|last| *last)
        .is_some_and(|at| at.elapsed() <= RECENT_TAP)
}

/// 记下真实按键的按下状态（钩子看到的所有非注入按键）。返回这次按下是不是系统连发：
/// 键已经按着时又来一次按下，就是连发。
fn note_key_state(vk: u16, down: bool) -> bool {
    let Ok(mut state) = DOWN.lock() else {
        return false;
    };
    if down {
        !state.insert(vk)
    } else {
        state.remove(&vk);
        false
    }
}

/// 在遥控器刚发过键的窗口里吞掉这次按下。
/// 第一次按下连发和抬起一起吞（遥控器的键一下都不漏进系统）；连发只吞这一下，
/// 抬起要放行 —— 那是实体键盘已经按着的键，吞掉抬起会让前台程序以为它一直按着。
fn swallow_in_tap_window(vk: u16, repeat: bool) -> bool {
    if !repeat {
        if let Ok(mut held) = HELD.lock() {
            held.insert(vk);
        }
    }
    crate::voice_diagnostics::voice_trace!(
        "key_shield_tap_window",
        serde_json::json!({ "vk": vk, "repeat": repeat })
    );
    true
}

/// 原始输入里看到目标设备的按键：把真实虚拟键补进候选集。
pub fn learn_for(path: &str, vk: u16) {
    if !ARMED.load(Ordering::Relaxed) || !targets(path) {
        return;
    }
    if let Ok(mut candidates) = CANDIDATES.lock() {
        candidates.insert(vk);
    }
}

/// 这条路径是不是当前屏蔽目标设备的。
pub fn targets(path: &str) -> bool {
    let Ok(target) = TARGET.lock() else {
        return false;
    };
    crate::hid_collection::ids_match(path, &target.0, &target.1)
}

/// 认领一条还没过期的边沿；`tap_only` 时只认领 tap 过滤组件上报的边沿。
fn take_edge(vk: u16, down: bool, tap_only: bool) -> bool {
    let Ok(mut edges) = EDGES.lock() else {
        return false;
    };
    let now = Instant::now();
    loop {
        let expired = edges
            .front()
            .is_some_and(|(_, _, at, _)| now.duration_since(*at) > EDGE_TTL);
        if !expired {
            break;
        }
        edges.pop_front();
    }
    let Some(index) = edges.iter().position(|(edge_vk, edge_down, _, tap)| {
        *edge_vk == vk && *edge_down == down && (!tap_only || *tap)
    }) else {
        return false;
    };
    edges.remove(index);
    true
}

fn swallow(vk: u16, down: bool, repeat: bool) -> bool {
    if !ARMED.load(Ordering::Relaxed) {
        return false;
    }
    let recording = RECORDING.load(Ordering::Relaxed);
    // 按下已被吞掉的键：它的重复和抬起一起吞。
    if HELD.lock().map(|set| set.contains(&vk)).unwrap_or(false) {
        if !down {
            // 伴随键没有直读边沿可依赖（键盘类集合我们读不到），抬起时自己清掉，
            // 否则 HELD 里会一直留着它，以后所有同键都会被吞。
            if let Ok(mut held) = HELD.lock() {
                held.remove(&vk);
            }
        }
        return true;
    }
    // 抬起只跟随已吞掉的按下，不等边沿，否则会吞掉实体键盘的抬起。
    if !down {
        return false;
    }
    // 遥控器刚发过键：这次按键几乎肯定是它发的。usage 不在对照表里、或 Windows 翻译出的键
    // 和对照表不一致时认领不到边沿，只能靠这个窗口吞。录制期间不吞，否则录制链路看不到信号。
    if !recording && tap_window_open() {
        return swallow_in_tap_window(vk, repeat);
    }
    let candidate = CANDIDATES
        .lock()
        .map(|set| set.contains(&vk))
        .unwrap_or(false);
    // 认不出的键平时直接放行，不给实体键盘加延迟；刚用过遥控器时才等边沿和窗口。
    if !candidate && !tap_recently_active() {
        return false;
    }
    // 这里不能要求直读已连上：键盘集合被系统独占时直读根本打不开（AB Shutter3 就是），
    // 边沿只能来自原始输入的 confirm。等不到就放行，宁可漏吞也不吞用户的键。
    // 系统按键通常比 tap 边沿早到几毫秒，边沿或窗口到了再决定。
    let deadline = Instant::now() + WAIT;
    loop {
        if take_edge(vk, true, recording) {
            if let Ok(mut held) = HELD.lock() {
                held.insert(vk);
            }
            crate::voice_diagnostics::voice_trace!(
                "key_shield_swallow",
                serde_json::json!({ "vk": vk, "recording": recording })
            );
            return true;
        }
        if !recording && tap_window_open() {
            return swallow_in_tap_window(vk, repeat);
        }
        if Instant::now() >= deadline {
            // 同一次按下的伴随键：直读刚见过本设备按下，这个候选键几乎肯定是它发的。
            // 录制期间不走伴随键：那是给直读设备用的，录制时吞错会丢信号。
            if !recording && companion_window_open() {
                if let Ok(mut held) = HELD.lock() {
                    held.insert(vk);
                }
                crate::voice_diagnostics::voice_trace!(
                    "key_shield_companion",
                    serde_json::json!({ "vk": vk })
                );
                return true;
            }
            // 认领不到就放行：吞了原始输入也到不了，我们自己和录制都收不到。
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// 语音快捷键注入时带上的标记（与 MoteDeck 的标记同族）：前缀 + 非零序号。
const VOICE_MARKER_PREFIX: usize = 0x524D4943_0000_0000;
const VOICE_MARKER_PREFIX_MASK: usize = 0xFFFF_FFFF_0000_0000;
const VOICE_MARKER_SEQUENCE_MASK: usize = 0x0000_0000_FFFF_FFFF;

fn is_voice_marker(value: usize) -> bool {
    (value & VOICE_MARKER_PREFIX_MASK) == VOICE_MARKER_PREFIX
        && value & VOICE_MARKER_SEQUENCE_MASK != 0
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mut injected_marker = false;
    if code == HC_ACTION as i32 {
        let info = &mut *(lparam as *mut KBDLLHOOKSTRUCT);
        // 我们自己注入的按键（动作执行）必须放行，否则遥控器动作会被自己的钩子吃掉。
        let injected = info.flags & LLKHF_INJECTED != 0;
        let down = wparam == WM_KEYDOWN as usize || wparam == WM_SYSKEYDOWN as usize;
        if !injected {
            // 录制信号时补捉媒体键（音量 +/- 这些 GetAsyncKeyState 轮询不到）。
            crate::commands::observe_signal_key(info.vkCode as u16, down);
            let repeat = note_key_state(info.vkCode as u16, down);
            if swallow(info.vkCode as u16, down, repeat) {
                if down {
                    // 被吞掉的按下几乎肯定是遥控器的：拿去和 tap 报的 usage 配对。
                    note_remote_down(info.vkCode as u16);
                }
                return 1;
            }
        } else if is_voice_marker(info.dwExtraInfo as usize) {
            // 有些输入法（微信输入法）会忽略带 LLKHF_INJECTED 的按键：
            // 把语音快捷键自己的注入标记抹掉，伪装成真实键盘事件再放行。
            injected_marker = true;
        }
    }
    if injected_marker {
        let info = &mut *(lparam as *mut KBDLLHOOKSTRUCT);
        let flags = info.flags;
        let extra = info.dwExtraInfo;
        info.flags &= !(LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED);
        info.dwExtraInfo = 0;
        let result = CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam);
        info.flags = flags;
        info.dwExtraInfo = extra;
        return result;
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}
