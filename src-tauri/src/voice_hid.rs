//! Observe only the selected RC003 keyboard collection and its microphone key.

use std::mem::{size_of, MaybeUninit};
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::{Input::*, Shell::*, WindowsAndMessaging::*};

use tauri::Emitter;

use crate::voice_gatt::GattEvent;

struct Route {
    address: String,
    sender: Sender<GattEvent>,
    held_device: Option<usize>,
}

static ROUTE: Mutex<Option<Route>> = Mutex::new(None);

/// 信号录制：把选中设备的原始按键事件直接上报，不依赖 Windows 是否翻译成 VK。
struct Watch {
    address: String,
    app: tauri::AppHandle,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// 分发器只接受已连接遥控器自己的按键：实体键盘的按键不能当成遥控器信号，
/// 否则用户打字时会被映射成动作（例如 A → ok → 回车，把输入法的编码直接上屏）。
struct DispatchTarget {
    address: String,
    vid: String,
    pid: String,
}

static DISPATCH_TARGET: Mutex<Option<DispatchTarget>> = Mutex::new(None);
static IGNORED_DEVICES: std::sync::LazyLock<Mutex<std::collections::HashSet<usize>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
/// 排查用：前几十条原始输入都记下来，确认系统到底有没有把设备报上来。
static RAW_SEEN: AtomicUsize = AtomicUsize::new(0);
static RAW_KEY_SEEN: AtomicUsize = AtomicUsize::new(0);

pub fn set_dispatch_target(address: &str, vid: &str, pid: &str) {
    *DISPATCH_TARGET.lock().unwrap() = Some(DispatchTarget {
        address: address.to_ascii_lowercase(),
        vid: vid.to_ascii_lowercase(),
        pid: pid.to_ascii_lowercase(),
    });
    if let Ok(mut seen) = IGNORED_DEVICES.lock() {
        seen.clear();
    }
}

pub fn clear_dispatch_target() {
    *DISPATCH_TARGET.lock().unwrap() = None;
}

/// 这只原始输入设备是不是已连接的遥控器：按蓝牙地址或 VID/PID 匹配。
fn is_dispatch_device(device: HANDLE) -> bool {
    let target = match DISPATCH_TARGET.lock() {
        Ok(guard) => match guard.as_ref() {
            Some(target) => (
                target.address.clone(),
                target.vid.clone(),
                target.pid.clone(),
            ),
            None => return false,
        },
        Err(_) => return false,
    };
    let Some(name) = device_name(device) else {
        return false;
    };
    let path = name.to_ascii_lowercase();
    let by_address = !target.0.is_empty() && path.contains(&target.0);
    let by_ids = !target.1.is_empty()
        && !target.2.is_empty()
        && id_matches(&path, "vid", &target.1)
        && id_matches(&path, "pid", &target.2);
    by_address || by_ids
}

/// 第一次见到某只非遥控器键盘时记一条日志，便于确认过滤没有误伤。
fn log_ignored_device(device: HANDLE) {
    let key = device as usize;
    if let Ok(mut seen) = IGNORED_DEVICES.lock() {
        if !seen.insert(key) {
            return;
        }
    }
    let path = device_name(device).unwrap_or_default();
    crate::voice_diagnostics::voice_trace!(
        "dispatch_device_ignored",
        serde_json::json!({ "path": path })
    );
}

/// 最近一次原始输入事件来自哪个 HID 设备（录制第一个信号时用来识别型号）。
static LAST_DEVICE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn last_device_path() -> Option<String> {
    LAST_DEVICE.lock().ok().and_then(|guard| guard.clone())
}

pub fn start_watch(app: tauri::AppHandle, address: Option<String>) {
    *WATCH.lock().unwrap() = Some(Watch {
        address: address.unwrap_or_default().to_ascii_lowercase(),
        app,
    });
}

pub fn stop_watch() {
    *WATCH.lock().unwrap() = None;
}

pub fn route(address: Option<u64>, sender: Sender<GattEvent>) {
    *ROUTE.lock().unwrap() = address.map(|address| Route {
        address: format!("{address:012x}"),
        sender,
        held_device: None,
    });
}

pub fn clear() {
    *ROUTE.lock().unwrap() = None;
}

/// 装上原始输入监听：挂在独立线程的消息专用窗口上。
/// 主窗口只是配置界面，隐藏到托盘后遥控器的按键也要收得到 —— 按醒抢连、信号分发、录制
/// 都不能依赖窗口在不在。
pub fn install(_main: HWND) -> std::io::Result<()> {
    let (ready, started) = mpsc::channel();
    std::thread::Builder::new()
        .name("voxline-raw-input".into())
        .spawn(move || unsafe { raw_input_thread(ready) })
        .map_err(std::io::Error::other)?;
    started
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| std::io::Error::other("原始输入窗口启动超时"))?
}

unsafe fn raw_input_thread(ready: Sender<std::io::Result<()>>) {
    let class_name: Vec<u16> = "VoxlineRawInput".encode_utf16().chain(Some(0)).collect();
    let instance = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(DefWindowProcW),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    // 同名类已经注册过（重复注册会失败）：直接用。
    let _ = RegisterClassExW(&class);
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        std::ptr::null(),
        0,
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        std::ptr::null_mut(),
        instance,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        let _ = ready.send(Err(std::io::Error::last_os_error()));
        return;
    }
    MAIN_HWND.store(hwnd as isize, Ordering::SeqCst);
    if SetWindowSubclass(hwnd, Some(window_proc), 0x4b4456, 0) == 0 {
        let error = std::io::Error::last_os_error();
        DestroyWindow(hwnd);
        let _ = ready.send(Err(error));
        return;
    }
    if let Err(error) = register(hwnd) {
        DestroyWindow(hwnd);
        let _ = ready.send(Err(error));
        return;
    }
    let _ = ready.send(Ok(()));
    let mut message: MSG = std::mem::zeroed();
    while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
}

fn raw_devices(hwnd: HWND, keyboard_flags: u32) -> [RAWINPUTDEVICE; 3] {
    [
        RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: keyboard_flags, hwndTarget: hwnd },
        RAWINPUTDEVICE { usUsagePage: 0x0c, usUsage: 1, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd },
        RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x80, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd },
    ]
}

/// 注册原始输入：键盘、消费者控制、系统控制三路都监听。
fn register(hwnd: HWND) -> std::io::Result<()> {
    let devices = [
        RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 6,
            dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
            hwndTarget: hwnd,
        },
        RAWINPUTDEVICE {
            usUsagePage: 0x0c,
            usUsage: 1,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
        RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x80,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
    ];
    unsafe {
        if RegisterRawInputDevices(
            devices.as_ptr(),
            devices.len() as u32,
            size_of::<RAWINPUTDEVICE>() as u32,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

fn matches_rc003_keyboard(path: &str, address: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.contains("_dev_vid&012717_pid&32b8_") && path.contains(&format!("_{address}#"))
}

fn device_name(device: HANDLE) -> Option<String> {
    let mut length = 0;
    unsafe {
        if GetRawInputDeviceInfoW(device, RIDI_DEVICENAME, std::ptr::null_mut(), &mut length)
            == u32::MAX
            || length == 0
        {
            return None;
        }
        let mut name = vec![0u16; length as usize];
        let result = GetRawInputDeviceInfoW(
            device,
            RIDI_DEVICENAME,
            name.as_mut_ptr().cast(),
            &mut length,
        );
        (result != u32::MAX).then(|| {
            String::from_utf16_lossy(
                &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())],
            )
        })
    }
}

fn report_watch(header: &RAWINPUTHEADER, key: &RAWKEYBOARD, down: bool) {
    let Ok(watch) = WATCH.lock() else { return };
    let Some(watch) = watch.as_ref() else { return };
    let Some(name) = device_name(header.hDevice) else {
        return;
    };
    let path = name.to_ascii_lowercase();
    if !watch.address.is_empty() && !path.contains(&format!("_{}#", watch.address)) {
        return;
    }
    crate::voice_diagnostics::voice_trace!("raw_signal", serde_json::json!({
        "vk": key.VKey, "scan": key.MakeCode, "flags": key.Flags, "down": down,
        "device_tail": path.rsplit('#').next().unwrap_or("").chars().take(12).collect::<String>(),
    }));
    let _ = watch.app.emit(
        "kd-signal-raw",
        serde_json::json!({
            "vk": key.VKey,
            "scan": key.MakeCode,
            "flags": key.Flags,
            "down": down,
        }),
    );
}

/// 缓冲要放得下 RAWHID：消费者控制条目比键盘结构大。
const RAW_INPUT_BUFFER: usize = 512;

fn keyboard_event(handle: HRAWINPUT) {
    // 先读报文：录制不依赖语音通道是否已建立。
    let mut buffer = MaybeUninit::<[u8; RAW_INPUT_BUFFER]>::uninit();
    let mut size = RAW_INPUT_BUFFER as u32;
    unsafe {
        let bytes = GetRawInputData(
            handle,
            RID_INPUT,
            buffer.as_mut_ptr().cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        );
        if bytes < size_of::<RAWINPUTHEADER>() as u32 || bytes as usize > RAW_INPUT_BUFFER {
            return;
        }
        let input = buffer.as_ptr().cast::<u8>();
        let header = std::ptr::addr_of!((*(input as *const RAWINPUT)).header).read();
        if header.hDevice.is_null() {
            return;
        }
        if let Some(path) = device_name(header.hDevice) {
            if let Ok(mut guard) = LAST_DEVICE.lock() {
                *guard = Some(path);
            }
        }
        if RAW_SEEN.fetch_add(1, Ordering::Relaxed) < 50 {
            crate::voice_diagnostics::voice_trace!("raw_input_seen", serde_json::json!({
                "type": header.dwType,
                "path": device_name(header.hDevice).unwrap_or_default(),
            }));
        }
        if header.dwType == RIM_TYPEHID {
            // 消费者控制 / 厂商自定义集合：整份报告原样上报，供录制解析。
            let hid = std::ptr::addr_of!((*(input as *const RAWINPUT)).data.hid);
            let size_hid = (*hid).dwSizeHid as usize;
            let count = (*hid).dwCount as usize;
            let bytes_hid = size_hid.saturating_mul(count).min(64);
            if bytes_hid == 0 {
                return;
            }
            let raw = std::slice::from_raw_parts(
                std::ptr::addr_of!((*hid).bRawData).cast::<u8>(),
                bytes_hid,
            );
            let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
            if raw.iter().all(|b| *b == 0) {
                return;
            }
            if let Ok(watch) = WATCH.lock() {
                if let Some(watch) = watch.as_ref() {
                    let _ = watch.app.emit(
                        "kd-signal-raw",
                        serde_json::json!({ "kind": "hid", "hex": hex, "size": size_hid, "count": count }),
                    );
                }
            }
            crate::voice_diagnostics::voice_trace!("raw_hid_report",
                serde_json::json!({ "hex": hex, "size": size_hid, "count": count }));
            return;
        }
        if header.dwType != RIM_TYPEKEYBOARD {
            return;
        }
        let key = std::ptr::addr_of!((*(input as *const RAWINPUT)).data.keyboard).read();
        let down_now = key.Flags & RI_KEY_BREAK as u16 == 0;
        if RAW_KEY_SEEN.fetch_add(1, Ordering::Relaxed) < 50 {
            crate::voice_diagnostics::voice_trace!("raw_input_key", serde_json::json!({
                "vk": key.VKey,
                "scan": key.MakeCode,
                "flags": key.Flags,
                "down": down_now,
                "path": device_name(header.hDevice).unwrap_or_default(),
            }));
        }
        report_watch(&header, &key, down_now);
        // 只有遥控器自己的键盘集合才进分发器
        if is_dispatch_device(header.hDevice) {
            // 遥控器被按醒：待命下一轮立刻抢连 GATT，不用等退避重试。
            crate::voice::standby_wake();
            // 探针：记录遥控器按键的键值与设备路径，用于确认型号差异。
            crate::voice_diagnostics::voice_trace!(
                "dispatch_key",
                serde_json::json!({
                    "vk": key.VKey,
                    "scan": key.MakeCode,
                    "flags": key.Flags,
                    "down": down_now,
                    "path": device_name(header.hDevice).unwrap_or_default(),
                })
            );
            // 屏蔽钩子按真实虚拟键认设备：HID 直读只认得 usage，这里补上 VK。
            if let Some(path) = device_name(header.hDevice) {
                crate::key_shield::learn_for(&path, key.VKey);
            }
            // 键盘集合被系统独占、直读打不开时，原始输入是唯一能确认来源的通道：
            // 把边沿喂给屏蔽钩子，它才能认领并吞掉这颗键（否则音量条会照常弹）。
            crate::key_shield::note_edge(key.VKey, down_now);
            crate::key_dispatch::handle(key.VKey, down_now);
        } else {
            log_ignored_device(header.hDevice);
        }
        // RC003 exposes HID usage 0x003E as keyboard F5.
        if key.VKey != 0x74 {
            return;
        }
        let Ok(mut route) = ROUTE.lock() else { return };
        let Some(route) = route.as_mut() else { return };
        let device = header.hDevice as usize;
        let down = key.Flags & RI_KEY_BREAK as u16 == 0;
        if down {
            if route.held_device.is_some()
                || !device_name(header.hDevice)
                    .is_some_and(|name| matches_rc003_keyboard(&name, &route.address))
            {
                return;
            }
            route.held_device = Some(device);
        } else if route.held_device == Some(device) {
            route.held_device = None;
        } else {
            return;
        }
        crate::voice_diagnostics::voice_trace!("hid_mic_edge", serde_json::json!({
            "usage_page": 7, "usage": 0x3e, "vk": key.VKey, "scan_code": key.MakeCode, "down": down,
        }));
        let _ = route.sender.send(GattEvent::PhysicalMic(down));
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_INPUT => keyboard_event(lparam as HRAWINPUT),
        WM_INPUT_DEVICE_CHANGE => {
            // 设备出现/消失都要记：集合节点起不来时这里能看出是设备没来还是来了打不开。
            crate::voice_diagnostics::voice_trace!("raw_input_device_change", serde_json::json!({
                "change": if wparam == GIDC_ARRIVAL as usize { "arrival" } else { "removal" },
                "path": device_name(lparam as HANDLE).unwrap_or_default(),
            }));
            if wparam == GIDC_ARRIVAL as usize {
                // 集合刚出现：让 HID 直读立刻抢一次，别等下一个轮询周期。
                crate::hid_collection::request_reopen();
                // 遥控器被拿起/按键唤醒时它的 HID 集合会重新出现：待命马上抢连 GATT，
                // 不用等退避重试，也不用用户再点一次。
                crate::voice::standby_wake();
            }
            if wparam == GIDC_REMOVAL as usize {
                if let Ok(mut route) = ROUTE.lock() {
                    if let Some(route) = route
                        .as_mut()
                        .filter(|r| r.held_device == Some(lparam as usize))
                    {
                        route.held_device = None;
                        let _ = route.sender.send(GattEvent::PhysicalMic(false));
                    }
                }
            }
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(window_proc), 0x4b4456);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_selected_rc003_can_supply_mic_edges() {
        let path = r"\\?\HID#{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&012717_PID&32b8_REV&00a4_C05D39FA1A78#a&10ff75d0&0&0000";
        assert!(matches_rc003_keyboard(path, "c05d39fa1a78"));
        assert!(!matches_rc003_keyboard(path, "a05d39fa1a78"));
        assert!(!matches_rc003_keyboard(
            r"\\?\HID#VID_046D&PID_C338#8&5091232",
            "c05d39fa1a78"
        ));
    }
}

/// 设备路径里的 VID/PID 有两种写法：`vid&012717`、`vid_046d`，
/// 经典蓝牙还会写成 `vid&000205ac`（前面补了 0002），所以只比较后四位。
fn id_matches(path: &str, base: &str, wanted: &str) -> bool {
    for marker in [format!("{base}&"), format!("{base}_")] {
        let mut rest = path;
        while let Some(index) = rest.find(&marker) {
            let after = &rest[index + marker.len()..];
            let hex: String = after
                .chars()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            if hex.len() >= 4 && hex[hex.len() - 4..].eq_ignore_ascii_case(wanted) {
                return true;
            }
            rest = after;
        }
    }
    false
}
