import { HOTSPOTS, type KeyRow } from "./data";

/** 扩展版 key_bindings.json 里的动作结构（只取展示需要的字段）。 */
interface RawAction {
  kind?: string;
  keys?: string[];
  target?: string;
  script?: string;
  device?: string;
  op?: string;
  label?: string;
  uri?: string;
}

const KIND_LABELS: Record<string, string> = {
  local_asr_toggle: "启用或停止本地模型识别",
  escape: "Escape",
  return: "回车",
  delete_backward: "退格",
  arrow_up: "方向上",
  arrow_down: "方向下",
  arrow_left: "方向左",
  arrow_right: "方向右",
  show_desktop: "显示桌面",
  context_menu: "右键菜单",
  app_switcher: "应用切换",
  system_volume_up: "系统音量 +",
  system_volume_down: "系统音量 −",
  system_volume_mute: "系统静音",
  play_pause: "播放 / 暂停",
  disabled: "禁用",
  voice_hold: "语音（按住说话）",
  system_mic_hold: "启动系统拾音",
  system_mic_toggle: "开始或停止系统麦克风",
  remote_voice_toggle: "开始或停止遥控器语音",
  set_virtual_mic: "虚拟麦克风为系统录音设置",
  restore_mic: "恢复系统录音设备",
  voice_default: "默认行为",
  voice_input_toggle: "开始或停用语音输入法",
};

export function actionText(action: RawAction | undefined): string {
  if (!action)
    return "未设置";
  const kind = action.kind ?? "";
  if (kind === "sequence") {
    const steps = (action as { steps?: unknown[] }).steps ?? [];
    // 空组合等于未设置，不能显示「组合（0 步）」。
    if (steps.length === 0)
      return "未设置";
    return `组合（${steps.length} 步）`;
  }
  if (kind === "keys" || kind === "key_combo")
    return (action.keys ?? []).join("+") || "未设置";
  if (kind === "disabled" || kind === "")
    return "未设置";
  if (kind === "open_application")
    return `启动应用：${baseName(action.target ?? "")}`;
  if (kind === "run_script")
    return `脚本：${action.script ?? ""}`;
  if (kind === "openmexia_device")
    return action.label || `米家：${action.device ?? ""}`;
  if (kind === "quicker_uri")
    return action.uri ?? "Quicker";
  return KIND_LABELS[kind] ?? (kind || "未设置");
}

function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

interface Binding {
  kind?: string;
  secondary_bindings?: Record<string, Record<string, RawAction>>;
}

/** 把一份配置记录映射成按键页的行；缺的键用“未设置”。 */
export function rowsFromRecord(bindings: Record<string, Binding>): KeyRow[] {
  return HOTSPOTS.map((hotspot) => {
    const binding = bindings[hotspot.id] ?? {};
    const secondary = binding.secondary_bindings ?? {};
    const primary = actionText(binding as RawAction);
    return {
      hotspot,
      gestures: [
        { id: "press" as const, label: "按下",
          action: actionText(secondary["press"]), raw: secondary["press"] },
        { id: "release" as const, label: "弹起",
          action: actionText(secondary["release"]), raw: secondary["release"] },
        { id: "single_click" as const, label: "单击", action: primary,
          raw: binding as RawAction },
        { id: "double_click" as const, label: "双击",
          action: actionText(secondary["double_click"]), raw: secondary["double_click"] },
        { id: "long_press" as const, label: "长按",
          action: actionText(secondary["long_press"]), raw: secondary["long_press"] },
      ],
    };
  });
}

interface BindingsDocument {
  remote_settings?: {
    records?: Record<string, { bindings?: Record<string, Binding> }>;
  };
}

/**
 * 读本机扩展版 VOXLINE 的 key_bindings.json。
 * 浏览器里跑（没有 Tauri）时返回 null，调用方回退到样例数据。
 */
export async function loadRowsFromConfig(): Promise<KeyRow[] | null> {
  if (!("__TAURI_INTERNALS__" in window))
    return null;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const document = (await invoke("read_bindings")) as BindingsDocument;
    const records = document.remote_settings?.records ?? {};
    // 只认当前选中的遥控器，不借用别的设备的映射。
    const deviceId = window.localStorage.getItem("voxline.keys.device") ?? "";
    const record = records[deviceId];
    if (!record)
      return null;
    return rowsFromRecord(record.bindings ?? {});
  } catch {
    return null;
  }
}



const KIND_BY_LABEL: Record<string, string> = {
  回车: "return",
  Escape: "escape",
  退格: "delete_backward",
  方向上: "arrow_up",
  方向下: "arrow_down",
  方向左: "arrow_left",
  方向右: "arrow_right",
  显示桌面: "show_desktop",
  应用切换: "app_switcher",
  右键菜单: "context_menu",
  "系统音量 +": "system_volume_up",
  "系统音量 −": "system_volume_down",
  系统静音: "system_volume_mute",
  "播放 / 暂停": "play_pause",
  禁用: "disabled",
  启动系统拾音: "system_mic_hold",
  "开始或停止系统麦克风": "system_mic_toggle",
  "点击开始/停止系统拾音": "system_mic_toggle",
  "开始或停止遥控器语音": "remote_voice_toggle",
  虚拟麦克风为系统录音设置: "set_virtual_mic",
  恢复系统录音设备: "restore_mic",
  开始或停用语音输入法: "voice_input_toggle",
};

/** 把动作面板里的显示文本翻译成 key_bindings.json 里的动作对象。 */
export function actionFromLabel(label: string): RawAction {
  const text = label.trim();
  if (text.startsWith("脚本："))
    return { kind: "run_script", script: text.slice(3).trim() };
  const known = KIND_BY_LABEL[text];
  if (known)
    return { kind: known, keys: [] };
  if (text === "未设置")
    return { kind: "disabled", keys: [] };
  const tokens = text
    .split("+")
    .map((token) => token.trim().toLowerCase())
    .filter(Boolean);
  if (tokens.length > 0)
    return { kind: "key_combo", keys: tokens };
  return { kind: "disabled", keys: [] };
}
