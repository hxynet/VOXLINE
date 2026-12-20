/// <reference lib="webworker" />
import { transform } from "sucrase";

// 在 Worker 里用原生 JS 执行脚本：setTimeout / Promise / async-await 都是引擎
// 自带的，不需要模拟；UI 线程也不受影响。脚本跑在独立线程里，断点暂停只暂停它，
// 不会像主线程那样把界面冻住。

interface RunMessage {
  type: "run";
  source: string;
  /** 要调用的导出函数；为空时整段执行。 */
  fn?: string;
  /** 调试用：给这段代码一个稳定的 sourceURL，断点按它匹配。 */
  sourceURL?: string;
}

type OutMessage =
  | { type: "log"; text: string }
  | { type: "done" }
  | { type: "error"; message: string }
  | { type: "host"; method: string; args: unknown[] }
  | { type: "uia"; id: number; method: string; args: unknown[] };

type InMessage =
  | RunMessage
  | { type: "uiaResult"; id: number; value: unknown }
  | { type: "uiaError"; id: number; message: string };

const post = (message: OutMessage) => (self as unknown as Worker).postMessage(message);

function formatValue(value: unknown): string {
  if (typeof value === "string")
    return value;
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

const pendingUia = new Map<
  number,
  { resolve: (value: unknown) => void; reject: (error: Error) => void }
>();
let nextUiaId = 1;

/** 界面自动化调用要等主线程的命令回来，所以走一次 round-trip。 */
function callUia(method: string, ...args: unknown[]): Promise<unknown> {
  const id = nextUiaId++;
  post({ type: "uia", id, method, args });
  return new Promise((resolve, reject) => pendingUia.set(id, { resolve, reject }));
}

self.onmessage = (event: MessageEvent<InMessage>) => {
  const data = event.data;
  if (data?.type === "run") {
    void run(data.source, data.fn ?? "", data.sourceURL ?? "");
    return;
  }
  if (data?.type === "uiaResult" || data?.type === "uiaError") {
    const entry = pendingUia.get(data.id);
    if (!entry)
      return;
    pendingUia.delete(data.id);
    if (data.type === "uiaResult")
      entry.resolve(data.value);
    else
      entry.reject(new Error(data.message));
  }
};

async function run(source: string, fn: string, sourceURL = ""): Promise<void> {
  let code: string;
  try {
    code = transform(source, { transforms: ["typescript"] }).code;
  } catch (error) {
    post({ type: "error", message: `TypeScript 编译失败：${String(error)}` });
    return;
  }

  const api = {
    log: (...values: unknown[]) => {
      post({ type: "log", text: values.map(formatValue).join(" ") });
    },
    sleep: (ms: number) =>
      new Promise<void>((resolve) => setTimeout(resolve, Number(ms) || 0)),
    sendKeys: (...keys: string[]) => {
      post({ type: "host", method: "sendKeys", args: keys });
    },
    sendText: (text: string) => {
      post({ type: "host", method: "sendText", args: [text] });
    },
    launchApp: (target: string) => {
      post({ type: "host", method: "launchApp", args: [target] });
    },
    foregroundTitle: () => "",
    // 界面自动化：与脚本页调试时用的是同一组命令。
    uia: {
      window: (title: string) => callUia("window", title),
      windows: () => callUia("windows"),
      find: (parent: number, name: string, type?: number) =>
        callUia("find", parent, name, type ?? null),
      findAll: (parent: number, name: string, type?: number) =>
        callUia("findAll", parent, name, type ?? null),
      findType: (parent: number, type: number) => callUia("findType", parent, type),
      children: (handle: number) => callUia("children", handle),
      parent: (handle: number) => callUia("parent", handle),
      rect: (handle: number) => callUia("rect", handle),
      expandState: (handle: number) => callUia("expandState", handle),
      setExpanded: (handle: number, expanded: boolean) => callUia("setExpanded", handle, expanded),
      invoke: (handle: number) => callUia("invoke", handle),
      focus: (handle: number) => callUia("focus", handle),
      value: (handle: number) => callUia("value", handle),
      click: (handle: number) => callUia("click", handle),
      dump: (depth = 3, parent = 0) => callUia("dump", depth, parent),
    },
  };

  try {
    // 用户代码包进 async 函数：顶层 await 合法；提供的 API 作为参数注入。
    // 导出函数：去掉 export 关键字后在同一个作用域里声明，再按名字调用。
    // 包装前缀与用户代码第一行同处一行 → 行号不变，断点按原始行号即可命中。
    const stripped = fn ? code.replace(/^export\s+/gm, "") : code;
    const call = fn ? `\n;return await ${fn}();` : "";
    const wrapped = `return (async () => {${stripped}${call}\n})();`;
    const body = sourceURL ? `${wrapped}\n//# sourceURL=${sourceURL}` : wrapped;
    const factory = new Function(
      "log",
      "sleep",
      "sendKeys",
      "sendText",
      "launchApp",
      "foregroundTitle",
      "uia",
      body,
    );
    await factory(
      api.log,
      api.sleep,
      api.sendKeys,
      api.sendText,
      api.launchApp,
      api.foregroundTitle,
      api.uia,
    );
    post({ type: "done" });
  } catch (error) {
    post({
      type: "error",
      message: error instanceof Error ? error.message : String(error),
    });
  }
}
