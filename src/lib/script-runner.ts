import { invoke } from "@tauri-apps/api/core";
import { transform } from "sucrase";
import { Engine262BrowserAdapter } from "./debug/engine262-adapter";
import type { AdapterEvent } from "./debug/adapter";
import { L } from "../i18n";

export interface ScriptHostApi {
  sendKeys(...keys: string[]): void;
  sendText(text: string): void;
  launchApp(target: string): void;
  foregroundTitle(): string;
}

export interface RunOptions {
  name: string;
  source: string;
  api: ScriptHostApi;
  onOutput: (line: string) => void;
  /** 要调用的导出函数名；不给就取第一个导出函数。 */
  fn?: string;
  /** 传给该函数的实参（按脚本里的形参顺序）。 */
  args?: unknown[];
  /** 断点行号（1 起），空数组表示直接运行。 */
  breakpoints?: number[];
  onPaused?: (line: number | null) => void;
  /** 脚本跑完（或异常结束）时回调，页面据此退出调试状态。 */
  onEnd?: () => void;
}

export interface ScriptSession {
  adapter: Engine262BrowserAdapter;
  dispose(): void;
}

/**
 * 用 sunmo 的 Engine262BrowserAdapter 在页面内跑 TypeScript 脚本。
 *
 * 适配器负责：TS 剥类型、source map、generator 续跑、job queue、断点与单步。
 * 这里只做三件事：注入 voxline 全局、把 console 事件转成输出、把停止/结束
 * 转成 Promise。
 */
// 当前会话的适配器句柄：宿主定时器恢复 Promise 时要靠它执行 realm 代码。
const runtime: {
  adapter: Engine262BrowserAdapter | null;
  pending: number;
  output: ((line: string) => void) | null;
} = { adapter: null, pending: 0, output: null };

export async function startScript(options: RunOptions): Promise<ScriptSession> {
  const { name, source, api, onOutput, breakpoints = [], onPaused, onEnd, fn, args = [] } = options;

  let done = false;
  const hostDone = (error: unknown) => {
    if (done)
      return;
    done = true;
    if (error) {
      const raw = runtime.adapter?.currentLine() ?? null;
      const line = raw === null ? null : Math.max(1, raw - preludeLines);
      onOutput(line === null
        ? L(`脚本异常结束：${String(error)}`, `Script aborted: ${String(error)}`)
        : L(`脚本异常结束（第 ${line} 行）：${String(error)}`, `Script aborted (line ${line}): ${String(error)}`));
    } else {
      onOutput(L("（脚本结束）", "(script finished)"));
    }
    onEnd?.();
  };

  const hostCall = (method: string, args: unknown[]) => {
    switch (method) {
      case "sendKeys":
        api.sendKeys(...(args as string[]));
        break;
      case "sendText":
        api.sendText(String(args[0] ?? ""));
        break;
      case "launchApp":
        api.launchApp(String(args[0] ?? ""));
        break;
      case "foregroundTitle":
        return api.foregroundTitle();
      default:
        break;
    }
    return undefined;
  };

  const globals: Record<string, unknown> = {
    __hostCall: hostCall,
    __hostUia: (method: string, args: unknown[], id: number) => {
      runtime.pending += 1;
      void (async () => {
        const [a, b, c] = args as [unknown, unknown, unknown];
        let value: unknown = null;
        try {
          switch (method) {
            case "window": value = await invoke("kd_uia_window", { title: String(a ?? "") }); break;
            case "windows": value = await invoke("kd_uia_windows"); break;
            case "find": value = await invoke("kd_uia_find_in", { parent: Number(a ?? 0), name: String(b ?? ""), controlType: (c ?? null) as number | null }); break;
            case "findAll": value = await invoke("kd_uia_find_all", { parent: Number(a ?? 0), name: String(b ?? ""), controlType: (c ?? null) as number | null }); break;
            case "findType": value = await invoke("kd_uia_find_type", { parent: Number(a ?? 0), controlType: Number(b ?? 0) }); break;
            case "children": value = await invoke("kd_uia_children", { handle: Number(a ?? 0) }); break;
            case "parent": value = await invoke("kd_uia_parent", { handle: Number(a ?? 0) }); break;
            case "rect": value = await invoke("kd_uia_rect", { handle: Number(a ?? 0) }); break;
            case "expandState": value = await invoke("kd_uia_expand_state", { handle: Number(a ?? 0) }); break;
            case "setExpanded": value = await invoke("kd_uia_set_expanded", { handle: Number(a ?? 0), expanded: Boolean(b) }); break;
            case "invoke": value = await invoke("kd_uia_invoke", { handle: Number(a ?? 0) }); break;
            case "focus": value = await invoke("kd_uia_focus", { handle: Number(a ?? 0) }); break;
            case "value": value = await invoke("kd_uia_value", { handle: Number(a ?? 0) }); break;
            case "click": {
              if (typeof a === "number") {
                value = await invoke("kd_uia_click", { handle: a });
              } else {
                // click("选择器") 走前台窗口；click("窗口标题", "选择器") 在指定窗口里找。
                value = await invoke("kd_ui_click", {
                  window: typeof b === "string" ? b : "",
                  name: String(a ?? ""),
                  dry: false,
                  timeoutMs: 1500,
                  foregroundOnly: null,
                });
              }
              break;
            }
            case "dump": value = await invoke("kd_uia_dump", { depth: Number(a ?? 3), parent: Number(b ?? 0) }); break;
            default: value = null;
          }
          runtime.adapter?.runRealmStatement(`__resumeUia(${id}, true, ${JSON.stringify(JSON.stringify(value ?? null))})`);
        } catch (error) {
          // 这里不打印：脚本常用 try/catch 探测控件（例如「停止」按钮）是否存在，
          // 找不到是正常分支。真正没被捕获的错误会以“脚本异常结束（第 N 行）”出现。
          runtime.adapter?.runRealmStatement(`__resumeUia(${id}, false, ${JSON.stringify(String(error))})`);
        } finally {
          // runRealmStatement 内部跑完那句 resolve 后会自动切到 job queue 继续执行，
          // 这里只归还计数；再调 resumeAfterHostTask 会把语句迭代器覆盖掉。
          runtime.pending = Math.max(0, runtime.pending - 1);
        }
      })();
    },
    __hostDone: hostDone,
    __hostSleep: (ms: number, id: number) => {
      runtime.pending += 1;
      setTimeout(() => {
        // 关键：在解释器内部执行 resolve，任务才会进对 job queue。
        runtime.adapter?.runRealmStatement(`__resumeSleep(${Number(id)})`);
        runtime.pending = Math.max(0, runtime.pending - 1);
      }, Math.max(0, Number(ms) || 0));
    },
  };

  // 脚本侧 API 用 realm 自己的 Promise 包装，避免跨 realm 等待失效；
  // 用户代码整体放进 async 函数里，顶层 await 才合法。
  const prelude = `
const __sleeps = new Map();
let __sleepSeq = 0;
function __resumeSleep(id) {
  const resolve = __sleeps.get(id);
  if (resolve) {
    __sleeps.delete(id);
    resolve();
  }
}
globalThis.__resumeSleep = __resumeSleep;
const voxline = {
  log: (...values) => console.log(...values),
  sleep: (ms) => new Promise((resolve) => {
    const id = ++__sleepSeq;
    __sleeps.set(id, resolve);
    __hostSleep(Number(ms) || 0, id);
  }),
  sendKeys: (...keys) => __hostCall("sendKeys", keys),
  sendText: (text) => __hostCall("sendText", [String(text)]),
  launchApp: (target) => __hostCall("launchApp", [String(target)]),
  foregroundTitle: () => __hostCall("foregroundTitle", []),
};
const log = voxline.log;
const sleep = voxline.sleep;
const sendKeys = voxline.sendKeys;
const sendText = voxline.sendText;
const launchApp = voxline.launchApp;
const foregroundTitle = voxline.foregroundTitle;
// 和 Rust 侧脚本引擎同名：脚本里写 kd.* 也能跑。
const kd = voxline;
// 界面自动化：通过 host 往返调用 Rust 命令，和调试外的行为一致。
const __uiaPending = new Map();
let __uiaSeq = 0;
function __resumeUia(id, ok, json) {
  const entry = __uiaPending.get(id);
  if (!entry) return;
  __uiaPending.delete(id);
  if (ok) {
    try { entry.resolve(JSON.parse(json)); } catch (error) { entry.resolve(null); }
  } else {
    entry.reject(new Error(String(json)));
  }
}
// 宿主要用 runRealmStatement("__resumeUia(...)") 回调，那是全局作用域，
// 所以这两个函数必须挂到 globalThis 上，否则调用会静默失败、Promise 永不 resolve。
globalThis.__resumeUia = __resumeUia;
function __uiaCall(method, args) {
  return new Promise((resolve, reject) => {
    const id = ++__uiaSeq;
    __uiaPending.set(id, { resolve, reject });
    __hostUia(method, args, id);
  });
}
const uia = {
  window: (title) => __uiaCall("window", [String(title)]),
  windows: () => __uiaCall("windows", []),
  find: (parent, name, type) => __uiaCall("find", [parent, name, type === undefined ? null : type]),
  findAll: (parent, name, type) => __uiaCall("findAll", [parent, name, type === undefined ? null : type]),
  findType: (parent, type) => __uiaCall("findType", [parent, type]),
  children: (handle) => __uiaCall("children", [handle]),
  parent: (handle) => __uiaCall("parent", [handle]),
  rect: (handle) => __uiaCall("rect", [handle]),
  expandState: (handle) => __uiaCall("expandState", [handle]),
  setExpanded: (handle, expanded) => __uiaCall("setExpanded", [handle, expanded]),
  invoke: (handle) => __uiaCall("invoke", [handle]),
  focus: (handle) => __uiaCall("focus", [handle]),
  value: (handle) => __uiaCall("value", [handle]),
  click: (...args) => __uiaCall("click", args),
  dump: (depth, parent) => __uiaCall("dump", [depth === undefined ? 3 : depth, parent === undefined ? 0 : parent]),
};
`;

  // 注入段占用的行数：断点行号与暂停行号都要按它换算。
  const preludeLines = prelude.split("\n").length;

  // wrapAsync：由适配器负责把用户代码包成 async 作用域，顶层 await 合法。
  // 之前手动包 async IIFE 会让解释器在解析阶段报 SyntaxError。
  runtime.output = onOutput;
  const adapter = new Engine262BrowserAdapter({
    wrapAsync: true,
    globals,
  });
  // 宿主还有未完成的异步任务（uia / sleep）时，解释器不能在 await 处判定结束。
  adapter.hostPendingTasks = () => runtime.pending;
  runtime.adapter = adapter;

  const off = adapter.on((event: AdapterEvent) => {
    if (event.type === "console")
      onOutput(event.msg.text);
    else if (event.type === "paused" && onPaused) {
      const raw = event.info.location.line;
      onPaused(raw === null || raw === undefined ? null : Math.max(1, raw - preludeLines));
    }
    else if (event.type === "terminated") {
      // run() 只是启动 pump 就返回了，这里才是脚本真正跑完（或异常）的时刻。
      hostDone("error" in event ? event.error : null);
    }
  });

  // 只有 __hostDone 被调用才算真正结束（interpreter 的 terminated 可能提前）。
  // engine262 只认 JS：先把 TypeScript 去类型（sucrase 不动行号，断点仍按行命中）。
  // 去掉 export：engine262 里代码被包进函数作用域，`export` 在那里是非法语法
  // （这就是 "SyntaxError: Unexpected token" 的来源）。行首替换，不影响行号。
  const compiled = transform(source, { transforms: ["typescript"] })
    .code.replace(/^export\s+/gm, "");
  // 顶层 await 交给适配器的 wrapAsync；这里只把 API 前置代码放前面，再追加对导出
  // 函数的调用 —— 去掉 export 后代码只是声明，不调用就什么都不执行。
  const entry =
    fn ??
    [...source.matchAll(/export\s+(?:async\s+)?function\s+([A-Za-z_$][\w$]*)/g)].map(
      (match) => match[1],
    )[0] ??
    "";
  const callArgs = args.map((value) => JSON.stringify(value ?? null)).join(", ");
  const wrapped = `${prelude}
${compiled}
${entry ? `await ${entry}(${callArgs});` : ""}`;
  // 适配器内部把 `.ts` 归一成 `.js` 再比对文件名；load 与 setBreakpoints 必须用
  // 同一个键，否则断点会被判定为“不是这个文件”而整体丢弃。
  const fileKey = name.replace(/\.tsx?$/, ".js");
  await adapter.load(fileKey, wrapped);
  if (breakpoints.length > 0) {
    const registered = await adapter.setBreakpoints(
      name,
      breakpoints.map((line) => ({
        file: fileKey,
        line: line + preludeLines,
        type: "simple" as const,
      })),
    );
    // 诊断：打印每个断点是否落到可停位置（未命中时能看出行号映射对不对）。
    const marks = Array.isArray(registered)
      ? registered.map((bp) => `${bp.line}${bp.verified ? "✓" : "✗"}`).join(" ")
      : String(registered);
    onOutput(L(`断点设置：${marks}（注入段 ${preludeLines} 行）`, `Breakpoints: ${marks} (prelude ${preludeLines} lines)`));
  }
  void adapter.run().catch((error: unknown) => hostDone(error));

  return {
    adapter,
    dispose: () => {
      off();
      void adapter.detach();
    },
  };
}
