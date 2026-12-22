import { buildRows, type KeyRow } from "./data";
import { loadRowsFromConfig } from "./bindings";
import { mountButtons } from "./pages/buttons";
import { mountDevice } from "./pages/device";
import { mountVoice } from "./pages/voice";
import { mountScripts } from "./pages/scripts";
import { mountSimulatorWindow } from "./pages/simulator";
import { mountDevices } from "./pages/devices";
import { mountImeDialog } from "./pages/ime-dialog";
import { refreshStandby } from "./lib/voice-service";
import { L, lang, setLang, syncInstallerLanguage, t, watchLocalize } from "./i18n";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { executeAction, type RawAction } from "./lib/executor";
import { listen } from "@tauri-apps/api/event";

// 遥控器语音键在 Windows 键盘页里是 F5：漏到本应用窗口时别让页面刷新（会丢选中状态）。
window.addEventListener(
  "keydown",
  (event) => {
    if (event.key === "F5" || (event.ctrlKey && event.key.toLowerCase() === "r")) {
      event.preventDefault();
      event.stopPropagation();
    }
  },
  true,
);

interface NavIcon {
  viewBox: string;
  body: string;
  /** 实心图标（用 fill 绘制）而不是描边。 */
  filled?: boolean;
}

const ICONS: Record<string, NavIcon> = {
  device: {
    viewBox: "0 0 1024 1024",
    filled: true,
    body:
      '<path d="M668.672 355.328h-305.664c-23.552 0-43.008-19.456-43.008-43.008v-123.904c0-23.552 19.456-43.008 43.008-43.008h305.664c23.552 0 43.008 19.456 43.008 43.008v123.904c0 23.552-19.456 43.008-43.008 43.008z m-302.592-46.08H665.6v-117.76h-299.52v117.76z"/><path d="M518.656 649.728c-48.64 0-88.576-39.424-88.576-88.576 0-48.64 39.424-88.576 88.576-88.576 48.64 0 88.576 39.424 88.576 88.576-0.512 49.152-39.936 88.576-88.576 88.576z m0-130.56c-23.552 0-42.496 18.944-42.496 42.496 0 23.552 18.944 42.496 42.496 42.496 23.552 0 42.496-18.944 42.496-42.496 0-23.552-19.456-42.496-42.496-42.496z"/><path d="M518.656 900.608c-48.64 0-88.576-39.424-88.576-88.576 0-49.152 39.424-88.576 88.576-88.576 48.64 0 88.576 39.424 88.576 88.576 0 49.152-39.936 88.576-88.576 88.576z m0-130.56c-23.552 0-42.496 18.944-42.496 42.496s18.944 42.496 42.496 42.496c23.552 0 42.496-18.944 42.496-42.496s-19.456-42.496-42.496-42.496z"/><path d="M685.056 991.232h-337.408c-76.8 0-139.264-62.464-139.264-139.264V162.816c0-76.8 62.464-139.264 139.264-139.264h337.408c76.8 0 139.264 62.464 139.264 139.264v689.152c0 76.8-62.464 139.264-139.264 139.264z m-337.408-921.6c-51.2 0-93.184 41.984-93.184 93.184v689.152c0 51.2 41.984 93.184 93.184 93.184h337.408c51.2 0 93.184-41.984 93.184-93.184V162.816c0-51.2-41.984-93.184-93.184-93.184h-337.408z"/>',
  },
  keys: {
    viewBox: "0 0 20 20",
    body: '<rect x="2.5" y="5" width="15" height="10" rx="2.5"/><path d="M6 8.5h.01M10 8.5h.01M14 8.5h.01M6.5 12h7"/>',
  },
  mic: {
    viewBox: "0 0 20 20",
    body: '<rect x="7.5" y="2.5" width="5" height="9" rx="2.5"/><path d="M4.75 9.5a5.25 5.25 0 0 0 10.5 0M10 14.75v2.75"/>',
  },
  code: {
    viewBox: "0 0 20 20",
    body: '<path d="M7 6l-3.5 4 3.5 4M13 6l3.5 4-3.5 4"/>',
  },
  simulator: {
    viewBox: "0 0 20 20",
    body: '<rect x="6.5" y="2.5" width="7" height="15" rx="3.5"/><circle cx="10" cy="6.5" r="1.2"/><path d="M10 13.5h.01"/>',
  },
  deviceList: {
    viewBox: "0 0 20 20",
    body: '<rect x="7" y="2.5" width="6" height="15" rx="2"/><path d="M9.2 6.2h1.6M9.2 10h1.6M2.5 6h2M2.5 10h2M2.5 14h2"/>',
  },
};


interface PageDef {
  id: string;
  label: string;
  title: string;
  subtitle: string;
  icon: keyof typeof ICONS;
  mount: (host: HTMLElement, rows: KeyRow[]) => void | (() => void);
}

// 与设计稿一致的品牌图标：深色圆角底 + 橙色声波 + 白色箭头。
const BRAND_ICON_DARK = `<svg viewBox="0 0 512 512" aria-hidden="true">
<defs><linearGradient id="vxBgDark" x1="0" y1="0" x2="1" y2="1">
<stop offset="0" stop-color="#242833"/><stop offset="0.55" stop-color="#171A21"/><stop offset="1" stop-color="#0B0D11"/>
</linearGradient></defs>
<rect width="512" height="512" rx="118" fill="url(#vxBgDark)"/>
<path d="M172 168 A 108 108 0 0 0 172 344" fill="none" stroke="#FF6B3D" stroke-width="30" stroke-linecap="round"/>
<path d="M110 116 A 184 184 0 0 0 110 396" fill="none" stroke="#FF6B3D" stroke-width="25" stroke-linecap="round" opacity="0.38"/>
<path d="M258 170 L352 256 L258 342" fill="none" stroke="#F6F1E8" stroke-width="44" stroke-linecap="round" stroke-linejoin="round"/>
<circle cx="380" cy="342" r="15" fill="#FF6B3D"/></svg>`;

// 浅色版：米色底、朱砂声波、深色箭头（对应设计稿 ic1-light）
const BRAND_ICON_LIGHT = `<svg viewBox="0 0 512 512" aria-hidden="true">
<rect width="512" height="512" rx="118" fill="#F1ECE4"/>
<path d="M172 168 A 108 108 0 0 0 172 344" fill="none" stroke="#DD5227" stroke-width="30" stroke-linecap="round"/>
<path d="M110 116 A 184 184 0 0 0 110 396" fill="none" stroke="#DD5227" stroke-width="25" stroke-linecap="round" opacity="0.35"/>
<path d="M258 170 L352 256 L258 342" fill="none" stroke="#191B20" stroke-width="44" stroke-linecap="round" stroke-linejoin="round"/>
<circle cx="380" cy="342" r="15" fill="#DD5227"/></svg>`;

const PAGES: PageDef[] = [
  {
    id: "device",
    icon: "device",
    label: "nav.device",
    title: "page.device.title",
    subtitle: "page.device.subtitle",
    mount: (host) => mountDevice(host),
  },
  {
    id: "keys",
    icon: "keys",
    label: "nav.keys",
    title: "page.keys.title",
    subtitle: "page.keys.subtitle",
    mount: (host, rows) => mountButtons(host, rows),
  },
  {
    id: "voice",
    icon: "mic",
    label: "nav.voice",
    title: "page.voice.title",
    subtitle: "page.voice.subtitle",
    mount: (host) => mountVoice(host),
  },
  {
    id: "scripts",
    icon: "code",
    label: "nav.scripts",
    title: "page.scripts.title",
    subtitle: "page.scripts.subtitle",
    mount: (host) => mountScripts(host),
  },
  {
    id: "devices",
    icon: "deviceList",
    label: "nav.devices",
    title: "page.devices.title",
    subtitle: "page.devices.subtitle",
    mount: (host) => mountDevices(host),
  },
];

// 模拟器暂时隐藏：页面与独立窗口的代码保留，入口先不给。
const SIMULATOR_ENABLED = false;

const app = document.querySelector<HTMLDivElement>("#app")!;
// 外壳重绘（切换语言）会替换整个 DOM：这几项要用 let 保存，在 renderShell 里重新绑定。
let pageHost!: HTMLDivElement;
let titleEl!: HTMLHeadingElement;
let subtitleEl!: HTMLParagraphElement;
const pageSlots = new Map<string, { host: HTMLElement; dispose?: () => void }>();

// 遥控器按键触发的脚本/宏由前端执行（按键类动作在 Rust 侧直接完成）。
// 调试钩子：控制台/CDP 里可以直接跑一条动作，便于复现卡顿。
(window as unknown as Record<string, unknown>).__voxlineRunAction = (action: RawAction) =>
  executeAction(action, { onOutput: (line: string) => console.log(`[voxline] ${line}`) });

// 动作按队列串行执行：语音键的「按下」和「弹起」如果并发，
// 后一个点击可能先落地，导致程小帮开了录音却停不下来。
let actionQueue: Promise<void> = Promise.resolve();
void listen<{ key: string; action: RawAction }>("kd-run-action", ({ payload }) => {
  actionQueue = actionQueue
    .then(() =>
      executeAction(payload.action, {
        onOutput: (line: string) => console.log(`[voxline] ${payload.key}: ${line}`),
      }),
    )
    .then(() => undefined)
    .catch((error) => console.error("执行动作失败", error));
});

// 独立模拟器窗口：?sim=1 时整窗只显示遥控器。
if (new URLSearchParams(location.search).has("sim")) {
  mountSimulatorWindow(app);
} else {
  await syncInstallerLanguage();
  renderShell();
}

function renderShell(): void {
  app.innerHTML = `
  <div class="shell">
    <nav class="nav" id="nav">
      <div class="nav-brand">
        <span class="tb-icon" aria-hidden="true">
          <span class="tb-icon-dark">${BRAND_ICON_DARK}</span>
          <span class="tb-icon-light">${BRAND_ICON_LIGHT}</span>
        </span>
      </div>
      <span class="nav-indicator" id="nav-indicator"></span>
      ${PAGES.map(
        (page) =>
          `<button class="nav-item${page.id === "device" ? " active" : ""}" data-nav="${page.id}">
             ${(() => {
               const icon = ICONS[page.icon];
               if (!icon)
                 return "";
               return `<svg viewBox="${icon.viewBox}"${icon.filled ? ' class="filled"' : ""}>${icon.body}</svg>`;
             })()}
             <span>${t(page.label)}</span>
           </button>`,
      ).join("")}
      <div class="nav-foot">
        <div class="tp" id="tp">
          <button class="tool" id="theme-toggle" title="${t("common.theme")}">
            <svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="4.2"/><path d="M12 2.6v2.4M12 19v2.4M4.6 4.6l1.7 1.7M17.7 17.7l1.7 1.7M2.6 12H5M19 12h2.4M4.6 19.4l1.7-1.7M17.7 6.3l1.7-1.7"/></svg>
          </button>
          <div class="tp-panel" id="tp-panel" hidden>
            <div class="tp-head">
              <span>主题</span>
              <button class="tp-close" id="tp-close" aria-label="关闭">×</button>
            </div>
            <div class="tp-scroll" id="tp-list"></div>
          </div>
        </div>
        <button class="tool lang" id="lang-toggle" title="${t("common.language")}">
          ${lang() === "zh" ? "中" : "EN"}
        </button>
        <span class="nav-version" id="app-version">v0.1.0</span>
      </div>
    </nav>
    <div class="main">
      <div class="titlebar">
        <span class="tb-name">VOXLINE</span>
        <div class="tb-controls">
          <button class="wbtn" id="win-min" title="最小化"><svg viewBox="0 0 12 12"><path d="M2 6h8"/></svg></button>
          <button class="wbtn x" id="win-close" title="关闭"><svg viewBox="0 0 12 12"><path d="M2.5 2.5l7 7M9.5 2.5l-7 7"/></svg></button>
        </div>
      </div>
      <div class="header">
        <div class="header-text">
          <div class="header-row">
            <h1 id="page-title"></h1>
            <div class="header-inline" id="header-inline"></div>
          </div>
          <p id="page-subtitle"></p>
        </div>
        <div class="header-actions" id="header-actions"></div>
      </div>
      <div class="page" id="page"></div>
    </div>
  </div>`;
  bindShellRefs();
  afterShell();
}

// 新外壳落地后重新拿引用；已挂载过的页面 host 重新塞回新的 #page，保留状态。
function bindShellRefs(): void {
  pageHost = document.querySelector<HTMLDivElement>("#page")!;
  titleEl = document.querySelector<HTMLHeadingElement>("#page-title")!;
  subtitleEl = document.querySelector<HTMLParagraphElement>("#page-subtitle")!;
  for (const entry of pageSlots.values())
    pageHost.appendChild(entry.host);
}

function afterShell(): void {
  // 主题：12 套配色（浅 6 + 深 6），点左下角图标弹出菜单选择。
  const THEME_KEY = "yuling.theme";
  interface ThemeEntry { id: string; name: string; en: string; mode: "light" | "dark" }
  const THEMES: ThemeEntry[] = [
    { id: "amber", name: "蜜琥珀", en: "Amberglow", mode: "light" },
    { id: "green", name: "竹青", en: "Bamboo", mode: "light" },
    { id: "rose", name: "暮樱", en: "Duskrose", mode: "light" },
    { id: "autumn", name: "晚秋", en: "Harvest", mode: "light" },
    { id: "cedar", name: "雪松", en: "Cedar", mode: "light" },
    { id: "salt", name: "海盐", en: "Seasalt", mode: "light" },
    { id: "indigo", name: "午夜靛", en: "Midnight", mode: "dark" },
    { id: "copper", name: "赤铜", en: "Copper", mode: "dark" },
    { id: "jade", name: "墨玉", en: "Darkjade", mode: "dark" },
    { id: "night", name: "夜航", en: "Nightflight", mode: "dark" },
    { id: "rosewood", name: "紫檀", en: "Rosewood", mode: "dark" },
    { id: "pine", name: "苍松", en: "Evergreen", mode: "dark" },
  ];
  // 每套主题的图标（取自设计稿）
  const THEME_ICONS: Record<string, string> = {
    amber: '<path d="M8 2h8l5 10-5 10H8L3 12z"/><circle cx="12" cy="12" r="2.5"/>',
    green: '<path d="M12 3v18M12 8c-3 0-5-2-5-5M12 13c3 0 5-2 5-5M12 17c-2 0-3.5-1.5-3.5-3.5"/>',
    rose: '<circle cx="12" cy="12" r="2"/><path d="M12 8V4M15 10l3-2.5M15 14l3 2.5M9 14l-3 2.5M9 10l-3-2.5"/>',
    autumn: '<path d="M12 21V4M12 8L8.5 4.5M12 8l3.5-3.5M12 13L8.5 9.5M12 13l3.5-3.5M12 18l-3.5-3.5M12 18l3.5-3.5"/>',
    cedar: '<path d="M12 2L7 11h10zM12 9L5 17h14zM12 17v4"/>',
    salt: '<path d="M2 10c3-3 5-3 8 0s5 3 8 0M2 17c3-3 5-3 8 0s5 3 8 0"/>',
    indigo: '<path d="M21 12.8A8.5 8.5 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/>',
    copper: '<path d="M12 2c-1 4-5 5-5 10a5 5 0 0 0 10 0c0-5-4-6-5-10z"/>',
    jade: '<path d="M6 8l6-5 6 5-6 13z"/><path d="M6 8h12"/>',
    night: '<path d="M22 2L2 10l8 4 4 8z"/><path d="M22 2L10 14"/>',
    rosewood: '<path d="M5 19C5 9 9 5 19 5c0 10-4 14-14 14z"/><path d="M5 19L19 5"/>',
    pine: '<path d="M2 18L9 7l3.5 5.5L16 7l6 11z"/><path d="M9 7l3-5 3 5"/>',
  };

  const themeById = (id: string): ThemeEntry =>
    THEMES.find((entry) => entry.id === id) ?? THEMES[0];
  const themeLabel = (entry: ThemeEntry): string =>
    lang() === "en" ? entry.en : entry.name;
  // 兼容旧值：system / light / dark
  const normaliseTheme = (value: string): string => {
    if (value === "light") return "amber";
    if (value === "dark") return "indigo";
    if (value === "system") {
      const dark = window.matchMedia?.("(prefers-color-scheme: dark)").matches;
      return dark ? "indigo" : "amber";
    }
    return themeById(value).id;
  };
  const applyTheme = (id: string): void => {
    const entry = themeById(normaliseTheme(id));
    document.documentElement.dataset.theme = entry.id;
    document.documentElement.dataset.mode = entry.mode;
    const button = document.querySelector<HTMLElement>("#theme-toggle");
    if (button) {
      button.title = `${t("common.theme")} · ${themeLabel(entry)}`;
      // 按钮上直接显示当前主题的图标
      button.innerHTML = `<svg viewBox="0 0 24 24" class="theme-glyph">${THEME_ICONS[entry.id] ?? ""}</svg>`;
    }
  };
  let theme = "amber";
  try {
    theme = localStorage.getItem(THEME_KEY) ?? "amber";
  } catch {
    theme = "amber";
  }
  theme = normaliseTheme(theme);
  applyTheme(theme);

  const tp = document.querySelector<HTMLElement>("#tp");
  const tpPanel = document.querySelector<HTMLElement>("#tp-panel");
  const tpList = document.querySelector<HTMLElement>("#tp-list");

  const renderThemeMenu = (): void => {
    if (!tpList)
      return;
    const group = (mode: "light" | "dark", label: string): string => `
      <div class="tp-section">${label}</div>
      ${THEMES.filter((entry) => entry.mode === mode)
        .map(
          (entry) => `
            <button class="tp-card${entry.id === theme ? " on" : ""}" data-theme-id="${entry.id}">
              <span class="tp-row">
                <span class="tp-icon">
                  <svg viewBox="0 0 24 24">${THEME_ICONS[entry.id] ?? ""}</svg>
                </span>
                <span class="tp-zh">${themeLabel(entry)}</span>
              </span>
              <span class="tp-en">${entry.en.toUpperCase()}</span>
            </button>`,
        )
        .join("")}`;
    tpList.innerHTML = group("light", "LIGHT") + group("dark", "DARK");
    for (const card of tpList.querySelectorAll<HTMLButtonElement>("[data-theme-id]")) {
      card.addEventListener("click", () => {
        theme = card.dataset.themeId ?? theme;
        try {
          localStorage.setItem(THEME_KEY, theme);
        } catch {
          // 存不下也能切换。
        }
        applyTheme(theme);
        renderThemeMenu();
        closeThemeMenu();
      });
    }
  };

  const openThemeMenu = (): void => {
    tp?.classList.add("open");
    if (tpPanel)
      tpPanel.hidden = false;
  };
  const closeThemeMenu = (): void => {
    tp?.classList.remove("open");
    if (tpPanel)
      tpPanel.hidden = true;
  };

  renderThemeMenu();
  document.querySelector("#theme-toggle")?.addEventListener("click", (event) => {
    event.stopPropagation();
    if (tpPanel?.hidden)
      openThemeMenu();
    else
      closeThemeMenu();
  });
  document.querySelector("#tp-close")?.addEventListener("click", () => closeThemeMenu());
  document.addEventListener("click", (event) => {
    if (!tpPanel || tpPanel.hidden)
      return;
    if (!(event.target as HTMLElement).closest("#tp"))
      closeThemeMenu();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape")
      closeThemeMenu();
  });

  // 开关首屏按真实值渲染，不播动画；用户第一次按下去之后才开启过渡。
  document.addEventListener(
    "pointerdown",
    (event) => {
      const target = event.target;
      if (target instanceof Element) target.closest(".switch")?.classList.add("animated");
    },
    true,
  );

  // 待命（连接、退避重试、按醒抢连）由 Rust 侧按设置启动；窗口只同步状态用于显示。
  void refreshStandby();

  mountImeDialog(document.body);

  // 版本号写进侧栏底部。
  void getVersion()
    .then((version) => {
      const el = document.querySelector("#app-version");
      if (el) el.textContent = `v${version}`;
    })
    .catch(() => undefined);

  const appWindow = getCurrentWindow();
  // 拖动：挂在 document 的捕获阶段，按「鼠标在窗口顶部 57px 内」判断。
  // 之前只绑在 .titlebar 上，只要有任何元素盖住标题栏（页面内容、浮层）就点不到，
  // 表现为"按标题栏拖不动"。
  // 正常情况下标题栏的拖动由 Rust 在 WebView 子窗口的按下钩子里当场接管（见
  // windows_app.rs 的 webview_titlebar_wndproc），这里是钩子没挂上时的兜底。
  // 不用 Tauri 的 startDragging()：它走系统的移动循环，主线程忙的时候会把主线程卡死，
  // tao 的 dragging 标志也会永久卡住。标题栏不再挂 data-tauri-drag-region，
  // 免得 Tauri 注入的拖动脚本和这里重复发起。
  document.addEventListener(
    "mousedown",
    (event) => {
      if (event.button !== 0) return;
      if (event.clientY > 57) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("button, select, input, textarea, .tb-tools, .tb-controls")) return;
      // 别让按下标题栏时选中文字。
      event.preventDefault();
      void invoke("kd_start_drag").catch(() => undefined);
    },
    true,
  );
  document.querySelector("#win-min")?.addEventListener("click", () => void appWindow.minimize());
  document.querySelector("#win-close")?.addEventListener("click", () => void appWindow.close());
  document.querySelector("#lang-toggle")?.addEventListener("click", () => {
    setLang(lang() === "zh" ? "en" : "zh");
    // 英文模式是把 DOM 文本就地翻成英文的，切回中文没法逐节点还原；
    // 丢弃页面缓存，让 show() 在当前语言下重新挂载所有页面。
    for (const entry of pageSlots.values()) {
      try {
        entry.dispose?.();
      } catch {
        // 释放失败不阻塞重挂
      }
      entry.host.remove();
    }
    pageSlots.clear();
    const keep = currentId;
    renderShell();
    show(keep);
  });

  // 调试钩子：CDP/控制台里可以直接调用后端命令。
  void import("@tauri-apps/api/core").then(({ invoke }) => {
    (window as unknown as Record<string, unknown>).__voxline = { invoke };
  });


let rows: KeyRow[] = buildRows();
/** 上次停留的页面：WebView 意外重载后回到原处，不要掉回设备页。 */
const PAGE_KEY = "voxline.page";
const BOOT_KEY = "voxline.bootAt";
function rememberedPage(): string {
  try {
    const saved = localStorage.getItem(PAGE_KEY);
    if (saved && PAGES.some((entry) => entry.id === saved)) return saved;
  } catch {
    // 读不到就用默认页。
  }
  return "device";
}
let currentId = rememberedPage();
let stopLocalize: void | (() => void);

function show(id: string): void {
  const page = PAGES.find((entry) => entry.id === id) ?? PAGES[0];
  currentId = page.id;
  try {
    localStorage.setItem(PAGE_KEY, page.id);
  } catch {
    // 存不进去不影响使用。
  }
  // 页面动作槽随页面切换清空，由页面自己往里放控件。
  const actions = document.querySelector<HTMLElement>("#header-actions");
  if (actions) actions.innerHTML = "";
  const inline = document.querySelector<HTMLElement>("#header-inline");
  if (inline) inline.innerHTML = "";
  titleEl.textContent = t(page.title);
  subtitleEl.textContent = t(page.subtitle);
  // 页头槽位刚被清空：通知页面把它的页头控件（比如脚本页的探针）重新挂上。
  window.dispatchEvent(new CustomEvent("voxline:page-shown", { detail: page.id }));
  // 设备页直接展示设备卡片，不需要页头标题。
  const headerText = document.querySelector<HTMLElement>(".header-text");
  if (headerText) headerText.hidden = page.id === "device";
  let activeItem: HTMLElement | null = null;
  for (const item of document.querySelectorAll<HTMLElement>("[data-nav]")) {
    const active = item.dataset.nav === page.id;
    item.classList.toggle("active", active);
    if (active)
      activeItem = item;
  }
  moveNavIndicator(activeItem);

  // 每个页面只挂载一次，之后只切换显示：切回时保留切出时的全部状态
  // （编辑面板、滚动位置、选中项），不再每次重新初始化。
  let slot = pageSlots.get(page.id);
  if (!slot) {
    const host = document.createElement("div");
    host.className = `page page-page${page.id === "keys" ? " buttons-page" : ""}`;
    host.dataset.pageId = page.id;
    pageHost.appendChild(host);
    const dispose = page.mount(host, rows) ?? (() => undefined);
    const created = { host, dispose };
    pageSlots.set(page.id, created);
    slot = created;
  }
  for (const [id, entry] of pageSlots)
    entry.host.hidden = id !== page.id;
  pageHost.classList.toggle("buttons-page", page.id === "keys");
  // 英文模式下翻译整页（页面是异步渲染的，标题栏、气泡和 body 上的对话框也要翻）。
  stopLocalize?.();
  stopLocalize = watchLocalize(document.body);
}

function moveNavIndicator(item: HTMLElement | null): void {
  const indicator = document.querySelector<HTMLElement>("#nav-indicator");
  if (!indicator || !item)
    return;
  const top = item.offsetTop + item.offsetHeight / 2 - indicator.offsetHeight / 2;
  indicator.style.transform = `translateY(${top}px)`;
  indicator.classList.add("visible");
}

for (const item of document.querySelectorAll<HTMLElement>("[data-nav]")) {
  item.addEventListener("click", () => {
    const id = item.dataset.nav ?? "device";
    if (id === "simulator" && SIMULATOR_ENABLED) {
      // 模拟器是独立窗口，不开新页面。
      void import("@tauri-apps/api/core")
        .then(({ invoke }) => invoke("kd_open_simulator"))
        .catch((error) => {
          console.error("[voxline] 打开模拟器失败", error);
          document.title = L(`模拟器打开失败：${String(error)}`, `Failed to open simulator: ${String(error)}`);
        });
      return;
    }
    show(id);
  });
}

window.addEventListener("voxline:navigate", (event) => {
  const id = (event as CustomEvent<string>).detail;
  if (id)
    show(id);
});

show(currentId);

// 首屏渲染完成后告诉后端：托盘图标可以从加载动效换回正常图标。
// 窗口隐藏在托盘时不走 requestAnimationFrame（隐藏窗口的 rAF 会被节流），直接通知。
const signalAppReady = (): void => {
  void invoke("kd_app_ready").catch(() => undefined);
};
if (document.readyState === "complete")
  signalAppReady();
else
  window.addEventListener("load", () => signalAppReady(), { once: true });

// 一律拦掉 WebView2 的右键菜单：自绘界面用不到它，录制按键时更碍事。
// 需要审查元素请用 F12 / Ctrl+Shift+I（下面已处理）。
window.addEventListener("contextmenu", (event) => {
  event.preventDefault();
});

// F12 / Ctrl+Shift+I 打开开发者工具。
window.addEventListener("keydown", (event) => {
  const isF12 = event.key === "F12";
  const isInspect =
    event.ctrlKey && event.shiftKey && event.key.toLowerCase() === "i";
  if (!isF12 && !isInspect) return;
  event.preventDefault();
  void invoke("plugin:webview|internal_toggle_devtools").catch(() => undefined);
});

// 短时间内再次启动 = WebView 重载（不是用户重开）：记一笔，便于追根因。
void (async () => {
  try {
    const last = Number(localStorage.getItem(BOOT_KEY) ?? 0);
    const now = Date.now();
    if (last > 0 && now - last < 120000) {
      await import("@tauri-apps/api/core").then(({ invoke }) =>
        invoke("kd_trace", {
          event: "webview_reload",
          data: { delta_ms: now - last, page: currentId },
        }).catch(() => undefined),
      );
    }
    localStorage.setItem(BOOT_KEY, String(now));
  } catch {
    // 统计失败不影响启动。
  }
})();

// 优先用本机扩展版的真实配置；浏览器里预览时保留样例数据。
void loadRowsFromConfig().then((loaded) => {
  if (!loaded)
    return;
  rows = loaded;
  if (currentId === "keys")
    show("keys");
});
}
