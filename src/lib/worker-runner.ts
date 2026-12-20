import { invoke } from "@tauri-apps/api/core";
import ScriptWorker from "../workers/script.worker?worker";

/** 同 executor 的日志通道：脚本里每次宿主调用都记一条，卡住时看最后一条。 */
function trace(event: string, data: Record<string, unknown> = {}): void {
  void invoke("kd_trace", { event, data }).catch(() => undefined);
}

export interface WorkerRun {
  stop(): void;
}

/**
 * 在 Web Worker 里跑脚本：解释器与 sleep 都不占用 UI 线程，
 * 主线程只负责把日志和结束状态转发到界面。
 */
export function runScriptInWorker(
  source: string,
  onOutput: (line: string) => void,
  onFinished: () => void,
  fn = "",
  arg = "",
): WorkerRun {
  const worker = new ScriptWorker();
  let finished = false;

  const finish = () => {
    if (finished)
      return;
    finished = true;
    worker.terminate();
    onFinished();
  };

  worker.onmessage = (event: MessageEvent) => {
    const data = event.data as {
      type?: string;
      text?: string;
      message?: string;
      method?: string;
      args?: unknown[];
      id?: number;
    };
    if (data?.type === "log" && typeof data.text === "string")
      onOutput(data.text);
    else if (data?.type === "error") {
      trace("worker_error", { fn: fn || "(whole file)", message: data.message ?? "" });
      onOutput(`脚本出错：${data.message ?? ""}`);
    }
    else if (data?.type === "host" && data.method)
      forwardHostCall(data.method, data.args ?? []);
    else if (data?.type === "uia" && typeof data.id === "number" && data.method)
      void forwardUia(data.id!, data.method, data.args ?? []);
    else if (data?.type === "done") {
      trace("worker_done", { fn: fn || "(whole file)", ms: Date.now() - startedAt });
      finish();
    }
  };
  worker.onerror = (event) => {
    onOutput(`Worker 异常：${event.message}`);
    finish();
  };

  const startedAt = Date.now();
  trace("worker_start", { fn: fn || "(whole file)" });
  worker.postMessage({ type: "run", source, fn, arg });

  /** 界面自动化：把 Worker 的调用转成 Tauri 命令，再把结果送回去。 */
  async function forwardUia(id: number, method: string, args: unknown[]): Promise<void> {
    const callAt = Date.now();
    try {
      const [first, second, third] = args as [number, string, number | null];
      let value: unknown;
      switch (method) {
        case "window":
          value = await invoke("kd_uia_window", { title: String(first ?? "") });
          break;
        case "windows":
          value = await invoke("kd_uia_windows");
          break;
        case "find":
          value = await invoke("kd_uia_find_in", {
            parent: Number(first ?? 0),
            name: String(second ?? ""),
            controlType: third ?? null,
          });
          break;
        case "findAll":
          value = await invoke("kd_uia_find_all", {
            parent: Number(first ?? 0),
            name: String(second ?? ""),
            controlType: third ?? null,
          });
          break;
        case "findType":
          value = await invoke("kd_uia_find_type", {
            parent: Number(first ?? 0),
            controlType: Number(second ?? 0),
          });
          break;
        case "children":
          value = await invoke("kd_uia_children", { handle: Number(first ?? 0) });
          break;
        case "parent":
          value = await invoke("kd_uia_parent", { handle: Number(first ?? 0) });
          break;
        case "rect":
          value = await invoke("kd_uia_rect", { handle: Number(first ?? 0) });
          break;
        case "expandState":
          value = await invoke("kd_uia_expand_state", { handle: Number(first ?? 0) });
          break;
        case "setExpanded":
          value = await invoke("kd_uia_set_expanded", {
            handle: Number(first ?? 0),
            expanded: Boolean(second),
          });
          break;
        case "invoke":
          value = await invoke("kd_uia_invoke", { handle: Number(first ?? 0) });
          break;
        case "focus":
          value = await invoke("kd_uia_focus", { handle: Number(first ?? 0) });
          break;
        case "value":
          value = await invoke("kd_uia_value", { handle: Number(first ?? 0) });
          break;
        case "click":
          value = await invoke("kd_uia_click", { handle: Number(first ?? 0) });
          break;
        case "dump":
          value = await invoke("kd_uia_dump", {
            depth: Number(first ?? 3),
            parent: Number(second ?? 0),
          });
          break;
        default:
          throw new Error(`未知的界面调用：${method}`);
      }
      trace("uia_done", { method, ms: Date.now() - callAt });
      worker.postMessage({ type: "uiaResult", id, value });
    } catch (error) {
      trace("uia_error", { method, ms: Date.now() - callAt, message: String(error) });
      worker.postMessage({ type: "uiaError", id, message: String(error) });
    }
  }

  function forwardHostCall(method: string, args: unknown[]): void {
    const command =
      method === "sendKeys" ? "kd_send_keys"
      : method === "sendText" ? "kd_send_text"
      : method === "launchApp" ? "kd_launch_app"
      : "";
    if (!command)
      return;
    const payload =
      method === "sendKeys" ? { keys: args }
      : method === "sendText" ? { text: String(args[0] ?? "") }
      : { target: String(args[0] ?? "") };
    void invoke(command, payload).catch((error) => {
      onOutput(`[host] ${method} 失败：${String(error)}`);
    });
  }

  return {
    stop: () => {
      finished = true;
      worker.terminate();
    },
  };
}
