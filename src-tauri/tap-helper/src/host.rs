//! 找设备的 UMDF 宿主进程，并算出注入端要的「设备身份」key。
//!
//! 宿主进程由驱动写在注册表里：
//! `HKLM\SYSTEM\CurrentControlSet\Enum\BTHLEDEVICE\<服务>\<实例>\Device Parameters\WUDFDiagnosticInfo`
//! 的 `HostPid`。实例的 `ContainerID` 用来算 key —— 注入端用它绑定设备来源。

use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
};

/// 蓝牙设备枚举器：BLE 设备在 BTHLEDEVICE，老的经典蓝牙在 BTHLE。
const ENUMERATORS: [&str; 2] = [
    r"SYSTEM\CurrentControlSet\Enum\BTHLEDEVICE",
    r"SYSTEM\CurrentControlSet\Enum\BTHLE",
];
const WUDF_SUFFIX: &str = r"Device Parameters\WUDFDiagnosticInfo";

/// 一只设备实例：宿主进程 + 设备身份。
#[derive(Clone)]
pub struct Entry {
    pub service: String,
    pub instance: String,
    pub pid: u32,
    pub key: String,
}

pub struct Host {
    pub pid: u32,
    /// 64 位十六进制的设备身份，注入端用它校验来源。
    pub key: String,
    /// 这个宿主进程是不是只托管我们这一只设备。
    pub exclusive: bool,
}

/// 设备身份：`SHA-256("RemoteMic physical remote v1\0" + 容器 GUID 的 16 字节)`。
pub fn container_key(container: &str) -> Option<String> {
    let trimmed = container.trim().trim_matches(|c| c == '{' || c == '}');
    let id = uuid::Uuid::parse_str(trimmed).ok()?;
    // 0/1 是系统占位，不是真实设备。
    if id.as_u128() <= 1 {
        return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(b"RemoteMic physical remote v1\0");
    hasher.update(id.as_bytes());
    Some(format!("{:x}", hasher.finalize()))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open(parent: HKEY, path: &str) -> Option<HKEY> {
    let mut handle: HKEY = std::ptr::null_mut();
    let status = unsafe { RegOpenKeyExW(parent, wide(path).as_ptr(), 0, KEY_READ, &mut handle) };
    (status == ERROR_SUCCESS).then_some(handle)
}

fn subkeys(handle: HKEY) -> Vec<String> {
    let mut found = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buffer = [0u16; 512];
        let mut length = buffer.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                handle,
                index,
                buffer.as_mut_ptr(),
                &mut length,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        found.push(String::from_utf16_lossy(&buffer[..length as usize]));
        index += 1;
    }
    found
}

/// 读一个值：返回 (类型, 原始字节)。
fn read_value(handle: HKEY, name: &str) -> Option<(u32, Vec<u8>)> {
    let mut kind = 0u32;
    let mut size = 0u32;
    let name = wide(name);
    let status = unsafe {
        RegQueryValueExW(
            handle,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS || size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    let mut size = size;
    let status = unsafe {
        RegQueryValueExW(
            handle,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            data.as_mut_ptr(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some((kind, data))
}

fn read_string(handle: HKEY, name: &str) -> Option<String> {
    let (_kind, data) = read_value(handle, name)?;
    // REG_SZ：UTF-16，可能带结尾 0。
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn read_u32(handle: HKEY, name: &str) -> Option<u32> {
    let (_kind, data) = read_value(handle, name)?;
    (data.len() >= 4).then(|| u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
}

/// 扫出所有带宿主信息的蓝牙 HID 实例。
fn scan() -> Vec<Entry> {
    let mut found: Vec<Entry> = Vec::new();
    for enumerator in ENUMERATORS {
        let Some(root) = open(HKEY_LOCAL_MACHINE, enumerator) else {
            continue;
        };
        for service in subkeys(root) {
            let Some(service_key) = open(root, &service) else {
                continue;
            };
            for instance in subkeys(service_key) {
                let Some(instance_key) = open(service_key, &instance) else {
                    continue;
                };
                let key = read_string(instance_key, "ContainerID")
                    .and_then(|container| container_key(&container));
                unsafe { RegCloseKey(instance_key) };
                let Some(key) = key else { continue };
                let diagnostic = format!("{service}\\{instance}\\{WUDF_SUFFIX}");
                let Some(diagnostic_key) = open(root, &diagnostic) else {
                    continue;
                };
                let pid = read_u32(diagnostic_key, "HostPid");
                unsafe { RegCloseKey(diagnostic_key) };
                let Some(pid) = pid.filter(|pid| *pid > 0) else {
                    continue;
                };
                found.push(Entry {
                    service: service.clone(),
                    instance,
                    pid,
                    key,
                });
            }
            unsafe { RegCloseKey(service_key) };
        }
        unsafe { RegCloseKey(root) };
    }
    found
}

/// 按蓝牙地址找宿主（服务键名里带地址），并判断这个宿主是否只托管我们这一只。
pub fn find(address: &str) -> Result<Host, &'static str> {
    let wanted = address.trim().to_ascii_lowercase();
    if wanted.len() != 12 || !wanted.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("bad_address");
    }
    let entries = scan();
    let mut hosts: Vec<Host> = Vec::new();
    for entry in entries
        .iter()
        .filter(|entry| entry.service.to_ascii_lowercase().contains(&wanted))
    {
        if hosts.iter().any(|host| host.pid == entry.pid) {
            continue;
        }
        // 同一个宿主进程里还有别的设备 → 不独占。
        let exclusive = !entries.iter().any(|other| {
            other.pid == entry.pid && !other.service.to_ascii_lowercase().contains(&wanted)
        });
        hosts.push(Host {
            pid: entry.pid,
            key: entry.key.clone(),
            exclusive,
        });
    }
    match hosts.len() {
        1 => Ok(hosts.remove(0)),
        0 if entries.is_empty() => Err("service_not_found"),
        0 => Err("host_pid_missing"),
        _ => Err("ambiguous_hosts"),
    }
}
