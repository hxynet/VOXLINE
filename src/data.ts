export type KeyId =
  | "power" | "mic" | "up" | "down" | "left" | "right" | "ok"
  | "back" | "home" | "menu" | "volume_up" | "volume_down" | "tv";

export interface Hotspot {
  id: KeyId;
  label: string;
  /** 自定义遥控器里标成语音键的热点。 */
  role?: "voice" | "normal";
  /** 按键中心与尺寸，都是照片宽高的分数（照片 720×1080）。 */
  cx: number;
  cy: number;
  w: number;
  h: number;
}

import type { RawAction } from "./lib/executor";

export interface Gesture {
  id: "press" | "release" | "single_click" | "double_click" | "long_press";
  label: string;
  action: string;
  /** 绑定里的原始动作对象（编辑器按它渲染参数） */
  raw?: RawAction;
}

export interface KeyRow {
  hotspot: Hotspot;
  gestures: Gesture[];
}

/**
 * 热点取自扩展版 remote_layout.SIMULATOR_SHAPES 的真实按键中心：
 * 方向盘四段是扇形环，这里取每段的质心，中间确认键取圆心。
 */
export const HOTSPOTS: Hotspot[] = [
  { id: "power", label: "电源键", cx: 0.2521, cy: 0.0708, w: 0.2512, h: 0.0645 },
  { id: "mic", label: "麦克风键", cx: 0.7544, cy: 0.0697, w: 0.2512, h: 0.0645 },
  { id: "up", label: "上键", cx: 0.5060, cy: 0.1460, w: 0.3070, h: 0.0591 },
  { id: "left", label: "左键", cx: 0.1851, cy: 0.2287, w: 0.1535, h: 0.1182 },
  { id: "ok", label: "确定键", cx: 0.5060, cy: 0.2287, w: 0.2233, h: 0.0860 },
  { id: "right", label: "右键", cx: 0.8270, cy: 0.2287, w: 0.1535, h: 0.1182 },
  { id: "down", label: "下键", cx: 0.5060, cy: 0.3115, w: 0.3070, h: 0.0591 },
  { id: "back", label: "返回键", cx: 0.2940, cy: 0.3856, w: 0.2791, h: 0.0806 },
  { id: "volume_up", label: "音量 + 键", cx: 0.7042, cy: 0.3878, w: 0.2512, h: 0.0806 },
  { id: "home", label: "主页键", cx: 0.2940, cy: 0.4834, w: 0.2791, h: 0.0806 },
  { id: "volume_down", label: "音量 − 键", cx: 0.7042, cy: 0.4813, w: 0.2512, h: 0.0806 },
  { id: "menu", label: "菜单键", cx: 0.2940, cy: 0.5801, w: 0.2791, h: 0.0806 },
  { id: "tv", label: "TV 键", cx: 0.7042, cy: 0.5801, w: 0.2791, h: 0.0806 },
];

const DEFAULT_ACTIONS: Record<KeyId, string> = {
  power: "Escape",
  mic: "语音（按住说话）",
  up: "方向上",
  down: "方向下",
  left: "方向左",
  right: "方向右",
  ok: "回车",
  back: "退格",
  home: "显示桌面",
  menu: "右键菜单",
  volume_up: "系统音量 +",
  volume_down: "系统音量 −",
  tv: "应用切换",
};

export function buildRows(actions: Partial<Record<KeyId, string>> = {}): KeyRow[] {
  return HOTSPOTS.map((hotspot) => ({
    hotspot,
    gestures: [
      { id: "press" as const, label: "按下", action: "未设置" },
      { id: "release" as const, label: "弹起", action: "未设置" },
      {
        id: "single_click" as const,
        label: "单击",
        action: actions[hotspot.id] ?? DEFAULT_ACTIONS[hotspot.id],
      },
      { id: "double_click" as const, label: "双击", action: "未设置" },
      { id: "long_press" as const, label: "长按", action: "未设置" },
    ],
  }));
}
