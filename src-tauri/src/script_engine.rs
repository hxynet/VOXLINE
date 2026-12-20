//! 后台脚本引擎：用编进 exe 的 QuickJS 跑用户脚本，不依赖外部 Node。
//!
//! 以前这个动作被 emit 给 webview 的 Worker 执行，窗口最小化/前端异常时就静默不跑；
//! 现在直接在 Rust 侧执行：
//!   * 脚本从 `%LOCALAPPDATA%\VOXLINE\scripts` 找（导出函数名全局唯一）
//!   * 脚本里可以调 `kd.*`：sleep / sendKeys / sendText / launchApp / systemMicToggle / localAsrToggle
//!   * 支持 `export function` / `export async function`
//!
//! 每次执行都在独立线程上新建运行时：QuickJS 运行时不能跨线程共享，脚本卡住也不影响按键分发。

use std::path::PathBuf;

use rquickjs::{Context, Function, Object, Runtime, Value};

/// 执行脚本里名为 `name` 的导出函数。
pub fn run_exported(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("没有指定导出函数".into());
    }
    let (file, source) = locate(name)?;
    let module_name = file.to_string_lossy().to_string();
    let entry = name.to_string();

    let runtime = Runtime::new().map_err(|error| format!("脚本引擎启动失败：{error}"))?;
    let context = Context::full(&runtime).map_err(|error| format!("脚本上下文失败：{error}"))?;

    context
        .with(|ctx| -> rquickjs::Result<()> {
            install(&ctx)?;
            // 先声明再 eval：这样能拿到模块命名空间，读出里面的导出函数。
            let (module, promise) =
                rquickjs::Module::declare(ctx.clone(), module_name, source)?.eval()?;
            let _: Value = promise.finish()?;
            let function: Function = module.get(entry.as_str())?;
            let _: Value = function.call(())?;
            Ok(())
        })
        .map_err(|error| format!("脚本执行失败：{error}"))
}

/// 找定义了这个导出函数的脚本文件。
///
/// 优先用转译产物 `<名字>.js`（保存时前端顺带写的那份）：QuickJS 只认 JS，
/// 而脚本源文件是 TypeScript。没有产物时才退回源文件。
fn locate(name: &str) -> Result<(PathBuf, String), String> {
    let dir = crate::commands::local_root().join("scripts");
    let entries = std::fs::read_dir(&dir).map_err(|error| format!("脚本目录读取失败：{error}"))?;
    let plain = format!("export function {name}");
    let async_form = format!("export async function {name}");
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().to_string();
        if !path.is_file() || !(file_name.ends_with(".js") || file_name.ends_with(".ts")) {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(&path) else {
            continue;
        };
        if source.contains(&plain) || source.contains(&async_form) {
            candidates.push((path, source));
        }
    }
    candidates.sort_by_key(|(path, _)| !path.extension().is_some_and(|ext| ext == "js"));
    candidates
        .into_iter()
        .next()
        .ok_or_else(|| format!("没有脚本导出函数 {name}"))
}

/// 给脚本挂上 `kd` 对象；接口名跟前端 Worker 那套保持一致。
fn install(ctx: &rquickjs::Ctx<'_>) -> rquickjs::Result<()> {
    let kd = Object::new(ctx.clone())?;

    kd.set(
        "sleep",
        Function::new(ctx.clone(), |ms: f64| {
            std::thread::sleep(std::time::Duration::from_millis(ms.max(0.0) as u64));
        })?,
    )?;

    kd.set(
        "sendKeys",
        Function::new(ctx.clone(), |keys: Vec<String>| {
            let _ = crate::commands::kd_send_keys(keys);
        })?,
    )?;

    kd.set(
        "sendText",
        Function::new(ctx.clone(), |text: String| {
            let _ = crate::commands::kd_send_text(text);
        })?,
    )?;

    kd.set(
        "launchApp",
        Function::new(ctx.clone(), |target: String| {
            let _ = crate::platform::launch(&target);
        })?,
    )?;

    kd.set(
        "systemMicToggle",
        Function::new(ctx.clone(), || -> bool {
            crate::commands::kd_system_mic_toggle()
                .get("running")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        })?,
    )?;

    kd.set(
        "localAsrToggle",
        Function::new(ctx.clone(), || -> bool {
            let running = crate::asr::forced_active();
            if running {
                crate::audio_bus::set_asr_sink(false);
                crate::overlay::set_visible(false);
                crate::asr::capture_finish_remote();
            } else {
                crate::audio_bus::set_asr_sink(true);
                crate::asr::capture_start_remote();
                crate::overlay::set_visible(true);
            }
            !running
        })?,
    )?;

    ctx.globals().set("kd", kd)?;

    // uia.*：窗口/控件自动化，和前端 Worker 里的同名接口一一对应。
    // 原生层统一返回 JSON 字符串，前置一小段 JS 负责 parse 和抛错。
    install_uia(ctx)?;

    // console.log 落到诊断日志，方便排查脚本问题。
    let console = Object::new(ctx.clone())?;
    console.set(
        "log",
        Function::new(ctx.clone(), |line: String| {
            crate::voice_diagnostics::voice_trace!(
                "script_log",
                serde_json::json!({ "line": line })
            );
        })?,
    )?;
    ctx.globals().set("console", console)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 端到端自检：写一个临时脚本 → 加载模块 → 调用导出函数（含 kd.sleep 与 console.log）。
    #[test]
    fn runs_exported_function_without_node() {
        let dir = crate::commands::local_root().join("scripts");
        std::fs::create_dir_all(&dir).expect("scripts dir");
        let file = dir.join("_engine_probe.js");
        std::fs::write(
            &file,
            "export function engineProbe() {\n  kd.sleep(5);\n  console.log('engine-probe-ok');\n}\n",
        )
        .expect("write probe");
        let result = run_exported("engineProbe");
        let _ = std::fs::remove_file(&file);
        assert!(result.is_ok(), "engine failed: {result:?}");
    }
}

/// uia.*：把 `uia.rs` 里已有的接口包一层给脚本用。原生函数统一返回 JSON 字符串，
/// 出错时是 `{"__error": "..."}`，由 JS 侧的包装抛成异常。
fn install_uia(ctx: &rquickjs::Ctx<'_>) -> rquickjs::Result<()> {
    fn json(value: Result<serde_json::Value, String>) -> String {
        match value {
            Ok(value) => value.to_string(),
            Err(detail) => serde_json::json!({ "__error": detail }).to_string(),
        }
    }
    fn unit(value: Result<(), String>) -> String {
        match value {
            Ok(()) => "null".to_string(),
            Err(detail) => serde_json::json!({ "__error": detail }).to_string(),
        }
    }

    let raw = Object::new(ctx.clone())?;
    let c = ctx.clone();

    raw.set(
        "window",
        Function::new(c.clone(), |title: String| json(
            crate::uia::kd_uia_window(title).map(|handle| serde_json::json!(handle)),
        ))?,
    )?;
    let c2 = ctx.clone();
    raw.set(
        "windows",
        Function::new(c2, || json(crate::uia::kd_uia_windows()))?,
    )?;
    let c3 = ctx.clone();
    // 与页面里的调试桥保持一致：find(parent, name, type)。
    // 只给两个参数的老写法 find(name, type) 仍然可用（从当前前台窗口找）。
    raw.set(
        "find",
        Function::new(
            c3,
            |first: rquickjs::Value, second: rquickjs::Value, third: Option<u32>| {
                let parent = first.as_number().map(|value| value as u64);
                let (scope, name, kind) = match parent {
                    Some(handle) => (
                        handle,
                        second.as_string().map(|text| text.to_string().unwrap_or_default()),
                        third,
                    ),
                    None => (
                        0,
                        first.as_string().map(|text| text.to_string().unwrap_or_default()),
                        second.as_number().map(|value| value as u32).or(third),
                    ),
                };
                let Some(name) = name else {
                    return json(Err::<serde_json::Value, String>("find 需要一个控件名".to_string()));
                };
                if scope == 0 {
                    json(crate::uia::kd_uia_find(name, kind).map(|handle| serde_json::json!(handle)))
                } else {
                    json(
                        crate::uia::kd_uia_find_in(scope, name, kind)
                            .map(|handle| serde_json::json!(handle)),
                    )
                }
            },
        )?,
    )?;
    let c4 = ctx.clone();
    raw.set(
        "findAll",
        Function::new(c4, |parent: u64, name: String, control_type: Option<u32>| json(
            crate::uia::kd_uia_find_all(parent, name, control_type)
                .map(|list| serde_json::json!(list)),
        ))?,
    )?;
    let c5 = ctx.clone();
    raw.set(
        "findType",
        Function::new(c5, |parent: u64, control_type: u32| json(
            crate::uia::kd_uia_find_type(parent, control_type)
                .map(|handle| serde_json::json!(handle)),
        ))?,
    )?;
    let c6 = ctx.clone();
    raw.set(
        "children",
        Function::new(c6, |handle: u64| json(crate::uia::kd_uia_children(handle)))?,
    )?;
    let c7 = ctx.clone();
    raw.set(
        "parent",
        Function::new(c7, |handle: u64| json(
            crate::uia::kd_uia_parent(handle).map(|handle| serde_json::json!(handle)),
        ))?,
    )?;
    let c8 = ctx.clone();
    raw.set(
        "rect",
        Function::new(c8, |handle: u64| json(crate::uia::kd_uia_rect(handle)))?,
    )?;
    let c9 = ctx.clone();
    raw.set(
        "invoke",
        Function::new(c9, |handle: u64| unit(crate::uia::kd_uia_invoke(handle)))?,
    )?;
    let c10 = ctx.clone();
    raw.set(
        "focus",
        Function::new(c10, |handle: u64| unit(crate::uia::kd_uia_focus(handle)))?,
    )?;
    let c11 = ctx.clone();
    raw.set(
        "value",
        Function::new(c11, |handle: u64| json(
            crate::uia::kd_uia_value(handle).map(|text| serde_json::json!(text)),
        ))?,
    )?;
    let c12 = ctx.clone();
    // click 三种写法：
    //   click(handle)                    按句柄真实点击
    //   click("选择器")                   在前台窗口里按选择器找并点击
    //   click("窗口标题", "选择器")        在指定窗口里按选择器找并点击
    raw.set(
        "click",
        Function::new(
            c12,
            |first: rquickjs::Value, second: Option<String>| {
                if let Some(handle) = first.as_number() {
                    return unit(crate::uia::kd_uia_click(handle as u64));
                }
                let Some(selector) = first.as_string().map(|text| text.to_string().unwrap_or_default())
                else {
                    return json(Err::<serde_json::Value, String>("click 需要句柄或选择器".to_string()));
                };
                let window = second.unwrap_or_default();
                json(
                    crate::uia::kd_ui_click(window, selector, false, Some(1500), None)
                        .map(|value| value),
                )
            },
        )?,
    )?;
    let c13 = ctx.clone();
    raw.set(
        "expandState",
        Function::new(c13, |handle: u64| json(
            crate::uia::kd_uia_expand_state(handle).map(|text| serde_json::json!(text)),
        ))?,
    )?;
    let c14 = ctx.clone();
    raw.set(
        "setExpanded",
        Function::new(c14, |handle: u64, expanded: bool| unit(
            crate::uia::kd_uia_set_expanded(handle, expanded),
        ))?,
    )?;

    ctx.globals().set("__uiaRaw", raw)?;

    // 包装：JSON.parse + 错误转异常。脚本里可以直接 await uia.xxx(...)。
    let prelude = r#"
globalThis.uia = (() => {
  const raw = globalThis.__uiaRaw;
  const wrap = (fn) => (...args) => {
    const text = fn(...args);
    const value = JSON.parse(text);
    if (value && typeof value === "object" && "__error" in value) {
      throw new Error(value.__error);
    }
    return value;
  };
  delete globalThis.__uiaRaw;
  return {
    window: wrap(raw.window),
    windows: wrap(raw.windows),
    find: wrap(raw.find),
    findAll: wrap(raw.findAll),
    findType: wrap(raw.findType),
    children: wrap(raw.children),
    parent: wrap(raw.parent),
    rect: wrap(raw.rect),
    invoke: wrap(raw.invoke),
    focus: wrap(raw.focus),
    value: wrap(raw.value),
    click: wrap(raw.click),
    expandState: wrap(raw.expandState),
    setExpanded: wrap(raw.setExpanded),
  };
})();
"#;
    ctx.eval::<(), _>(prelude)?;
    Ok(())
}

