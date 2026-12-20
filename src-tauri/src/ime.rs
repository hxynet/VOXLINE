//! 输入法枚举与切换：直接用 TSF（Text Services Framework）的系统接口。
//!
//! 比注入 `ctrl+win` 这类热键更可靠：不会留下按住的修饰键，也不受用户
//! 把「输入语言热键」改掉的影响。搜狗、讯飞这类第三方输入法都以 TIP
//! （Text Input Processor）形式出现在枚举结果里。

use windows::core::{Interface, GUID};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, IEnumTfInputProcessorProfiles, ITfInputProcessorProfileMgr,
    ITfInputProcessorProfiles, TF_INPUTPROCESSORPROFILE,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, PostMessageW};

const TF_PROFILETYPE_INPUTPROCESSOR: u32 = 1;
const TF_PROFILETYPE_KEYBOARDLAYOUT: u32 = 2;

const TF_IPP_FLAG_ACTIVE: u32 = 0x0001;
const TF_IPP_FLAG_ENABLED: u32 = 0x0002;

const TF_IPPMF_ENABLEPROFILE: u32 = 0x0001;
const TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE: u32 = 0x0004;
const TF_IPPMF_FORSESSION: u32 = 0x2000_0000;

const WM_INPUTLANGCHANGEREQUEST: u32 = 0x0050;

#[derive(serde::Serialize, Clone)]
pub struct ImeInfo {
    /// `tsf:{CLSID}:{ProfileGUID}:{LANGID}` 或 8 位 KLID（如 `00000804`）
    pub id: String,
    pub name: String,
    /// tsf = 输入法自身（搜狗/微软拼音…），layout = 键盘布局
    pub kind: String,
    pub active: bool,
}

struct Com;

impl Com {
    fn new() -> windows::core::Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Com)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn with_profiles<T>(f: impl FnOnce(&ITfInputProcessorProfiles) -> T) -> Option<T> {
    let _com = Com::new().ok()?;
    let profiles: ITfInputProcessorProfiles =
        unsafe { CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) }
            .ok()?;
    Some(f(&profiles))
}

fn guid_str(value: &GUID) -> String {
    format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        value.data1,
        value.data2,
        value.data3,
        value.data4[0],
        value.data4[1],
        value.data4[2],
        value.data4[3],
        value.data4[4],
        value.data4[5],
        value.data4[6],
        value.data4[7],
    )
}

fn parse_guid(text: &str) -> Option<GUID> {
    let clean: String = text
        .chars()
        .filter(|c| *c != '-' && *c != '{' && *c != '}')
        .collect();
    let value = u128::from_str_radix(&clean, 16).ok()?;
    let bytes = value.to_be_bytes();
    Some(GUID {
        data1: u32::from_be_bytes(bytes[0..4].try_into().ok()?),
        data2: u16::from_be_bytes(bytes[4..6].try_into().ok()?),
        data3: u16::from_be_bytes(bytes[6..8].try_into().ok()?),
        data4: bytes[8..16].try_into().ok()?,
    })
}

fn enumerate(profiles: &ITfInputProcessorProfiles) -> Vec<TF_INPUTPROCESSORPROFILE> {
    let mut out = Vec::new();
    let Ok(manager) = profiles.cast::<ITfInputProcessorProfileMgr>() else {
        return out;
    };
    // langid = 0 表示枚举全部语言下的全部输入法
    let Ok(enumerator): windows::core::Result<IEnumTfInputProcessorProfiles> =
        (unsafe { manager.EnumProfiles(0) })
    else {
        return out;
    };
    loop {
        let mut buffer = [unsafe { std::mem::zeroed::<TF_INPUTPROCESSORPROFILE>() }];
        let mut fetched = 0u32;
        let _ = unsafe { enumerator.Next(&mut buffer, &mut fetched) };
        if fetched == 0 {
            break;
        }
        out.push(buffer[0]);
    }
    out
}

fn description(profiles: &ITfInputProcessorProfiles, profile: &TF_INPUTPROCESSORPROFILE) -> String {
    let text = unsafe {
        profiles.GetLanguageProfileDescription(&profile.clsid, profile.langid, &profile.guidProfile)
    };
    match text {
        Ok(value) if !value.is_empty() => value.to_string(),
        _ => format!("输入法 {}", guid_str(&profile.guidProfile)),
    }
}

/// 语言栏里「这个输入法可不可用」由注册表决定：
/// `HKCU\Software\Microsoft\CTF\TIP\{CLSID}\LanguageProfile\0x{LANGID}\{ProfileGUID}\Enable`
/// 它比 TSF 的 ENABLED 标记稳定（后者会随当前激活状态漂移）。
fn registry_enabled(clsid: &GUID, langid: u16, profile: &GUID) -> Option<bool> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
    };
    let path = format!(
        "Software\\Microsoft\\CTF\\TIP\\{{{}}}\\LanguageProfile\\0x{:08x}\\{{{}}}\\",
        guid_str(clsid),
        langid as u32,
        guid_str(profile)
    );
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let name: Vec<u16> = "Enable".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return None;
        }
        let mut kind = 0u32;
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            (&mut value as *mut u32).cast(),
            &mut size,
        );
        RegCloseKey(key);
        if status != 0 || kind != REG_DWORD {
            return None;
        }
        Some(value != 0)
    }
}

/// 用户语言栏里能看到的输入法。
///
/// TSF 会把「装过但没启用」的输入法（各种小语种语音）也列出来，所以只保留
/// 语言栏里真正可用的：注册表 Enable=1；没有这个键时退回 ENABLED 标记。
/// langid 为 0 的是触控输入更正、Ink Correction 这类辅助组件，直接排除。
pub fn list() -> Vec<ImeInfo> {
    with_profiles(|profiles| {
        let mut out = Vec::new();
        for profile in enumerate(profiles) {
            if profile.langid == 0 {
                continue;
            }
            let enabled = match profile.dwProfileType {
                TF_PROFILETYPE_INPUTPROCESSOR => {
                    registry_enabled(&profile.clsid, profile.langid, &profile.guidProfile)
                        .unwrap_or(profile.dwFlags & TF_IPP_FLAG_ENABLED != 0)
                }
                _ => profile.dwFlags & TF_IPP_FLAG_ENABLED != 0,
            };
            if !enabled {
                continue;
            }
            let active = profile.dwFlags & TF_IPP_FLAG_ACTIVE != 0;
            match profile.dwProfileType {
                TF_PROFILETYPE_KEYBOARDLAYOUT => out.push(ImeInfo {
                    id: format!("{:08X}", profile.hkl.0 as u32),
                    name: format!("键盘布局 {:04X}", profile.langid),
                    kind: "layout".into(),
                    active,
                }),
                TF_PROFILETYPE_INPUTPROCESSOR => out.push(ImeInfo {
                    id: format!(
                        "tsf:{}:{}:{:04X}",
                        guid_str(&profile.clsid),
                        guid_str(&profile.guidProfile),
                        profile.langid
                    ),
                    name: description(profiles, &profile),
                    kind: "tsf".into(),
                    active,
                }),
                _ => {}
            }
        }
        out
    })
    .unwrap_or_default()
}

/// 给前台窗口发一次 WM_INPUTLANGCHANGEREQUEST。
/// TSF 的 ActivateProfile 只改「会话默认值」，已获得焦点的窗口往往要等
/// 下次切换焦点才生效；补这一下让它立刻切过去。
fn nudge_foreground(hkl: *mut std::ffi::c_void) {
    if hkl.is_null() {
        return;
    }
    unsafe {
        let window = GetForegroundWindow();
        if !window.is_invalid() {
            let _ = PostMessageW(
                Some(window),
                WM_INPUTLANGCHANGEREQUEST,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(hkl as isize),
            );
        }
    }
}

/// 切换到指定输入法。id 来自 [`list`]。
pub fn switch_to(id: &str) -> Result<(), String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("没有指定输入法".into());
    }
    let Some(rest) = id.strip_prefix("tsf:") else {
        return switch_layout(id);
    };
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() != 3 {
        return Err(format!("输入法标识格式不对: {id}"));
    }
    let clsid = parse_guid(parts[0]).ok_or("CLSID 解析失败")?;
    let guid_profile = parse_guid(parts[1]).ok_or("Profile GUID 解析失败")?;
    let langid = u16::from_str_radix(parts[2], 16).map_err(|_| "LANGID 解析失败")?;

    let activated = with_profiles(|profiles| {
        let Ok(manager) = profiles.cast::<ITfInputProcessorProfileMgr>() else {
            return false;
        };
        let result = unsafe {
            manager.ActivateProfile(
                TF_PROFILETYPE_INPUTPROCESSOR,
                langid,
                &clsid,
                &guid_profile,
                HKL(std::ptr::null_mut()),
                TF_IPPMF_FORSESSION | TF_IPPMF_ENABLEPROFILE | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
            )
        };
        if result.is_ok() {
            true
        } else {
            unsafe { profiles.ActivateLanguageProfile(&clsid, langid, &guid_profile) }.is_ok()
        }
    })
    .unwrap_or(false);

    if !activated {
        return Err("系统拒绝了这次输入法切换".into());
    }
    // 找到该 profile 的 HKL（TIP 也有自己的 HKL，如搜狗 0xE020804），催前台窗口立即切换
    if let Some(found) = with_profiles(|profiles| {
        enumerate(profiles)
            .into_iter()
            .find(|p| {
                p.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR
                    && p.langid == langid
                    && p.clsid == clsid
                    && p.guidProfile == guid_profile
            })
            .map(|p| p.hkl.0)
    })
    .flatten()
    {
        nudge_foreground(found);
    }
    Ok(())
}

fn switch_layout(klid: &str) -> Result<(), String> {
    let klid = klid.strip_prefix("klid:").unwrap_or(klid);
    if klid.len() != 8 || !klid.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("键盘布局应为 8 位十六进制，收到: {klid}"));
    }
    let wide: Vec<u16> = klid.encode_utf16().chain(std::iter::once(0)).collect();
    let hkl = unsafe {
        windows::Win32::UI::Input::KeyboardAndMouse::LoadKeyboardLayoutW(
            windows::core::PCWSTR(wide.as_ptr()),
            windows::Win32::UI::Input::KeyboardAndMouse::KLF_ACTIVATE,
        )
    }
    .map_err(|_| format!("键盘布局 {klid} 没有安装"))?;
    nudge_foreground(hkl.0);
    Ok(())
}

/// 当前处于激活状态的输入法 id。
pub fn current() -> Option<String> {
    list().into_iter().find(|item| item.active).map(|item| item.id)
}
