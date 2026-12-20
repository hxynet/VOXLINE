//! 注入端控制：attach 宿主进程、加载 agent、起停拦截、把消息转成协议事件。
//!
//! agent 用 `send()` 发普通对象；frida crate 只把 rpc 响应当 `Send` 转发，其余会兜底成
//! `Message::Other`，原始 JSON 保留在 `data` 字段里 —— 这里按它解析。
//!
//! 注入方式：frida 自带的宿主注入器进不了 WUDFHost（LOCAL SERVICE 账户 + 动态代码限制），
//! 所以按上游验证过的做法走 gadget DLL 注入（见 `gadget.rs`），再经 gadget 暴露的本地端口建会话。

use std::time::Duration;

use frida::{Device, DeviceManager, Frida, Message, Script, ScriptHandler, ScriptOption, Session};
use serde_json::{json, Value};

use crate::gadget;
use crate::protocol;

/// 注入脚本（我们自己的实现：阶段一 报告抹键 + 阶段二 来源绑定）。
const AGENT: &str = include_str!("../agent/voxline-tap-agent.js");

struct Handler;

impl ScriptHandler for Handler {
    fn on_message(&mut self, message: Message, _data: Option<Vec<u8>>) {
        match message {
            // agent 用 send() 发普通对象：crate 只认 RPC 响应的形状，其余兜底成 Other，
            // 原始 JSON 留在 data 字段里。
            Message::Other(value) => {
                let Some(raw) = value.get("data").and_then(Value::as_str) else {
                    if let Some(error) = value.get("error").and_then(Value::as_str) {
                        eprintln!("[tap] agent message undecodable: {error}");
                    }
                    return;
                };
                let Ok(parsed) = serde_json::from_str::<Value>(raw) else {
                    return;
                };
                if parsed.get("type").and_then(Value::as_str) != Some("send") {
                    return;
                }
                if let Some(payload) = parsed.get("payload") {
                    protocol::from_agent(payload);
                }
            }
            Message::Error(error) => {
                eprintln!("[tap] agent script error: {}", error.description);
                protocol::failed("agent_script_error");
            }
            Message::Log(log) => eprintln!("[tap] agent log: {}", log.payload),
            _ => {}
        }
    }
}

/// 起一次拦截；返回 agent 是否接受。
fn start_once<'a>(
    session: &'a Session<'a>,
    key: &str,
    profile: &Value,
    usage_only: bool,
    driver: Option<Value>,
) -> Result<(Script<'a>, bool), &'static str> {
    eprintln!("[tap] start: key={key} usage_only={usage_only} profile={profile}");
    let mut script = session
        .create_script(AGENT, &mut ScriptOption::default())
        .map_err(|_| "script_create_failed")?;
    script
        .handle_message(Handler)
        .map_err(|_| "handler_failed")?;
    script.load().map_err(|_| "script_load_failed")?;
    let args = json!([key, profile, { "usagesOnly": usage_only, "driver": driver }]);
    let accepted = match script.exports.call("start", Some(args)) {
        Ok(Some(Value::Bool(true))) => true,
        Ok(_) => false,
        Err(_) => return Err("rpc_start_failed"),
    };
    if !accepted {
        // 拆掉这次装上的钩子，免得下一张脚本重复挂钩。
        let _ = script.unload();
    }
    Ok((script, accepted))
}

/// 进程还活着吗、叫什么名字（注册表里的 HostPid 可能是设备休眠后残留的死进程）。
fn process_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            eprintln!(
                "[tap] OpenProcess({pid}) failed: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        let mut buffer = [0u16; 512];
        let mut length = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut length) != 0;
        if !ok {
            eprintln!(
                "[tap] QueryFullProcessImageNameW({pid}) failed: {}",
                std::io::Error::last_os_error()
            );
        }
        CloseHandle(handle);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buffer[..length as usize]);
        Some(
            path.rsplit(['\\', '/'])
                .next()
                .unwrap_or(path.as_str())
                .to_ascii_lowercase(),
        )
    }
}

/// 拿到 gadget 上的会话：刚注入时可能要等它就绪，它上报的 pid 也可能和宿主真实 pid 不一致。
fn attach_gadget<'a>(device: &'a Device<'a>, pid: u32) -> Result<Session<'a>, &'static str> {
    for attempt in 0..10 {
        if let Ok(session) = device.attach(pid) {
            return Ok(session);
        }
        if attempt >= 2 {
            for process in device.enumerate_processes() {
                let candidate = process.get_pid();
                if candidate == pid {
                    continue;
                }
                if let Ok(session) = device.attach(candidate) {
                    eprintln!("[tap] attached via gadget-reported pid {candidate}");
                    return Ok(session);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err("gadget_attach_failed")
}

/// 端口上有没有人在听（gadget 起来后才会监听）。
fn port_open(port: u16) -> bool {
    use std::net::{SocketAddr, TcpStream};
    let Ok(address) = format!("127.0.0.1:{port}").parse::<SocketAddr>() else {
        return false;
    };
    TcpStream::connect_timeout(&address, Duration::from_millis(400)).is_ok()
}

fn wait_port(port: u16, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if port_open(port) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// 备好 gadget 并拿到设备：端口按 pid 定死，上一轮留下的 gadget 还在就直接连，否则注入。
///
/// 注意：frida 的 `add_remote_device` 是懒连接，端口没人听也会"成功"，随后 attach 会崩；
/// 所以必须先用普通 socket 确认端口。
fn gadget_device<'a>(
    manager: &'a DeviceManager,
    pid: u32,
) -> Result<(Device<'a>, bool), &'static str> {
    let (dll, port) = gadget::prepare(pid).map_err(|detail| {
        eprintln!("[tap] gadget prepare failed: {detail}");
        "gadget_prepare_failed"
    })?;
    let address = format!("127.0.0.1:{port}");
    eprintln!(
        "[tap] gadget runtime ready: {} (port {port})",
        dll.display()
    );
    let mut injected = false;
    if !port_open(port) {
        eprintln!("[tap] injecting gadget into {pid} ({})", dll.display());
        gadget::inject(pid, &dll).map_err(|detail| {
            eprintln!("[tap] gadget inject failed: {detail}");
            "gadget_inject_failed"
        })?;
        injected = true;
        if !wait_port(port, Duration::from_secs(10)) {
            eprintln!("[tap] gadget did not start listening on {port}");
            return Err("gadget_not_listening");
        }
    }
    let device = manager.get_remote_device(&address).map_err(|error| {
        eprintln!("[tap] remote device {address} failed: {error:?}");
        "gadget_device_failed"
    })?;
    Ok((device, injected))
}

/// 驱动回调信息：agent 用它按蓝牙 MAC 绑定设备身份。
/// 定位失败就不给 —— agent 会退回按报告布局认（见 agent 里的 layoutFallback）。
fn driver_callback(address: &str) -> Option<Value> {
    let callback = match crate::driver::resolve() {
        Ok(callback) => callback,
        Err(detail) => {
            eprintln!("[tap] driver callback unavailable ({detail}); 退回按报告布局认设备");
            return None;
        }
    };
    let bytes: Vec<u8> = (0..6)
        .filter_map(|index| {
            let pair = address.get(index * 2..index * 2 + 2)?;
            u8::from_str_radix(pair, 16).ok()
        })
        .collect();
    if bytes.len() != 6 {
        eprintln!("[tap] bad address for driver binding: {address}");
        return None;
    }
    eprintln!(
        "[tap] driver callback rva=0x{:X} ({}，sha256={})",
        callback.rva, callback.source, callback.sha256
    );
    Some(json!({
        "modulePath": callback.module.to_string_lossy(),
        "rva": callback.rva,
        "address": bytes,
    }))
}

/// 接管宿主进程并保持租约，直到进程结束。
///
/// `usage_only` = true 时用阶段一（按报告布局匹配，安全性靠控制端的宿主独占性校验）；
/// false 时用阶段二（按设备身份绑定来源）。
pub fn run(
    pid: u32,
    key: String,
    profile: Value,
    usage_only: bool,
    address: &str,
) -> Result<(), &'static str> {
    match process_name(pid) {
        None => {
            eprintln!("[tap] host pid {pid} is gone");
            return Err("host_process_gone");
        }
        Some(name) if name != "wudfhost.exe" => {
            eprintln!("[tap] host pid {pid} is {name}, not wudfhost.exe");
            return Err("host_not_wudfhost");
        }
        Some(name) => eprintln!("[tap] attaching to {name} ({pid})"),
    }

    let frida = unsafe { Frida::obtain() };
    let manager = DeviceManager::obtain(&frida);
    let (device, injected) = gadget_device(&manager, pid)?;
    if injected {
        eprintln!("[tap] gadget loaded into {pid}");
    }
    let session = attach_gadget(&device, pid)?;

    let driver = driver_callback(address);
    let (mut script, accepted) = start_once(&session, &key, &profile, usage_only, driver)?;
    if !accepted {
        eprintln!("[tap] agent rejected start (usage_only={usage_only})");
        return Err("start_rejected");
    }

    // 租约 2 秒：必须周期性续，否则 agent 会报 intercept_expired。
    loop {
        std::thread::sleep(Duration::from_millis(800));
        if session.is_detached() {
            protocol::failed("session_detached");
            return Ok(());
        }
        if script.exports.call("renew", None).is_err() {
            protocol::failed("renew_failed");
            return Ok(());
        }
    }
}

/// 调试用：走完整的 gadget 路径（注入 + 建会话 + 加载 agent），不起拦截。
pub fn probe_gadget(pid: u32) -> Result<(), String> {
    eprintln!("[tap] probe: frida init");
    let frida = unsafe { Frida::obtain() };
    let manager = DeviceManager::obtain(&frida);
    eprintln!("[tap] probe: gadget device");
    let (device, _) = gadget_device(&manager, pid).map_err(|detail| detail.to_string())?;
    eprintln!("[tap] probe: attach");
    let session = attach_gadget(&device, pid).map_err(|detail| detail.to_string())?;
    let mut script = session
        .create_script(AGENT, &mut ScriptOption::default())
        .map_err(|error| format!("script_create: {error:?}"))?;
    script
        .load()
        .map_err(|error| format!("script_load: {error:?}"))?;
    let _ = script.unload();
    Ok(())
}

