import { invoke } from "@tauri-apps/api/core";
import { parseExports } from "./script-exports";

/** key_bindings.json 里的动作与步骤结构（只取需要的字段）。 */
export interface RawAction {
  kind?: string;
  keys?: string[];
  target?: string;
  script?: string;
  macro?: string;
  /** send_text：发送固定文本 */
  text?: string;
  /** ui_click：窗口标题、控件名（按 tooltip/名字包含匹配）、可选的等待超时 */
  window?: string;
  name?: string;
  timeoutMs?: number;
}

export interface MacroStep {
  kind: string;
  target?: string;
  ms?: number;
  timeout_ms?: number;
  text?: string;
  script?: string;
  /** run_script：要调用的导出函数和传给它的参数 */
  fn?: string;
  arg?: string;
  keys?: string[];
  /** ui_click：窗口标题、控件名（按名字/tooltip 包含匹配）、等待出现的最长时间 */
  window?: string;
  name?: string;
  timeoutMs?: number;
}

export type Trigger = "press" | "release" | "single_click" | "double_click" | "long_press";

export interface ExecuteOptions {
  onOutput?: (line: string) => void;
}

const SIMPLE_KEYS: Record<string, string[]> = {
  escape: ["esc"],
  return: ["enter"],
  delete_backward: ["backspace"],
  arrow_up: ["up"],
  arrow_down: ["down"],
  arrow_left: ["left"],
  arrow_right: ["right"],
  show_desktop: ["win", "d"],
  app_switcher: ["alt", "tab"],
  context_menu: ["shift", "f10"],
};

let bindingsCache: Record<string, RawAction> | null = null;

/** 读取（并缓存）当前这只遥控器自己的全局映射。 */
export async function loadBindings(force = false): Promise<Record<string, RawAction>> {
  if (bindingsCache && !force)
    return bindingsCache;
  try {
    const document = await invoke<{
      remote_settings?: { records?: Record<string, { bindings?: Record<string, RawAction> }> };
    }>("read_bindings");
    const records = document.remote_settings?.records ?? {};
    // 只认当前选中的遥控器，不借用别的设备的映射。
    const stored = window.localStorage.getItem("voxline.keys.device") ?? "";
    // 旧版本存的 id 带 custom- 前缀，迁移后目录名去掉了前缀：找不到就按去掉前缀再找一次。
    const deviceId = records[stored] ? stored : stored.replace(/^custom-/, "");
    bindingsCache = records[deviceId]?.bindings ?? {};
  } catch {
    bindingsCache = {};
  }
  return bindingsCache;
}

/** 取某个按键某个手势绑定的动作（含 secondary_bindings）。 */
export async function actionFor(
  keyId: string,
  trigger: Trigger = "single_click",
): Promise<RawAction | undefined> {
  try {
    const document = await invoke<{
      remote_settings?: {
        records?: Record<
          string,
          {
            bindings?: Record<string, RawAction>;
            secondary_bindings?: Record<string, Record<string, RawAction>>;
          }
        >;
      };
    }>("read_bindings");
    const records = document.remote_settings?.records ?? {};
    const stored = window.localStorage.getItem("voxline.keys.device") ?? "";
    const deviceId = records[stored] ? stored : stored.replace(/^custom-/, "");
    const record = records[deviceId];
    if (!record)
      return undefined;
    if (trigger === "single_click")
      return record.bindings?.[keyId];
    return record.secondary_bindings?.[keyId]?.[trigger];
  } catch {
    return undefined;
  }
}

/** 动作链路日志：写到 %TEMP%\VOXLINction-trace-<pid>.jsonl，卡住时看最后一行。 */
export async function trace(event: string, data: Record<string, unknown> = {}): Promise<void> {
  try {
    await invoke("kd_trace", { event, data });
  } catch {
    // 日志失败不影响动作本身
  }
}

/** 执行一个按按键映射解析出来的动作。 */
export async function executeAction(
  action: RawAction | undefined,
  options: ExecuteOptions = {},
  depth = 0,
): Promise<string> {
  const log = options.onOutput ?? (() => undefined);
  if (!action || !action.kind)
    return "未设置";

  if ((action.kind === "keys" || action.kind === "key_combo") && (action.keys ?? []).length > 0) {
    await invoke("kd_send_keys", { keys: action.keys });
    return `发送 ${(action.keys ?? []).join("+")}`;
  }
  if (action.kind === "open_application" && action.target) {
    await invoke("kd_launch_app", { target: action.target });
    return `启动 ${action.target}`;
  }
  const simple = SIMPLE_KEYS[action.kind];
  if (simple) {
    await invoke("kd_send_keys", { keys: simple });
    return `发送 ${simple.join("+")}`;
  }
  if (action.kind === "sequence") {
    // 只有当前台窗口匹配时才执行整个组合（比如只在程小帮里操作）
    const required = (action as { foregroundWindow?: string }).foregroundWindow ?? "";
    if (required) {
      const title = await invoke<string>("kd_foreground_title").catch(() => "");
      if (!title.includes(required))
        return `跳过（前台不是 ${required}）`;
    }
    const steps = (action as { steps?: RawAction[] }).steps ?? [];
    const startedAt = Date.now();
    await trace("sequence_start", { steps: steps.length, depth });
    for (let index = 0; index < steps.length; index += 1) {
      const step = steps[index];
      const stepAt = Date.now();
      await trace("step_start", { index, kind: step.kind, depth });
      try {
        await executeAction(step, { onOutput: log }, depth + 1);
      } finally {
        await trace("step_done", { index, kind: step.kind, ms: Date.now() - stepAt, depth });
      }
      if (step.kind === "delay")
        await new Promise((resolve) => setTimeout(resolve, Math.max(0, (step as { ms?: number }).ms ?? 0)));
    }
    await trace("sequence_done", { steps: steps.length, ms: Date.now() - startedAt, depth });
    return `执行组合（${steps.length} 步）`;
  }

  if (action.kind === "send_text" && action.text) {
    await invoke("kd_send_text", { text: action.text });
    return `输入文本：${action.text}`;
  }
  if (action.kind === "system_mic_toggle") {
    const state = await invoke<{ running: boolean }>("kd_system_mic_toggle");
    return state?.running ? "系统麦克风：开" : "系统麦克风：关";
  }
  if (action.kind === "remote_voice_toggle") {
    const state = await invoke<{ running: boolean }>("kd_remote_voice_toggle");
    return state?.running ? "遥控器语音：开" : "遥控器语音：关";
  }
  if (action.kind === "set_virtual_mic") {
    const name = await invoke<string>("kd_use_virtual_mic");
    return `默认录音设备 → ${name}`;
  }
  if (action.kind === "voice_input_toggle") {
    const state = await invoke<{ running: boolean }>("kd_voice_input_toggle");
    return state?.running ? "开始语音输入" : "停用语音输入";
  }
  if (action.kind === "restore_mic") {
    const name = await invoke<string>("kd_set_default_mic", { target: "" });
    return `默认录音设备 → ${name}`;
  }
  if (action.kind === "ui_click" && action.name) {
    await invoke("kd_ui_click", {
      // 没填窗口：操作当前前台窗口（Rust 侧用空字符串表示）
      window: action.window ?? "",
      name: action.name,
      dry: false,
      timeoutMs: action.timeoutMs ?? null,
      foregroundOnly: (action as { foregroundOnly?: boolean }).foregroundOnly ?? false,
    });
    return `点击「${action.name}」`;
  }

  if (action.kind === "run_script") {
    const fn = (action as { fn?: string }).fn ?? (action as { script?: string }).script ?? "";
    if (!fn)
      return "未选择脚本函数";
    const startedAt = Date.now();
    await trace("script_start", { fn, depth });
    try {
      await runExported(fn, log);
    } finally {
      await trace("script_done", { fn, ms: Date.now() - startedAt, depth });
    }
    return `运行脚本 ${fn}`;
  }
  return `暂不支持的动作：${action.kind}`;
}

/** 按按键 id + 手势执行（读最新配置）。 */
export async function executeKey(
  keyId: string,
  trigger: Trigger = "single_click",
  options: ExecuteOptions = {},
): Promise<string> {
  const action = await actionFor(keyId, trigger);
  return executeAction(action, options);
}

/** 按导出函数名找脚本：函数名全局唯一，所以不需要再指定文件。 */
export async function runExported(
  fn: string,
  onOutput: (line: string) => void,
): Promise<void> {
  const list = await invoke<{ name: string }[]>("kd_list_scripts");
  for (const entry of list) {
    const source = await invoke<string>("kd_read_script", { name: entry.name });
    if (parseExports(source).some((item) => item.name === fn)) {
      await trace("script_located", { fn, file: entry.name });
      await runScriptFile(entry.name, onOutput, fn);
      return;
    }
  }
  await trace("script_missing", { fn });
  onOutput(`找不到导出的函数：${fn}`);
}

/** 运行脚本：取脚本源码，在 Worker 里跑（不阻塞界面）。 */
export async function runScriptFile(
  name: string,
  onOutput: (line: string) => void,
  fn = "",
  arg = "",
): Promise<void> {
  const source = await invoke<string>("kd_read_script", { name });
  const { runScriptInWorker } = await import("./worker-runner");
  await new Promise<void>((resolve) => {
    runScriptInWorker(source, onOutput, resolve, fn, arg);
  });
}


