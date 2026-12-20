//! 系统默认录音设备的读取与切换（Windows）。
//!
//! 用的是 `IPolicyConfig::SetDefaultEndpoint`——Windows 没有公开的替代接口，
//! 但它是自 Vista 起一直没变过的内部契约，切换默认设备全靠它。
//! macOS 上对应的实现会是 Core Audio 的
//! `kAudioHardwarePropertyDefaultInputDevice`，接口保持同一套函数名。

use std::ffi::c_void;

use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
    STGM_READ,
};

const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

#[repr(transparent)]
#[derive(Clone)]
struct IPolicyConfig(windows::core::IUnknown);

#[repr(C)]
struct IPolicyConfigVtbl {
    base__: windows::core::IUnknown_Vtbl,
    _pad: [*const c_void; 10],
    set_default_endpoint: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        windows::Win32::Media::Audio::ERole,
    ) -> windows::core::HRESULT,
    _pad2: [*const c_void; 1],
}

unsafe impl windows::core::Interface for IPolicyConfig {
    type Vtable = IPolicyConfigVtbl;
    const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
}
/// Vista 版 PolicyConfig，老接口在新系统上有时更听话。
const CLSID_POLICY_CONFIG_VISTA: GUID = GUID::from_u128(0x568b9108_44bf_40b4_9006_86afe5b5a620);
/// IPolicyConfig 的 IID；显式请求接口，别拿 IUnknown 硬转 vtable。
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

/// ERole
const ROLE_CONSOLE: i32 = 0;
const ROLE_MULTIMEDIA: i32 = 1;
const ROLE_COMMUNICATIONS: i32 = 2;

#[derive(serde::Serialize)]
pub struct MicInfo {
    pub name: String,
    pub id: String,
}

struct Com;

impl Com {
    fn new() -> windows::core::Result<Self> {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Ok(Com)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn device_name(device: &IMMDevice) -> Option<String> {
    unsafe {
        let store: IPropertyStore = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        Some(text.to_string().unwrap_or_default())
    }
}

fn device_id(device: &IMMDevice) -> Option<String> {
    unsafe {
        let id = device.GetId().ok()?;
        Some(id.to_string().unwrap_or_default())
    }
}

/// 所有处于启用状态的录音设备。
pub fn inputs() -> Vec<MicInfo> {
    let _com = match Com::new() {
        Ok(com) => com,
        Err(_) => return Vec::new(),
    };
    let Ok(enumerator) = enumerator() else {
        return Vec::new();
    };
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) })
    else {
        return Vec::new();
    };
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    let mut out = Vec::new();
    for index in 0..count {
        let Ok(device) = (unsafe { collection.Item(index) }) else {
            continue;
        };
        let name = device_name(&device).unwrap_or_default();
        let id = device_id(&device).unwrap_or_default();
        if !name.is_empty() {
            out.push(MicInfo { name, id });
        }
    }
    out
}

/// 当前默认录音设备的名字。
pub fn default_input_name() -> Option<String> {
    let _com = Com::new().ok()?;
    let enumerator = enumerator().ok()?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }.ok()?;
    device_name(&device)
}

/// IPolicyConfig 的 vtable：SetDefaultEndpoint 在第 13 个槽位（IUnknown 占 3 个）。
unsafe fn set_default_endpoint(config: *mut c_void, id: PCWSTR, role: i32) -> i32 {
    let vtable = *(config as *mut *const *const usize);
    let method: extern "system" fn(*mut c_void, PCWSTR, i32) -> i32 =
        std::mem::transmute(*vtable.add(13));
    method(config, id, role)
}

/// 把指定设备设为默认录音设备（同时设通信设备，微信/Teams 用的是通信角色）。
/// PolicyConfig 在已经初始化为 STA 的线程上会返回 0x32，所以放到独立 MTA 线程里调用。
pub fn set_default_input(id: &str) -> Result<(), String> {
    let id = id.to_string();
    let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
    std::thread::spawn(move || {
        let result = (|| -> Result<(), String> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let policy: IPolicyConfig = unsafe {
                CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
            }
            .map_err(|error| format!("创建 PolicyConfig 失败：{error}"))?;
            let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
            let mut failure: Option<i32> = None;
            for role in [
                windows::Win32::Media::Audio::eConsole,
                windows::Win32::Media::Audio::eMultimedia,
                windows::Win32::Media::Audio::eCommunications,
            ] {
                let hr = unsafe {
                    (windows::core::Interface::vtable(&policy).set_default_endpoint)(
                        windows::core::Interface::as_raw(&policy),
                        PCWSTR(wide.as_ptr()),
                        role,
                    )
                };
                crate::voice_diagnostics::voice_trace!(
                    "default_mic_call",
                    serde_json::json!({ "id": id, "role": role.0, "hr": format!("0x{:08X}", hr.0) })
                );
                if hr.is_err() && failure.is_none() {
                    failure = Some(hr.0);
                }
            }
            unsafe { CoUninitialize() };
            match failure {
                Some(code) => Err(format!("设置默认录音设备失败，HRESULT=0x{code:08X}")),
                None => Ok(()),
            }
        })();
        let _ = tx.send(result);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(result) => result,
        Err(_) => Err("切换默认录音设备超时".into()),
    }
}

/// 按名字找录音设备。
pub fn find_input_by_name(name: &str) -> Option<MicInfo> {
    inputs().into_iter().find(|item| item.name == name)
}
