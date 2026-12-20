//! gadget 注入：把 frida-gadget 载入 UMDF 宿主，再经它暴露的本地端口建立会话。
//!
//! frida 自带的宿主注入器进不了 WUDFHost（LOCAL SERVICE 账户 + 动态代码限制），
//! 报 "refused to load frida-agent"；所以按上游验证过的做法走 DLL 注入：
//! CreateRemoteThread + LoadLibraryW，不需要在目标里分配可执行内存。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use serde_json::json;

const DLL_NAME: &str = "voxline-tap-gadget.dll";
const CONFIG_NAME: &str = "voxline-tap-gadget.config";
const PORT_BASE: u32 = 39000;
const PORT_SPAN: u32 = 19000;
/// LOCAL SERVICE 的 SID；icacls 用 `*SID` 形式，不受系统语言影响。
const LOCAL_SERVICE_SID: &str = "*S-1-5-19";
/// CreateRemoteThread 里 LoadLibraryW 的等待上限。
const LOAD_TIMEOUT_MS: u32 = 15_000;

fn wide(value: &str) -> Vec<u16> {
    OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 运行时目录：gadget DLL 和配置必须放在 LOCAL SERVICE 读得到的地方。
pub fn runtime_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("VOXLINE_TAP_GADGET_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from(r"C:\ProgramData\VOXLINE\tap")
}

/// 端口按宿主 pid 定死：控制端重启后能直接连回上一轮留下的 gadget，不必重复注入。
pub fn port_for(pid: u32) -> u16 {
    (PORT_BASE + pid % PORT_SPAN) as u16
}

/// 找 gadget DLL：先看环境变量，再看控制端同目录。
fn source_dll() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("VOXLINE_TAP_GADGET_DLL").map(PathBuf::from) {
        if path.is_file() {
            return Ok(path);
        }
    }
    let exe = std::env::current_exe().map_err(|error| format!("current_exe: {error}"))?;
    let candidate = exe
        .parent()
        .ok_or_else(|| "exe_dir_missing".to_string())?
        .join(DLL_NAME);
    if candidate.is_file() {
        return Ok(candidate);
    }
    Err("gadget_dll_missing".into())
}

/// 备好运行时：目录、DLL、配置，并把读权限给 LOCAL SERVICE。
pub fn prepare(pid: u32) -> Result<(PathBuf, u16), String> {
    let root = runtime_root();
    std::fs::create_dir_all(&root).map_err(|error| format!("runtime_dir: {error}"))?;
    let dll = root.join(DLL_NAME);
    if !dll.is_file() {
        let source = source_dll()?;
        std::fs::copy(&source, &dll).map_err(|error| format!("gadget_copy: {error}"))?;
    }
    let port = port_for(pid);
    let body = json!({
        "interaction": {
            "type": "listen",
            "address": "127.0.0.1",
            "port": port,
            "on_load": "resume",
            "on_port_conflict": "fail"
        },
        "runtime": "qjs",
        "teardown": "minimal"
    })
    .to_string();
    std::fs::write(root.join(CONFIG_NAME), &body)
        .map_err(|error| format!("gadget_config: {error}"))?;
    // 另一种命名约定（<dll>.config）也写一份，内容相同。
    let _ = std::fs::write(root.join(format!("{DLL_NAME}.config")), &body);
    grant_local_service(&root)?;
    Ok((dll, port))
}

/// 目标进程属于 LOCAL SERVICE，读不到用户建的目录；显式给它读+执行权限。
fn grant_local_service(root: &Path) -> Result<(), String> {
    // stdout 是给主进程读 JSON 行协议的，icacls 的输出必须丢掉。
    let status = std::process::Command::new("icacls.exe")
        .arg(root)
        .arg("/grant")
        .arg(format!("{LOCAL_SERVICE_SID}:(OI)(CI)(RX)"))
        .args(["/T", "/C", "/Q"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // DETACHED_PROCESS：不要控制台，也就不会拉起 conhost。
        .creation_flags(0x0000_0008)
        .status()
        .map_err(|error| format!("icacls: {error}"))?;
    if !status.success() {
        return Err(format!("gadget_acl_failed: {status}"));
    }
    Ok(())
}

/// 把 gadget 载入宿主进程。
pub fn inject(pid: u32, dll: &Path) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Memory::{
        VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
    };
    use windows_sys::Win32::System::Threading::{
        CreateRemoteThread, GetExitCodeThread, OpenProcess, WaitForSingleObject,
        LPTHREAD_START_ROUTINE, PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION,
        PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
    };

    enable_debug_privilege();

    let path: Vec<u16> = dll
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let bytes = path.len() * std::mem::size_of::<u16>();

    unsafe {
        let handle = OpenProcess(
            PROCESS_CREATE_THREAD
                | PROCESS_QUERY_INFORMATION
                | PROCESS_VM_OPERATION
                | PROCESS_VM_WRITE
                | PROCESS_VM_READ,
            0,
            pid,
        );
        if handle.is_null() {
            return Err(format!("open_process: {}", GetLastError()));
        }
        let remote = VirtualAllocEx(
            handle,
            null_mut(),
            bytes,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            let error = GetLastError();
            CloseHandle(handle);
            return Err(format!("virtual_alloc: {error}"));
        }
        let mut written = 0usize;
        let ok = WriteProcessMemory(
            handle,
            remote,
            path.as_ptr() as *const _,
            bytes,
            &mut written,
        ) != 0
            && written == bytes;
        if !ok {
            let error = GetLastError();
            VirtualFreeEx(handle, remote, 0, MEM_RELEASE);
            CloseHandle(handle);
            return Err(format!("write_memory: {error}"));
        }

        // kernel32 在同一台机器的所有进程里映射到同一地址，直接用本进程查到的入口。
        let kernel = GetModuleHandleW(wide("kernel32.dll").as_ptr());
        let load = GetProcAddress(kernel, c"LoadLibraryW".as_ptr() as *const u8);
        let Some(load) = load else {
            VirtualFreeEx(handle, remote, 0, MEM_RELEASE);
            CloseHandle(handle);
            return Err("load_library_missing".into());
        };
        let routine: LPTHREAD_START_ROUTINE = Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
        >(load));

        let thread = CreateRemoteThread(handle, null_mut(), 0, routine, remote, 0, null_mut());
        if thread.is_null() {
            let error = GetLastError();
            VirtualFreeEx(handle, remote, 0, MEM_RELEASE);
            CloseHandle(handle);
            return Err(format!("create_thread: {error}"));
        }
        WaitForSingleObject(thread, LOAD_TIMEOUT_MS);
        let mut code = 0u32;
        GetExitCodeThread(thread, &mut code);
        CloseHandle(thread);
        VirtualFreeEx(handle, remote, 0, MEM_RELEASE);
        CloseHandle(handle);
        if code == 0 {
            return Err("gadget_load_failed".into());
        }
    }
    Ok(())
}

/// 打开 LOCAL SERVICE 的进程需要 SeDebugPrivilege；当前进程已提权，把它显式打开。
fn enable_debug_privilege() {
    use windows_sys::Win32::Foundation::{CloseHandle, LUID};
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return;
        }
        let mut luid = LUID {
            LowPart: 0,
            HighPart: 0,
        };
        if LookupPrivilegeValueW(null_mut(), wide("SeDebugPrivilege").as_ptr(), &mut luid) != 0 {
            let privileges = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            AdjustTokenPrivileges(token, 0, &privileges, 0, null_mut(), null_mut());
        }
        CloseHandle(token);
    }
}
