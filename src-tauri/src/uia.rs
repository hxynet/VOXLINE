//! 脚本可用的 UI Automation 最小子集。
//!
//! 遥控器脚本最终都要落到「找到某个窗口里的某个控件并操作它」，VOXLIN 自己
//! 没有 GUI 自动化能力，这里把 UIA 的常用动作暴露成命令，供脚本页调用。
//! COM 对象不是线程安全的，所有 UIA 调用都排到同一个工作线程上执行；
//! 脚本只拿整数句柄，不接触 COM 指针。

use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;

use serde_json::{json, Value};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationExpandCollapsePattern,
    IUIAutomationInvokePattern, TreeScope_Children, TreeScope_Descendants,
    UIA_ControlTypePropertyId, UIA_ExpandCollapsePatternId, UIA_InvokePatternId,
    UIA_NativeWindowHandlePropertyId,
    ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded, UIA_NamePropertyId,
    UIA_ValuePatternId, IUIAutomationValuePattern,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetForegroundWindow, IsIconic, SetForegroundWindow, ShowWindow, GA_ROOT,
    SW_RESTORE,
};

struct Registry {
    automation: IUIAutomation,
    elements: Vec<IUIAutomationElement>,
}

impl Registry {
    fn new() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let automation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .expect("UIAutomation 初始化失败");
            Self { automation, elements: Vec::new() }
        }
    }

    fn register(&mut self, element: IUIAutomationElement) -> u64 {
        self.elements.push(element);
        self.elements.len() as u64
    }

    fn get(&self, handle: u64) -> Result<IUIAutomationElement, String> {
        self.elements
            .get(handle.saturating_sub(1) as usize)
            .cloned()
            .ok_or_else(|| "控件句柄已失效".to_string())
    }

    fn foreground(&self) -> Result<IUIAutomationElement, String> {
        unsafe {
            let window = GetForegroundWindow();
            if window.0.is_null() {
                return Err("没有前台窗口".into());
            }
            self.automation
                .ElementFromHandle(window)
                .map_err(|error| format!("读取前台窗口失败：{error}"))
        }
    }
}

type Job = Box<dyn FnOnce(&mut Registry) -> Result<Value, String> + Send>;

static WORKER: OnceLock<Sender<Job>> = OnceLock::new();

fn call(
    job: impl FnOnce(&mut Registry) -> Result<Value, String> + Send + 'static,
) -> Result<Value, String> {
    let sender = WORKER.get_or_init(|| {
        let (sender, receiver) = channel::<Job>();
        std::thread::Builder::new()
            .name("voxline-uia".into())
            .spawn(move || {
                let mut registry = Registry::new();
                while let Ok(job) = receiver.recv() {
                    let _ = job(&mut registry);
                }
            })
            .expect("UIA 线程启动失败");
        sender
    });
    let (reply_tx, reply_rx) = channel();
    sender
        .send(Box::new(move |registry| {
            let result = job(registry);
            let _ = reply_tx.send(result);
            Ok(Value::Null)
        }))
        .map_err(|_| "UIA 线程不可用".to_string())?;
    reply_rx.recv().map_err(|_| "UIA 调用未返回".to_string())?
}

const SELF_WINDOW_ERROR: &str = "这是 VOXLINE 自己的窗口，不能读取它的控件，请换一个程序";

/// 目标窗口属于 VOXLINE 自己：UIA 枚举自己的窗口要界面线程回来应答，
/// 而调用方正等着结果，容易互相卡死，这些入口直接拒绝。
fn is_self_window(hwnd: usize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    if hwnd == 0 {
        return false;
    }
    let handle = windows::Win32::Foundation::HWND(hwnd as *mut std::ffi::c_void);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(handle, Some(&mut pid)) };
    pid == std::process::id()
}

fn foreground_is_self() -> bool {
    let hwnd = unsafe { GetForegroundWindow() };
    is_self_window(hwnd.0 as usize)
}

/// 读屏幕某一点上的控件信息（脚本页的「控件探针」用）。
///
/// 只读不操作：返回控件名、类型、AutomationId 和所属顶层窗口标题，
/// 前端据此拼出“这个控件怎么用 uia 拿到”的示例代码。
#[tauri::command(async)]
pub(crate) fn kd_uia_from_point(x: i32, y: i32) -> Result<Value, String> {
    {
        use windows::Win32::UI::WindowsAndMessaging::WindowFromPoint;
        let point = windows::Win32::Foundation::POINT { x, y };
        let hwnd = unsafe { WindowFromPoint(point) };
        if !hwnd.is_invalid() {
            let top = unsafe { GetAncestor(hwnd, GA_ROOT) };
            if is_self_window(top.0 as usize) {
                return Err(SELF_WINDOW_ERROR.into());
            }
        }
    }
    call(move |registry| {
        let point = windows::Win32::Foundation::POINT { x, y };
        let element = unsafe { registry.automation.ElementFromPoint(point) }
            .map_err(|error| format!("读取屏幕控件失败：{error}"))?;

        // 从命中点一路向上收集祖先链：网页/Electron 里的按钮常常是「无名 Image」，
        // 真正能用来定位的信息在它的祖先（按钮、分组、文档）身上。
        let mut chain: Vec<Value> = Vec::new();
        let mut current = element.clone();
        let mut window_title = String::new();
        let mut process_name = String::new();
        // 优先用「屏幕坐标点所在的顶层窗口」：同进程可能有多个窗口（悬浮球、小工具），
        // 按标题长度挑主窗口会挑错；命中点落在哪个窗口里，那个才是真正的窗口。
        {
            use windows::Win32::UI::WindowsAndMessaging::WindowFromPoint;
            let hwnd = unsafe { WindowFromPoint(point) };
            if !hwnd.is_invalid() {
                let top = unsafe { GetAncestor(hwnd, GA_ROOT) };
                window_title = window_title_of(top);
            }
        }
        // UIA 元素自带 ProcessId：Chromium/Electron 的网页节点祖先都没有原生窗口句柄，
        // 窗口标题拿不到时再按进程兜底；进程名也由它得到。
        if let Ok(pid) = unsafe { element.CurrentProcessId() } {
            if pid > 0 {
                let pid = pid as u32;
                if window_title.is_empty() {
                    window_title = top_window_title_for_pid(pid);
                }
                process_name = crate::app_icons::process_path(pid)
                    .map(|full| full.rsplit(['\\', '/']).next().unwrap_or_default().to_string())
                    .unwrap_or_default();
            }
        }
        let walker = unsafe { registry.automation.ControlViewWalker() }.ok();
        for depth in 0..8 {
            // 近几层的直接子节点也带上：按钮的文字经常放在子 Text 里，按钮自己的
            // Name/HelpText 为空，靠子节点文字才能真正认出它。
            let mut children: Vec<Value> = Vec::new();
            if depth <= 3 {
                if let Some(walker) = &walker {
                    let mut child = unsafe { walker.GetFirstChildElement(&current) }.ok();
                    while let Some(node) = child {
                        if children.len() >= 6 {
                            break;
                        }
                        children.push(json!({
                            "name": name_of(&node),
                            "controlType": control_type_of(&node),
                            "helpText": help_text_of(&node),
                        }));
                        child = unsafe { walker.GetNextSiblingElement(&node) }.ok();
                    }
                }
            }
            chain.push(json!({
                "name": name_of(&current),
                "controlType": control_type_of(&current),
                "automationId": unsafe { current.CurrentAutomationId() }
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                "className": unsafe { current.CurrentClassName() }
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                "helpText": help_text_of(&current),
                "children": children,
            }));
            if depth == 0 {
                if let Ok(rect) = unsafe { current.CurrentBoundingRectangle() } {
                    chain[0]["x"] = json!((rect.left + rect.right) / 2);
                    chain[0]["y"] = json!((rect.top + rect.bottom) / 2);
                }
            }
            if window_title.is_empty() {
                if let Ok(raw) = unsafe { current.CurrentNativeWindowHandle() } {
                    if !raw.is_invalid() {
                        let top = unsafe { GetAncestor(raw, GA_ROOT) };
                        window_title = window_title_of(top);
                        if process_name.is_empty() {
                            process_name = process_name_of(top);
                        }
                    }
                }
            }
            let parent = unsafe { registry.automation.ControlViewWalker() }
                .ok()
                .and_then(|walker| unsafe { walker.GetParentElement(&current) }.ok());
            match parent {
                Some(parent) => current = parent,
                None => break,
            }
        }

        Ok(json!({
            "windowTitle": window_title,
            "processName": process_name,
            "chain": chain,
            "path": path_of(registry, &element),
        }))
    })
}

/// 按进程找可见顶层窗口的标题：同进程多个窗口时挑面积最大的那个（主窗口）。
fn top_window_title_for_pid(pid: u32) -> String {
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible,
    };

    struct Search {
        pid: u32,
        best_title: String,
        best_area: i64,
    }
    extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut owner = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
        if owner == search.pid && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            let length = unsafe { GetWindowTextLengthW(hwnd) };
            if length > 0 {
                let mut rect = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
                    let area = (rect.right - rect.left) as i64 * (rect.bottom - rect.top) as i64;
                    if area > search.best_area {
                        let mut buffer = vec![0u16; length as usize + 1];
                        let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
                        search.best_area = area;
                        search.best_title = String::from_utf16_lossy(&buffer[..copied as usize]);
                    }
                }
            }
        }
        true.into()
    }

    let mut search = Search { pid, best_title: String::new(), best_area: 0 };
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)) };
    search.best_title
}

/// 顶层窗口所属进程的可执行文件名（窗口没有标题时用它兜底）。
fn process_name_of(hwnd: windows::Win32::Foundation::HWND) -> String {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    if hwnd.is_invalid() {
        return String::new();
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return String::new();
    }
    let Some(full) = crate::app_icons::process_path(pid) else {
        return String::new();
    };
    full.rsplit(['\\', '/']).next().unwrap_or_default().to_string()
}

fn window_title_of(hwnd: windows::Win32::Foundation::HWND) -> String {
    if hwnd.is_invalid() {
        return String::new();
    }
    unsafe {
        let length = windows::Win32::UI::WindowsAndMessaging::GetWindowTextLengthW(hwnd);
        if length <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let copied = windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(hwnd, &mut buffer);
        String::from_utf16_lossy(&buffer[..copied as usize])
    }
}

fn name_of(element: &IUIAutomationElement) -> String {
    unsafe { element.CurrentName() }
        .map(|value| value.to_string())
        .unwrap_or_default()
}

fn control_type_of(element: &IUIAutomationElement) -> i32 {
    unsafe { element.CurrentControlType() }
        .map(|kind| kind.0)
        .unwrap_or(0)
}

/// 整个窗口的 UI 树（脚本页探针的「显示 UI 树」用）。
///
/// 每个节点带 path（从窗口根到自己的子节点下标链，如 "0/2/1"），界面据此默认选中
/// 探针命中的那个控件。节点数有上限，避免大型页面把界面撑爆。
#[tauri::command(async)]
pub(crate) fn kd_uia_tree(window: String, max_nodes: Option<u32>) -> Result<Value, String> {
    let win = kd_uia_window(window)?;
    let limit = max_nodes.unwrap_or(6000).clamp(50, 20000) as usize;
    call(move |registry| {
        let root = registry.get(win)?;
        let mut count = 0usize;
        let node = build_tree(registry, &root, "0", &mut count, limit, 0);
        Ok(json!({ "root": node, "count": count, "truncated": count >= limit }))
    })
}

fn build_tree(
    registry: &Registry,
    element: &IUIAutomationElement,
    path: &str,
    count: &mut usize,
    limit: usize,
    depth: usize,
) -> Value {
    *count += 1;
    let mut node = json!({
        "type": control_type_of(element),
        "name": name_of(element),
        "helpText": help_text_of(element),
        "automationId": unsafe { element.CurrentAutomationId() }
            .map(|value| value.to_string())
            .unwrap_or_default(),
        "className": unsafe { element.CurrentClassName() }
            .map(|value| value.to_string())
            .unwrap_or_default(),
        "path": path,
        "children": Vec::<Value>::new(),
    });
    if *count >= limit || depth >= 32 {
        return node;
    }
    let Ok(walker) = (unsafe { registry.automation.ControlViewWalker() }) else {
        return node;
    };
    let mut children: Vec<Value> = Vec::new();
    let mut index = 0usize;
    let mut child = match unsafe { walker.GetFirstChildElement(element) } {
        Ok(child) => child,
        Err(_) => return node,
    };
    loop {
        children.push(build_tree(
            registry,
            &child,
            &format!("{path}/{index}"),
            count,
            limit,
            depth + 1,
        ));
        if *count >= limit {
            break;
        }
        match unsafe { walker.GetNextSiblingElement(&child) } {
            Ok(next) => child = next,
            Err(_) => break,
        }
        index += 1;
    }
    node["children"] = Value::Array(children);
    node
}

/// 元素相对顶层窗口的子节点下标链（探针默认选中用）。
///
/// 树（kd_uia_tree）以窗口元素为根、path 固定 "0"；这里向上爬到第一个 Window 节点
/// 为止（再往上就是桌面，不属于这棵树），并把它的下标丢掉。
fn path_of(registry: &Registry, element: &IUIAutomationElement) -> String {
    let Ok(walker) = (unsafe { registry.automation.ControlViewWalker() }) else {
        return String::new();
    };
    let mut parts: Vec<usize> = Vec::new();
    let mut current = element.clone();
    for _ in 0..32 {
        let mut index = 0usize;
        let mut sibling = current.clone();
        while let Ok(previous) = unsafe { walker.GetPreviousSiblingElement(&sibling) } {
            index += 1;
            sibling = previous;
            if index > 500 {
                break;
            }
        }
        parts.push(index);
        let is_window = control_type_of(&current) == 50032;
        if is_window {
            // 当前节点就是窗口根：它的下标是相对桌面的，不属于树内路径。
            parts.pop();
            break;
        }
        match unsafe { walker.GetParentElement(&current) } {
            Ok(parent) => current = parent,
            Err(_) => break,
        }
    }
    parts.reverse();
    let mut path = String::from("0");
    for part in parts {
        path.push('/');
        path.push_str(&part.to_string());
    }
    path
}

fn describe(element: &IUIAutomationElement) -> Value {
    json!({ "name": name_of(element), "type": control_type_of(element) })
}

fn walk(registry: &Registry, element: &IUIAutomationElement, depth: u32, out: &mut Value) {
    if depth == 0 {
        return;
    }
    let Ok(condition) = (unsafe { registry.automation.CreateTrueCondition() }) else {
        return;
    };
    let Ok(list) = (unsafe { element.FindAll(TreeScope_Children, &condition) }) else {
        return;
    };
    let Ok(length) = (unsafe { list.Length() }) else { return };
    let mut items = Vec::new();
    for index in 0..length.min(60) {
        if let Ok(child) = unsafe { list.GetElement(index) } {
            let mut node = describe(&child);
            walk(registry, &child, depth - 1, &mut node);
            items.push(node);
        }
    }
    if let Some(object) = out.as_object_mut() {
        object.insert("children".into(), Value::Array(items));
    }
}

/// 前台窗口的控件树（写脚本前先用它看结构）。
#[tauri::command(async)]
pub(crate) fn kd_uia_dump(depth: u32, parent: Option<u64>) -> Result<Value, String> {
    if parent.map_or(true, |handle| handle == 0) && foreground_is_self() {
        return Err(SELF_WINDOW_ERROR.into());
    }
    call(move |registry| {
        let root = match parent {
            Some(handle) if handle > 0 => registry.get(handle)?,
            _ => registry.foreground()?,
        };
        let mut tree = describe(&root);
        walk(registry, &root, depth.clamp(1, 6), &mut tree);
        Ok(tree)
    })
}

/// 列出所有顶层窗口（按标题筛选不同后缀的应用，例如 “— DeepSeek Harness”）。
#[tauri::command(async)]
/// 用 EnumWindows 快速列出可见的顶层窗口（比 UIA 遍历桌面快一个数量级）。
fn visible_windows() -> Vec<(usize, String)> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible,
    };

    extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        let list = unsafe { &mut *(lparam.0 as *mut Vec<(usize, String)>) };
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let length = GetWindowTextLengthW(hwnd);
                if length > 0 {
                    let mut buffer = vec![0u16; (length + 1) as usize];
                    let copied = GetWindowTextW(hwnd, &mut buffer);
                    if copied > 0 {
                        let title = String::from_utf16_lossy(&buffer[..copied as usize]);
                        list.push((hwnd.0 as usize, title));
                    }
                }
            }
        }
        windows::core::BOOL(1)
    }

    let mut found: Vec<(usize, String)> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut found as *mut _ as isize));
    }
    found
}

/// 把一个 Win32 窗口句柄包装成 UIA 元素。
fn element_from_hwnd(registry: &Registry, hwnd: usize) -> Result<IUIAutomationElement, String> {
    unsafe {
        registry
            .automation
            .ElementFromHandle(windows::Win32::Foundation::HWND(hwnd as *mut std::ffi::c_void))
    }
        .map_err(|error| format!("读取窗口失败：{error}"))
}

#[tauri::command(async)]
pub(crate) fn kd_uia_windows() -> Result<Value, String> {
    let raw = visible_windows();
    call(move |registry| {
        let mut items = Vec::new();
        for (hwnd, name) in raw {
            if name.is_empty() {
                continue;
            }
            let Ok(element) = element_from_hwnd(registry, hwnd) else { continue };
            let handle = registry.register(element);
            items.push(json!({ "handle": handle, "name": name, "type": 0 }));
        }
        Ok(json!(items))
    })
}

/// 真实鼠标点击控件中心（有的应用只认鼠标，不认 Invoke 模式）。
#[tauri::command(async)]
pub(crate) fn kd_uia_click(handle: u64) -> Result<(), String> {
    call(move |registry| {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
            MOUSEEVENTF_ABSOLUTE,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SetCursorPos, SM_CXSCREEN, SM_CYSCREEN,
        };
        let element = registry.get(handle)?;
        let mut point = POINT::default();
        unsafe { element.GetClickablePoint(&mut point) }
            .map_err(|error| format!("控件没有可点击位置：{error}"))?;
        // 直接移到屏幕坐标再点击：MOUSEEVENTF_ABSOLUTE 只能按主屏归一化，
        // 多显示器/缩放下会把光标挪到别的地方，点不中控件。
        unsafe {
            SetCursorPos(point.x, point.y).ok();
            std::thread::sleep(std::time::Duration::from_millis(30));
            mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
            mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
        }
        Ok(Value::Null)
    })
    .map(|_| ())
}

/// 枚举直接子控件（脚本遍历项目/会话树时用）。
#[tauri::command(async)]
pub(crate) fn kd_uia_children(handle: u64) -> Result<Value, String> {
    call(move |registry| {
        let root = if handle == 0 { registry.foreground()? } else { registry.get(handle)? };
        let condition = unsafe { registry.automation.CreateTrueCondition() }
            .map_err(|error| format!("构造条件失败：{error}"))?;
        let list = unsafe { root.FindAll(TreeScope_Children, &condition) }
            .map_err(|error| format!("枚举子控件失败：{error}"))?;
        let length = unsafe { list.Length() }.map_err(|error| error.to_string())?;
        let mut items = Vec::new();
        for index in 0..length {
            if let Ok(child) = unsafe { list.GetElement(index) } {
                let name = name_of(&child);
                let kind = control_type_of(&child);
                let handle = registry.register(child);
                items.push(json!({ "handle": handle, "name": name, "type": kind }));
            }
        }
        Ok(json!(items))
    })
}

/// 父控件句柄；没有父级时返回 0。
#[tauri::command(async)]
pub(crate) fn kd_uia_parent(handle: u64) -> Result<u64, String> {
    call(move |registry| {
        let element = registry.get(handle)?;
        let walker = unsafe { registry.automation.ControlViewWalker() }
            .map_err(|error| format!("构造遍历器失败：{error}"))?;
        match unsafe { walker.GetParentElement(&element) } {
            Ok(parent) => Ok(json!(registry.register(parent))),
            Err(_) => Ok(json!(0)),
        }
    })
    .map(|value| value.as_u64().unwrap_or(0))
}

/// 控件矩形（按显示位置排序用）。
#[tauri::command(async)]
pub(crate) fn kd_uia_rect(handle: u64) -> Result<Value, String> {
    call(move |registry| {
        let element = registry.get(handle)?;
        let rect = unsafe { element.CurrentBoundingRectangle() }
            .map_err(|error| format!("读取位置失败：{error}"))?;
        Ok(json!({
            "left": rect.left,
            "top": rect.top,
            "width": rect.right - rect.left,
            "height": rect.bottom - rect.top,
        }))
    })
}

/// 展开状态：expanded / collapsed / 其他 / none（没有该模式）。
#[tauri::command(async)]
pub(crate) fn kd_uia_expand_state(handle: u64) -> Result<String, String> {
    call(move |registry| {
        let element = registry.get(handle)?;
        let state = match unsafe {
            element.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            )
        } {
            Ok(pattern) => match unsafe { pattern.CurrentExpandCollapseState() } {
                Ok(value) if value == ExpandCollapseState_Expanded => "expanded",
                Ok(value) if value == ExpandCollapseState_Collapsed => "collapsed",
                Ok(_) => "other",
                Err(_) => "none",
            },
            Err(_) => "none",
        };
        Ok(json!(state))
    })
    .map(|value| value.as_str().unwrap_or("none").to_string())
}

/// 展开 / 收起（没有该模式时返回错误，脚本据此判断是否可展开）。
#[tauri::command(async)]
pub(crate) fn kd_uia_set_expanded(handle: u64, expanded: bool) -> Result<(), String> {
    call(move |registry| {
        let element = registry.get(handle)?;
        let pattern = unsafe {
            element.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            )
        }
        .map_err(|_| "该控件不支持展开/收起".to_string())?;
        if expanded {
            unsafe { pattern.Expand() }.map_err(|error| format!("展开失败：{error}"))?;
        } else {
            unsafe { pattern.Collapse() }.map_err(|error| format!("收起失败：{error}"))?;
        }
        Ok(Value::Null)
    })
    .map(|_| ())
}

/// 找出所有同名控件（列表项、多个「引导」按钮这类场景），按树中的顺序返回。
#[tauri::command(async)]
pub(crate) fn kd_uia_find_all(
    parent: u64,
    name: String,
    control_type: Option<u32>,
) -> Result<Vec<u64>, String> {
    if parent == 0 && foreground_is_self() {
        return Err(SELF_WINDOW_ERROR.into());
    }
    call(move |registry| {
        let scope_root = if parent == 0 {
            registry.foreground()?
        } else {
            registry.get(parent)?
        };
        let mut condition = unsafe {
            registry
                .automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(name.as_str()))
                .map_err(|error| format!("构造查找条件失败：{error}"))?
        };
        if let Some(kind) = control_type {
            if let Ok(typed) = unsafe {
                registry
                    .automation
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind as i32))
            } {
                if let Ok(combined) = unsafe { registry.automation.CreateAndCondition(&condition, &typed) } {
                    condition = combined;
                }
            }
        }
        let found = unsafe { scope_root.FindAll(TreeScope_Descendants, &condition) }
            .map_err(|error| format!("查找控件失败：{error}"))?;
        let length = unsafe { found.Length() }.map_err(|error| error.to_string())?;
        let mut handles = Vec::new();
        for index in 0..length {
            if let Ok(element) = unsafe { found.GetElement(index) } {
                handles.push(registry.register(element));
            }
        }
        Ok(json!(handles))
    })
    .map(|value| {
        value
            .as_array()
            .map(|items| items.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default()
    })
}

/// 在指定窗口内按控件类型找第一个控件（Chromium 的内容节点常用它定位）。
#[tauri::command(async)]
pub(crate) fn kd_uia_find_type(parent: u64, control_type: u32) -> Result<u64, String> {
    if parent == 0 && foreground_is_self() {
        return Err(SELF_WINDOW_ERROR.into());
    }
    call(move |registry| {
        let scope_root = if parent == 0 {
            registry.foreground()?
        } else {
            registry.get(parent)?
        };
        let condition = unsafe {
            registry
                .automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(control_type as i32))
                .map_err(|error| format!("构造类型条件失败：{error}"))?
        };
        let element = unsafe { scope_root.FindFirst(TreeScope_Descendants, &condition) }
            .map_err(|error| format!("查找控件失败：{error}"))?;
        Ok(json!(registry.register(element)))
    })
    .map(|value| value.as_u64().unwrap_or(0))
}

/// 读取控件当前的值/内容（输入框是否为空要靠它判断）。
#[tauri::command(async)]
pub(crate) fn kd_uia_value(handle: u64) -> Result<String, String> {
    call(move |registry| {
        let element = registry.get(handle)?;
        let value = unsafe { element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            .ok()
            .and_then(|pattern| unsafe { pattern.CurrentValue() }.ok())
            .map(|text| text.to_string())
            .unwrap_or_else(|| name_of(&element));
        Ok(json!(value))
    })
    .map(|value| value.as_str().unwrap_or_default().to_string())
}

/// 在前台窗口里按名字（可选控件类型）找第一个控件，返回句柄。
#[tauri::command(async)]
pub(crate) fn kd_uia_find(name: String, control_type: Option<u32>) -> Result<u64, String> {
    if foreground_is_self() {
        return Err(SELF_WINDOW_ERROR.into());
    }
    call(move |registry| {
        let root = registry.foreground()?;
        let mut condition = unsafe {
            registry
                .automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(name.as_str()))
                .map_err(|error| format!("构造查找条件失败：{error}"))?
        };
        if let Some(kind) = control_type {
            let typed = unsafe {
                registry
                    .automation
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind))
                    .map_err(|error| format!("构造类型条件失败：{error}"))?
            };
            condition = unsafe {
                registry
                    .automation
                    .CreateAndCondition(&condition, &typed)
                    .map_err(|error| format!("组合查找条件失败：{error}"))?
            };
        }
        let element = unsafe { root.FindFirst(TreeScope_Descendants, &condition) }
            .map_err(|error| format!("查找控件失败：{error}"))?;
        Ok(json!(registry.register(element)))
    })
    .map(|value| value.as_u64().unwrap_or(0))
}

/// 按标题找顶层窗口（模糊匹配），返回句柄。
#[tauri::command(async)]
pub(crate) fn kd_uia_window(title: String) -> Result<u64, String> {
    let wanted = title.trim().to_lowercase();
    let raw = visible_windows();
    // 精确同名优先，避免选中「<标题>悬浮球」这类附属窗口。
    let mut hwnd = raw
        .iter()
        .find(|(_, name)| name.to_lowercase() == wanted)
        .or_else(|| raw.iter().find(|(_, name)| name.to_lowercase().contains(&wanted)))
        .map(|(hwnd, _)| *hwnd);
    // 兜底：标题匹配不到就按进程名找（无标题窗口/只记得程序名时用）。
    if hwnd.is_none() {
        hwnd = raw
            .iter()
            .find(|(hwnd, _)| {
                let handle = windows::Win32::Foundation::HWND(*hwnd as *mut std::ffi::c_void);
                process_name_of(handle).to_lowercase().contains(&wanted)
            })
            .map(|(hwnd, _)| *hwnd);
    }
    let Some(hwnd) = hwnd else {
        return Err("window_not_found".into());
    };
    if is_self_window(hwnd) {
        return Err(SELF_WINDOW_ERROR.into());
    }
    call(move |registry| {
        let element = element_from_hwnd(registry, hwnd)?;
        Ok(json!(registry.register(element)))
    })
    .map(|value| value.as_u64().unwrap_or(0))
}

/// 在指定窗口（或任意句柄）内部按名字找控件。
#[tauri::command(async)]
pub(crate) fn kd_uia_find_in(
    parent: u64,
    name: String,
    control_type: Option<u32>,
) -> Result<u64, String> {
    if parent == 0 && foreground_is_self() {
        return Err(SELF_WINDOW_ERROR.into());
    }
    call(move |registry| {
        let scope_root = if parent == 0 {
            registry.foreground()?
        } else {
            registry.get(parent)?
        };
        let mut condition = unsafe {
            registry
                .automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(name.as_str()))
                .map_err(|error| format!("构造查找条件失败：{error}"))?
        };
        if let Some(kind) = control_type {
            // 有的属性不接受整数 VARIANT；退化成只按名字查找即可。
            if let Ok(typed) = unsafe {
                registry
                    .automation
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind))
            } {
                if let Ok(combined) = unsafe { registry.automation.CreateAndCondition(&condition, &typed) } {
                    condition = combined;
                }
            }
        }
        let element = unsafe { scope_root.FindFirst(TreeScope_Descendants, &condition) }
            .map_err(|error| format!("查找控件失败：{error}"))?;
        Ok(json!(registry.register(element)))
    })
    .map(|value| value.as_u64().unwrap_or(0))
}

/// 触发控件默认动作（按钮走 Invoke，可展开项则展开）。
#[tauri::command(async)]
pub(crate) fn kd_uia_invoke(handle: u64) -> Result<(), String> {
    call(move |registry| {
        let element = registry.get(handle)?;
        if let Ok(pattern) =
            unsafe { element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
        {
            unsafe { pattern.Invoke() }.map_err(|error| format!("点击失败：{error}"))?;
            return Ok(Value::Null);
        }
        if let Ok(pattern) = unsafe {
            element.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            )
        } {
            unsafe { pattern.Expand() }.map_err(|error| format!("展开失败：{error}"))?;
            return Ok(Value::Null);
        }
        unsafe { element.SetFocus() }.map_err(|error| format!("控件不可操作：{error}"))?;
        Ok(Value::Null)
    })
    .map(|_| ())
}

/// 把焦点放到控件上（输入框场景）。
#[tauri::command(async)]
pub(crate) fn kd_uia_focus(handle: u64) -> Result<(), String> {
    call(move |registry| {
        let element = registry.get(handle)?;
        // 只是 SetFocus 对后台窗口无效：跨窗口设焦点需要目标窗口先在前台。
        // 这里按控件句柄找到顶层窗口，必要时恢复最小化并激活它。
        if let Ok(raw) = unsafe { element.CurrentNativeWindowHandle() } {
            if !raw.is_invalid() {
                let top = unsafe { GetAncestor(raw, GA_ROOT) };
                if !top.is_invalid() {
                    if unsafe { IsIconic(top) }.as_bool() {
                        let _ = unsafe { ShowWindow(top, SW_RESTORE) };
                    }
                    let _ = unsafe { SetForegroundWindow(top) };
                }
            }
        }
        unsafe { element.SetFocus() }.map_err(|error| format!("聚焦失败：{error}"))?;
        Ok(Value::Null)
    })
    .map(|_| ())
}

/// 控件是否仍可用（脚本里用来等待窗口/提示消失）。
#[tauri::command(async)]
pub(crate) fn kd_uia_alive(handle: u64) -> Result<bool, String> {
    call(move |registry| {
        let element = registry.get(handle)?;
        Ok(json!(unsafe { element.CurrentName() }.is_ok()))
    })
    .map(|value| value.as_bool().unwrap_or(false))
}


/// Chromium/WebView2 类界面默认不构建无障碍树，发一次 WM_GETOBJECT
/// 告诉它「有无障碍客户端在问」，按钮才会暴露出来。
fn wake_accessibility(element: &IUIAutomationElement) {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_GETOBJECT};
    const OBJID_CLIENT: isize = -4;
    let Ok(value) = (unsafe { element.GetCurrentPropertyValue(UIA_NativeWindowHandlePropertyId) })
    else {
        return;
    };
    let handle = unsafe { value.Anonymous.Anonymous.Anonymous.lVal };
    if handle == 0 {
        return;
    }
    unsafe {
        SendMessageW(
            windows::Win32::Foundation::HWND(handle as *mut _),
            WM_GETOBJECT,
            Some(windows::Win32::Foundation::WPARAM(0)),
            Some(windows::Win32::Foundation::LPARAM(OBJID_CLIENT)),
        );
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
}

/// 列出窗口里所有按钮的「名字 / 提示文本 / 矩形」。
/// 图标按钮通常没有名字，tooltip 落在 HelpText 上，用它来认按钮。
#[tauri::command(async)]
pub(crate) fn kd_ui_buttons(window: String) -> Result<Value, String> {
    let win = kd_uia_window(window)?;
    call(move |registry| {
        let window_element = registry.get(win)?;
        wake_accessibility(&window_element);
        let document = find_type_in(registry, &window_element, 50030)
            .unwrap_or_else(|| window_element.clone());
        let condition = unsafe { registry.automation.CreateTrueCondition() }
            .map_err(|error| error.to_string())?;
        let list = unsafe { document.FindAll(TreeScope_Descendants, &condition) }
            .map_err(|error| error.to_string())?;
        let length = unsafe { list.Length() }.unwrap_or(0);
        let mut out = Vec::new();
        for index in 0..length {
            let Ok(element) = (unsafe { list.GetElement(index) }) else {
                continue;
            };
            if control_type_of(&element) != 50000 {
                continue;
            }
            let help = help_text_of(&element);
            let rect = unsafe { element.CurrentBoundingRectangle() }.unwrap_or_default();
            out.push(json!({
                "name": name_of(&element),
                "help": help,
                "left": rect.left,
                "top": rect.top,
                "width": rect.right - rect.left,
                "height": rect.bottom - rect.top,
                "handle": registry.register(element),
            }));
        }
        Ok(json!(out))
    })
}

/// 在窗口里找控件并（可选）点击：先找 Document，再在它的后代里按名字「包含」匹配。
/// `dry` 为真时只定位并把鼠标移过去，不点击——用来先确认“点到哪”。
#[tauri::command(async)]
pub(crate) fn kd_ui_click(
    window: String,
    name: String,
    dry: bool,
    timeout_ms: Option<u64>,
    foreground_only: Option<bool>,
) -> Result<Value, String> {
    // 只在前台是该窗口时才点：用户切到别的程序时不要抢焦点
    if foreground_only == Some(true)
        && !window.trim().is_empty()
        && !foreground_title().contains(&window)
    {
        return Ok(json!({ "clicked": false, "skipped": "not_foreground" }));
    }
    // timeout_ms 为空：立刻找，找不到就报错；给了就轮询等它出现。
    let deadline = timeout_ms.map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms));
    loop {
        match click_once(&window, &name, dry) {
            Ok(value) => return Ok(value),
            Err(error) => {
                let expired = match deadline {
                    Some(limit) => std::time::Instant::now() >= limit,
                    None => true,
                };
                if expired {
                    return Err(error);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

/// 当前前台窗口的标题（脚本/条件动作用）。
#[tauri::command(async)]
pub(crate) fn kd_foreground_title() -> String {
    foreground_title()
}

/// 当前前台窗口的标题（用于“只在前台时点击”）。
fn foreground_title() -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return String::new();
        }
        let length = GetWindowTextLengthW(hwnd);
        if length <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; (length + 1) as usize];
        let copied = GetWindowTextW(hwnd, buffer.as_mut_ptr(), length + 1);
        String::from_utf16_lossy(&buffer[..copied.max(0) as usize])
    }
}

fn click_once(window: &str, name: &str, dry: bool) -> Result<Value, String> {
    if window.trim().is_empty() && foreground_is_self() {
        return Err(SELF_WINDOW_ERROR.into());
    }
    let window = window.to_string();
    let name = name.to_string();
    // 没填窗口就操作当前前台窗口
    let win = if window.trim().is_empty() {
        call(|registry| {
            let element = registry.foreground()?;
            Ok(json!(registry.register(element)))
        })?
        .as_u64()
        .unwrap_or(0)
    } else {
        kd_uia_window(window.clone())?
    };
    let needle = name.clone();
    let handle = call(move |registry| {
        let window_element = registry.get(win)?;
        wake_accessibility(&window_element);
        // 麦克风这类按钮只有在窗口激活、输入框就绪时才存在，先抢一下焦点
        let _ = unsafe { window_element.SetFocus() };
        std::thread::sleep(std::time::Duration::from_millis(80));
        // 优先在 Document 里找（Electron/Chromium 的内容都在它下面）
        let document = find_type_in(registry, &window_element, 50030)
            .unwrap_or_else(|| window_element.clone());
        let selector_like = needle.contains('[') || needle.contains('>');
        let found = if selector_like {
            resolve_selector(registry, &document, &needle)
                .or_else(|_| resolve_selector(registry, &window_element, &needle))
                .ok()
        } else {
            find_contains(registry, &document, &needle)
                .or_else(|| find_contains(registry, &window_element, &needle))
        }
        .ok_or_else(|| format!("窗口里没有匹配「{needle}」的控件"))?;
        Ok(json!(registry.register(found)))
    })?;
    let handle = handle.as_u64().ok_or("控件句柄无效")?;
    let rect = kd_uia_rect(handle)?;
    let left = rect.get("left").and_then(Value::as_f64).unwrap_or(0.0);
    let top = rect.get("top").and_then(Value::as_f64).unwrap_or(0.0);
    let width = rect.get("width").and_then(Value::as_f64).unwrap_or(0.0);
    let height = rect.get("height").and_then(Value::as_f64).unwrap_or(0.0);
    let point = (left + width / 2.0, top + height / 2.0);
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos(point.0 as i32, point.1 as i32);
    }
    if !dry {
        kd_uia_click(handle)?;
    }
    Ok(json!({
        "window": window,
        "name": name,
        "handle": handle,
        "rect": rect,
        "point": { "x": point.0, "y": point.1 },
        "clicked": !dry,
    }))
}

/// 在 root 的后代里找第一个控件类型等于 control_type 的元素。
fn find_type_in(
    registry: &Registry,
    root: &IUIAutomationElement,
    control_type: i32,
) -> Option<IUIAutomationElement> {
    let condition = unsafe { registry.automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(control_type)) };
    let condition = condition.ok()?;
    unsafe { root.FindFirst(TreeScope_Descendants, &condition) }.ok()
}

/// 后代里名字包含 needle 的第一个元素。
/// 图标按钮的 tooltip 在 HelpText 上（Name 往往为空）。
fn help_text_of(element: &IUIAutomationElement) -> String {
    use windows::Win32::System::Variant::VT_BSTR;
    let Ok(value) = (unsafe {
        element.GetCurrentPropertyValue(windows::Win32::UI::Accessibility::UIA_HelpTextPropertyId)
    }) else {
        return String::new();
    };
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        // 多数控件没有 HelpText，VARIANT 是 VT_EMPTY；不检查类型就按 BSTR 读会崩掉 UIA 线程。
        if inner.vt != VT_BSTR {
            return String::new();
        }
        let text = &inner.Anonymous.bstrVal;
        text.to_string()
    }
}

/// 选择器：`Button[name~="开始语音输入"]`、`Document > Button[help~="停止"][i=0]`。
/// 支持 name / help / id（AutomationId）/ cls（ClassName），`=` 精确、`~=` 包含，`[i=N]` 取第 N 个。
struct SelectorStep {
    type_id: Option<u32>,
    predicates: Vec<(String, String, bool)>,
    index: usize,
    /// 与上一段的关系：`>` 只找直接子节点，`>>`（以及第一步）找任意后代。
    direct_child: bool,
}

fn control_type_from_name(name: &str) -> Option<u32> {
    Some(match name.to_ascii_lowercase().as_str() {
        "button" => 50000,
        "edit" => 50004,
        "hyperlink" => 50005,
        "image" => 50006,
        "list" => 50008,
        "listitem" => 50007,
        "tabitem" => 50019,
        "text" => 50020,
        "document" => 50030,
        "group" => 50026,
        "pane" => 50032,
        "window" => 50033,
        "treeitem" => 50024,
        "tree" => 50023,
        _ => return None,
    })
}

fn parse_selector(selector: &str) -> Option<Vec<SelectorStep>> {
    // Playwright 风格：`>>` 后代（任意深度），`>` 直接子节点。
    // 例：`Document >> Button[help~="停止"]`、`Group > Button[text~="发送"]`。
    let mut segments: Vec<(bool, String)> = Vec::new();
    let mut rest = selector;
    let mut direct_next = false;
    loop {
        let Some(pos) = rest.find('>') else {
            let text = rest.trim();
            if !text.is_empty() {
                segments.push((direct_next, text.to_string()));
            }
            break;
        };
        let double = rest[pos..].starts_with(">>");
        let text = rest[..pos].trim();
        if !text.is_empty() {
            segments.push((direct_next, text.to_string()));
        }
        direct_next = !double;
        rest = &rest[pos + if double { 2 } else { 1 }..];
    }

    let mut steps = Vec::new();
    for (direct_child, text) in segments {
        let bracket = text.find('[').unwrap_or(text.len());
        let head = text[..bracket].trim();
        let mut step = SelectorStep {
            type_id: if head.is_empty() { None } else { control_type_from_name(head) },
            predicates: Vec::new(),
            index: 0,
            direct_child,
        };
        let mut rest = &text[bracket..];
        while let Some(start) = rest.find('[') {
            let Some(end) = rest[start..].find(']') else { break };
            let body = rest[start + 1..start + end].trim();
            if let Some((key, value)) = body.split_once("~=") {
                step.predicates.push((
                    key.trim().to_ascii_lowercase(),
                    value.trim().trim_matches(|c| c == '"' || c == '\'').to_string(),
                    true,
                ));
            } else if let Some((key, value)) = body.split_once('=') {
                let key = key.trim().to_ascii_lowercase();
                let value = value.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
                if key == "i" || key == "index" {
                    step.index = value.parse().unwrap_or(0);
                } else {
                    step.predicates.push((key, value, false));
                }
            }
            rest = &rest[start + end + 1..];
        }
        steps.push(step);
    }
    (!steps.is_empty()).then_some(steps)
}

fn automation_id_of(element: &IUIAutomationElement) -> String {
    unsafe {
        element.GetCurrentPropertyValue(windows::Win32::UI::Accessibility::UIA_AutomationIdPropertyId)
    }
    .ok()
    .map(|value| {
        let text = unsafe { value.Anonymous.Anonymous.Anonymous.bstrVal.clone() };
        text.to_string()
    })
    .unwrap_or_default()
}

fn class_name_of(element: &IUIAutomationElement) -> String {
    unsafe {
        element.GetCurrentPropertyValue(windows::Win32::UI::Accessibility::UIA_ClassNamePropertyId)
    }
    .ok()
    .map(|value| {
        let text = unsafe { value.Anonymous.Anonymous.Anonymous.bstrVal.clone() };
        text.to_string()
    })
    .unwrap_or_default()
}

fn matches_step(registry: &Registry, element: &IUIAutomationElement, step: &SelectorStep) -> bool {
    if let Some(kind) = step.type_id {
        if control_type_of(element) != kind as i32 {
            return false;
        }
    }
    for (key, value, contains) in &step.predicates {
        // text：控件自身或后代里有这段文字（按钮的文字常放在子 Text 节点里，
        // 此时按钮自己的 Name 可能为空，按文字找更可靠）。
        if key == "text" {
            let ok = subtree_contains_text(registry, element, value);
            if !ok {
                return false;
            }
            continue;
        }
        let actual = match key.as_str() {
            "name" => name_of(element),
            "help" => help_text_of(element),
            "id" => automation_id_of(element),
            "cls" | "class" => class_name_of(element),
            _ => continue,
        };
        let ok = if *contains { actual.contains(value) } else { actual == *value };
        if !ok {
            return false;
        }
    }
    true
}

/// 控件自身或后代里有没有包含 needle 的文字（限 300 个节点，避免大页面卡住）。
fn subtree_contains_text(
    registry: &Registry,
    element: &IUIAutomationElement,
    needle: &str,
) -> bool {
    if name_of(element).contains(needle) || help_text_of(element).contains(needle) {
        return true;
    }
    let Ok(condition) = (unsafe { registry.automation.CreateTrueCondition() }) else {
        return false;
    };
    let Ok(list) = (unsafe { element.FindAll(TreeScope_Descendants, &condition) }) else {
        return false;
    };
    let length = unsafe { list.Length() }.unwrap_or(0).min(300);
    for index in 0..length {
        let Ok(child) = (unsafe { list.GetElement(index) }) else { continue };
        if name_of(&child).contains(needle) || help_text_of(&child).contains(needle) {
            return true;
        }
    }
    false
}

fn resolve_selector(
    registry: &Registry,
    root: &IUIAutomationElement,
    selector: &str,
) -> Result<IUIAutomationElement, String> {
    let Some(steps) = parse_selector(selector) else {
        return Err(format!("选择器无法解析：{selector}"));
    };
    let mut scope = root.clone();
    for (depth, step) in steps.iter().enumerate() {
        // 候选集合：`>` 只取直接子节点，`>>`（及第一段）取所有后代。
        let mut candidates: Vec<IUIAutomationElement> = Vec::new();
        if step.direct_child && depth > 0 {
            if let Ok(walker) = unsafe { registry.automation.ControlViewWalker() } {
                let mut current = unsafe { walker.GetFirstChildElement(&scope) }.ok();
                while let Some(element) = current {
                    candidates.push(element.clone());
                    current = unsafe { walker.GetNextSiblingElement(&element) }.ok();
                    if candidates.len() > 4000 {
                        break;
                    }
                }
            }
        } else {
            let condition = unsafe { registry.automation.CreateTrueCondition() }
                .map_err(|error| error.to_string())?;
            let list = unsafe { scope.FindAll(TreeScope_Descendants, &condition) }
                .map_err(|error| error.to_string())?;
            let length = unsafe { list.Length() }.unwrap_or(0);
            for index in 0..length {
                if let Ok(element) = (unsafe { list.GetElement(index) }) {
                    candidates.push(element);
                }
            }
        }
        let mut seen = 0usize;
        let mut picked = None;
        for element in candidates {
            if !matches_step(registry, &element, step) {
                continue;
            }
            if seen == step.index {
                picked = Some(element);
                break;
            }
            seen += 1;
        }
        match picked {
            Some(element) => scope = element,
            None => {
                return Err(format!(
                    "选择器第 {} 段没有匹配：{}",
                    depth + 1,
                    selector
                ))
            }
        }
    }
    Ok(scope)
}

fn find_contains(
    registry: &Registry,
    root: &IUIAutomationElement,
    needle: &str,
) -> Option<IUIAutomationElement> {
    let condition = unsafe { registry.automation.CreateTrueCondition() };
    let condition = condition.ok()?;
    let list = unsafe { root.FindAll(TreeScope_Descendants, &condition) }.ok()?;
    let length = unsafe { list.Length() }.unwrap_or(0);
    // 屏幕上可见的优先；同样可见时优先真正的按钮（50000）。
    // 聊天记录里的文字也会匹配到关键字，它们的坐标通常在屏幕外。
    // 多显示器：用虚拟桌面的范围，别只用主屏尺寸（副屏上的按钮会被误判成屏幕外）
    let (screen_x, screen_y, screen_w, screen_h) = unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let mut fallback: Option<IUIAutomationElement> = None;
    for index in 0..length {
        let Ok(element) = (unsafe { list.GetElement(index) }) else {
            continue;
        };
        if !name_of(&element).contains(needle) && !help_text_of(&element).contains(needle) {
            continue;
        }
        let rect = unsafe { element.CurrentBoundingRectangle() }.unwrap_or_default();
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let on_screen = rect.right > screen_x
            && rect.bottom > screen_y
            && rect.left < screen_x + screen_w
            && rect.top < screen_y + screen_h
            && width > 0
            && height > 0
            && width < 600
            && height < 300;
        if !on_screen {
            fallback.get_or_insert(element);
            continue;
        }
        // 真正的图标按钮：按钮类型 + 尺寸小。聊天记录里的文字节点虽然同名，
        // 但宽度通常几百像素，靠这个区分开。
        if control_type_of(&element) == 50000 && width <= 120 && height <= 120 {
            return Some(element);
        }
        fallback.get_or_insert(element);
    }
    // 没有按钮时退回第一个匹配项（可能不是标准按钮，但位置对）
    fallback
}

// ── 「打开应用」动作之后：把目标应用的第一个文本框聚焦 ──────────────────

/// 目标程序（按 exe 名/完整路径匹配）的顶层可见窗口：优先前台窗口，其次面积最大的。
fn find_target_window(target: &str) -> Option<usize> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
        GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    let trimmed = target.trim().trim_matches('"');
    let wanted_name = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !wanted_name.ends_with(".exe") {
        return None;
    }
    let wanted_full = trimmed.replace('/', "\\").to_ascii_lowercase();
    let foreground = unsafe { GetForegroundWindow() }.0 as usize;
    let mut best: (usize, i64) = (0, 0);
    for (hwnd, _title) in visible_windows() {
        if hwnd == 0 || is_self_window(hwnd) {
            continue;
        }
        let handle = HWND(hwnd as *mut std::ffi::c_void);
        let ex_style = unsafe { GetWindowLongPtrW(handle, GWL_EXSTYLE) } as u32;
        if ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
            continue;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(handle, Some(&mut pid)) };
        let Some(full) = crate::app_icons::process_path(pid) else {
            continue;
        };
        let full_lower = full.to_ascii_lowercase();
        let name = full_lower.rsplit(['\\', '/']).next().unwrap_or("");
        if name != wanted_name && full_lower != wanted_full {
            continue;
        }
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(handle, &mut rect) }.is_err() {
            continue;
        }
        let area =
            (rect.right - rect.left).max(0) as i64 * (rect.bottom - rect.top).max(0) as i64;
        if area < 160 * 120 {
            // 跳过小浮窗/悬浮球
            continue;
        }
        if hwnd == foreground {
            return Some(hwnd);
        }
        if area > best.1 {
            best = (hwnd, area);
        }
    }
    (best.0 != 0).then_some(best.0)
}

/// 把目标窗口恢复到前台：先恢复最小化，再用 AttachThreadInput 绕开前台锁。
fn activate_window(hwnd: usize) {
    use windows_sys::Win32::Foundation::HWND as SysHwnd;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
        SetForegroundWindow, ShowWindow, SwitchToThisWindow, SW_RESTORE,
    };
    let raw = hwnd as SysHwnd;
    unsafe {
        if IsIconic(raw) != 0 {
            ShowWindow(raw, SW_RESTORE);
        }
        let foreground = GetForegroundWindow();
        let foreground_thread = if foreground.is_null() {
            0
        } else {
            GetWindowThreadProcessId(foreground, std::ptr::null_mut())
        };
        let current_thread = GetCurrentThreadId();
        let attached = foreground_thread != 0
            && foreground_thread != current_thread
            && AttachThreadInput(current_thread, foreground_thread, 1) != 0;
        SetForegroundWindow(raw);
        BringWindowToTop(raw);
        if attached {
            AttachThreadInput(current_thread, foreground_thread, 0);
        }
        if GetForegroundWindow() != raw {
            // 被前台锁挡住时退回 SwitchToThisWindow（点托盘图标走的就是这条路）。
            SwitchToThisWindow(raw, 1);
        }
    }
}

/// Chromium/Electron 默认不建无障碍树，发一次 WM_GETOBJECT 让它暴露控件（带超时，别被无响应的窗口卡住）。
fn wake_chromium_accessibility(hwnd: usize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_GETOBJECT,
    };
    const OBJID_CLIENT: isize = -4;
    let mut result = 0usize;
    unsafe {
        SendMessageTimeoutW(
            hwnd as _,
            WM_GETOBJECT,
            0,
            OBJID_CLIENT,
            SMTO_ABORTIFHUNG,
            500,
            &mut result,
        );
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
}

/// 能不能当作文本框：可用、在屏幕上、不是只读；拿不到 ValuePattern 的必须是真的 Edit 控件。
fn is_editable_text_box(element: &IUIAutomationElement) -> bool {
    let enabled = unsafe { element.CurrentIsEnabled() }
        .map(|value| value.as_bool())
        .unwrap_or(false);
    if !enabled {
        return false;
    }
    let offscreen = unsafe { element.CurrentIsOffscreen() }
        .map(|value| value.as_bool())
        .unwrap_or(true);
    if offscreen {
        return false;
    }
    let rect = unsafe { element.CurrentBoundingRectangle() }.unwrap_or_default();
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return false;
    }
    match unsafe { element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) } {
        Ok(pattern) => !unsafe { pattern.CurrentIsReadOnly() }
            .map(|value| value.as_bool())
            .unwrap_or(false),
        Err(_) => control_type_of(element) == 50004,
    }
}

/// 目标窗口里是不是已经有文本框拿着键盘焦点（那就不要再动焦点）。
fn focused_text_box_in(registry: &Registry, hwnd: usize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    // 只有前台就是目标窗口时，GetFocusedElement 拿到的焦点元素才属于它。
    if unsafe { GetForegroundWindow() }.0 as usize != hwnd {
        return false;
    }
    let Ok(focused) = (unsafe { registry.automation.GetFocusedElement() }) else {
        return false;
    };
    let kind = control_type_of(&focused);
    (kind == 50004 || kind == 50030) && is_editable_text_box(&focused)
}

/// 检查目标窗口当前是不是已经有文本框拿到焦点（抢前台之前先判断）。
fn has_focused_text_box(hwnd: usize) -> bool {
    call(move |registry| Ok(json!(focused_text_box_in(registry, hwnd))))
        .map(|value| value.as_bool().unwrap_or(false))
        .unwrap_or(false)
}

/// 在目标窗口里找第一个可编辑文本框并把键盘焦点放进去。
/// 已经有文本框聚焦时不动它，返回 `already_focused`。
fn focus_first_text_box(hwnd: usize) -> Result<&'static str, String> {
    call(move |registry| {
        if focused_text_box_in(registry, hwnd) {
            return Ok(json!("already_focused"));
        }
        let root = element_from_hwnd(registry, hwnd)?;
        // 先找真正的编辑框（Edit）；没有再退到可编辑的文档（contenteditable 聊天输入框）。
        for control_type in [50004i32, 50030i32] {
            let condition = unsafe {
                registry
                    .automation
                    .CreatePropertyCondition(
                        UIA_ControlTypePropertyId,
                        &VARIANT::from(control_type),
                    )
                    .map_err(|error| format!("构造类型条件失败：{error}"))?
            };
            let Ok(found) = (unsafe { root.FindAll(TreeScope_Descendants, &condition) }) else {
                continue;
            };
            let length = unsafe { found.Length() }.unwrap_or(0);
            for index in 0..length {
                let Ok(element) = (unsafe { found.GetElement(index) }) else {
                    continue;
                };
                if !is_editable_text_box(&element) {
                    continue;
                }
                unsafe { element.SetFocus() }
                    .map_err(|error| format!("聚焦失败：{error}"))?;
                return Ok(json!("focused"));
            }
        }
        Err("没有找到可编辑的文本框".into())
    })
    .map(|value| match value.as_str() {
        Some("already_focused") => "already_focused",
        _ => "focused",
    })
}

/// 「打开应用」动作成功后调用：等目标应用的窗口出来并激活，把焦点放进它的第一个文本框。
/// 后台线程最多试 12 秒；目标已经在运行时窗口马上就能找到。
pub(crate) fn focus_first_text_box_after_launch(target: &str) {
    let target = target.to_string();
    let _ = std::thread::Builder::new()
        .name("voxline-launch-focus".into())
        .spawn(move || {
            use std::time::{Duration, Instant};
            let started = Instant::now();
            let deadline = started + Duration::from_secs(12);
            // 刚启动的窗口可能还没出来；已经在运行的应用窗口马上就能找到。
            std::thread::sleep(Duration::from_millis(120));
            let mut woken: Option<usize> = None;
            let mut activated: Option<usize> = None;
            let mut activate_tries = 0u32;
            let mut last_error = String::new();
            while Instant::now() < deadline {
                let Some(hwnd) = find_target_window(&target) else {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                };
                // 已经有文本框拿到焦点（应用自己默认聚焦了输入框，或之前就停在输入框里）：不操作。
                if has_focused_text_box(hwnd) {
                    crate::voice_diagnostics::voice_trace!(
                        "launch_focus_textbox",
                        serde_json::json!({
                            "target": target,
                            "elapsed_ms": started.elapsed().as_millis(),
                            "outcome": "already_focused",
                        })
                    );
                    return;
                }
                if woken != Some(hwnd) {
                    woken = Some(hwnd);
                    wake_chromium_accessibility(hwnd);
                }
                if activated != Some(hwnd) {
                    activated = Some(hwnd);
                    activate_tries = 0;
                }
                // 只在前几次尝试里抢前台：之后如果还是找不到文本框（例如该程序没暴露输入控件），
                // 不要每 250ms 把用户正在用的窗口抢回来。
                if activate_tries < 3 {
                    activate_window(hwnd);
                    activate_tries += 1;
                }
                match focus_first_text_box(hwnd) {
                    Ok(outcome) => {
                        crate::voice_diagnostics::voice_trace!(
                            "launch_focus_textbox",
                            serde_json::json!({
                                "target": target,
                                "elapsed_ms": started.elapsed().as_millis(),
                                "outcome": outcome,
                            })
                        );
                        return;
                    }
                    Err(error) => {
                        last_error = error;
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            }
            crate::voice_diagnostics::voice_trace!(
                "launch_focus_textbox_failed",
                serde_json::json!({
                    "target": target,
                    "elapsed_ms": started.elapsed().as_millis(),
                    "error": last_error,
                })
            );
        });
}
