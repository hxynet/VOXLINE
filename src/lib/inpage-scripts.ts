import { Interpreter } from "@casual-simulation/js-interpreter";
import type { ConstructedFunction, InterpreterStop } from "@casual-simulation/js-interpreter";
import { transform } from "sucrase";

export interface ScriptResult {
  ok: boolean;
  output: string[];
  error?: string;
  durationMs: number;
}

export interface ScriptHostApi {
  sendKeys(...keys: string[]): void;
  sendText(text: string): void;
  launchApp(target: string): Promise<void> | void;
  foregroundTitle(): Promise<string> | string;
}

const PRELUDE = `
const __hostLog = console.log.bind(console);
const voxline = {
  log: (...values) => __hostLog(...values.map((v) => {
    try { return typeof v === "string" ? v : JSON.stringify(v); }
    catch { return String(v); }
  })),
  sleep: (ms) => new Promise((resolve) => {
    __hostSleep(Number(ms) || 0, () => resolve());
  }),
  sendKeys: (...keys) => { __hostCall("sendKeys", keys); },
  sendText: (text) => { __hostCall("sendText", [String(text)]); },
  launchApp: (target) => { __hostCall("launchApp", [String(target)]); },
  foregroundTitle: () => "",
};
// 脚本里不用写 import，直接用这些全局即可（页面内执行没有模块加载器）。
const log = voxline.log;
const sleep = voxline.sleep;
const sendKeys = voxline.sendKeys;
const sendText = voxline.sendText;
const launchApp = voxline.launchApp;
const foregroundTitle = voxline.foregroundTitle;
`;

/**
 * 在页面内执行 TypeScript 脚本。
 *
 * 用 sucrase 把 TS 剥成 JS，交给 engine262 解释执行；宿主的 sleep / 副作用
 * 通过注册到全局的 `__hostSleep` / `__hostCall` 回调转出去，因此不需要
 * Node 进程。注意：这里只做"运行"，断点/单步是下一步在解释器生成器上接。
 */
export async function runInPageScript(
  source: string,
  api: ScriptHostApi,
  onOutput: (line: string) => void,
): Promise<ScriptResult> {
  const started = performance.now();
  const output: string[] = [];

  let code: string;
  try {
    // 页面内没有模块加载器：把 voxline 的 import 去掉，API 走全局注入。
    const stripped = source.replace(
      /^\s*import\s*\{[^}]*\}\s*from\s*["']voxline["'];?\s*$/gm,
      "",
    );
    code = transform(stripped, { transforms: ["typescript"] }).code;
  } catch (error) {
    return {
      ok: false,
      output,
      error: `TypeScript 编译失败：${String(error)}`,
      durationMs: performance.now() - started,
    };
  }

  const interpreter = new Interpreter();
  let finished = false;

  const globals = new Map<string, unknown>();
  const consoleHost = {
    log: (...values: unknown[]) => {
      const line = values
        .map((value) => (typeof value === "string" ? value : safeStringify(value)))
        .join(" ");
      output.push(line);
      onOutput(line);
    },
  };
  globals.set("console", consoleHost);
  globals.set("__hostSleep", (ms: number, resume: () => void) => {
    setTimeout(() => {
      try {
        resume();
      } finally {
        pump();
      }
    }, ms);
  });
  globals.set("__hostCall", (method: string, args: unknown[]) => {
    switch (method) {
      case "sendKeys":
        api.sendKeys(...(args as string[]));
        break;
      case "sendText":
        api.sendText(String(args[0] ?? ""));
        break;
      case "launchApp":
        void api.launchApp(String(args[0] ?? ""));
        break;
      default:
        break;
    }
  });
  interpreter.addGlobalProperties(globals);

  let fn: ConstructedFunction;
  try {
    fn = interpreter.createFunction(
      "__userMain__",
      `${PRELUDE}\n(async () => {\n${code}\n})()`,
    );
  } catch (error) {
    return {
      ok: false,
      output,
      error: `脚本语法错误：${String(error)}`,
      durationMs: performance.now() - started,
    };
  }

  let iterator: Generator<InterpreterStop, unknown, unknown> =
    interpreter.callFunction(fn);
  let phase: "main" | "jobs" = "main";

  function pump(): void {
    if (finished)
      return;
    let steps = 0;
    try {
      while (steps++ < 2000) {
        const next = iterator.next(null);
        if (next.done) {
          if (phase === "main") {
            // async IIFE 里的 await 会把恢复任务排进 job queue，必须继续排空。
            phase = "jobs";
            iterator = interpreter.runJobQueue();
            continue;
          }
          finished = true;
          return;
        }
      }
    } catch (error) {
      finished = true;
      const message = `运行出错：${String(error)}`;
      output.push(message);
      onOutput(message);
      return;
    }
    setTimeout(pump, 0);
  }

  pump();

  // 等待脚本结束（含 sleep 之类异步跳转），最多 60 秒。
  const deadline = Date.now() + 60_000;
  while (!finished && Date.now() < deadline)
    await new Promise((resolve) => setTimeout(resolve, 20));

  if (!finished) {
    output.push("运行超时（60 秒）");
    onOutput("运行超时（60 秒）");
  }

  return { ok: finished, output, durationMs: performance.now() - started };
}

function safeStringify(value: unknown): string {
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}
