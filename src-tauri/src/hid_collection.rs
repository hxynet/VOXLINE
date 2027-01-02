//! 直接读取 HID 集合：绕开 Windows 的按键翻译。
//!
//! 有些遥控器把按键放在短报告里（例如 Consumer Control 的 `01 <索引> 00`），
//! 这类报文既不进 Raw Input，也不走 UMDF 拷贝路径，只能按设备接口自己读。
//!
//! 信号来源是可叠加的：这里失败只会记一条日志，不影响键盘、ATVV 等其它来源。

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::mem::size_of;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiGetDeviceInterfaceDetailW,
    SetupDiEnumDeviceInfo, SetupDiGetDevicePropertyW, SetupDiGetDeviceRegistryPropertyW,
    CM_Get_Device_IDW, CM_Get_Parent, DIGCF_ALLCLASSES, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVINFO_DATA,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetFeature, HidD_GetInputReport, HidD_GetPreparsedData,
    HidD_SetOutputReport,
    HidP_GetButtonCaps,
    HidP_GetCaps,
    HidP_GetUsageValue, HidP_GetUsages, HidP_GetValueCaps, HIDP_BUTTON_CAPS, HIDP_CAPS,
    HIDP_VALUE_CAPS, HidP_Input,
};
use windows_sys::Win32::System::IO::CancelIoEx;

const GUID_DEVINTERFACE_HID: windows_sys::core::GUID =
    windows_sys::core::GUID::from_u128(0x4d1e55b2_f16f_11cf_88cb_001111000030);
const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;

static RUNNING: AtomicBool = AtomicBool::new(false);
/// 直读线程当前是否握着目标设备的集合：界面据此判断「已连接 / 未连接」。
static CONNECTED: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// 已打开的集合句柄：停止时取消阻塞中的读，让读线程立刻退出。
static OPEN_HANDLES: Mutex<Vec<isize>> = Mutex::new(Vec::new());
/// 上一次枚举结果：只在结果变化时记日志。
static ENUM_SIGNATURE: Mutex<String> = Mutex::new(String::new());
/// 设备节点刚出现时置位：监督线程立刻重试，不用等下一个轮询周期。
static REOPEN_REQUESTED: AtomicBool = AtomicBool::new(false);

/// 当前直读握着的集合实例 ID：看门狗据此判断设备是否掉线重连换了实例。
static OPEN_INSTANCES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// 最后一次真正收到报告的时刻（毫秒）。用来识别「集合开着但通道没数据」的半连接。
static LAST_REPORT_MS: AtomicU64 = AtomicU64::new(0);
/// 当前绑定的设备（vid, pid）：判断连接状态时要查它的蓝牙链路。
static BOUND_DEVICE: Mutex<Option<(String, String)>> = Mutex::new(None);
/// 当前读者真正绑定的目标；信号录制期间临时换目标后据此恢复。
static ACTIVE_TARGET: Mutex<Option<HidTarget>> = Mutex::new(None);
/// `None` = 不在临时录制；`Some(previous)` = 录制结束后要恢复的旧读者。
static RECORDING_PREVIOUS: Mutex<Option<Option<HidTarget>>> = Mutex::new(None);

#[derive(Clone, PartialEq, Eq)]
struct HidTarget {
    address: String,
    vid: String,
    pid: String,
    /// 通用录制：不绑定任何型号，枚举所有标准 HID usage 集合。
    all: bool,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

/// 当前直读线程握着的集合实例 ID：HidHide 隐藏这些会让我们的句柄失效，
/// 所以隐藏前必须排除它们。
pub fn open_instances() -> Vec<String> {
    OPEN_INSTANCES
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

/// 取消所有已打开句柄的 I/O：让阻塞中的读线程立刻报错退出，触发重开。
/// 蓝牙设备休眠后旧句柄不会自己报错，只能靠这个逼出来。
fn cancel_open_handles() {
    if let Ok(handles) = OPEN_HANDLES.lock() {
        for handle in handles.iter() {
            unsafe { CancelIoEx(*handle as *mut core::ffi::c_void, std::ptr::null()) };
        }
    }
}

/// 设备节点刚出现（原始输入设备到达）时调用，让直读马上抢一次。
pub fn request_reopen() {
    REOPEN_REQUESTED.store(true, Ordering::SeqCst);
}

pub fn stop() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    RUNNING.store(false, Ordering::SeqCst);
    CONNECTED.store(false, Ordering::SeqCst);
    if let Ok(mut active) = ACTIVE_TARGET.lock() {
        *active = None;
    }
    if let Ok(mut handles) = OPEN_HANDLES.lock() {
        for handle in handles.drain(..) {
            unsafe { CancelIoEx(handle as *mut core::ffi::c_void, std::ptr::null()) };
        }
    }
}

/// 录制信号时临时进入通用发现模式：枚举所有标准 HID usage 集合，由实际报告
/// 判断 usage page / usage / 边沿。录制期间动作分发已静音；结束后恢复原读者。
pub fn start_recording() {
    let already_active = ACTIVE_TARGET
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|target| target.all))
        .unwrap_or(false);
    if already_active {
        return;
    }
    let previous = ACTIVE_TARGET.lock().ok().and_then(|guard| guard.clone());
    if let Ok(mut session) = RECORDING_PREVIOUS.lock() {
        // 切换录制热点时保留最初的目标，不能拿临时读者当“原读者”。
        if session.is_none() {
            *session = Some(previous);
        }
    }
    crate::voice_diagnostics::voice_trace!(
        "hid_recording_discovery",
        json!({ "mode": "all_standard_usage_collections" })
    );
    start_internal(String::new(), String::new(), String::new(), true);
}

/// 恢复开始录制前的 HID 直读目标。没有录制过时什么也不做。
pub fn stop_recording() {
    let previous = RECORDING_PREVIOUS
        .lock()
        .ok()
        .and_then(|mut session| session.take());
    let Some(previous) = previous else { return };
    match previous {
        Some(target) if target.all => start_internal(String::new(), String::new(), String::new(), true),
        Some(target) => start_internal(target.address, target.vid, target.pid, false),
        None => stop(),
    }
}

/// 直读链路现在是否真的连着设备（集合已打开）。
pub fn connected() -> bool {
    // 光看句柄不够：设备关掉后句柄照样有效，界面会一直显示"已连接"。
    // 判据：蓝牙链路还连着，或者最近 90 秒内真的收到过报告。
    // 设备关机后链路会断开（几十秒内），界面就会切到未连接。
    if !CONNECTED.load(Ordering::Relaxed) {
        return false;
    }
    let last = LAST_REPORT_MS.load(Ordering::Relaxed);
    if last > 0 && now_ms().saturating_sub(last) < 90_000 {
        return true;
    }
    let bound = BOUND_DEVICE
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    match bound {
        Some((vid, pid)) => link_connected(&vid, &pid),
        None => false,
    }
}

/// 这只设备在系统里是否还配对着（看 `BTHENUM\DEV_<地址>` 节点，不依赖 HID 服务节点）。
///
/// 刚重配的设备往往只有 DEV 节点、HID 服务还没枚举出来，用 HID 节点判断会误报"未配对"。
pub fn device_address(vid: &str, pid: &str) -> Option<String> {
    let wanted_vid = vid.to_ascii_lowercase();
    let wanted_pid = pid.to_ascii_lowercase();
    if wanted_vid.is_empty() || wanted_pid.is_empty() {
        return None;
    }
    let enumerator: Vec<u16> = "BTHENUM".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let info = SetupDiGetClassDevsW(
            std::ptr::null(),
            enumerator.as_ptr(),
            std::ptr::null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        );
        if info == -1 {
            return None;
        }
        let mut index = 0u32;
        let mut found = None;
        loop {
            let mut devinfo = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ClassGuid: windows_sys::core::GUID::from_u128(0),
                DevInst: 0,
                Reserved: 0,
            };
            if SetupDiEnumDeviceInfo(info, index, &mut devinfo) == 0 {
                break;
            }
            index += 1;
            let mut instance = [0u16; 512];
            let mut length = 512u32;
            if SetupDiGetDeviceInstanceIdW(info, &devinfo, instance.as_mut_ptr(), 512, &mut length) == 0 {
                continue;
            }
            let end = instance.iter().position(|c| *c == 0).unwrap_or(instance.len());
            let id = String::from_utf16_lossy(&instance[..end]);
            let lower = id.to_ascii_lowercase();
            if !lower.contains("dev_") || !lower.contains(&wanted_vid) || !lower.contains(&wanted_pid) {
                continue;
            }
            if let Some(address) = address_from_instance(&id) {
                found = Some(address.to_ascii_lowercase());
                break;
            }
        }
        SetupDiDestroyDeviceInfoList(info);
        found
    }
}

/// 这只设备在系统里的蓝牙服务节点地址（12 位十六进制）；没配对就找不到。
pub fn service_address(vid: &str, pid: &str) -> Option<String> {
    let wanted_vid = vid.to_ascii_lowercase();
    let wanted_pid = pid.to_ascii_lowercase();
    if wanted_vid.is_empty() || wanted_pid.is_empty() {
        return None;
    }
    let enumerator: Vec<u16> = "BTHENUM".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let info = SetupDiGetClassDevsW(
            std::ptr::null(),
            enumerator.as_ptr(),
            std::ptr::null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        );
        if info == -1 {
            return None;
        }
        let mut index = 0u32;
        let mut found = None;
        loop {
            let mut devinfo = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ClassGuid: windows_sys::core::GUID::from_u128(0),
                DevInst: 0,
                Reserved: 0,
            };
            if SetupDiEnumDeviceInfo(info, index, &mut devinfo) == 0 {
                break;
            }
            index += 1;
            let mut instance = [0u16; 512];
            let mut length = 512u32;
            if SetupDiGetDeviceInstanceIdW(
                info,
                &devinfo,
                instance.as_mut_ptr(),
                512,
                &mut length,
            ) == 0
            {
                continue;
            }
            let end = instance.iter().position(|c| *c == 0).unwrap_or(instance.len());
            let id = String::from_utf16_lossy(&instance[..end]);
            let lower = id.to_ascii_lowercase();
            // 00001124 = 蓝牙 HID 服务；00001200 = 设备标识服务。
            // 刚重配的设备往往只有 00001200（HID 档还没枚举），也要列出来，
            // 否则用户在「选择设备」里根本选不到它。
            let is_hid = lower.contains("{00001124-");
            let is_device_id = lower.contains("{00001200-");
            if !(is_hid || is_device_id) || !lower.contains("vid&") || !lower.contains("pid&") {
                continue;
            }
            let Some(item_vid) = extract_id_with(&lower, "vid", '&') else {
                continue;
            };
            let Some(item_pid) = extract_id_with(&lower, "pid", '&') else {
                continue;
            };
            if item_vid != wanted_vid || item_pid != wanted_pid {
                continue;
            }
            if let Some(address) = address_from_instance(&id) {
                found = Some(address.to_ascii_lowercase());
                break;
            }
        }
        SetupDiDestroyDeviceInfoList(info);
        found
    }
}

/// 这只设备的 HID 服务节点实例 ID（`BTHENUM\{00001124-…}_VID&…_PID&…\…`）。
/// 半连接状态（蓝牙连着但集合没起来）时用它重启节点。
pub fn hid_service_instance(vid: &str, pid: &str) -> Option<String> {
    let wanted_vid = vid.to_ascii_lowercase();
    let wanted_pid = pid.to_ascii_lowercase();
    if wanted_vid.is_empty() || wanted_pid.is_empty() {
        return None;
    }
    let enumerator: Vec<u16> = "BTHENUM".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let info = SetupDiGetClassDevsW(
            std::ptr::null(),
            enumerator.as_ptr(),
            std::ptr::null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        );
        if info == -1 {
            return None;
        }
        let mut index = 0u32;
        let mut found = None;
        loop {
            let mut devinfo = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ClassGuid: windows_sys::core::GUID::from_u128(0),
                DevInst: 0,
                Reserved: 0,
            };
            if SetupDiEnumDeviceInfo(info, index, &mut devinfo) == 0 {
                break;
            }
            index += 1;
            let mut instance = [0u16; 512];
            let mut length = 512u32;
            if SetupDiGetDeviceInstanceIdW(info, &devinfo, instance.as_mut_ptr(), 512, &mut length) == 0 {
                continue;
            }
            let end = instance.iter().position(|c| *c == 0).unwrap_or(instance.len());
            let id = String::from_utf16_lossy(&instance[..end]);
            let lower = id.to_ascii_lowercase();
            if !lower.contains("{00001124-") || !lower.contains(&wanted_vid) || !lower.contains(&wanted_pid) {
                continue;
            }
            found = Some(id);
            break;
        }
        SetupDiDestroyDeviceInfoList(info);
        found
    }
}

/// 蓝牙链路当前是否连着（设备信息里的 fConnected）。
pub fn link_connected(vid: &str, pid: &str) -> bool {
    let Some(address) = service_address(vid, pid) else {
        return false;
    };
    request_connect_state(&address).map(|state| state.0).unwrap_or(false)
}

/// 读设备信息，返回 (是否连接, 名字)。找不到返回 None。
fn request_connect_state(address: &str) -> Option<(bool, String)> {
    use windows_sys::Win32::Devices::Bluetooth::{
        BluetoothFindFirstRadio, BluetoothFindRadioClose, BluetoothFindNextRadio,
        BluetoothGetDeviceInfo, BLUETOOTH_DEVICE_INFO, BLUETOOTH_FIND_RADIO_PARAMS,
        HBLUETOOTH_RADIO_FIND,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

    let wanted = address.trim().to_ascii_lowercase();
    if wanted.len() != 12 || !wanted.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0u8; 6];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&wanted[index * 2..index * 2 + 2], 16).ok()?;
    }
    let reversed = bytes
        .iter()
        .rev()
        .enumerate()
        .fold(0u64, |value, (index, byte)| value | (*byte as u64) << (8 * index));
    let natural = bytes
        .iter()
        .enumerate()
        .fold(0u64, |value, (index, byte)| value | (*byte as u64) << (8 * index));

    unsafe {
        let params = BLUETOOTH_FIND_RADIO_PARAMS {
            dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
        };
        let mut radio: HANDLE = std::ptr::null_mut();
        let find: HBLUETOOTH_RADIO_FIND = BluetoothFindFirstRadio(&params, &mut radio);
        if find.is_null() {
            return None;
        }
        let mut result = None;
        loop {
            if !radio.is_null() {
                for value in [natural, reversed] {
                    let mut info: BLUETOOTH_DEVICE_INFO = std::mem::zeroed();
                    info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
                    info.Address.Anonymous.ullLong = value;
                    if BluetoothGetDeviceInfo(radio, &mut info) != 0 {
                        let name = String::from_utf16_lossy(&info.szName)
                            .split('\0')
                            .next()
                            .unwrap_or("")
                            .to_string();
                        result = Some((info.fConnected != 0, name));
                        break;
                    }
                }
                CloseHandle(radio);
                if result.is_some() {
                    break;
                }
            }
            radio = std::ptr::null_mut();
            if BluetoothFindNextRadio(find, &mut radio) == 0 {
                break;
            }
        }
        BluetoothFindRadioClose(find);
        result
    }
}

/// 主动请求 Windows 连接这只经典蓝牙 HID 设备：打开 HID 服务会触发一次连接尝试。
/// 休眠的设备不一定会应答，但能排除「系统根本没去连」这种情况。
pub fn request_connect(address: &str) -> Result<String, String> {
    use windows_sys::Win32::Devices::Bluetooth::{
        BluetoothFindFirstRadio, BluetoothFindNextRadio, BluetoothFindRadioClose,
        BluetoothGetDeviceInfo, BluetoothSetServiceState, BLUETOOTH_DEVICE_INFO,
        BLUETOOTH_FIND_RADIO_PARAMS, BLUETOOTH_SERVICE_ENABLE, HBLUETOOTH_RADIO_FIND,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

    let wanted = address.trim().to_ascii_lowercase();
    if wanted.len() != 12 || !wanted.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("bad_address".into());
    }
    // BLUETOOTH_ADDRESS 是 union：rgBytes[0] 是 MAC 的第一个字节，ullLong 按小端拼出来。
    // 实例 ID 里的地址顺序和蓝牙 API 存的顺序不一定一致，两种都试。
    let mut bytes = [0u8; 6];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&wanted[index * 2..index * 2 + 2], 16)
            .map_err(|_| "bad_address".to_string())?;
    }
    let natural = bytes
        .iter()
        .enumerate()
        .fold(0u64, |value, (index, byte)| value | (*byte as u64) << (8 * index));
    let reversed = bytes
        .iter()
        .rev()
        .enumerate()
        .fold(0u64, |value, (index, byte)| value | (*byte as u64) << (8 * index));
    // HID 服务 {00001124-0000-1000-8000-00805f9b34fb}
    let service = windows_sys::core::GUID {
        data1: 0x0000_1124,
        data2: 0x0000,
        data3: 0x1000,
        data4: [0x80, 0x00, 0x00, 0x80, 0x5f, 0x9b, 0x34, 0xfb],
    };

    unsafe {
        let params = BLUETOOTH_FIND_RADIO_PARAMS {
            dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
        };
        let mut radio: HANDLE = std::ptr::null_mut();
        let find: HBLUETOOTH_RADIO_FIND = BluetoothFindFirstRadio(&params, &mut radio);
        if find.is_null() {
            return Err("no_radio".into());
        }
        let mut result = Err("device_not_paired".to_string());
        loop {
            if !radio.is_null() {
                for (order, value) in [("natural", natural), ("reversed", reversed)] {
                    let mut info: BLUETOOTH_DEVICE_INFO = std::mem::zeroed();
                    info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
                    info.Address.Anonymous.ullLong = value;
                    if BluetoothGetDeviceInfo(radio, &mut info) != 0 {
                        continue;
                    }
                    let name = String::from_utf16_lossy(&info.szName)
                        .split('\0')
                        .next()
                        .unwrap_or("")
                        .to_string();
                    let state = format!(
                        "name={name} connected={} remembered={} authenticated={} order={order}",
                        info.fConnected, info.fRemembered, info.fAuthenticated
                    );
                    // 只开不关：DISABLE 会把这台设备从「已配对」里注销掉（实测事件日志：
                    // 「此设备已经作为个人或成对设备删除。你必须重新安装此设备」），不能用来重置。
                    let status = BluetoothSetServiceState(
                        radio,
                        &info,
                        &service,
                        BLUETOOTH_SERVICE_ENABLE,
                    );
                    result = if status == 0 {
                        Ok(state)
                    } else {
                        Err(format!("service_state_failed({status}) {state}"))
                    };
                    break;
                }
                CloseHandle(radio);
                if result.is_ok() {
                    break;
                }
            }
            radio = std::ptr::null_mut();
            if BluetoothFindNextRadio(find, &mut radio) == 0 {
                break;
            }
        }
        BluetoothFindRadioClose(find);
        result
    }
}

/// 打开这只设备的所有集合，每个集合一个读线程。
pub fn start(address: String, vid: String, pid: String) {
    start_internal(address, vid, pid, false);
}

fn start_internal(address: String, vid: String, pid: String, recording_all: bool) {
    stop();
    crate::voice_diagnostics::voice_trace!(
        "hid_collection_start",
        json!({ "address": address.clone(), "vid": vid.clone(), "pid": pid.clone(), "all": recording_all })
    );
    // 有 VID/PID 就能按设备打开，不要求蓝牙地址（经典 HID 没有地址）。
    if !recording_all && address.is_empty() && (vid.is_empty() || pid.is_empty()) {
        return;
    }
    if let Ok(mut bound) = BOUND_DEVICE.lock() {
        *bound = (!recording_all).then(|| (vid.clone(), pid.clone()));
    }
    if let Ok(mut active) = ACTIVE_TARGET.lock() {
        *active = Some(HidTarget {
            address: address.to_ascii_lowercase(),
            vid: vid.clone(),
            pid: pid.clone(),
            all: recording_all,
        });
    }
    RUNNING.store(true, Ordering::SeqCst);
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::Builder::new()
        .name("voxline-hid-read".into())
        .spawn(move || {
            // 遥控器休眠时集合不存在，唤醒后实例 ID 还会变，所以一直重试到停止为止。
            let mut waiting_logged = false;
            // 连续「一打开就掉线」时退避：设备刚连上、还没就绪就被我们打开，很容易把它打断
            // （事件日志里是 HidBth「超出范围或不响应」）。
            let mut quick_failures: u32 = 0;
            // 上次主动请求连接的时间；首次约 2 秒后就试一次，之后每 30 秒。
            let mut last_connect_attempt = Instant::now() - Duration::from_secs(28);
            // 半连接自愈：蓝牙连着但集合迟迟不出现时，重启 HID 服务节点。
            let mut missing_since: Option<Instant> = None;
            let mut last_heal = Instant::now() - Duration::from_secs(600);
            // 看门狗：只起一次，覆盖本次 start 的整个生命周期。
            // 蓝牙设备掉线重连会换实例 ID，旧句柄 ReadFile 会一直阻塞不报错，
            // CONNECTED 卡在 true，重试循环永远不触发。每秒核对一次实例集合，
            // 变了就取消 I/O，逼读线程退出并重开。
            let watch_vid = vid.clone();
            let watch_pid = pid.clone();
            let watch_gen = generation;
            if !recording_all {
                std::thread::Builder::new()
                    .name("voxline-hid-watchdog".into())
                    .spawn(move || {
                        while RUNNING.load(Ordering::SeqCst)
                            && GENERATION.load(Ordering::SeqCst) == watch_gen
                        {
                            std::thread::sleep(Duration::from_millis(1000));
                            // 只看我们自己握着的实例还在不在。
                            // instances() 会多出 BTHENUM 蓝牙父节点等，不能按数量比，
                            // 否则每秒都会误判「变了」，界面就会在已连接/未连接之间狂跳。
                            let present =
                                crate::hid_collection::instances(&watch_vid, &watch_pid);
                            let opened = OPEN_INSTANCES
                                .lock()
                                .map(|guard| guard.clone())
                                .unwrap_or_default();
                            if opened.is_empty() {
                                continue;
                            }
                            let stale = opened.iter().any(|keep| {
                                !present
                                    .iter()
                                    .any(|item| item.eq_ignore_ascii_case(keep))
                            });
                            if stale {
                                cancel_open_handles();
                            }
                        }
                    })
                    .ok();
            }
            while RUNNING.load(Ordering::SeqCst) && GENERATION.load(Ordering::SeqCst) == generation {
                if quick_failures >= 3 {
                    // 连续多次「一打开就掉线」说明设备还没稳住：这时候立刻重开会把它按在
                    // 连-断震荡里（日志里就是 2~3 秒断一次）。按次数逐级冷却，让链路有机会恢复；
                    // 一旦有一次撑过 3 秒，quick_failures 归零、立刻回到紧凑轮询。
                    let delay = match quick_failures {
                        3 => 3_000u64,
                        4 => 6_000,
                        5 => 12_000,
                        _ => 20_000,
                    };
                    crate::voice_diagnostics::voice_trace!(
                        "hid_collection_backoff",
                        json!({ "ms": delay, "failures": quick_failures })
                    );
                    let mut waited = 0u64;
                    while waited < delay {
                        if !RUNNING.load(Ordering::SeqCst)
                            || GENERATION.load(Ordering::SeqCst) != generation
                        {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                        waited += 50;
                    }
                }
                let opened_at = Instant::now();
                let opened_result = if recording_all {
                    open_recording_collections()
                } else {
                    open_collections(&address, &vid, &pid)
                };
                match opened_result {
                    Ok(collections) => {
                        waiting_logged = false;
                        missing_since = None;
                        CONNECTED.store(true, Ordering::SeqCst);
                        crate::key_shield::set_connected(true);

                        // 记下这次握着的实例 ID，看门狗据此判断设备是否换了实例。
                        {
                            let ids: Vec<String> = collections
                                .iter()
                                .map(|item| item.instance_id.clone())
                                .collect();
                            if let Ok(mut opened) = OPEN_INSTANCES.lock() {
                                *opened = ids;
                            }
                        }
                        let readers: Vec<_> = collections
                            .into_iter()
                            .map(|collection| {
                                let label = collection.label.clone();
                                let device_vid = vid.clone();
                                let device_pid = pid.clone();
                                std::thread::Builder::new()
                                    .name(format!("voxline-hid-{label}"))
                                    .spawn(move || {
                                        read_reports(collection, generation, device_vid, device_pid)
                                    })
                            })
                            .collect();
                        for reader in readers {
                            if let Ok(handle) = reader {
                                let _ = handle.join();
                            }
                        }
                        CONNECTED.store(false, Ordering::SeqCst);
                        crate::key_shield::set_connected(false);
                        if let Ok(mut opened) = OPEN_INSTANCES.lock() {
                            opened.clear();
                        }
                        // 目标不在这里清：设备重连后系统会立刻重新接管，目标一旦清空
                        // 那段时间就又漏给系统了。只有真正停止（stop）时才清。
                        // 打开后 3 秒内就掉线算一次快速失败：多半是设备还没就绪。
                        if opened_at.elapsed() < Duration::from_secs(3) {
                            quick_failures = (quick_failures + 1).min(6);
                        } else {
                            quick_failures = 0;
                        }
                    }
                    Err(reason) => {
                        // 设备空闲时集合还没枚举出来：只记一次，别刷屏。
                        if !waiting_logged {
                            waiting_logged = true;
                            crate::voice_diagnostics::voice_trace!(
                                "hid_collection_waiting",
                                json!({ "reason": reason })
                            );
                        }
                        // 半连接：蓝牙链路是通的，但 HID 集合一直不出现。
                        // 这是 Windows 的 HID 档没起来（不是设备没连），重启服务节点即可自愈。
                        if link_connected(&vid, &pid) {
                            let since = *missing_since.get_or_insert_with(Instant::now);
                            if since.elapsed() > Duration::from_secs(20)
                                && last_heal.elapsed() > Duration::from_secs(120)
                            {
                                last_heal = Instant::now();
                                missing_since = None;
                                if let Some(instance) = hid_service_instance(&vid, &pid) {
                                    // 先按普通权限试一次（管理员启动时直接就成功）；
                                    // 失败则弹 UAC 提权重试。
                                    let mut elevated = false;
                                    let mut ok = restart_device(&instance);
                                    if !ok {
                                        elevated = true;
                                        ok = restart_device_elevated(&instance);
                                    }
                                    crate::voice_diagnostics::voice_trace!(
                                        "hid_heal",
                                        json!({
                                            "instance": instance,
                                            "ok": ok,
                                            "elevated": elevated,
                                        })
                                    );
                                }
                            }
                        } else {
                            missing_since = None;
                        }
                        // 已配对但集合一直没起来：隔久一点主动请求一次连接（打开 HID 服务）。
                        // 设备没连上时这个调用必然失败（87），而且会重置服务、把正在建立的
                        // 链路打断 —— 所以只在连续多次都拿不到集合时才试，间隔也从 30s 拉到 2 分钟。
                        if last_connect_attempt.elapsed() > Duration::from_secs(120) {
                            last_connect_attempt = Instant::now();
                            if let Some(address) = service_address(&vid, &pid) {
                                let result = request_connect(&address);
                                crate::voice_diagnostics::voice_trace!(
                                    "hid_reconnect",
                                    json!({
                                        "address": address,
                                        "ok": result.is_ok(),
                                        "detail": match &result {
                                            Ok(state) => state.clone(),
                                            Err(detail) => detail.clone(),
                                        },
                                    })
                                );
                            }
                        }
                    }
                }
                // 设备被按醒后集合出现得很快：轮询要密，事件触发的重试要立刻响应，
                // 否则第一下按键会漏掉（用户得按第二下才生效）。
                // 但设备没应答时不能一直 400ms 硬刷：持续连接请求会把链路搅得更碎，
                // 所以连续失败后按 0.4s → 1s → 2s 退避，一旦拿到集合就恢复紧凑轮询。
                let wait_ms = match quick_failures {
                    0..=4 => 50u64,
                    5..=9 => 250,
                    _ => 500,
                };
                let rounds = (800 / wait_ms).max(1);
                for _ in 0..rounds {
                    if !RUNNING.load(Ordering::SeqCst)
                        || GENERATION.load(Ordering::SeqCst) != generation
                    {
                        return;
                    }
                    if REOPEN_REQUESTED.swap(false, Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(wait_ms));
                }
            }
        })
        .ok();
}

/// 一只已打开的 HID 集合：句柄 + 解析字段。
struct Collection {
    file: File,
    /// `HidD_GetPreparsedData` 的结果，报文解析全程要用。
    preparsed: isize,
    report_len: usize,
    /// Feature 报告长度：保活时用只读的 GetFeature 产生真实流量。
    feature_len: usize,
    /// 输出报告长度：键盘类集合都有（LED），可以拿它做心跳。
    output_len: usize,
    label: String,
    /// 设备实例 ID：下发给过滤驱动，让它只对我们连接的这些集合做隐藏。
    instance_id: String,
    /// 按键字段的 (UsagePage, LinkCollection)：每个组合调一次 `HidP_GetUsages`。
    groups: Vec<(u16, u16)>,
    /// 取值字段的 (UsagePage, LinkCollection, Usage)：每个字段读一次 `HidP_GetUsageValue`。
    fields: Vec<(u16, u16, u16)>,
}

impl Drop for Collection {
    fn drop(&mut self) {
        let handle = self.file.as_raw_handle() as isize;
        if let Ok(mut handles) = OPEN_HANDLES.lock() {
            handles.retain(|item| *item != handle);
        }
        unsafe { HidD_FreePreparsedData(self.preparsed) };
    }
}

/// 提权重启设备节点：走 `runas` 弹一次 UAC，用户点"是"后就由系统执行。
///
/// 返回值只是"提权是否被接受"（>32 表示 ShellExecute 成功启动），
/// 真正的重启结果由外层下一轮枚举来验证。
fn restart_device_elevated(instance: &str) -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let verb: Vec<u16> = "runas".encode_utf16().chain(std::iter::once(0)).collect();
    let file: Vec<u16> = "pnputil.exe".encode_utf16().chain(std::iter::once(0)).collect();
    let params: Vec<u16> = format!("/restart-device \"{instance}\"")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            SW_HIDE,
        )
    };
    result as isize > 32
}

/// 重启一个 PnP 设备节点（等价于设备管理器里的"禁用再启用"）。
///
/// 用它自愈"蓝牙连着但 HID 档没起来"的半连接状态。需要管理员权限：
/// 非管理员时 pnputil 会失败，返回值就是 `false`，不会影响主流程。
fn restart_device(instance: &str) -> bool {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new("pnputil.exe");
    command.args(["/restart-device", instance]);
    command.creation_flags(crate::platform::NO_CONSOLE);
    command.stdin(std::process::Stdio::null());
    command.stdout(std::process::Stdio::null());
    command.stderr(std::process::Stdio::null());
    matches!(command.status(), Ok(status) if status.success())
}

fn read_reports(mut collection: Collection, generation: u64, vid: String, pid: String) {
    crate::voice_diagnostics::voice_trace!(
        "hid_collection_open",
        json!({
            "collection": collection.label,
            "report_len": collection.report_len,
            "buttons": collection.groups.len(),
            "values": collection.fields.len(),
        })
    );
    // HidP 要求报告长度和描述符里声明的一致：多给一个字节都会返回
    // HIDP_STATUS_INVALID_REPORT_LENGTH（0xc0110003），解析就全空了。
    let report_len = collection.report_len;
    // 报告照旧从集合自己读：设备空闲时不会有报文上来，链路会因为一直没有流量被
    // 判超时断开（经典蓝牙遥控器的表现：自己掉线 → 灯闪 → 按键重连 → 又掉）。
    // 所以起一个保活线程，隔 8 秒发一次 HID GET_REPORT，让链路一直有控制通道流量。
    // 设备空闲时链路没流量就会被判超时断开（表现：自己掉线 → 灯闪 → 按键重连 → 又掉）。
    // 这个遥控器不接受 GetInputReport，所以先试只读的 GetFeature，再退到 GetInputReport。
    // 间隔 4 秒：比空闲判定窗口更短，又不至于把设备唤醒得太频繁。
    // 从打开这一刻开始算静默：一条报告都没收到时，`last` 不能是 0，否则自愈条件永远不成立。
    LAST_REPORT_MS.store(now_ms(), Ordering::SeqCst);
    let keepalive_enabled = std::env::var("VOXLINE_NO_KEEPALIVE").is_err();
    let keepalive = if keepalive_enabled {
        collection.file.try_clone()
        .ok()
        .map(|file| {
            let feature_len = collection.feature_len;
            let output_len = collection.output_len;
            (file, feature_len, output_len)
        })
        .and_then(|(file, feature_len, output_len)| {
            std::thread::Builder::new()
                .name("voxline-hid-keepalive".into())
                .spawn(move || {
                    use std::os::windows::io::AsRawHandle;
                    let mut buffer = vec![0u8; feature_len.max(64)];
                    let led = vec![0u8; output_len.max(1)];
                    let mut failures = 0u32;
                    let mut alive = 0u64;
                    // 记住哪条通道能通（feature / input），之后优先用它；失败再换另一条。
                    // 两条都试过才叫"这个设备没法保活"。
                    let mut channel: Option<&'static str> = None;
                    let mut wait = std::time::Duration::from_millis(1200);
                    while RUNNING.load(Ordering::SeqCst)
                        && GENERATION.load(Ordering::SeqCst) == generation
                    {
                        std::thread::sleep(wait);
                        wait = std::time::Duration::from_secs(4);
                        if !RUNNING.load(Ordering::SeqCst)
                            || GENERATION.load(Ordering::SeqCst) != generation
                        {
                            return;
                        }
                        let handle = file.as_raw_handle() as _;
                        let feature = |buffer: &mut [u8]| -> bool {
                            if feature_len == 0 || buffer.len() < feature_len {
                                return false;
                            }
                            let ok = unsafe {
                                HidD_GetFeature(
                                    handle,
                                    buffer.as_mut_ptr() as *mut core::ffi::c_void,
                                    feature_len as u32,
                                )
                            };
                            ok != 0
                        };
                        let input = |buffer: &mut [u8]| -> bool {
                            if buffer.len() < 64 {
                                return false;
                            }
                            let ok = unsafe {
                                HidD_GetInputReport(
                                    handle,
                                    buffer.as_mut_ptr() as *mut core::ffi::c_void,
                                    64,
                                )
                            };
                            ok != 0
                        };
                        // 先用上一条成功过的通道，失败再换另一条。
                        let ok = match channel {
                            Some("feature") => {
                                if feature(&mut buffer) {
                                    true
                                } else if input(&mut buffer) {
                                    channel = Some("input");
                                    true
                                } else {
                                    false
                                }
                            }
                            Some("input") => {
                                if input(&mut buffer) {
                                    true
                                } else if feature(&mut buffer) {
                                    channel = Some("feature");
                                    true
                                } else {
                                    false
                                }
                            }
                            _ => {
                                if feature(&mut buffer) {
                                    channel = Some("feature");
                                    true
                                } else if input(&mut buffer) {
                                    channel = Some("input");
                                    true
                                } else if output_len > 0 {
                                    // 键盘类集合的 LED 输出报告：发全 0 不改变任何灯的状态语义之外
                                    // 的东西，只产生一次真实写入，链路就不会闲到超时。
                                    let ok = unsafe {
                                        HidD_SetOutputReport(
                                            handle,
                                            led.as_ptr() as *const core::ffi::c_void,
                                            output_len as u32,
                                        )
                                    } != 0;
                                    if ok {
                                        channel = Some("output");
                                    }
                                    ok
                                } else {
                                    false
                                }
                            }
                        };
                        // 不再按"静默"重启节点：设备空闲时本来就没有报告，
                        // 那样会把正常空闲误判成假连接，每两分钟重启一次节点反而制造断线。
                        // 真正的半连接（蓝牙连着但没有集合）由外层循环处理。
                        if ok {
                            alive += 1;
                            failures = 0;
                            if alive == 1 {
                                // 第一次成功：把选中的通道记下来，以后排查一眼就知道心跳走的哪条。
                                crate::voice_diagnostics::voice_trace!(
                                    "hid_keepalive_channel",
                                    json!({ "channel": channel, "feature_len": feature_len })
                                );
                            }
                            continue;
                        }
                        failures += 1;
                        if failures == 1 || failures % 20 == 0 {
                            crate::voice_diagnostics::voice_trace!(
                                "hid_keepalive_failed",
                                json!({
                                    "failures": failures,
                                    "alive": alive,
                                    "channel": channel,
                                    "feature_len": feature_len,
                                    "output_len": output_len,
                                })
                            );
                        }
                        if failures >= 15 {
                            return;
                        }
                    }
                })
                .ok()
        })
    } else {
        None
    };
    let _keepalive = keepalive;

    let mut buffer = vec![0u8; report_len];
    let mut pressed: HashSet<(u16, u16)> = HashSet::new();
    let mut active_index: Option<u8> = None;
    let mut raw_logged = 0;
    let mut read_errors = 0;
    let mut exit_reason = "stopped";
    while RUNNING.load(Ordering::SeqCst) && GENERATION.load(Ordering::SeqCst) == generation {
        let filled = match collection.file.read(&mut buffer) {
            Ok(0) => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Ok(read) => {
                LAST_REPORT_MS.store(now_ms(), Ordering::SeqCst);
                read
            }
            // 设备被移除或读被取消：交给监督线程重新打开。
            Err(error) => {
                if read_errors < 5 {
                    read_errors += 1;
                    crate::voice_diagnostics::voice_trace!(
                        "hid_read_error",
                        json!({
                            "collection": collection.label,
                            "error": error.to_string(),
                            "os": error.raw_os_error(),
                        })
                    );
                }
                exit_reason = "read_error";
                break;
            }
        };
        let filled = filled.min(report_len);
        // HidP 按整份报告长度解析，短读时把尾巴清零，避免拿上一次的数据。
        for byte in buffer[filled..report_len].iter_mut() {
            *byte = 0;
        }
        if filled < 2 {
            continue;
        }
        let mut notes: Vec<String> = Vec::new();
        let current = pressed_usages(&collection, &buffer[..report_len], &mut notes);
        if raw_logged < 30 {
            raw_logged += 1;
            let hex: String = buffer[..filled]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            crate::voice_diagnostics::voice_trace!(
                "hid_raw_report",
                json!({
                    "collection": collection.label,
                    "hex": hex,
                    "pressed": current
                        .iter()
                        .map(|(page, usage)| format!("{page:#06x}:{usage:#06x}"))
                        .collect::<Vec<_>>(),
                    "notes": notes,
                })
            );
        }
        if collection.groups.is_empty() && collection.fields.is_empty() {
            // 描述符里没有可解析的字段：沿用按字节索引的老路子。
            let index = buffer[1];
            let next = (index != 0).then_some(index);
            if next == active_index {
                continue;
            }
            if let Some(previous) = active_index {
                emit_index(previous, false);
            }
            if let Some(current) = next {
                emit_index(current, true);
            }
            active_index = next;
            continue;
        }
        for item in current.difference(&pressed) {
            emit_usage(item.0, item.1, true);
        }
        for item in pressed.difference(&current) {
            emit_usage(item.0, item.1, false);
        }
        pressed = current;
    }
    // 设备断开时还按着的键要补一次抬起，否则分发器会一直认为它在按住。
    for item in pressed.iter() {
        emit_usage(item.0, item.1, false);
    }
    crate::voice_diagnostics::voice_trace!(
        "hid_collection_closed",
        json!({ "collection": collection.label, "reason": exit_reason })
    );
}

/// 这份报告里当前按下的 (UsagePage, Usage)；`notes` 收集每一步的解析结果，供排查。
fn pressed_usages(
    collection: &Collection,
    report: &[u8],
    notes: &mut Vec<String>,
) -> HashSet<(u16, u16)> {
    let mut found = HashSet::new();
    let length = report.len() as u32;
    let mut note = |text: String| {
        if notes.len() < 24 {
            notes.push(text);
        }
    };
    unsafe {
        for (page, link) in &collection.groups {
            let mut list = [0u16; 32];
            let mut count = list.len() as u32;
            let status = HidP_GetUsages(
                HidP_Input,
                *page,
                *link,
                list.as_mut_ptr(),
                &mut count,
                collection.preparsed,
                report.as_ptr() as *mut u8,
                length,
            );
            if status != HIDP_STATUS_SUCCESS {
                note(format!(
                    "usages page={page:#06x} link={link} status={status:#x}"
                ));
                continue;
            }
            let usages = &list[..(count as usize).min(list.len())];
            note(format!("usages page={page:#06x} link={link} -> {usages:?}"));
            for usage in usages {
                if *usage != 0 {
                    found.insert((*page, *usage));
                }
            }
        }
        for (page, link, usage) in &collection.fields {
            let mut value = 0u32;
            let status = HidP_GetUsageValue(
                HidP_Input,
                *page,
                *link,
                *usage,
                &mut value,
                collection.preparsed,
                report.as_ptr(),
                length,
            );
            if status != HIDP_STATUS_SUCCESS {
                note(format!(
                    "value page={page:#06x} usage={usage:#06x} status={status:#x}"
                ));
                continue;
            }
            if value == 0 {
                continue;
            }
            note(format!("value page={page:#06x} usage={usage:#06x} = {value}"));
            // 消费者控制常把 usage 码直接塞进取值字段（>1 的值就是 usage 本身），
            // 布尔字段则按声明的 usage 算按下。
            let pressed = if *page == 0x0c && value > 1 { value as u16 } else { *usage };
            found.insert((*page, pressed));
        }
    }
    found
}

fn emit_usage(page: u16, usage: u16, down: bool) {
// 档案里存的是 VK（如 0xAF 音量加），这里把 HID usage 换成 VK 再分发。
    let known = crate::commands::hid_usage_to_vk(usage);
    let vk = known.unwrap_or(usage);
    // 屏蔽钩子等这条边沿决定要不要吞掉系统按键：只有能确定是真实虚拟键时才报，
    // 否则 usage 的数值可能和某个虚拟键撞车，把实体键盘的键吞掉。
    if let Some(vk) = known {
        crate::key_shield::note_edge(vk, down);
    }
    crate::voice_diagnostics::voice_trace!(
        "hid_usage_edge",
        json!({ "page": page, "usage": usage, "vk": vk, "down": down })
    );
    if let Some(app) = crate::key_dispatch::app_handle() {
        use tauri::Emitter;
        let _ = app.emit(
            "kd-signal-raw",
            json!({ "kind": "usage", "page": page, "usage": usage, "vk": vk, "down": down }),
        );
    }
    crate::key_dispatch::handle(vk, down);
}

fn emit_index(index: u8, down: bool) {
    crate::voice_diagnostics::voice_trace!(
        "hid_index_edge",
        json!({ "index": index, "down": down })
    );
    if let Some(app) = crate::key_dispatch::app_handle() {
        use tauri::Emitter;
        let _ = app.emit(
            "kd-signal-raw",
            json!({ "kind": "hid-index", "index": index, "down": down }),
        );
    }
    crate::key_dispatch::handle(index as u16, down);
}

/// 枚举 HID 接口，打开属于这只遥控器的所有集合。
fn open_collections(address: &str, vid: &str, pid: &str) -> Result<Vec<Collection>, String> {
    enumerate_collections(address, vid, pid, false)
}

/// 通用录制：不依赖型号或地址，打开所有键盘/Consumer/系统控制/电话顶层集合。
fn open_recording_collections() -> Result<Vec<Collection>, String> {
    enumerate_collections("", "", "", true)
}

fn is_recording_collection(page: u16, usage: u16) -> bool {
    matches!(
        (page, usage),
        (0x01, 0x06 | 0x07 | 0x80) | (0x0c, 0x01) | (0x0b, _)
    )
}

fn enumerate_collections(
    address: &str,
    vid: &str,
    pid: &str,
    recording_all: bool,
) -> Result<Vec<Collection>, String> {
    let mut opened: Vec<Collection> = Vec::new();
    let mut candidates: Vec<String> = Vec::new();
    let mut seen_total = 0usize;
    let mut related: Vec<serde_json::Value> = Vec::new();
    let wanted_address = address.to_ascii_lowercase();
    unsafe {
        let info = SetupDiGetClassDevsW(
            &GUID_DEVINTERFACE_HID,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if info == -1 {
            return Err("enum_failed".into());
        }
        let mut index = 0u32;
        loop {
            let mut interface = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                InterfaceClassGuid: GUID_DEVINTERFACE_HID,
                Flags: 0,
                Reserved: 0,
            };
            if SetupDiEnumDeviceInterfaces(
                info,
                std::ptr::null_mut(),
                &GUID_DEVINTERFACE_HID,
                index,
                &mut interface,
            ) == 0
            {
                break;
            }
            index += 1;
            let mut needed = 0u32;
            SetupDiGetDeviceInterfaceDetailW(
                info,
                &interface,
                std::ptr::null_mut(),
                0,
                &mut needed,
                std::ptr::null_mut(),
            );
            if needed == 0 {
                continue;
            }
            let mut buffer = vec![0u8; needed as usize];
            // SP_DEVICE_INTERFACE_DETAIL_DATA_W：cbSize 之后紧跟 DevicePath。
            let cb = size_of::<u32>()
                + if cfg!(target_pointer_width = "64") {
                    4
                } else {
                    0
                };
            std::ptr::write_unaligned(buffer.as_mut_ptr() as *mut u32, cb as u32);
            let mut devinfo = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ClassGuid: GUID_DEVINTERFACE_HID,
                DevInst: 0,
                Reserved: 0,
            };
            if SetupDiGetDeviceInterfaceDetailW(
                info,
                &interface,
                buffer.as_mut_ptr().cast(),
                needed,
                &mut needed,
                &mut devinfo,
            ) == 0
            {
                continue;
            }
            let wide = buffer.as_ptr().add(4) as *const u16;
            let mut length = 0usize;
            while *wide.add(length) != 0 && length < 1024 {
                length += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(wide, length));
            let mut instance = [0u16; 512];
            let mut instance_len = 512u32;
            let mut instance_id = String::new();
            if SetupDiGetDeviceInstanceIdW(
                info,
                &mut devinfo,
                instance.as_mut_ptr(),
                512,
                &mut instance_len,
            ) != 0
            {
                let end = instance.iter().position(|c| *c == 0).unwrap_or(0);
                instance_id = String::from_utf16_lossy(&instance[..end]).to_ascii_lowercase();
            }
            let lower = format!("{instance_id} {path}").to_ascii_lowercase();
            seen_total += 1;
            // 经典蓝牙把 VID 写成 vid&000205ac（补了前四位），只能比后四位；
            // 同一只遥控器的各个集合不一定都带地址，所以地址只作补充。
            let by_ids = !vid.is_empty() && !pid.is_empty() && ids_match(&lower, vid, pid);
            let by_address = !wanted_address.is_empty() && lower.contains(&wanted_address);
            // 和目标设备沾边的接口都记下来（没匹配上的也记），否则匹配规则写错时无从发现。
            let related_hit = by_ids
                || by_address
                || (!pid.is_empty() && lower.contains(pid))
                || (!vid.is_empty() && lower.contains(vid));
            let mut entry = json!({
                "instance": instance_id,
                "path": path,
                "matched": by_ids || by_address,
            });
            if !recording_all && !by_ids && !by_address {
                if related_hit {
                    related.push(entry);
                }
                continue;
            }
            let file = match std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0x1 | 0x2 | 0x4)
                .open(&path)
            {
                Ok(file) => file,
                Err(error) => {
                    // 打开失败最常见的原因是被 HidHide 拦了（白名单没匹配上）。
                    entry["open_error"] = json!(format!("{error} (os={:?})", error.raw_os_error()));
                    related.push(entry);
                    continue;
                }
            };
            let handle = file.as_raw_handle() as isize;
            let mut preparsed: isize = 0;
            if HidD_GetPreparsedData(handle as *mut core::ffi::c_void, &mut preparsed) == 0 {
                entry["preparsed_error"] = json!(true);
                related.push(entry);
                continue;
            }
            let mut caps: HIDP_CAPS = std::mem::zeroed();
            if HidP_GetCaps(preparsed, &mut caps) != HIDP_STATUS_SUCCESS {
                entry["caps_error"] = json!(true);
                HidD_FreePreparsedData(preparsed);
                related.push(entry);
                continue;
            }
            let len = caps.InputReportByteLength as usize;
            if len == 0 || len > 512 {
                entry["report_len"] = json!(len);
                HidD_FreePreparsedData(preparsed);
                related.push(entry);
                continue;
            }
            if recording_all && !is_recording_collection(caps.UsagePage, caps.Usage) {
                // 录制只接受标准输入 usage 集合；鼠标、厂商私有模拟量等不进入候选。
                HidD_FreePreparsedData(preparsed);
                continue;
            }
            let (groups, fields, describe) = input_fields(preparsed, &caps);
            let label = collection_label(&instance_id);
            entry["report_len"] = json!(len);
            entry["usage"] = json!(format!("{:04x}/{:04x}", caps.UsagePage, caps.Usage));
            entry["fields"] = json!(describe);
            related.push(entry);
            candidates.push(format!(
                "{label}:{len}:{:04x}/{:04x}:buttons={}:values={}",
                caps.UsagePage,
                caps.Usage,
                groups.len(),
                fields.len()
            ));
            if let Ok(mut handles) = OPEN_HANDLES.lock() {
                handles.push(handle);
            }
            opened.push(Collection {
                file,
                preparsed,
                report_len: len,
                feature_len: caps.FeatureReportByteLength as usize,
                output_len: caps.OutputReportByteLength as usize,
                label,
                instance_id,
                groups,
                fields,
            });
        }
        SetupDiDestroyDeviceInfoList(info);
    }
    trace_enum_once(
        format!("{seen_total}|{related:?}"),
        json!({ "interfaces": seen_total, "related": related }),
    );
    if opened.is_empty() {
        return Err("collection_not_found".into());
    }
    crate::voice_diagnostics::voice_trace!(
        "hid_collection_candidates",
        json!({ "candidates": candidates })
    );
    Ok(opened)
}

/// 枚举结果没变就不重复记：重试循环每秒跑一次，不能刷屏。
fn trace_enum_once(signature: String, fields: serde_json::Value) {
    let Ok(mut last) = ENUM_SIGNATURE.lock() else {
        return;
    };
    if *last == signature {
        return;
    }
    *last = signature;
    crate::voice_diagnostics::voice_trace!("hid_enum", fields);
}

/// 输入报告里要解析的字段：按键组、取值字段，外加一份给人看的描述。
unsafe fn input_fields(
    preparsed: isize,
    caps: &HIDP_CAPS,
) -> (Vec<(u16, u16)>, Vec<(u16, u16, u16)>, Vec<String>) {
    let mut groups: Vec<(u16, u16)> = Vec::new();
    let mut fields: Vec<(u16, u16, u16)> = Vec::new();
    let mut describe: Vec<String> = Vec::new();
    let count = caps.NumberInputButtonCaps as usize;
    if count > 0 {
        let mut buffer: Vec<HIDP_BUTTON_CAPS> = vec![std::mem::zeroed(); count];
        let mut length = count as u16;
        let status = HidP_GetButtonCaps(HidP_Input, buffer.as_mut_ptr(), &mut length, preparsed);
        if status == HIDP_STATUS_SUCCESS {
            for cap in buffer.iter().take((length as usize).min(count)) {
                let group = (cap.UsagePage, cap.LinkCollection);
                if !groups.contains(&group) {
                    groups.push(group);
                }
                let usage = if cap.IsRange != 0 {
                    let range = cap.Anonymous.Range;
                    format!("range {:#06x}-{:#06x}", range.UsageMin, range.UsageMax)
                } else {
                    format!("usage {:#06x}", cap.Anonymous.NotRange.Usage)
                };
                describe.push(format!(
                    "button page={:#06x} link={} id={} {} count={}",
                    cap.UsagePage, cap.LinkCollection, cap.ReportID, usage, cap.ReportCount
                ));
            }
        } else {
            describe.push(format!("button caps failed status={status:#x}"));
        }
    }
    let count = caps.NumberInputValueCaps as usize;
    if count > 0 {
        let mut buffer: Vec<HIDP_VALUE_CAPS> = vec![std::mem::zeroed(); count];
        let mut length = count as u16;
        let status = HidP_GetValueCaps(HidP_Input, buffer.as_mut_ptr(), &mut length, preparsed);
        if status == HIDP_STATUS_SUCCESS {
            for cap in buffer.iter().take((length as usize).min(count)) {
                // 范围字段逐个 usage 读，声明得再宽也只取前 64 个。
                let usages: Vec<u16> = if cap.IsRange != 0 {
                    let range = cap.Anonymous.Range;
                    let max = range.UsageMax.min(range.UsageMin.saturating_add(63));
                    (range.UsageMin..=max).collect()
                } else {
                    vec![cap.Anonymous.NotRange.Usage]
                };
                let usage = if cap.IsRange != 0 {
                    let range = cap.Anonymous.Range;
                    format!("range {:#06x}-{:#06x}", range.UsageMin, range.UsageMax)
                } else {
                    format!("usage {:#06x}", cap.Anonymous.NotRange.Usage)
                };
                describe.push(format!(
                    "value page={:#06x} link={} id={} {} bits={} count={} logical={}-{}",
                    cap.UsagePage,
                    cap.LinkCollection,
                    cap.ReportID,
                    usage,
                    cap.BitSize,
                    cap.ReportCount,
                    cap.LogicalMin,
                    cap.LogicalMax
                ));
                for usage in usages {
                    let field = (cap.UsagePage, cap.LinkCollection, usage);
                    if !fields.contains(&field) {
                        fields.push(field);
                    }
                }
            }
        } else {
            describe.push(format!("value caps failed status={status:#x}"));
        }
    }
    (groups, fields, describe)
}

/// 集合标签：实例路径里带 `&Col01` 就用它，否则退回最后一段。
fn collection_label(instance_id: &str) -> String {
    let lower = instance_id.to_ascii_lowercase();
    if let Some(index) = lower.find("&col") {
        let rest = &lower[index + 1..];
        let end = rest.find('\\').unwrap_or(rest.len());
        return rest[..end].to_string();
    }
    instance_id.rsplit('&').next().unwrap_or("col").to_string()
}

/// 路径里的 VID/PID 有两种写法（`vid&000205ac`、`vid_05ac`），
/// 经典蓝牙还会把 VID 补成 8 位，所以只比后四位。
pub fn id_matches(path: &str, base: &str, wanted: &str) -> bool {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return false;
    }
    // 调用方可能传 000205ac 或 05ac，统一比后四位。
    let wanted = if wanted.len() > 4 {
        &wanted[wanted.len() - 4..]
    } else {
        wanted
    };
    let path = path.to_ascii_lowercase();
    for marker in [format!("{base}&"), format!("{base}_")] {
        let mut rest = path.as_str();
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

/// 设备实例路径 / 接口路径是不是这只 VID/PID 的。
pub fn ids_match(path: &str, vid: &str, pid: &str) -> bool {
    !vid.is_empty() && !pid.is_empty() && id_matches(path, "vid", vid) && id_matches(path, "pid", pid)
}

/// 从实例路径 / 接口路径里取某个 ID（`vid` / `pid`）的后四位，取不到返回空串。
pub fn id_from_path(path: &str, base: &str) -> String {
    let lower = path.to_ascii_lowercase();
    for marker in [format!("{base}&"), format!("{base}_")] {
        if let Some(index) = lower.find(&marker) {
            let hex: String = lower[index + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            if hex.len() >= 4 {
                return hex[hex.len() - 4..].to_string();
            }
        }
    }
    String::new()
}

/// 这只设备当前存在的全部设备节点（父节点 + 各 HID 集合）。
///
/// HidHide 按设备实例路径隐藏，实例 ID 每次重连都会变，所以要按 VID/PID 现查。
pub fn instances(vid: &str, pid: &str) -> Vec<String> {
    instances_with_class(vid, pid)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

/// 同 `instances`，附带安装类名（`Keyboard` / `Mouse` / `HIDClass` / `Bluetooth` …）。
/// 这只设备是经典蓝牙 HID 还是 BLE(HOGP) 的 HID。
///
/// 不按设备名/型号写死：直接看系统里实际枚举出的设备节点 ——
/// `BTHENUM\{00001124-…}` 是经典蓝牙 HID 服务，`BTHLEDEVICE\{00001812-…}` 是 BLE HID over GATT。
/// 两个都没看到就返回 None，交给界面让用户自己决定。
pub fn transport(vid: &str, pid: &str) -> Option<&'static str> {
    let mut classic = false;
    let mut ble = false;
    for (instance, _) in instances_with_class(vid, pid) {
        let lower = instance.to_ascii_lowercase();
        if lower.contains("{00001124-") {
            classic = true;
        }
        if lower.contains("{00001812-") || lower.contains("bthledevice") {
            ble = true;
        }
    }
    if classic {
        Some("classic")
    } else if ble {
        Some("ble")
    } else {
        None
    }
}

pub fn instances_with_class(vid: &str, pid: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    unsafe {
        let info = SetupDiGetClassDevsW(
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        );
        if info == -1 {
            return found;
        }
        let mut index = 0u32;
        loop {
            let mut devinfo = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ClassGuid: windows_sys::core::GUID::from_u128(0),
                DevInst: 0,
                Reserved: 0,
            };
            if SetupDiEnumDeviceInfo(info, index, &mut devinfo) == 0 {
                break;
            }
            index += 1;
            let mut buffer = [0u16; 512];
            let mut length = 512u32;
            if SetupDiGetDeviceInstanceIdW(
                info,
                &mut devinfo,
                buffer.as_mut_ptr(),
                512,
                &mut length,
            ) == 0
            {
                continue;
            }
            let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
            let id = String::from_utf16_lossy(&buffer[..end]);
            if !ids_match(&id, vid, pid) || found.iter().any(|(item, _)| *item == id) {
                continue;
            }
            let class = device_class(info, &devinfo).unwrap_or_default();
            found.push((id, class));
        }
        SetupDiDestroyDeviceInfoList(info);
    }
    found
}

/// 设备节点的安装类名（`SPDRP_CLASS`）。
fn device_class(info: isize, devinfo: &SP_DEVINFO_DATA) -> Option<String> {
    const SPDRP_CLASS: u32 = 0x0000_0007;
    let mut buffer = [0u16; 256];
    let mut needed = 0u32;
    let mut type_ = 0u32;
    let ok = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            info,
            devinfo,
            SPDRP_CLASS,
            &mut type_,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 2) as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

/// 选择器里可以选的一只 HID 设备（键盘 / 消费者控制）。
#[derive(Clone, serde::Serialize)]
pub struct HidDevice {
    pub name: String,
    pub path: String,
    /// SetupAPI 的设备实例路径（HidHide 隐藏时用这个）。
    pub instance: String,
    pub vid: String,
    pub pid: String,
    /// 键盘、消费者控制、系统控制 —— 决定「是不是遥控器类设备」。
    pub kind: String,
}

/// 枚举本机所有键盘类 / 消费者控制类 HID 集合。
///
/// 经典蓝牙遥控器（例如 AB Shutter3）不会出现在 BLE 配对列表里，
/// 但它们在系统里是 HID 键盘，这里可以直接列出来供选择。
pub fn list() -> Vec<HidDevice> {
    let mut found: Vec<HidDevice> = Vec::new();
    unsafe {
        let info = SetupDiGetClassDevsW(
            &GUID_DEVINTERFACE_HID,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if info == -1 {
            return found;
        }
        let mut index = 0u32;
        loop {
            let mut interface = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                InterfaceClassGuid: GUID_DEVINTERFACE_HID,
                Flags: 0,
                Reserved: 0,
            };
            if SetupDiEnumDeviceInterfaces(
                info,
                std::ptr::null_mut(),
                &GUID_DEVINTERFACE_HID,
                index,
                &mut interface,
            ) == 0
            {
                break;
            }
            index += 1;
            let mut needed = 0u32;
            SetupDiGetDeviceInterfaceDetailW(
                info,
                &interface,
                std::ptr::null_mut(),
                0,
                &mut needed,
                std::ptr::null_mut(),
            );
            if needed == 0 {
                continue;
            }
            let mut buffer = vec![0u8; needed as usize];
            let cb = size_of::<u32>()
                + if cfg!(target_pointer_width = "64") {
                    4
                } else {
                    0
                };
            std::ptr::write_unaligned(buffer.as_mut_ptr() as *mut u32, cb as u32);
            let mut devinfo = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ClassGuid: GUID_DEVINTERFACE_HID,
                DevInst: 0,
                Reserved: 0,
            };
            if SetupDiGetDeviceInterfaceDetailW(
                info,
                &interface,
                buffer.as_mut_ptr().cast(),
                needed,
                &mut needed,
                &mut devinfo,
            ) == 0
            {
                continue;
            }
            let wide = buffer.as_ptr().add(4) as *const u16;
            let mut length = 0usize;
            while *wide.add(length) != 0 && length < 1024 {
                length += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(wide, length));
            let mut instance_buf = [0u16; 512];
            let mut instance_len = 512u32;
            let instance = if SetupDiGetDeviceInstanceIdW(
                info,
                &devinfo,
                instance_buf.as_mut_ptr(),
                512,
                &mut instance_len,
            ) != 0
            {
                let end = instance_buf
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(instance_buf.len());
                String::from_utf16_lossy(&instance_buf[..end])
            } else {
                String::new()
            };
            let lower = path.to_ascii_lowercase();
            let Some(vid) = extract_id(&lower, "vid_") else {
                continue;
            };
            let Some(pid) = extract_id(&lower, "pid_") else {
                continue;
            };
            // 只留键盘、系统控制、消费者控制：鼠标、触摸板之类不列。
            let Some((usage_page, usage)) = interface_usage(&path) else {
                continue;
            };
            let kind = match (usage_page, usage) {
                (0x01, 0x06) => "keyboard",
                (0x01, 0x80) => "system",
                (0x0c, 0x01) => "consumer",
                _ => continue,
            };
            // 只列蓝牙父设备下的 HID 集合：USB 键盘、接收器之类不混进来。
            let Some(parent) = device_parent(info, &devinfo) else {
                continue;
            };
            // 往上找到真正带蓝牙地址的那一级：HID 集合 → HID 服务节点 →
            // BTHENUM\{...}_VID&...\..._<地址>_C00000000。
            let chain = ancestors(info, devinfo.DevInst, 5);
            let classic = chain
                .iter()
                .any(|item| item.to_ascii_uppercase().contains("BTHENUM"));
            if !classic {
                continue;
            }
            // 集合自己的名字通常是「符合 HID 标准的消费者控制设备」，
            // 真正有意义的是父节点（蓝牙设备）的 FriendlyName，例如 AB Shutter3。
            let address = chain.iter().find_map(|item| address_from_instance(item));
            let from_registry = address.as_deref().and_then(bluetooth_name);
            let name = from_registry
                .clone()
                .or_else(|| bus_reported_name(info, &devinfo))
                .or_else(|| best_name(info, &devinfo))
                .unwrap_or_else(|| format!("HID 设备 {vid}:{pid}"));
            crate::voice_diagnostics::voice_trace!(
                "hid_device_named",
                json!({
                    "path": path,
                    "parent": parent,
                    "address": address,
                    "registry": from_registry,
                    "name": name,
                    "kind": kind,
                })
            );
            if found
                .iter()
                .any(|item| item.vid == vid && item.pid == pid && item.name == name)
            {
                continue;
            }
            found.push(HidDevice {
                name,
                path,
                instance,
                vid,
                pid,
                kind: kind.to_string(),
            });
        }
        SetupDiDestroyDeviceInfoList(info);
    }
    // 经典蓝牙遥控器空闲时只有「蓝牙 HID 服务」节点，没有 HID 接口；
    // 这一层也列出来，用户不按按键也能选中它。
    list_bluetooth_hid_services(&mut found);
    // SetupAPI 枚举不到的机器上，再走注册表兜底。
    for (vid, pid, name) in paired_bluetooth_devices() {
        if found.iter().any(|item| item.vid == vid && item.pid == pid) {
            continue;
        }
        found.push(HidDevice {
            name,
            path: String::new(),
            instance: String::new(),
            vid,
            pid,
            kind: "classic".into(),
        });
    }
    found.sort_by(|left, right| left.name.to_lowercase().cmp(&right.name.to_lowercase()));
    found
}

/// 枚举 BTHENUM 下的 HID 服务节点（{00001124-...}），补上 idle 设备。
fn list_bluetooth_hid_services(found: &mut Vec<HidDevice>) {
    unsafe {
        let info = SetupDiGetClassDevsW(
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        );
        if info == -1 {
            return;
        }
        let mut index = 0u32;
        loop {
            let mut devinfo = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ClassGuid: windows_sys::core::GUID::from_u128(0),
                DevInst: 0,
                Reserved: 0,
            };
            if SetupDiEnumDeviceInfo(info, index, &mut devinfo) == 0 {
                break;
            }
            index += 1;
            let mut instance = [0u16; 512];
            let mut length = 512u32;
            if SetupDiGetDeviceInstanceIdW(
                info,
                &devinfo,
                instance.as_mut_ptr(),
                512,
                &mut length,
            ) == 0
            {
                continue;
            }
            let end = instance.iter().position(|c| *c == 0).unwrap_or(instance.len());
            let id = String::from_utf16_lossy(&instance[..end]);
            let lower = id.to_ascii_lowercase();
            // 00001124 = 蓝牙 HID 服务；00001200 = 设备标识服务。
            // 刚重配的设备往往只有 00001200（HID 档还没枚举），也要列出来，
            // 否则用户在「选择设备」里根本选不到它。
            if !lower.contains("bthnum") {
                continue;
            }
            let is_hid = lower.contains("{00001124-");
            let is_device_id = lower.contains("{00001200-");
            if !(is_hid || is_device_id) || !lower.contains("vid&") || !lower.contains("pid&") {
                continue;
            }
            let Some(vid) = extract_id_with(&lower, "vid", '&') else {
                continue;
            };
            let Some(pid) = extract_id_with(&lower, "pid", '&') else {
                continue;
            };
            if found.iter().any(|item| item.vid == vid && item.pid == pid) {
                continue;
            }
            let address = address_from_instance(&id);
            let name = address
                .as_deref()
                .and_then(bluetooth_name)
                .or_else(|| registry_friendly_name(&id))
                .filter(|value| !generic_name(value))
                .unwrap_or_else(|| format!("HID 设备 {vid}:{pid}"));
            crate::voice_diagnostics::voice_trace!(
                "hid_service_listed",
                json!({ "instance": id, "address": address, "name": name })
            );
            found.push(HidDevice {
                name,
                path: id.clone(),
                instance: id,
                vid,
                pid,
                kind: "classic".into(),
            });
        }
        SetupDiDestroyDeviceInfoList(info);
    }
}


/// 从注册表列出已配对的蓝牙设备（SetupAPI 在某些机器/状态下枚举不到 BTHENUM，
/// 注册表这条一定在）。返回 (vid, pid, name)。
fn paired_bluetooth_devices() -> Vec<(String, String, String)> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    };

    const ROOT: &str = r"SYSTEM\CurrentControlSet\Enum\BTHENUM";
    let mut out: Vec<(String, String, String)> = Vec::new();
    let wide: Vec<u16> = ROOT.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return out;
        }
        let mut index = 0u32;
        loop {
            let mut buffer = [0u16; 256];
            let mut length = buffer.len() as u32;
            if RegEnumKeyW(key, index, buffer.as_mut_ptr(), length) != 0 {
                break;
            }
            index += 1;
            length = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len()) as u32;
            let name = String::from_utf16_lossy(&buffer[..length as usize]);
            let lower = name.to_ascii_lowercase();
            if !(lower.contains("{00001200-") || lower.contains("{00001124-")) {
                continue;
            }
            let Some(vid) = extract_id_with(&lower, "vid", '&') else {
                continue;
            };
            let Some(pid) = extract_id_with(&lower, "pid", '&') else {
                continue;
            };
            if out.iter().any(|(v, p, _)| *v == vid && *p == pid) {
                continue;
            }
            // 名字依次尝试：蓝牙设备名（最准）→ 注册表 FriendlyName → 兜底。
            let label = address_from_instance(&name)
                .as_deref()
                .and_then(bluetooth_name)
                .or_else(|| registry_friendly_name(&name))
                .filter(|value| !generic_name(value))
                .unwrap_or_else(|| format!("蓝牙设备 {vid}:{pid}"));
            out.push((vid, pid, label));
        }
        RegCloseKey(key);
    }
    out
}

fn extract_id(path: &str, marker: &str) -> Option<String> {
    // BLE / 经典蓝牙的路径分别写成 vid&0123 和 vid_05ac，两种都认。
    let base = marker.trim_end_matches(['_', '&']);
    let marker = if path.contains(marker) {
        marker
    } else {
        return extract_id_with(path, base, '&').or_else(|| extract_id_with(path, base, '_'));
    };
    let start = path.find(marker)? + marker.len();
    let rest = &path[start..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    // 有的路径写 VID&000205AC（多补了 0002），取后四位。
    (digits.len() >= 4).then(|| digits[digits.len() - 4..].to_string())
}

fn extract_id_with(path: &str, base: &str, sep: char) -> Option<String> {
    let marker = format!("{base}{sep}");
    let start = path.find(&marker)? + marker.len();
    let rest = &path[start..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    (digits.len() >= 4).then(|| digits[digits.len() - 4..].to_string())
}

fn interface_usage(path: &str) -> Option<(u16, u16)> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2 | 0x4)
        .open(path)
        .ok()?;
    let handle = file.as_raw_handle() as isize;
    let mut preparsed: isize = 0;
    unsafe {
        if HidD_GetPreparsedData(handle as *mut core::ffi::c_void, &mut preparsed) == 0 {
            return None;
        }
        let mut caps: HIDP_CAPS = std::mem::zeroed();
        let status = HidP_GetCaps(preparsed, &mut caps);
        HidD_FreePreparsedData(preparsed);
        (status == 0x0011_0000).then(|| (caps.UsagePage, caps.Usage))
    }
}

fn friendly_name(
    info: isize,
    devinfo: &SP_DEVINFO_DATA,
) -> Option<String> {
    const SPDRP_FRIENDLYNAME: u32 = 0x0000_000C;
    let mut buffer = [0u16; 256];
    let mut needed = 0u32;
    let mut type_ = 0u32;
    let ok = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            info,
            devinfo,
            SPDRP_FRIENDLYNAME,
            &mut type_,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 2) as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

/// 集合的父设备实例路径（蓝牙遥控器是 BTHENUM\... 或 BTHLE\...）。
fn device_parent(info: isize, devinfo: &SP_DEVINFO_DATA) -> Option<String> {
    use windows_sys::Win32::Devices::Properties::{DEVPROPKEY, DEVPROPTYPE};
    const DEVPKEY_DEVICE_PARENT: DEVPROPKEY = DEVPROPKEY {
        fmtid: windows_sys::core::GUID::from_u128(0x4340a6c5_93fa_4706_972c_7b648008a5a7),
        pid: 8,
    };
    let mut kind: DEVPROPTYPE = 0;
    let mut buffer = [0u16; 512];
    let mut needed = 0u32;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            info,
            devinfo,
            &DEVPKEY_DEVICE_PARENT,
            &mut kind,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 2) as u32,
            &mut needed,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

/// 读设备实例的 FriendlyName（注册表 Enum 下那一层）。
fn registry_friendly_name(instance: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let path = format!(r"SYSTEM\CurrentControlSet\Enum\{instance}");
    let path: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let value: Vec<u16> = "FriendlyName".encode_utf16().chain(std::iter::once(0)).collect();
    let mut buffer = [0u16; 512];
    let mut size = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

/// 沿父节点往上找「真正有意义」的名字：
/// 集合自己叫「符合 HID 标准的消费者控制设备」，上一级叫「蓝牙 HID 设备」，
/// 再上一级才是「AB Shutter3」这种用户认得的名字。
fn best_name(info: isize, devinfo: &SP_DEVINFO_DATA) -> Option<String> {
    let mut devinst = devinfo.DevInst;
    for _ in 0..4 {
        let mut buffer = [0u16; 512];
        let status = unsafe { CM_Get_Device_IDW(devinst, buffer.as_mut_ptr(), buffer.len() as u32, 0) };
        if status != 0 {
            break;
        }
        let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
        let instance = String::from_utf16_lossy(&buffer[..end]);
        if let Some(name) = registry_friendly_name(&instance) {
            if !generic_name(&name) {
                return Some(name);
            }
        }
        let mut parent = 0u32;
        if unsafe { CM_Get_Parent(&mut parent, devinst, 0) } != 0 || parent == devinst {
            break;
        }
        devinst = parent;
    }
    friendly_name(info, devinfo).filter(|name| !generic_name(name))
}

fn generic_name(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return true;
    }
    ["HID 标准", "HID-compliant", "蓝牙 HID 设备", "Bluetooth HID", "USB 输入设备", "USB Input"]
        .iter()
        .any(|marker| name.contains(marker))
}

/// 从设备实例路径里取蓝牙地址：
/// 经典蓝牙是 `..._620220000414_C00000000`，BLE 是 `BTHLE\DEV_75EC062BB838\...`。
fn address_from_instance(instance: &str) -> Option<String> {
    let upper = instance.to_ascii_uppercase();
    if let Some(index) = upper.find("DEV_") {
        let hex: String = upper[index + 4..]
            .chars()
            .take_while(|c| c.is_ascii_hexdigit())
            .collect();
        if hex.len() >= 12 {
            return Some(hex[..12].to_string());
        }
    }
    if let Some(index) = upper.find("_C00000000") {
        let head = &upper[..index];
        let hex: String = head
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_hexdigit())
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        if hex.len() >= 12 {
            return Some(hex[hex.len() - 12..].to_string());
        }
    }
    None
}

/// 蓝牙设备名在 `Enum\<BTHENUM|BTHLE>\DEV_<地址>\<实例>` 的 FriendlyName 上，
/// 父节点这一级只有「蓝牙 HID 设备」这种通用名。
pub(crate) fn bluetooth_name(address: &str) -> Option<String> {
    let address = address.to_ascii_uppercase();
    let needle = ["\\", "DEV_", address.as_str(), "\\"].concat();
    for base in ["BTHENUM", "BTHLE"] {
        let enumerator: Vec<u16> = base.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let info = SetupDiGetClassDevsW(
                std::ptr::null(),
                enumerator.as_ptr(),
                std::ptr::null_mut(),
                DIGCF_ALLCLASSES | DIGCF_PRESENT,
            );
            if info == -1 {
                continue;
            }
            let mut index = 0u32;
            loop {
                let mut devinfo = SP_DEVINFO_DATA {
                    cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                    ClassGuid: windows_sys::core::GUID::from_u128(0),
                    DevInst: 0,
                    Reserved: 0,
                };
                if SetupDiEnumDeviceInfo(info, index, &mut devinfo) == 0 {
                    break;
                }
                index += 1;
                let mut instance = [0u16; 512];
                let mut length = 512u32;
                if SetupDiGetDeviceInstanceIdW(
                    info,
                    &devinfo,
                    instance.as_mut_ptr(),
                    512,
                    &mut length,
                ) == 0
                {
                    continue;
                }
                let end = instance.iter().position(|c| *c == 0).unwrap_or(instance.len());
                let id = String::from_utf16_lossy(&instance[..end]);
                if !id.to_ascii_uppercase().contains(&needle) {
                    continue;
                }
                if let Some(name) = friendly_name(info, &devinfo) {
                    if !generic_name(&name) {
                        SetupDiDestroyDeviceInfoList(info);
                        return Some(name);
                    }
                }
            }
            SetupDiDestroyDeviceInfoList(info);
        }
    }
    None
}

/// 总线报告的设备名（蓝牙遥控器常用这个字段返回真实名字）。
fn bus_reported_name(info: isize, devinfo: &SP_DEVINFO_DATA) -> Option<String> {
    use windows_sys::Win32::Devices::Properties::{DEVPROPKEY, DEVPROPTYPE};
    const DEVPKEY_DEVICE_BUS_REPORTED_DESC: DEVPROPKEY = DEVPROPKEY {
        fmtid: windows_sys::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 4,
    };
    let mut kind: DEVPROPTYPE = 0;
    let mut buffer = [0u16; 512];
    let mut needed = 0u32;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            info,
            devinfo,
            &DEVPKEY_DEVICE_BUS_REPORTED_DESC,
            &mut kind,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 2) as u32,
            &mut needed,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    let name = String::from_utf16_lossy(&buffer[..end]);
    (!generic_name(&name)).then_some(name)
}

/// 从设备节点开始，沿父节点向上收集实例路径。
fn ancestors(info: isize, devinst: u32, depth: usize) -> Vec<String> {
    let _ = info;
    let mut found = Vec::new();
    let mut current = devinst;
    for _ in 0..depth {
        let mut buffer = [0u16; 512];
        let status = unsafe { CM_Get_Device_IDW(current, buffer.as_mut_ptr(), buffer.len() as u32, 0) };
        if status != 0 {
            break;
        }
        let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
        found.push(String::from_utf16_lossy(&buffer[..end]));
        let mut parent = 0u32;
        if unsafe { CM_Get_Parent(&mut parent, current, 0) } != 0 || parent == current {
            break;
        }
        current = parent;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_discovery_accepts_standard_input_pages_not_vendor_or_mouse() {
        assert!(is_recording_collection(0x01, 0x06)); // Keyboard
        assert!(is_recording_collection(0x01, 0x07)); // Keypad
        assert!(is_recording_collection(0x01, 0x80)); // System Control
        assert!(is_recording_collection(0x0c, 0x01)); // Consumer Control
        assert!(is_recording_collection(0x0b, 0x05)); // Telephony
        assert!(!is_recording_collection(0x01, 0x02)); // Mouse
        assert!(!is_recording_collection(0xff01, 0x01)); // Vendor-defined
    }

    /// 经典蓝牙把 VID 补成八位（vid&000205ac），旧代码按四位的 `vid&05ac` 匹配，
    /// 所以直读永远找不到集合。
    #[test]
    fn classic_bluetooth_ids_match_padded_vid() {
        let instance = r"HID\{00001124-0000-1000-8000-00805f9b34fb}_VID&000205ac_PID&022c&Col01\9&1e876e9f&1&0000";
        assert!(ids_match(instance, "05ac", "022c"));
        assert!(ids_match(instance, "000205ac", "022c"));
        assert!(!ids_match(instance, "05ad", "022c"));
        assert!(!ids_match(instance, "05ac", "022d"));
        // USB 写法也认。
        assert!(ids_match(r"HID\VID_046D&PID_C338&MI_00\8&5091232&0&0000", "046d", "c338"));
    }

    #[test]
    fn ids_from_paths_and_labels() {
        let instance = r"BTHENUM\{00001124-0000-1000-8000-00805f9b34fb}_VID&000205AC_PID&022C\8&1F9C77D3&0&620220000414_C00000000";
        assert_eq!(id_from_path(instance, "vid"), "05ac");
        assert_eq!(id_from_path(instance, "pid"), "022c");
        // 接口路径（前端以前传的那个）同样能取出 ID。
        let interface = r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&000205ac_pid&022c&col02#9&1e876e9f&1&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(id_from_path(interface, "vid"), "05ac");
        assert_eq!(id_from_path(interface, "pid"), "022c");
        assert_eq!(
            collection_label(r"HID\{00001124-0000-1000-8000-00805f9b34fb}_VID&000205ac_PID&022c&Col02\9&1e876e9f&1&0001"),
            "col02"
        );
    }
}

#[cfg(test)]
mod list_probe {
    /// 打印当前能列出的设备：排查「选择设备里看不到」时用。
    #[test]
    fn prints_device_list() {
        for device in super::list() {
            println!("{} | vid={} pid={} kind={} path={}", device.name, device.vid, device.pid, device.kind, device.path);
        }
    }
}

#[cfg(test)]
mod enum_probe {
    /// 把 BTHENUM 下的实例 ID 全打出来，看看枚举到底能不能看到设备节点。
    #[test]
    fn dumps_bth_enum_ids() {
        println!("probe-start");
        use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
        let enumerator: Vec<u16> = "BTHENUM".encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let info = SetupDiGetClassDevsW(std::ptr::null(), enumerator.as_ptr(), std::ptr::null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT);
            if info == -1 { println!("枚举失败"); return; }
            let mut index = 0u32;
            loop {
                let mut devinfo = SP_DEVINFO_DATA {
                    cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                    ClassGuid: windows_sys::core::GUID::from_u128(0),
                    DevInst: 0,
                    Reserved: 0,
                };
                if SetupDiEnumDeviceInfo(info, index, &mut devinfo) == 0 { break; }
                index += 1;
                let mut instance = [0u16; 512];
                let mut length = 512u32;
                if SetupDiGetDeviceInstanceIdW(info, &devinfo, instance.as_mut_ptr(), 512, &mut length) == 0 { continue; }
                let end = instance.iter().position(|c| *c == 0).unwrap_or(instance.len());
                println!("{}", String::from_utf16_lossy(&instance[..end]));
            }
            SetupDiDestroyDeviceInfoList(info);
        }
    }
}
