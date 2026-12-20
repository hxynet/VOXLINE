//! VOXLINE 按键过滤控制端（需要管理员权限）。
//!
//! 用法：`voxline-tap-helper --controller <蓝牙地址12位十六进制> <主进程pid>`
//! 环境变量：
//! - `VOXLINE_DEVICE_INPUT`：设备档案 JSON（报告布局等），agent 用它解析报文。
//! - `VOXLINE_TAP_MODE`：`auto`（默认，先过滤后 usage）/ `filter` / `usage`。
//!
//! 事件按 JSON 行写到 stdout，由主进程读取。

mod driver;
mod gadget;
mod host;
mod protocol;
mod tap;

use serde_json::Value;

/// 控制端要打开并注入 LOCAL SERVICE 的 WUDFHost：管理员令牌里 SeDebugPrivilege 默认是关着的，
/// 不主动启用时 `OpenProcess` 会返回拒绝访问（开机自启的计划任务就是这样）。
fn enable_debug_privilege() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return;
        }
        let mut luid = std::mem::zeroed();
        let name: Vec<u16> = "SeDebugPrivilege\0".encode_utf16().collect();
        if LookupPrivilegeValueW(std::ptr::null(), name.as_ptr(), &mut luid) != 0 {
            let privileges = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            AdjustTokenPrivileges(
                token,
                0,
                &privileges,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
        CloseHandle(token);
    }
}

fn main() {
    enable_debug_privilege();
    let args: Vec<String> = std::env::args().collect();
    // 调试入口：只看能不能定位到驱动回调（不动宿主进程）。
    if args.iter().any(|item| item == "--probe-driver") {
        match driver::resolve() {
            Ok(callback) => println!(
                "driver: rva=0x{:X} source={} sha256={} module={}",
                callback.rva,
                callback.source,
                callback.sha256,
                callback.module.display()
            ),
            Err(detail) => println!("driver: failed ({detail})"),
        }
        return;
    }
    // 调试入口：走完整的 gadget 路径（注入 + 建会话 + 加载 agent），不起拦截。
    if let Some(index) = args.iter().position(|item| item == "--probe-attach") {
        let Some(pid) = args.get(index + 1).and_then(|value| value.parse::<u32>().ok()) else {
            println!("bad pid");
            return;
        };
        println!(
            "probe {pid}: {}",
            match tap::probe_gadget(pid) {
                Ok(()) => "ok".to_string(),
                Err(detail) => format!("failed ({detail})"),
            }
        );
        return;
    }
    let Some(index) = args.iter().position(|item| item == "--controller") else {
        protocol::failed("bad_args");
        return;
    };
    let Some(address) = args.get(index + 1) else {
        protocol::failed("bad_args");
        return;
    };
    let profile: Value = std::env::var("VOXLINE_DEVICE_INPUT")
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let mode = std::env::var("VOXLINE_TAP_MODE").unwrap_or_else(|_| "auto".to_string());

    protocol::waiting();
    let host = match host::find(address) {
        Ok(host) => host,
        Err(detail) => {
            protocol::failed(detail);
            return;
        }
    };
    // 阶段二（来源绑定）是默认；阶段一（按报告布局匹配）只在显式要求且宿主独占时用。
    let usage_only = match mode.as_str() {
        "usage" => {
            if !host.exclusive {
                protocol::failed("host_not_exclusive");
                return;
            }
            true
        }
        _ => false,
    };
    if let Err(detail) = tap::run(host.pid, host.key, profile, usage_only, address) {
        protocol::failed(detail);
    }
}
