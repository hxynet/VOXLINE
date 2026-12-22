// 极简 i18n：字典 + 当前语言（存 localStorage），切换后由外壳重绘。
import { invoke } from "@tauri-apps/api/core";

export type Lang = "zh" | "en";

const DICT: Record<string, { zh: string; en: string }> = {
  "app.name": { zh: "VOXLINE", en: "VOXLINE" },

  "nav.device": { zh: "设备", en: "Device" },
  "nav.keys": { zh: "按键", en: "Keys" },
  "nav.voice": { zh: "语音", en: "Voice" },
  "nav.scripts": { zh: "脚本", en: "Scripts" },
  "nav.devices": { zh: "设备列表", en: "Devices" },

  "page.device.title": { zh: "设备", en: "Device" },
  "page.device.subtitle": { zh: "当前遥控器与快速配置", en: "Current remote and quick setup" },
  "page.keys.title": { zh: "按键映射", en: "Key mapping" },
  "page.keys.subtitle": { zh: "单击、双击、长按分别绑定动作", en: "Bind actions to click, double click and long press" },
  "page.voice.title": { zh: "语音", en: "Voice" },
  "page.voice.subtitle": { zh: "遥控器拾音经虚拟声卡送入输入法", en: "Remote audio goes through the virtual cable" },
  "page.scripts.title": { zh: "脚本", en: "Scripts" },
  "page.scripts.subtitle": { zh: "TypeScript，可在页面内调试", en: "TypeScript, debuggable in place" },
  "page.devices.title": { zh: "设备列表", en: "Devices" },
  "page.devices.subtitle": { zh: "内置机型与自定义遥控器", en: "Built-in and custom remotes" },

  "common.save": { zh: "保存", en: "Save" },
  "common.debug": { zh: "调试", en: "Debug" },
  "common.continue": { zh: "继续", en: "Continue" },
  "common.pause": { zh: "暂停", en: "Pause" },
  "common.stop": { zh: "停止", en: "Stop" },
  "common.theme": { zh: "切换主题", en: "Toggle theme" },
  "common.language": { zh: "语言", en: "Language" },
};

const KEY = "yuling.lang";

function read(): Lang {
  try {
    const value = localStorage.getItem(KEY);
    return value === "en" ? "en" : "zh";
  } catch {
    return "zh";
  }
}

let current: Lang = read();

/** 首次安装/手动重装时采用安装器中选择的语言；不覆盖应用内已经保存的手动选择。 */
export async function syncInstallerLanguage(): Promise<void> {
  let saved: string | null = null;
  try {
    saved = localStorage.getItem(KEY);
  } catch {
    // localStorage 不可用时仍可消费安装器选择。
  }
  const preferred = await invoke<string | null>("kd_take_installer_language").catch(() => null);
  if (saved !== "en" && saved !== "zh" && (preferred === "en" || preferred === "zh")) {
    setLang(preferred);
  }
}

export function lang(): Lang {
  return current;
}

export function setLang(next: Lang): void {
  current = next;
  try {
    localStorage.setItem(KEY, next);
  } catch {
    // 存不下不影响本次切换。
  }
  document.documentElement.lang = next === "en" ? "en" : "zh-CN";
  // 托盘菜单是 Rust 建的，DOM 翻译碰不到，单独通知后端改语言。
  void invoke("kd_set_language", { lang: next }).catch(() => undefined);
}

// 启动时把保存的语言告诉后端（托盘菜单）。
void invoke("kd_set_language", { lang: current }).catch(() => undefined);

/** 代码里拼出来的文案用这个：按当前语言二选一。 */
export function L(zh: string, en: string): string {
  return current === "en" ? en : zh;
}

/** 取文案；没有对应 key 时原样返回 key，便于发现漏翻。 */
export function t(key: string): string {
  const entry = DICT[key];
  if (!entry) return key;
  return current === "en" ? entry.en : entry.zh;
}

/**
 * 页面正文的中英对照：按中文原文查表。
 *
 * 只翻界面文案，不碰用户数据（动作名、脚本内容、设备名、进程名都不在表里），
 * 英文尽量短，避免在卡片和按钮里被截断。
 */
const CONTENT: Record<string, string> = {
  "主题": "Theme",
  "＋ 添加遥控器": "＋ Add remote",
  "+ 添加遥控器": "＋ Add remote",
  "点图片上的热点，或用下面的按钮新增一个。": "Click a hotspot, or add one below.",
  "仅 ATVV（不需要过滤）": "ATVV only (no filter)",
  "点图片上的热点，": "Click a hotspot,",
  "绑定设备": "Bind device",
  "槽位起点": "Slot start",
  "槽位宽度": "Slot width",
  "槽位数量": "Slot count",
  "保存输入参数": "Save input",
  "正在读取…": "Reading…",
  "读取": "Read",
  "复制": "Copy",
  "粘贴": "Paste",
  "重命名": "Rename",
  "内置机型的热点由程序内置，不能在这里编辑。": "Built-in hotspots cannot be edited",
  "没有找到 ATVV 遥控器": "No ATVV remote",
  "先配对，再按住「返回 + 主页」进入配对模式。": "Pair it first, then hold Back + Home",
  "或用下面的按钮新增一个。": "or add one with the buttons below.",
  "先读取设备列表并选择遥控器。": "Load the device list and pick a remote.",
  "先读取列表，再从下拉里选遥控器。": "Load the list, then pick a remote.",
  "遥控器麦克风 · 按住遥控器麦克风键": "Remote mic · hold the mic key",
  "语音键帮助": "Voice key help",
  "语音键配置": "Voice keys",
  "语音识别": "Speech recognition",
  "语音识别…": "Speech recognition…",
  "游戏语音": "Game voice",
  "输出端点": "Output endpoint",
  "查看语音键录入、模式切换与延迟发送说明": "Recording, mode switch and delay notes",
  "查看教程": "View guide",
  "管理配置…": "Manage…",
  "托盘图标实时显示当前语音键徽章": "Tray shows the voice-key badge",
  "识别模型": "Recognition model",
  "本地识别模型；未安装时使用系统输入法": "Local model; falls back to system IME",
  "音频前置": "Audio chain",
  "虚拟音频": "Virtual audio",
  "语音输出经虚拟声卡送进目标应用": "Voice goes through the virtual cable",
  "语音播放到哪个设备": "Playback device",
  "默认输出设备": "Default output",
  "虚拟麦克风为系统录音设置": "Set virtual mic for system recording",
  "默认行为": "Default behavior",
  "自定义事件": "Custom events",
  "绑定键值": "Bind key",
  "语音键使用默认行为：按住说话、松开结束，交给系统的语音输入链路处理。":
    "The voice key uses its default behavior: hold to talk, release to stop.",
  "语音输入": "Voice input",
  "函数": "Function",
  "脚本用 export 导出无参函数，函数名在脚本之间唯一；这里按名字调用，不用再选文件。":
    "Scripts export no-argument functions with globally unique names; pick the function, no file needed.",
  "（没有可用的导出函数）": "（no exported functions）",
  "还没有可用的导出函数，去脚本页用 export 写一个。": "No exported functions yet — add one with export in the Scripts page.",
  "参数": "Argument",
  "读取失败": "Read failed",
  "（无导出函数）": "（no exported functions）",
  "（脚本不符合约定）": "（script breaks the convention）",
  "脚本用 export 导出函数，函数接收一个字符串参数；这里填的就是传给它的值。":
    "Scripts export functions that take one string parameter; this is the value passed in.",
  "语音输入方式": "Voice input mode",
  "长按（按住说话）": "Hold to talk",
  "点击（按一下开始、再点一下结束）": "Tap (click to start, click again to end)",
  "长按：开始录音时只发送按键按下，结束录音发送弹起——微信输入法就是这种。点击：开始点一下（按下+弹起），结束再点一下。":
    "Hold: key down on start, key up on end (WeChat IME works this way). Tap: click to start (down + up), click again to end.",
  "最小化": "Minimize",
  "选择遥控器": "Select remote",
  "单击、双击、长按": "Click · Double · Hold",
  "按键按下及弹起": "Press & Release",
  "按下": "Press",
  "弹起": "Release",
  "单个动作": "Single action",
  "动作组合": "Action combo",
  "动作": "Action",
  "拖动排序": "Drag to reorder",
  "清除": "Clear",
  "选择快捷键": "Pick shortcut",
  "点右侧选择组合键": "Pick a combo on the right",
  "点右侧按钮选择组合键": "Pick a combo on the right",
  "发送文本": "Send text",
  "要输入的文本": "Text to type",
  "未选择": "Not selected",
  "选择…": "Choose…",
  "窗口标题": "Window title",
  "控件名": "Control name",
  "超时(ms)": "Timeout ms",
  "在下面选择动作类型。": "Pick an action type below.",
  "还没有步骤。点下面的动作类型添加第一步。": "No steps yet. Pick an action type below.",
  "快捷键": "Shortcut",
  "空格": "Space",
  "例如 微信": "e.g. WeChat",
  "使用的输入法": "Input method in use",
  "外面卡片显示的名字，如 微信输入法": "Shown on the card, e.g. WeChat IME",
  "系统 API：直接让系统切到下面的输入法，不注入按键，也不会被输入法热键改掉。":
    "System API: switch directly, no simulated keys, so IME hotkeys cannot override it.",
  "部分输入法只需要使用语音快捷键：按下语音键时它自己会切到对应输入法并开启语音输入，这里就不用再单独切换了。":
    "Some IMEs only need their voice shortcut: pressing the voice key switches the IME and starts voice input by itself.",
  "切完输入法后再按它自己的语音键让语音框弹出来（微信输入法一般是 ctrl+win，搜狗在输入法设置里查）。留空表示只切输入法、不触发语音。":
    "After switching, press the IME's own voice key to open its voice box (WeChat IME usually ctrl+win). Empty = switch only.",
  "启用虚拟麦克风": "Enable virtual mic",
  "停用虚拟麦克风": "Disable virtual mic",
  "开始或停止系统麦克风": "Start/stop system mic",
  "开始或停止遥控器语音": "Start/stop remote voice",
  "启用或停止本地模型识别": "Start/stop local model recognition",
  "开始或停用语音输入法": "Start/stop IME voice input",
  "音源：开关系统麦克风。音频发布到总线，已开启的处理模块各自取用。":
    "Source: toggle the system microphone. Audio goes to the bus; every enabled processor reads it.",
  "音源：开关遥控器语音（默认开）。关掉后语音键不再送音频。":
    "Source: toggle the remote's voice (on by default). When off, the voice key sends no audio.",
  "处理：开关语音输入法——虚拟声卡 + 系统默认录音设备 + 输入法自己的语音键。":
    "Processor: toggle the IME voice input — virtual cable + system default mic + the IME's own voice key.",
  "处理：开关本地模型识别（显示动效），代替输入法接收音频。":
    "Processor: toggle local model recognition (with animation), replacing the IME as the audio consumer.",
  "恢复系统录音设备": "Restore system recording device",
  "点击控件": "Click control",
  "点击": "Click",
  "点击开始/停止系统拾音": "Toggle system pickup",
  "系统拾音开关": "System pickup toggle",
  "默认录音设备": "Default recording device",
  "设为虚拟麦克风": "Use virtual mic",
  "切回真实麦克风": "Back to real mic",
  "麦克风权限": "Microphone access",
  "系统隐私设置里允许桌面应用使用麦克风": "Allow desktop apps to use the mic",
  "打开设置": "Open settings",
  "配置档案": "Profiles",
  "已保存配置": "Saved profiles",
  "一份配置包含语音键、音频与识别选项": "A profile covers keys, audio and recognition",
  "默认配置": "Default profile",
  "外部应用程序支持": "External apps",
  "语音插件": "Voice plugin",
  "把遥控器语音接到第三方应用或浏览器里的语音输入": "Send remote voice to other apps",
  "访问官网": "Visit site",
  "下载插件": "Download plugin",
  "个语音键": " voice keys",
  "+ 应用": "＋ App",
  "+ App": "＋ App",
  "托盘指示当前模式": "Tray shows current mode",
  "模式切换气泡": "Mode switch bubble",
  "切换时在屏幕上显示模式名称": "Show mode name when switching",
  "帮助": "Help",
  "查看语音键录入": "How to record the voice key",
  "模式切换与延迟发送说明": "Mode switch and delay notes",
  "版本": "Version",
  "报告布局": "Report layout",
  "绑定地址": "Bind address",
  "- 应用": "＋ App",
  "先读取列表": "Load the list first",
  "再从下拉里选遥控器": "then pick a remote",
  "自测播放": "Self-test",
  "按住说话": "Hold to talk",
  "开始": "Open",
  "结束": "Close",
  "短按切换模式": "Tap to switch mode",
  "可适配部分输入法的双模式或多个输入法": "Works with dual-mode IMEs",
  "类型": "Type",
  "不需要过滤": "No filter needed",
  "绑定": "Bound",
  "未过滤": "Unfiltered",
  "已过滤": "Filtered",
  "语音快捷键组合": "Voice hotkey combo",
  "发送": "Send",
  "上键": "Up",
  "下键": "Down",
  "左键": "Left",
  "右键": "Right",
  "确定键": "OK",
  "返回键": "Back",
  "主页键": "Home",
  "菜单键": "Menu",
  "电源键": "Power",
  "麦克风键": "Mic",
  "音量 + 键": "Volume +",
  "音量 − 键": "Volume −",
  "静音键": "Mute",
  "信源键": "Source",
  "TV 键": "TV",
  "YT 键": "YouTube",
  "NF 键": "Netflix",
  "遥控器语音": "Remote voice",
  "ATVV 遥控器语音": "ATVV remote voice",
  "状态": "Status",
  "读取设备": "Read devices",
  "未扫描": "Not scanned",
  "语音快捷键": "Voice hotkey",
  "音频输出": "Audio output",
  "按下语音键时先发这个组合，叫醒输入法的语音输入（如 ctrl+alt+v）": "Sent before speaking to wake the IME",
  "优先写入 CABLE Input（VB-CABLE），没有则用默认输出设备。": "Preferred CABLE Input, else default output",
  "未连接。小米 / Google TV 遥控器的语音键走 ATVV，不占用按键信号。": "Not connected. TV remotes use ATVV",
  "连接后按住开始推流，松开发送 MIC_CLOSE。": "Hold to stream after connecting",
  "扫描并连接遥控器": "Scan and connect",
  "点图片上的热点": "Click a hotspot on the image",
  "或用下面的按钮新增一个": "or add one with the buttons below",
  "输入参数": "Input",
  "矩形": "Rect",
  "圆形": "Circle",
  "扇形环": "Sector",
  "这只遥控器在 Windows 里的栈和报告格式；改完要重新连接才生效。": "Stack and report format; reconnect to apply",
  "服务 GUID": "Service GUID",
  "语音键 usage": "Voice usage",
  "没有找到 ATVV 遥控器：先配对，再按住「返回 + 主页」进入配对模式。": "No ATVV remote: pair it first",
  "等待": "Wait",
  "聚焦输入框": "Focus field",
  "输入文本": "Type text",
  "运行脚本": "Run script",
  "设备": "Device",
  "按键": "Keys",
  "语音": "Voice",
  "脚本": "Scripts",
  "设备列表": "Devices",
  "按键映射": "Key mapping",
  "当前遥控器与快速配置": "Current remote and quick setup",
  "单击、双击、长按分别绑定动作": "Bind click, double and long press",
  "遥控器拾音经虚拟声卡送入输入法": "Remote audio via virtual cable",
  "TypeScript，可在页面内调试": "TypeScript, debuggable here",
  "可复用的多步动作": "Reusable multi-step actions",
  "内置机型与自定义遥控器": "Built-in and custom remotes",
  "当前设备": "Current",
  "未连接": "Not connected",
  "连接中": "Connecting",
  "已连接": "Connected",
  "接收语音中": "Listening",
  "选择设备": "Select device",
  "按键屏蔽": "Key shielding",
  "HidHide 设备屏蔽": "HidHide device shielding",
  "拦截遥控器按键": "Intercept remote keys",
  "按键拦截已开启": "Key interception on",
  "按键拦截未开启": "Key interception off",
  "HidHide 未安装（可选）": "HidHide not installed (optional)",
  "HidHide 未启用（可选）": "HidHide off (optional)",
  "HidHide 已启用": "HidHide enabled",
  "HidHide 已启用 · 隐藏开关未打开": "HidHide enabled · cloaking is off",
  "已启用 HidHide 隐藏": "HidHide hiding enabled",
  "已停用 HidHide 隐藏": "HidHide hiding disabled",
  "先在「选择设备」里连接一只遥控器": "Connect a remote in \"Select device\" first",
  "检查中…": "Checking…",
  "安装 HidHide ↗": "Install HidHide ↗",
  "屏蔽当前遥控器": "Shield current remote",
  "取消屏蔽": "Remove shield",
  "蓝牙设置": "Bluetooth",
  "蓝牙设置 ↗": "Bluetooth ↗",
  "重新检查": "Recheck",
  "快速配置": "Quick setup",
  "输入法": "Input method",
  "选择切换方式与语音输入快捷键": "Switching method and voice input shortcut",
  "侦听未启用": "Listening off",
  "按键侦听": "Key listening",
  "音频通路与语音键": "Audio path and voice key",
  "允许语音程序访问麦克风": "Allow voice apps to use the microphone",
  "麦克风隐私": "Microphone privacy",
  "麦克风隐私 ↗": "Microphone privacy ↗",
  "切换按键映射与语音模式": "Switch key mapping and voice mode",
  "管理配置": "Manage",
  "查看教程 ↗": "Tutorial ↗",
  "切换时显示模式名称": "Show the mode name when switching",
  "深色": "Dark",
  "浅色": "Light",
  "已安装": "Installed",
  "未安装": "Missing",
  "卸载": "Uninstall",
  "测试": "Test",
  "正在进行测试": "Testing",
  "配置": "Configure",
  "启用": "Enable",
  "不使用语音输入法": "Do not use a voice input method",
  "输入法名称": "Input method name",
  "输入法设置": "Input method",
  "无须切换输入法": "No switching",
  "语音输入快捷键": "Voice input shortcut",
  "切换输入法快捷键": "Switching shortcut",
  "输入法切换方式": "Switching method",
  "读取中…": "Loading…",
  "确认": "OK",
  "修饰键可多选，字母/符号只保留最后一个。点击输入框右侧的 × 清空。":
    "Modifiers can be combined; only the last letter or symbol is kept. Click × to clear.",
  "系统 API": "System API",
  "输入法语音快捷键": "Input method voice key",
  "不切换": "No switching",
  "选择组合键": "Pick a key combo",
  "输入法切换快捷键": "Input method switch keys",
  "留空 = 不发送": "Empty = send nothing",
  "点「设置」选择组合键": "Click Set to pick keys",
  "已保存的输入法（当前不可用）": "Saved input method (unavailable)",
  "按键接收": "Key input",
  "让遥控器按键在电脑上生效": "Send remote keys to this PC",
  "关闭服务": "Stop service",
  "遥控器服务": "Remote service",
  "连接遥控器，接收按键和语音": "Receive keys and voice",
  "关于": "About",
  "更新": "Updates",
  "检查更新": "Check updates",
  "通用设置": "General",
  "随 Windows 启动": "Start with Windows",
  "登录后后台运行": "Run in background",
  "启动程序时自动运行服务": "Auto-start service",
  "自动连接遥控器": "Connect automatically",
  "关闭窗口时隐藏到任务栏": "Hide to tray",
  "保留右下角图标": "Keep the tray icon",
  "系统麦克风": "System microphone",
  "「系统拾音」时使用": "Used for system pickup",
  "跟随系统默认": "System default",
  "软件协助": "Assistance",
  "配置备份": "Config backup",
  "脚本、按键与应用方案打成一个压缩包": "Scripts, keys and app profiles in one zip",
  "备份…": "Backup…",
  "恢复…": "Restore…",
  "关闭": "Close",
  "刷新": "Refresh",
  "使用此设备": "Use this device",
  "正在读取设备…": "Reading devices…",
  "正在读取已配对设备…": "Reading paired devices…",
  "没有可用的已配对遥控器": "No paired remote found",
  "切换会结束录音，各设备设置分别保留。": "Switching ends recording.",
  "当前使用：": "In use: ",
  "全局": "Global",
  "＋ 应用": "＋ App",
  "添加应用": "Add app",
  "显示名称": "Name",
  "进程名": "Process",
  "应用路径（可选，用于取图标和启动）": "Path (optional)",
  "没找到？手动填写": "Not listed? Enter manually",
  "浏览…": "Browse…",
  "添加": "Add",
  "取消": "Cancel",
  "删除": "Delete",
  "确定": "OK",
  "选择要启动的应用": "Choose an app",
  "选择程序…": "Choose file…",
  "正在读取运行中的应用…": "Reading running apps…",
  "没有正在运行的应用": "No running apps",
  "没有可添加的应用，展开下面手动填写。": "None left, use manual entry.",
  "双击重命名": "Double-click to rename",
  "删除这个应用": "Remove this app",
  "编辑": "Edit",
  "完成": "Done",
  "备注": "Note",
  "注入方式": "Inject",
  "先填应用名称": "Enter a name first",
  "单击": "Click",
  "双击": "Double",
  "长按": "Hold",
  "未设置": "Not set",
  "禁用": "Disabled",
  "回车": "Enter",
  "退格": "Backspace",
  "方向上": "Up",
  "方向下": "Down",
  "方向左": "Left",
  "方向右": "Right",
  "显示桌面": "Show desktop",
  "应用切换": "App switcher",
  "右键菜单": "Context menu",
  "系统音量 +": "Volume +",
  "系统音量 −": "Volume −",
  "系统静音": "Mute",
  "播放 / 暂停": "Play / pause",
  "语音（按住说话）": "Voice (hold)",
  "语音模式切换": "Voice mode",
  "启动系统拾音": "System pickup",
  "启动应用…": "Launch app…",
  "启动应用": "Launch app",
  "按键操作": "Keys",
  "鼠标操作": "Mouse",
  "系统与媒体": "System",
  "其他": "Other",
  "应用": "App",
  "元素导航开关": "Element nav",
  "数字": "Digits",
  "发送按键": "Send key",
  "按键，如 ctrl+enter": "Key, e.g. ctrl+enter",
  "播放控制": "Playback",
  "方向与操作": "Navigation",
  "应用与界面": "App & UI",
  "添加遥控器": "Add remote",
  "重新检测": "Detect again",
  "请先连接设备并点击设备上的任何按键": "Connect the device and press any key on it",
  "＋ 矩形": "＋ Rect",
  "＋ 圆形": "＋ Circle",
  "＋ 扇形环": "＋ Sector",
  "更换图片": "Change photo",
  "选择遥控器图片": "Choose photo",
  "热点属性": "Hotspot",
  "信号录制": "Record",
  "录制信号": "Record signal",
  "复制热点": "Copy",
  "删除热点": "Delete hotspot",
  "输入参数（只读查看 / 点击展开编辑）": "Input (read-only)",
  "图片": "Image",
  "宽": "W",
  "高": "H",
  "半径": "Radius",
  "内半径": "Inner",
  "外半径": "Outer",
  "中心 X": "Center X",
  "中心 Y": "Center Y",
  "按钮用途": "Role",
  "普通键": "Normal key",
  "语音键": "Voice key",
  "按检测到的信号自动判定": "Detected automatically",
  "按住时检测到语音": "Voice detected",
  "未录制": "Not recorded",
  "未绑定": "Unbound",
  "写入映射用的 id": "Mapping id",
  "报告前缀": "Report prefix",
  "报告长度": "Report length",
  "厂商 ID": "Vendor ID",
  "产品 ID": "Product ID",
  "搜索（英文关键词）": "Search (English)",
  "正在等待信号…": "Waiting for signal…",
  "正在等待信号…（HID + ATVV 双通道）": "Waiting (HID + ATVV)…",
  "请按一下遥控器按键；如果是语音键，按住说一句话再松开": "Press a key; hold to speak if it is a voice key",
  "收到语音键报文，继续按住说话，松开后自动结算": "Voice packet received, keep holding",
  "松开后没有收到音频帧": "No audio frames after release",
  "已保存；重新连接后生效": "Saved; takes effect after reconnect",
  "按住遥控器麦克风键": "Hold the remote mic key",
  "扫描并连接": "Scan and connect",
  "断开": "Disconnect",
  "遥控器麦克风": "Remote mic",
  "本机麦克风": "PC mic",
  "本机": "This PC",
  "ATVV 语音键": "ATVV voice key",
  "HID 按键": "HID key",
  "仅 ATVV（无需过滤）": "ATVV only",
  "HID over GATT（按键过滤）": "HID over GATT",
  "HID over GATT（需要按键过滤）": "HID over GATT (filtered)",
  "不支持（经典蓝牙 / USB）": "Unsupported (classic BT / USB)",
  "专用": "Dedicated",
  "启动": "Launch",
  "毫秒": "ms",
  "保存": "Save",
  "调试": "Debug",
  "继续": "Continue",
  "暂停": "Pause",
  "停止": "Stop",
  "输出": "Output",
  "调用栈": "Call stack",
  "单步跳过": "Step over",
  "单步进入": "Step into",
  "单步跳出": "Step out",
  "未选择脚本": "No script selected",
  "新建脚本": "New script",
  "调试调用": "Debug call",
  "控件探针": "Control probe",
  "显示 UI 树": "Show UI tree",
  "正在读取 UI 树…": "Reading UI tree…",
  "控件探针，点击后在目标控件上悬停5秒": "Control probe: click, then hover a target control for 5s",
  "正在探测：把鼠标停在目标控件上 5 秒": "Probing: hover a target control for 5s",
  "选择要调用的函数；有参数就填上，没有直接开始。": "Pick the function to call; fill in its arguments, then start.",
  "开始调试": "Start debugging",
  "重命名脚本": "Rename script",
  "删除脚本": "Delete script",
  "向左滚动": "Scroll left",
  "向右滚动": "Scroll right",
  "正在启动调试…": "Starting debug…",
  "没有断点": "No breakpoints",
  "（脚本结束）": "(script finished)",
  "执行动作失败": "Action failed",
  "步骤改动会自动保存": "Steps save automatically",
  // 补齐：设备页 / 按键页 / 录制提示 / 执行反馈 / 输入法与脚本页
  "可选：按键漏到系统时再装": "Optional: install if keys leak",
  "经典蓝牙": "Classic BT",
  "已配对": "Paired",
  "未配对": "Not paired",
  "空": "Empty",
  "本地模型": "Local model",
  "遥控": "Remote",
  "备份配置": "Back up settings",
  "恢复配置": "Restore settings",
  "未选择设备": "No device selected",
  "当前使用：未选择设备": "In use: none selected",
  "请先在系统蓝牙设置里配对这只遥控器": "Pair this remote in Windows Bluetooth first",
  "遥控器休眠时按一下按键即可唤醒；仍不行就在系统蓝牙里删除后重新配对": "Press any key to wake the remote; if that fails, remove and re-pair it in Windows Bluetooth",
  "遥控器服务未连接": "Remote service not connected",
  "已进入待命：遥控器按一下就会自动连上": "Standing by: press any key to connect",
  "已设为开机自启": "Launch at login enabled",
  "已取消开机自启": "Launch at login disabled",
  "已开始按键侦听": "Key listening started",
  "已停止按键侦听": "Key listening stopped",
  "已卸载 HidHide（需重启生效）": "HidHide uninstalled (restart to apply)",
  "抬起": "Release",
  "程序": "App",
  "鼠标": "Mouse",
  "鼠标左键单击": "Left click",
  "鼠标右键单击": "Right click",
  "选择应用": "Choose app",
  "选择要启动的程序": "Choose program to launch",
  "收起": "Collapse",
  "显示更多": "Show more",
  "程序路径或名称": "Program path or name",
  "窗口 | 控件名": "Window | control",
  "等待毫秒": "Delay (ms)",
  "脚本名": "Script name",
  "脚本：": "Script: ",
  "（脚本库为空）": "(no scripts)",
  "进程名不能为空，例如 wechat.exe（或填应用路径）": "Process name required, e.g. wechat.exe (or a full path)",
  "上方向键": "Arrow up",
  "下方向键": "Arrow down",
  "左方向键": "Arrow left",
  "右方向键": "Arrow right",
  "请按一下遥控器按键": "Press a remote key",
  "请按一下遥控器按键；按住期间遥控器送出了麦克风音频才算语音键": "Press a remote key; the voice key only counts if mic audio arrives",
  "还没录制（将监听 HID 按键）": "Not recorded yet (listening for HID keys)",
  "还没录制（将监听 ATVV 语音键）": "Not recorded yet (listening for ATVV voice)",
  "还没录制（HID 与 ATVV 同时监听）": "Not recorded yet (listening to both HID and ATVV)",
  "监测到遥控器键弹起": "Remote key released",
  "监测到遥控器键按下（语音键）": "Remote key pressed (voice key)",
  "监测到遥控器键弹起（语音键）": "Remote key released (voice key)",
  "监测到遥控器键弹起（语音键 · 兜底）": "Remote key released (voice key, fallback)",
  "监测到遥控器键按下（语音键 · ATVV）": "Remote key pressed (voice key, ATVV)",
  "监测到语音输入": "Voice input detected",
  "5 秒内没有收到新的信号，录制已结束": "No new signal for 5s, recording ended",
  "结算超时，已强制结束录制": "Finish timed out, recording force-ended",
  "没有收到信号，请再试一次": "No signal received, try again",
  "HID 监听没能启动": "HID listening failed to start",
  "读取图片失败": "Failed to read image",
  "选择图标": "Choose icon",
  "（ATVV 事件）": "(ATVV event)",
  "（HID 直读槽位）": "(HID slot)",
  "（底层报文 usage）": "(raw usage)",
  "（系统按键翻译）": "(translated key)",
  "开始语音输入": "Start voice input",
  "停用语音输入": "Stop voice input",
  "切换语音输入法": "Toggle voice input method",
  "本地识别已开启": "Local recognition on",
  "本地识别已停止": "Local recognition stopped",
  "系统麦克风已开启": "System mic on",
  "系统麦克风已关闭": "System mic off",
  "系统麦克风：开": "System mic: on",
  "系统麦克风：关": "System mic: off",
  "遥控器语音已开启": "Remote voice on",
  "遥控器语音已关闭": "Remote voice off",
  "遥控器语音：开": "Remote voice: on",
  "遥控器语音：关": "Remote voice: off",
  "默认录音设备切到虚拟麦克风": "Default input switched to virtual mic",
  "默认录音设备已恢复": "Default input restored",
  "未选择脚本函数": "No script function selected",
  "焦点步骤暂未支持（需要 UIAutomation 支持）": "Focus step unsupported (needs UI Automation)",
  "使用本地模型": "Use local model",
  "使用输入法": "Use IME",
  "输入方式": "Input method",
  "本地模型直接输入文字，不再使用输入法。": "The local model types text directly, bypassing the IME.",
  "不使用任何切换动作，交给下面的语音输入快捷键完成。": "No switch action; leave it to the voice shortcut below.",
  "按下语音键、开始拾音之前，先把系统输入法切到这里选的那个。": "Switch to the IME chosen here before the voice key starts capturing.",
  "按下语音键、开始拾音之前，先切到上面选中的输入法。": "Switch to the IME selected above before the voice key starts capturing.",
  "按住语音键时会发送这组键：切输入法靠它，和下面的语音键互不影响。": "These keys are sent while the voice key is held; they switch the IME independently of the voice key below.",
  "语音键当前是「自定义事件」，本地模型只接管「默认行为」，所以现在不会生效。": "The voice key is set to custom, so the local model (which drives the default behavior) will not run.",
  "先选一组快捷键再测试。": "Pick a shortcut first, then test.",
  "没有检测到 VB-CABLE，语音送不进目标应用。": "VB-CABLE not found; voice audio cannot reach the target app.",
  "没找到卸载项，已打开「应用和功能」，在里面搜索 VB-CABLE 即可。": "Uninstall entry not found; opened Apps & features — search for VB-CABLE.",
  "读不到当前默认录音设备": "Cannot read the current default input device",
  "已安装 · 当前不可用": "Installed · currently unavailable",
  "删除已下载的识别模型？需要时会重新下载（约 240MB）。": "Delete the downloaded model? It will be re-downloaded (~240 MB) when needed.",
  "脚本名不能为空": "Script name cannot be empty",
  "未保存的修改也会一起丢掉。": "Unsaved changes will be lost too.",
  "运行超时（60 秒）": "Timed out (60s)",
  "找不到可调试的页面 target": "No debuggable page target found",
  "CDP 调用失败": "CDP call failed",
  "CDP WebSocket 连接失败": "CDP WebSocket connection failed",
  "读取语音服务状态失败": "Failed to read voice service status",
  // 图标选择器与主题名
  "海盐": "Sea salt",
  "墨玉": "Ink jade",
  "雪松": "Cedar",
  "竹青": "Bamboo",
  "夜航": "Night flight",
  "午夜靛": "Midnight indigo",
  "暮樱": "Dusk sakura",
  "晚秋": "Late autumn",
  "赤铜": "Copper",
  "紫檀": "Rosewood",
  "蜜琥珀": "Amber",
  "苍松": "Pine",
  // 图标选择器标签
  "电源与设备": "Power & devices",
  "电源 power": "Power power",
  "休眠 moon": "Sleep moon",
  "亮度 sun": "Brightness sun",
  "灯光 lightbulb": "Light lightbulb",
  "电量 battery-medium": "Battery battery-medium",
  "风扇 fan": "Fan fan",
  "音量与声音": "Volume & sound",
  "音量减 volume-1": "Volume down volume-1",
  "音量加 volume-2": "Volume up volume-2",
  "静音 volume-x": "Mute volume-x",
  "麦克风 mic": "Mic mic",
  "麦克风关 mic-off": "Mic off mic-off",
  "播放 play": "Play play",
  "暂停 pause": "Pause pause",
  "停止 square": "Stop square",
  "录制 circle": "Record circle",
  "下一个 skip-forward": "Next skip-forward",
  "上一个 skip-back": "Previous skip-back",
  "快进 fast-forward": "Fast forward fast-forward",
  "快退 rewind": "Rewind rewind",
  "弹出 eject": "Eject eject",
  "字幕 subtitles": "Subtitles subtitles",
  "上 chevron-up": "Up chevron-up",
  "下 chevron-down": "Down chevron-down",
  "左 chevron-left": "Left chevron-left",
  "右 chevron-right": "Right chevron-right",
  "确定 check": "OK check",
  "取消 x": "Cancel x",
  "中间 circle-dot": "Center circle-dot",
  "返回箭头 corner-down-left": "Back arrow corner-down-left",
  "返回 undo-2": "Back undo-2",
  "主页 home": "Home home",
  "菜单 menu": "Menu menu",
  "刷新 rotate-ccw": "Refresh rotate-ccw",
  "退出 log-out": "Exit log-out",
  "设置 settings": "Settings settings",
  "搜索 search": "Search search",
  "信息 info": "Info info",
  "列表 list": "List list",
  "应用网格 grid-2x2": "App grid grid-2x2",
  "投屏 cast": "Cast cast",
  "无线 wifi": "Wireless wifi",
  "蓝牙 bluetooth": "Bluetooth bluetooth",
  "电视 tv": "TV tv",
  "键盘 keyboard": "Keyboard keyboard",
  "加 plus": "Plus plus",
  "减 minus": "Minus minus",
  "删除 trash-2": "Delete trash-2",
  "收藏 star": "Favorite star",
  "喜欢 heart": "Like heart",
  "时钟 clock": "Clock clock",
  "信号 signal": "Signal signal",
  "手柄 gamepad-2": "Gamepad gamepad-2",
  "数字 0": "Key 0",
  "数字 1": "Key 1",
  "数字 2": "Key 2",
  "数字 3": "Key 3",
  "数字 4": "Key 4",
  "数字 5": "Key 5",
  "数字 6": "Key 6",
  "数字 7": "Key 7",
  "数字 8": "Key 8",
  "数字 9": "Key 9",
  // 设备页 / 设备列表 / 动作编辑器 / 脚本页 / 模拟器 / 语音页
  "查看日志": "View log",
  "安装 ↗": "Install ↗",
  "设置、按键、应用方案、遥控器图片与热点、脚本打成一个压缩包": "Bundle settings, keys, app profiles, remote image, hotspots and scripts into one zip",
  "事件日志": "Event log",
  "按下遥控器后在这里看手势记录。": "Press the remote, then refresh to see gestures here.",
  "清空": "Clear",
  "还没有记录，按一下遥控器再来刷新。": "No records yet; press the remote and refresh.",
  "停止失败：": "Stop failed: ",
  "遥控器": "Remote",
  "这个应用没有单独设置这个键，下面显示的是继承自全局的配置。": "This app has no override for this key; showing the global binding.",
  "绑定按键": "Bind key",
  "这只键没有生成可编辑的行。请把这个提示告诉我。": "This key has no editable row. Please report this message.",
  "宏": "Macro",
  "先在左侧选择或添加一个自定义遥控器": "Select or add a custom remote on the left",
  "这个设备还没有遥控器图片": "This device has no remote image yet",
  "选择图片": "Choose image",
  "已删除该设备": "Device deleted",
  "+ 矩形": "+ Rect",
  "+ 圆形": "+ Circle",
  "+ 扇形环": "+ Arc",
  "选择自定义遥控器后可编辑热点": "Select a custom remote to edit hotspots",
  "语音用法": "Voice usage",
  "长按说话": "Hold to talk",
  "按一下开始/停止": "Tap to start/stop",
  "两者都支持": "Both",
  "坐标原点在图片左上角；超出画布的数值会自动收回。": "Origin is the image top-left; out-of-range values are clamped.",
  "图标": "Icon",
  "先在下面选择动作类型。": "Pick an action type below.",
  "加入": "Add",
  "自定义字符，如 ~ 或 §": "Custom char, e.g. ~ or §",
  "（未选择）": "(none)",
  "开启后可断点调试脚本（重启应用生效）": "Enable breakpoint debugging for scripts (restart to apply)",
  "参数：": "Argument: ",
  "(匿名)": "(anonymous)",
  "点按遥控器上的按键": "Tap a key on the remote",
  "点击按键即可执行映射": "Click a key to run its mapping",
  "正在检测 VB-CABLE…": "Checking VB-CABLE…",
  "检测中": "Checking",
  "输出路由": "Output routing",
  "正在检测播放设备…": "Checking playback devices…",
  "离线识别": "Offline recognition",
  "SenseVoice-Small（离线，约 240MB，不随程序打包）": "SenseVoice-Small (offline, ~240 MB, not bundled)",
  "安装": "Install",
  "本地转文字": "Local transcription",
  "松开语音键后本地识别，直接输入到前台窗口，不经过输入法": "Recognize locally after you release the voice key and type into the focused window, bypassing the IME",
  "（本会话不可见）": "(not visible in this session)",
  "默认设备": "Default device",
  "本机没有 CABLE Output（VB-CABLE 未安装），无法设为虚拟麦克风。": "CABLE Output not found (VB-CABLE not installed); cannot use it as the virtual mic.",
  "尚未安装本地模型。请到「语音」页安装离线识别模型后，再在这里开启“使用本地模型”。": "Local model not installed. Install the offline model on the Voice page first.",
  "快捷键：按下语音键时发送这组键，靠输入法自己的热键切换，适合不想指定具体输入法的情况。": "Shortcut: send these keys with the voice key and let the IME switch via its own hotkey.",
  "关机 power-off": "Power off power-off",
  "中": "ZH",
  "名称": "Name",
  "键名": "Key name",
  "圆角": "Radius",
  "起始角度": "Start angle",
  "结束角度": "End angle",
  "还没有遥控器，点左下角「+ 添加遥控器」": "No remotes yet — click “+ Add remote” at the bottom left",
  "选择设备后可编辑热点和录制信号。": "Select a device to edit hotspots and record signals.",
  "ATVV 语音键事件": "ATVV voice key event",
  "再次点击停止录制": "Click again to stop recording",
  "开始录制信号": "Start recording signal",
  "这次按下录到了多个信号，选一个作为这个按钮的信号：": "This press produced several signals — pick one for this button:",
  "正在准备虚拟声卡…": "Preparing the virtual audio cable…",
  "虚拟声卡播放流不可用": "The virtual audio playback stream is unavailable",
  "已请求听写，等待遥控器音频": "Dictation requested; waiting for remote audio",
  "已结束听写请求": "Dictation request ended",
  "ATVV 已就绪；等待语音键过滤组件确认所选遥控器": "ATVV ready; waiting for the voice-key filter to confirm the selected remote",
  "已确认所选遥控器的语音键过滤，可按住语音键": "Voice-key filter confirmed for the selected remote; you can hold the voice key",
  "语音键已松开，已结束听写请求": "Voice key released; dictation request ended",
  "这台遥控器与档案里的型号不符，已按 ATVV 触发": "This remote does not match the profile model; triggered via ATVV",
  "正在转发遥控器语音；输入法状态未确认": "Forwarding remote voice; IME state not confirmed",
  "持续听写中；再按一次语音键结束": "Dictation in progress; press the voice key again to stop",
  "ATVV 音频停止，已松开听写快捷键": "ATVV audio stopped; dictation shortcut released",
  "虚拟声卡播放中断": "Virtual audio playback interrupted",
  "语音会话超时，已释放快捷键": "Voice session timed out; shortcut released",
  "没有收到遥控器音频，已释放快捷键": "No audio received from the remote; shortcut released",
  "已断开": "Disconnected",
  "语音通道已断开": "Voice channel disconnected",
  "HID 设备已接管按键": "HID device took over key input",
  "读取已配对设备超时": "Timed out reading paired devices",
  "蓝牙无线电未能恢复": "Could not restore the Bluetooth radio",
  "没有找到蓝牙无线电": "No Bluetooth radio found",
  "正在连接遥控器…": "Connecting to the remote…",
  "连接超时：确认遥控器在附近且已配对": "Connection timed out: make sure the remote is nearby and paired",
  "GATT 已连接，等待 ATVV 能力响应…": "GATT connected; waiting for the ATVV capability response…",
  "无法确认所选设备的蓝牙地址": "Could not determine the Bluetooth address of the selected device",
  "ATVV 已就绪；该型号不需要按键过滤": "ATVV ready; this model does not need key filtering",
  "ATVV 已就绪；等待语音键过滤组件授权和设备确认": "ATVV ready; waiting for the voice-key filter authorization and device confirmation",
  "ATVV 已就绪；未启用遥控器语音键过滤": "ATVV ready; remote voice-key filtering is off",
  "ATVV 协商前遥控器已断开": "The remote disconnected before ATVV negotiation",
  "遥控器未回应 ATVV 能力协商": "The remote did not answer ATVV capability negotiation",
  "无效的 ATVV 能力响应": "Invalid ATVV capability response",
  "无效的 ATVV 旧版能力响应": "Invalid legacy ATVV capability response",
  "遥控器未协商出可用 ATVV 音频格式": "The remote did not negotiate a usable ATVV audio format",
  "语音通道未连接": "Voice channel not connected",
  "请先结束听写，再测试虚拟声卡": "End dictation before testing the virtual audio cable",
  "这台设备没有 ATVV 语音服务": "This device has no ATVV voice service",
  "缺少 ATVV 发送特征": "Missing ATVV send characteristic",
  "缺少 ATVV 音频特征": "Missing ATVV audio characteristic",
  "缺少 ATVV 控制特征": "Missing ATVV control characteristic",
  "读取 ATVV 服务失败": "Failed to read the ATVV service",
  "UIAutomation 初始化失败": "Failed to initialize UI Automation",
  "控件句柄已失效": "The control handle is no longer valid",
  "没有前台窗口": "No foreground window",
  "UIA 线程启动失败": "Failed to start the UIA thread",
  "UIA 线程不可用": "The UIA thread is unavailable",
  "UIA 调用未返回": "The UIA call did not return",
  "这是 VOXLINE 自己的窗口，不能读取它的控件，请换一个程序": "This is VOXLINE's own window; its controls cannot be read — pick another program",
  "该控件不支持展开/收起": "This control does not support expand/collapse",
  "控件句柄无效": "Invalid control handle",
  "没有指定导出函数": "No exported function specified",
  "find 需要一个控件名": "find needs a control name",
  "click 需要句柄或选择器": "click needs a handle or a selector",
  "脚本名无效": "Invalid script name",
  "应用名不能为空": "App name cannot be empty",
  "进程名不能为空": "Process name cannot be empty",
  "应用配置不存在": "App profile does not exist",
  "设备不存在": "Device does not exist",
  "重命名设备目录失败": "Failed to rename the device folder",
  "虚拟声卡不可用": "Virtual audio cable unavailable",
  "按了语音键什么都不发生": "Pressing the voice key does nothing",
  "正在安装，稍后再卸载": "Installing; try uninstalling later",
  "没有可用的录音设备": "No recording device available",
  "没有找到真实麦克风": "No physical microphone found",
  "本机没有 CABLE Output（VB-CABLE 未安装）": "CABLE Output not found (VB-CABLE is not installed)",
  "启动卸载程序失败": "Failed to start the uninstaller",
  "脚本不存在": "Script does not exist",
  "脚本已被停止": "Script was stopped",
  "没有要发送的按键": "No keys to send",
  "SendInput 失败": "SendInput failed",
  "没有可发送的键": "No keys to send",
  "读取 HidHide 发布信息失败（网络或代理问题）": "Failed to read HidHide release info (network or proxy problem)",
  "没有找到 x64 安装包": "No x64 installer found",
  "下载安装包失败": "Failed to download the installer",
  "缺少设备 id": "Missing device id",
  "设备缺少 id": "Device is missing an id",
  "设备 id 非法": "Invalid device id",
  "record 结构无效": "Invalid record structure",
  "bindings 结构无效": "Invalid bindings structure",
  "secondary_bindings 结构无效": "Invalid secondary_bindings structure",
  "secondary_bindings 条目结构无效": "Invalid secondary_bindings entry",
  "settings.json 结构无效": "Invalid settings.json structure",
  "图片文件不存在": "Image file does not exist",
  "只支持 PNG / JPG": "Only PNG / JPG are supported",
  "设备没有照片": "Device has no photo",
  "缺少设备的 VID/PID": "Device is missing VID/PID",
  "没有选中的 HID 设备": "No HID device selected",
  "设备没有配对": "Device is not paired",
  "未安装 HidHide": "HidHide is not installed",
  "缺少设备实例路径": "Missing device instance path",
  "设备实例路径里没有 VID/PID": "The device instance path has no VID/PID",
  "名称不能为空": "Name cannot be empty",
  "图片数据无效": "Invalid image data",
  "没有指定输入法": "No input method specified",
  "CLSID 解析失败": "Failed to parse CLSID",
  "Profile GUID 解析失败": "Failed to parse Profile GUID",
  "LANGID 解析失败": "Failed to parse LANGID",
  "系统拒绝了这次输入法切换": "The system refused the input method switch",
  "启动麦克风超时": "Microphone start timed out",
  "没有可用的默认麦克风": "No default microphone available",
  "未找到虚拟声卡播放端 CABLE Input，未启动听写": "CABLE Input playback endpoint not found; dictation not started",
  "切换默认录音设备超时": "Timed out switching the default recording device",
  "无效的控制端路径或设备地址": "Invalid controller path or device address",
  "还没有设备，无法保存应用映射": "No devices yet; app profiles cannot be saved",
  "设备 id 不能为空": "Device id cannot be empty",
};

const PREFIXES: [string, string][] = [
  ["组合（", "Combo ("],
  [" 步）", " steps)"],
  ["已配置 ", "Configured: "],
  ["本机麦克风 · ", "PC mic · "],
  ["遥控器麦克风 · ", "Remote mic · "],
  ["已连接 ", "Connected: "],
  ["连接失败：", "Connect failed: "],
  ["已保存 ", "Saved "],
  ["已删除 ", "Deleted "],
  ["关闭失败：", "Stop failed: "],
  ["检查失败：", "Check failed: "],
  ["备份失败：", "Backup failed: "],
  ["恢复失败：", "Restore failed: "],
  ["已备份到 ", "Backed up to "],
  ["已恢复 ", "Restored "],
  ["重命名为 ", "Renamed to "],
  ["重命名失败：", "Rename failed: "],
  ["删除失败：", "Delete failed: "],
  ["读取失败：", "Read failed: "],
  ["保存失败：", "Save failed: "],
  ["写入语音键失败：", "Voice key failed: "],
  ["已识别为语音键", "Detected as voice key"],
  ["超时没有收到可识别的按键", "Timed out"],
  ["没有收到信号，请再试一次", "No signal, try again"],
  ["ATVV 已连接；遥控器语音键过滤未启用（", "ATVV connected; remote voice-key filtering is off ("],
  ["ATVV 已连接；无法启动语音键过滤组件：", "ATVV connected; failed to start the voice-key filter: "],
  ["等待 ATVV 写入结果失败：", "Timed out waiting for the ATVV write: "],
  ["打开设备失败：", "Failed to open the device: "],
  ["读取 ATVV 服务失败：", "Failed to read the ATVV service: "],
  ["读取特征失败：", "Failed to read characteristic: "],
  ["订阅通知失败：", "Failed to subscribe to notifications: "],
  ["写入失败：", "Write failed: "],
  ["写入 ATVV", "Write ATVV"],
  ["读取前台窗口失败：", "Failed to read the foreground window: "],
  ["读取屏幕控件失败：", "Failed to read the screen element: "],
  ["读取窗口失败：", "Failed to read the window: "],
  ["控件没有可点击位置：", "The control has no clickable point: "],
  ["构造条件失败：", "Failed to build condition: "],
  ["枚举子控件失败：", "Failed to enumerate child controls: "],
  ["构造遍历器失败：", "Failed to build the walker: "],
  ["读取位置失败：", "Failed to read the position: "],
  ["展开失败：", "Expand failed: "],
  ["收起失败：", "Collapse failed: "],
  ["构造查找条件失败：", "Failed to build the search condition: "],
  ["查找控件失败：", "Failed to find the control: "],
  ["构造类型条件失败：", "Failed to build the type condition: "],
  ["组合查找条件失败：", "Failed to combine search conditions: "],
  ["点击失败：", "Click failed: "],
  ["控件不可操作：", "The control cannot be operated: "],
  ["聚焦失败：", "Focus failed: "],
  ["选择器无法解析：", "Cannot parse selector: "],
  ["脚本引擎启动失败：", "Script engine failed to start: "],
  ["脚本上下文失败：", "Script context failed: "],
  ["脚本执行失败：", "Script execution failed: "],
  ["脚本目录读取失败：", "Failed to read the scripts folder: "],
  ["没有脚本导出函数 ", "No script exports function "],
  ["写入开机自启失败：", "Failed to write autostart: "],
  ["取程序路径失败：", "Failed to get the program path: "],
  ["启动下载失败：", "Failed to start the download: "],
  ["下载失败：", "Download failed: "],
  ["启动安装程序失败：", "Failed to start the installer: "],
  ["图片解码失败：", "Failed to decode image: "],
  ["调用 curl 失败：", "Failed to run curl: "],
  ["不认识的按键：", "Unknown key: "],
  ["不支持的语音快捷键：", "Unsupported voice shortcut: "],
  ["语音快捷键有重复的键：", "Duplicate key in the voice shortcut: "],
  ["没有找到录音设备：", "Recording device not found: "],
  ["启动麦克风线程失败：", "Failed to start the microphone thread: "],
  ["找不到麦克风：", "Microphone not found: "],
  ["读取麦克风格式失败：", "Failed to read the microphone format: "],
  ["不支持的麦克风格式：", "Unsupported microphone format: "],
  ["打开麦克风失败：", "Failed to open the microphone: "],
  ["启动麦克风失败：", "Failed to start the microphone: "],
  ["读取虚拟声卡格式失败：", "Failed to read the virtual cable format: "],
  ["不支持的虚拟声卡格式：", "Unsupported virtual cable format: "],
  ["打开虚拟声卡播放流失败：", "Failed to open the virtual cable playback stream: "],
  ["启动虚拟声卡播放流失败：", "Failed to start the virtual cable playback stream: "],
  ["音频线程不可用：", "Audio thread unavailable: "],
  ["等待虚拟声卡失败：", "Waiting for the virtual cable failed: "],
  ["音频写入失败：", "Audio write failed: "],
  ["创建 PolicyConfig 失败：", "Failed to create PolicyConfig: "],
  ["启动失败：", "Launch failed: "],
];

/** 带变量的后端报错（{name} 之类）：用正则把句子骨架换成英文，变量原样保留。 */
const PATTERNS: [RegExp, string][] = [
  [/窗口里没有匹配「(.+?)」的控件/, "No control matching \"$1\" in the window"],
  [/^设备 (.+) 不存在$/, "Device $1 does not exist"],
  [/^脚本 (.+) 不存在$/, "Script $1 does not exist"],
  [/^脚本 (.+) 已存在$/, "Script $1 already exists"],
  [/^读取 (.+) 失败：(.+)$/, "Failed to read $1: $2"],
  [/^删除 (.+) 失败：(.+)$/, "Failed to delete $1: $2"],
  [/^下载不完整：(.+?)\/(.+)$/, "Incomplete download: $1/$2"],
  [/^下载失败（curl 退出码 (.+)）$/, "Download failed (curl exit code $1)"],
  [/^启动 Node 失败（没装 Node 或不在 PATH）：(.+)$/, "Failed to start Node (not installed or not in PATH): $1"],
  [/^未知的语音通道：(.+)$/, "Unknown voice channel: $1"],
  [/^缺少 (.+)$/, "Missing $1"],
];

const ATTRIBUTES = ["title", "placeholder", "aria-label"] as const;

/** 长词优先：先匹配「添加遥控器」，再考虑更短的词，避免被短的截断。 */
const SORTED_ENTRIES = Object.entries(CONTENT).sort(
  (a, b) => b[0].length - a[0].length,
);

/** 把一段已知文案按当前语言翻译（英文模式下查表，查不到原样返回）。 */
export function translateText(text: string): string {
  if (current !== "en")
    return text;
  const trimmed = text.trim();
  if (!trimmed)
    return text;
  // 一轮里可能先翻前缀、再翻剩下的尾巴（"已配置 2 个语音键"），所以循环几次。
  let working = trimmed;
  let changed = false;
  for (let pass = 0; pass < 4; pass += 1) {
    const keyed = working.startsWith("+ ") ? working.replace("+ ", "＋ ") : working;
    const exact = CONTENT[keyed];
    if (exact) {
      working = exact;
      changed = true;
      break;
    }
    let matched = false;
    // 「组合（6 步）」先被翻成「Combo (6 步）」，尾巴在这里收掉。
    if (working.includes(" 步）")) {
      working = working.replace(" 步）", " steps)");
      changed = true;
      matched = true;
    }
    if (matched)
      continue;
    // 带变量的提示（"已连接 微信"）：翻前缀，名字保持原样。
    for (const [prefix, replacement] of PREFIXES) {
      if (working.startsWith(prefix)) {
        working = working.replace(prefix, replacement);
        changed = true;
        matched = true;
        break;
      }
    }
    if (matched)
      continue;
    // 带变量的后端报错（"窗口里没有匹配「开始」的控件"）。
    for (const [pattern, replacement] of PATTERNS) {
      if (!pattern.test(working))
        continue;
      working = working.replace(pattern, replacement);
      changed = true;
      matched = true;
      break;
    }
    if (matched)
      continue;
    // 组合标签（"+ 添加遥控器"）：整串占比够高才换，避免改到设备名。
    for (const [key, value] of SORTED_ENTRIES) {
      if (key.length < 2 || !working.includes(key))
        continue;
      const chinese = (working.match(/[一-龥]/g) ?? []).length;
      const keyChinese = (key.match(/[一-龥]/g) ?? []).length;
      // 关键词覆盖了剩下的中文就替换（"Configured: 2 个语音键" 里的尾巴）。
      if (keyChinese === 0 || keyChinese / Math.max(chinese, 1) < 0.75)
        continue;
      working = working.replace(key, value);
      changed = true;
      matched = true;
      break;
    }
    if (!matched)
      break;
  }
  return changed ? working : text;
}

/** 英文模式下把页面里的中文文案就地换成英文；中文模式什么都不做。 */
export function localize(root: ParentNode): void {
  if (current !== "en")
    return;
  const visit = (node: Node): void => {
    if (node.nodeType === Node.TEXT_NODE) {
      const raw = node.nodeValue ?? "";
      const text = raw.trim();
      if (!text)
        return;
      const working = translateText(text);
      if (working !== text)
        node.nodeValue = raw.replace(text, working);
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE)
      return;
    const element = node as HTMLElement;
    // 编辑器、输入框里的内容属于用户数据，不翻译。
    if (element.classList.contains("monaco-editor") || element.tagName === "TEXTAREA")
      return;
    // 打了 data-raw 的节点是用户自己录入的文本（按键名、设备名等），原样显示。
    if (element.hasAttribute?.("data-raw") || element.closest?.("[data-raw]"))
      return;
    for (const name of ATTRIBUTES) {
      const value = element.getAttribute(name);
      if (!value)
        continue;
      const trimmed = value.trim();
      const translated = CONTENT[trimmed];
      if (translated)
        element.setAttribute(name, translated);
    }
    for (const child of Array.from(element.childNodes))
      visit(child);
  };
  for (const child of Array.from((root as Node).childNodes ?? []))
    visit(child);
}

/** 页面挂载后调用：英文模式下持续翻译后插入的节点。 */
export function watchLocalize(root: HTMLElement): () => void {
  localize(root);
  if (current !== "en")
    return () => undefined;
  const observer = new MutationObserver(() => {
    // 页面里的节点是分批插入的，整页重翻一次最稳（页面规模很小）。
    localize(root);
  });
  observer.observe(root, { childList: true, subtree: true });
  return () => observer.disconnect();
}
