/** 遥控器常用线性图标：来自 Lucide（ISC），统一 24×24 描边风格。 */
export interface LineIcon {
  id: string;
  name: string;
  /** viewBox 0 0 24 24 的内部图形（描边由外层统一设置）。 */
  body?: string;
  /** 文字字形（数字这类）。 */
  glyph?: string;
}

export interface IconGroup {
  name: string;
  icons: LineIcon[];
}

export const ICON_GROUPS: IconGroup[] = [
  {
    name: "电源与设备",
    icons: [
      { id: "power", name: "电源 power", body: "<path d=\"M12 2v10\" /> <path d=\"M18.4 6.6a9 9 0 1 1-12.77.04\" />" },
      { id: "power-off", name: "关机 power-off", body: "<path d=\"M18.36 6.64A9 9 0 0 1 20.77 15\" /> <path d=\"M6.16 6.16a9 9 0 1 0 12.68 12.68\" /> <path d=\"M12 2v4\" /> <path d=\"m2 2 20 20\" />" },
      { id: "moon", name: "休眠 moon", body: "<path d=\"M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401\" />" },
      { id: "sun", name: "亮度 sun", body: "<circle cx=\"12\" cy=\"12\" r=\"4\" /> <path d=\"M12 2v2\" /> <path d=\"M12 20v2\" /> <path d=\"m4.93 4.93 1.41 1.41\" /> <path d=\"m17.66 17.66 1.41 1.41\" /> <path d=\"M2 12h2\" /> <path d=\"M20 12h2\" /> <path d=\"m6.34 17.66-1.41 1.41\" /> <path d=\"m19.07 4.93-1.41 1.41\" />" },
      { id: "lightbulb", name: "灯光 lightbulb", body: "<path d=\"M15 14c.2-1 .7-1.7 1.5-2.5 1-.9 1.5-2.2 1.5-3.5A6 6 0 0 0 6 8c0 1 .2 2.2 1.5 3.5.7.7 1.3 1.5 1.5 2.5\" /> <path d=\"M9 18h6\" /> <path d=\"M10 22h4\" />" },
      { id: "battery-medium", name: "电量 battery-medium", body: "<path d=\"M10 14v-4\" /> <path d=\"M22 14v-4\" /> <path d=\"M6 14v-4\" /> <rect x=\"2\" y=\"6\" width=\"16\" height=\"12\" rx=\"2\" />" },
      { id: "fan", name: "风扇 fan", body: "<path d=\"M10.827 16.379a6.082 6.082 0 0 1-8.618-7.002l5.412 1.45a6.082 6.082 0 0 1 7.002-8.618l-1.45 5.412a6.082 6.082 0 0 1 8.618 7.002l-5.412-1.45a6.082 6.082 0 0 1-7.002 8.618l1.45-5.412Z\" /> <path d=\"M12 12v.01\" />" },
    ],
  },
  {
    name: "音量与声音",
    icons: [
      { id: "volume-1", name: "音量减 volume-1", body: "<path d=\"M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z\" /> <path d=\"M16 9a5 5 0 0 1 0 6\" />" },
      { id: "volume-2", name: "音量加 volume-2", body: "<path d=\"M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z\" /> <path d=\"M16 9a5 5 0 0 1 0 6\" /> <path d=\"M19.364 18.364a9 9 0 0 0 0-12.728\" />" },
      { id: "volume-x", name: "静音 volume-x", body: "<path d=\"M11 4.702a.7.7 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.7.7 0 0 0 11 19.298z\" /> <path d=\"m16.5 14.5 5-5\" /> <path d=\"m16.5 9.5 5 5\" />" },
      { id: "mic", name: "麦克风 mic", body: "<path d=\"M12 19v3\" /> <path d=\"M19 10v2a7 7 0 0 1-14 0v-2\" /> <rect x=\"9\" y=\"2\" width=\"6\" height=\"13\" rx=\"3\" />" },
      { id: "mic-off", name: "麦克风关 mic-off", body: "<path d=\"M12 19v3\" /> <path d=\"M15 9.34V5a3 3 0 0 0-5.68-1.33\" /> <path d=\"M16.95 16.95A7 7 0 0 1 5 12v-2\" /> <path d=\"M18.89 13.23A7 7 0 0 0 19 12v-2\" /> <path d=\"m2 2 20 20\" /> <path d=\"M9 9v3a3 3 0 0 0 5.12 2.12\" />" },
    ],
  },
  {
    name: "播放控制",
    icons: [
      { id: "play", name: "播放 play", body: "<path d=\"M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z\" />" },
      { id: "pause", name: "暂停 pause", body: "<rect x=\"14\" y=\"3\" width=\"5\" height=\"18\" rx=\"1\" /> <rect x=\"5\" y=\"3\" width=\"5\" height=\"18\" rx=\"1\" />" },
      { id: "square", name: "停止 square", body: "<rect width=\"18\" height=\"18\" x=\"3\" y=\"3\" rx=\"2\" />" },
      { id: "circle", name: "录制 circle", body: "<circle cx=\"12\" cy=\"12\" r=\"10\" />" },
      { id: "skip-forward", name: "下一个 skip-forward", body: "<path d=\"M21 4v16\" /> <path d=\"M6.029 4.285A2 2 0 0 0 3 6v12a2 2 0 0 0 3.029 1.715l9.997-5.998a2 2 0 0 0 .003-3.432z\" />" },
      { id: "skip-back", name: "上一个 skip-back", body: "<path d=\"M17.971 4.285A2 2 0 0 1 21 6v12a2 2 0 0 1-3.029 1.715l-9.997-5.998a2 2 0 0 1-.003-3.432z\" /> <path d=\"M3 20V4\" />" },
      { id: "fast-forward", name: "快进 fast-forward", body: "<path d=\"M12 6a2 2 0 0 1 3.414-1.414l6 6a2 2 0 0 1 0 2.828l-6 6A2 2 0 0 1 12 18z\" /> <path d=\"M2 6a2 2 0 0 1 3.414-1.414l6 6a2 2 0 0 1 0 2.828l-6 6A2 2 0 0 1 2 18z\" />" },
      { id: "rewind", name: "快退 rewind", body: "<path d=\"M12 6a2 2 0 0 0-3.414-1.414l-6 6a2 2 0 0 0 0 2.828l6 6A2 2 0 0 0 12 18z\" /> <path d=\"M22 6a2 2 0 0 0-3.414-1.414l-6 6a2 2 0 0 0 0 2.828l6 6A2 2 0 0 0 22 18z\" />" },
      { id: "eject", name: "弹出 eject", body: "<path d=\"M4 13a1 1 0 0 1-.72-1.695l7.257-7.668a2 2 0 0 1 2.926 0l7.256 7.668A1 1 0 0 1 20 13z\" /> <rect x=\"3\" y=\"17\" width=\"18\" height=\"4\" rx=\"1\" />" },
      { id: "subtitles", name: "字幕 subtitles", body: "<rect width=\"18\" height=\"14\" x=\"3\" y=\"5\" rx=\"2\" ry=\"2\" /> <path d=\"M7 15h4M15 15h2M7 11h2M13 11h4\" />" },
    ],
  },
  {
    name: "方向与操作",
    icons: [
      { id: "chevron-up", name: "上 chevron-up", body: "<path d=\"m18 15-6-6-6 6\" />" },
      { id: "chevron-down", name: "下 chevron-down", body: "<path d=\"m6 9 6 6 6-6\" />" },
      { id: "chevron-left", name: "左 chevron-left", body: "<path d=\"m15 18-6-6 6-6\" />" },
      { id: "chevron-right", name: "右 chevron-right", body: "<path d=\"m9 18 6-6-6-6\" />" },
      { id: "check", name: "确定 check", body: "<path d=\"M20 6 9 17l-5-5\" />" },
      { id: "x", name: "取消 x", body: "<path d=\"M18 6 6 18\" /> <path d=\"m6 6 12 12\" />" },
      { id: "circle-dot", name: "中间 circle-dot", body: "<circle cx=\"12\" cy=\"12\" r=\"1\" /> <circle cx=\"12\" cy=\"12\" r=\"10\" />" },
      { id: "corner-down-left", name: "返回箭头 corner-down-left", body: "<path d=\"M20 4v7a4 4 0 0 1-4 4H4\" /> <path d=\"m9 10-5 5 5 5\" />" },
      { id: "undo-2", name: "返回 undo-2", body: "<path d=\"M9 14 4 9l5-5\" /> <path d=\"M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11\" />" },
      { id: "home", name: "主页 home", body: "<path d=\"M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8\" /> <path d=\"M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z\" />" },
      { id: "menu", name: "菜单 menu", body: "<path d=\"M4 5h16\" /> <path d=\"M4 12h16\" /> <path d=\"M4 19h16\" />" },
      { id: "rotate-ccw", name: "刷新 rotate-ccw", body: "<path d=\"M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8\" /> <path d=\"M3 3v5h5\" />" },
      { id: "log-out", name: "退出 log-out", body: "<path d=\"m16 17 5-5-5-5\" /> <path d=\"M21 12H9\" /> <path d=\"M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4\" />" },
    ],
  },
  {
    name: "应用与界面",
    icons: [
      { id: "settings", name: "设置 settings", body: "<path d=\"M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915\" /> <circle cx=\"12\" cy=\"12\" r=\"3\" />" },
      { id: "search", name: "搜索 search", body: "<path d=\"m21 21-4.34-4.34\" /> <circle cx=\"11\" cy=\"11\" r=\"8\" />" },
      { id: "info", name: "信息 info", body: "<circle cx=\"12\" cy=\"12\" r=\"10\" /> <path d=\"M12 16v-4\" /> <path d=\"M12 8h.01\" />" },
      { id: "list", name: "列表 list", body: "<path d=\"M3 5h.01\" /> <path d=\"M3 12h.01\" /> <path d=\"M3 19h.01\" /> <path d=\"M8 5h13\" /> <path d=\"M8 12h13\" /> <path d=\"M8 19h13\" />" },
      { id: "grid-2x2", name: "应用网格 grid-2x2", body: "<path d=\"M12 3v18\" /> <path d=\"M3 12h18\" /> <rect x=\"3\" y=\"3\" width=\"18\" height=\"18\" rx=\"2\" />" },
      { id: "cast", name: "投屏 cast", body: "<path d=\"M2 8V6a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-6\" /> <path d=\"M2 12a9 9 0 0 1 8 8\" /> <path d=\"M2 16a5 5 0 0 1 4 4\" /> <line x1=\"2\" x2=\"2.01\" y1=\"20\" y2=\"20\" />" },
      { id: "wifi", name: "无线 wifi", body: "<path d=\"M12 20h.01\" /> <path d=\"M2 8.82a15 15 0 0 1 20 0\" /> <path d=\"M5 12.859a10 10 0 0 1 14 0\" /> <path d=\"M8.5 16.429a5 5 0 0 1 7 0\" />" },
      { id: "bluetooth", name: "蓝牙 bluetooth", body: "<path d=\"m7 7 10 10-5 5V2l5 5L7 17\" />" },
      { id: "tv", name: "电视 tv", body: "<path d=\"m17 2-5 5-5-5\" /> <rect width=\"20\" height=\"15\" x=\"2\" y=\"7\" rx=\"2\" />" },
      { id: "keyboard", name: "键盘 keyboard", body: "<path d=\"M10 8h.01\" /> <path d=\"M12 12h.01\" /> <path d=\"M14 8h.01\" /> <path d=\"M16 12h.01\" /> <path d=\"M18 8h.01\" /> <path d=\"M6 8h.01\" /> <path d=\"M7 16h10\" /> <path d=\"M8 12h.01\" /> <rect width=\"20\" height=\"16\" x=\"2\" y=\"4\" rx=\"2\" />" },
      { id: "plus", name: "加 plus", body: "<path d=\"M5 12h14\" /> <path d=\"M12 5v14\" />" },
      { id: "minus", name: "减 minus", body: "<path d=\"M5 12h14\" />" },
      { id: "trash-2", name: "删除 trash-2", body: "<path d=\"M10 11v6\" /> <path d=\"M14 11v6\" /> <path d=\"M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6\" /> <path d=\"M3 6h18\" /> <path d=\"M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2\" />" },
    ],
  },
  {
    name: "其他",
    icons: [
      { id: "star", name: "收藏 star", body: "<path d=\"M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z\" />" },
      { id: "heart", name: "喜欢 heart", body: "<path d=\"M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5\" />" },
      { id: "clock", name: "时钟 clock", body: "<circle cx=\"12\" cy=\"12\" r=\"10\" /> <path d=\"M12 6v6l4 2\" />" },
      { id: "signal", name: "信号 signal", body: "<path d=\"M2 20h.01\" /> <path d=\"M7 20v-4\" /> <path d=\"M12 20v-8\" /> <path d=\"M17 20V8\" /> <path d=\"M22 4v16\" />" },
      { id: "gamepad-2", name: "手柄 gamepad-2", body: "<line x1=\"6\" x2=\"10\" y1=\"11\" y2=\"11\" /> <line x1=\"8\" x2=\"8\" y1=\"9\" y2=\"13\" /> <line x1=\"15\" x2=\"15.01\" y1=\"12\" y2=\"12\" /> <line x1=\"18\" x2=\"18.01\" y1=\"10\" y2=\"10\" /> <path d=\"M17.32 5H6.68a4 4 0 0 0-3.978 3.59c-.006.052-.01.101-.017.152C2.604 9.416 2 14.456 2 16a3 3 0 0 0 3 3c1 0 1.5-.5 2-1l1.414-1.414A2 2 0 0 1 9.828 16h4.344a2 2 0 0 1 1.414.586L17 18c.5.5 1 1 2 1a3 3 0 0 0 3-3c0-1.545-.604-6.584-.685-7.258-.007-.05-.011-.1-.017-.151A4 4 0 0 0 17.32 5z\" />" },
    ],
  },
  {
    name: "数字",
    icons: [
      { id: "num-0", name: "数字 0", glyph: "0" },
      { id: "num-1", name: "数字 1", glyph: "1" },
      { id: "num-2", name: "数字 2", glyph: "2" },
      { id: "num-3", name: "数字 3", glyph: "3" },
      { id: "num-4", name: "数字 4", glyph: "4" },
      { id: "num-5", name: "数字 5", glyph: "5" },
      { id: "num-6", name: "数字 6", glyph: "6" },
      { id: "num-7", name: "数字 7", glyph: "7" },
      { id: "num-8", name: "数字 8", glyph: "8" },
      { id: "num-9", name: "数字 9", glyph: "9" },
    ],
  },
];

export const ICON_MAP: Map<string, LineIcon> = new Map(
  ICON_GROUPS.flatMap((group) => group.icons.map((icon) => [icon.id, icon] as const)),
);

/** 生成图标 HTML：已知 id 画线性 SVG，未知值（历史 emoji）按文字渲染。 */
export function iconMarkup(icon: string | undefined, color: string, size = 14): string {
  if (!icon)
    return "";
  const def = ICON_MAP.get(icon);
  if (!def)
    return `<span class="dev-hotspot-icon" style="color:${color}">${icon}</span>`;
  if (def.glyph) {
    return `<svg class="dev-icon" width="${size}" height="${size}" viewBox="0 0 24 24" aria-hidden="true">
      <text x="12" y="12" text-anchor="middle" dominant-baseline="central"
            font-size="15" font-family="Segoe UI, sans-serif" fill="${color}">${def.glyph}</text>
    </svg>`;
  }
  return `<svg class="dev-icon" width="${size}" height="${size}" viewBox="0 0 24 24"
               fill="none" stroke="${color}" stroke-width="2"
               stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${def.body ?? ""}</svg>`;
}

export const ICON_TOTAL = ICON_MAP.size;
