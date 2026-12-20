import { invoke } from "@tauri-apps/api/core";
import { type Gesture, type Hotspot, type KeyId, type KeyRow } from "../data";
import { actionText } from "../bindings";
import { renderKeyEditor } from "./key-editor";
import { L } from "../i18n";

/** 离开按键页时记住正在编辑哪个键、哪个事件，切回来时恢复。 */
let lastSelected: { id: KeyId; gesture: Gesture["id"] } | null = null;

/** 按键页：中间实物图 + 左右两列映射卡片 + SVG 连线 + 单键编辑面板。 */
export function mountButtons(host: HTMLElement, initialRows: KeyRow[]): () => void {
  let rows: KeyRow[] = initialRows;
  let selectedId: KeyId | null = null;
  let activeGesture: Gesture["id"] = "single_click";


  host.innerHTML = `
    <div class="page-body keys-page">
      <div class="keys-toolbar">
        <select id="device-picker" title="选择遥控器"></select>
      </div>
      <svg class="connectors" id="links"></svg>
      <div class="workspace" id="workspace">
        <div class="column left" id="left-column"></div>
        <div class="stage-wrap">
          <div class="remote-stage" id="stage">
            <img id="stage-image" src="/RC003-remote-body.png" alt="遥控器" />
          </div>
        </div>
        <div class="column right" id="right-column"></div>
      </div>
      <div class="name-dialog" id="app-dialog" hidden>
        <div class="name-panel app-panel">
          <div class="name-title">添加应用</div>
          <div class="app-pick-list" id="app-pick-list"></div>
          <details class="app-manual">
            <summary>没找到？手动填写</summary>
            <label class="app-field">
              <span>显示名称</span>
              <input class="name-input" id="app-name" placeholder="例如 微信" spellcheck="false" />
            </label>
            <label class="app-field">
              <span>进程名</span>
              <input class="name-input" id="app-process" placeholder="wechat.exe" spellcheck="false" />
            </label>
            <label class="app-field">
              <span>应用路径（可选，用于取图标和启动）</span>
              <span class="app-path-row">
                <input class="name-input" id="app-path"
                       placeholder="C:\Program Files\…\app.exe" spellcheck="false" />
                <button class="btn" id="app-browse">浏览…</button>
              </span>
            </label>
            <button class="btn" id="app-manual-ok">添加</button>
          </details>
          <div class="name-hint" id="app-hint"></div>
          <div class="name-foot">
            <button class="btn" id="app-cancel">取消</button>
          </div>
        </div>
      </div>
      <div class="name-dialog" id="launch-dialog" hidden>
        <div class="name-panel app-panel">
          <div class="name-title">选择要启动的应用</div>
          <div class="app-pick-list" id="launch-list"></div>
          <div class="name-foot">
            <button class="btn" id="launch-browse">选择程序…</button>
            <button class="btn" id="launch-cancel">取消</button>
          </div>
        </div>
      </div>
      <aside class="editor" id="editor">
        <header>
          <h2 id="editor-title">编辑</h2>
          <div class="seg seg-small editor-mode" id="editor-mode" hidden>
            <button type="button" data-editor-mode="custom">自定义事件</button>
            <button type="button" data-editor-mode="bind">绑定键值</button>
          </div>
          <button class="editor-close" id="editor-close" aria-label="关闭">
            <svg viewBox="0 0 20 20" width="15" height="15" fill="none" stroke="currentColor"
                 stroke-width="1.6" stroke-linecap="round">
              <path d="M5.5 5.5l9 9M14.5 5.5l-9 9"/>
            </svg>
          </button>
        </header>
        <div class="editor-body" id="editor-body"></div>
      </aside>
    </div>`;

  const page = host;
  const workspace = host.querySelector<HTMLDivElement>("#workspace")!;
  const stage = host.querySelector<HTMLDivElement>("#stage")!;
  const stageImage = host.querySelector<HTMLImageElement>("#stage-image")!;
  const devicePicker = host.querySelector<HTMLSelectElement>("#device-picker")!;
  const leftColumn = host.querySelector<HTMLDivElement>("#left-column")!;

  interface AppProfileRow {
    id: string;
    name: string;
    process: string;
    path?: string;
    bindings?: Record<string, unknown>;
  }

  let appProfiles: AppProfileRow[] = [];
  let activeScope = "";
  let globalRecord: Record<string, unknown> = {};

  const appDialog = host.querySelector<HTMLDivElement>("#app-dialog")!;
  const appNameInput = host.querySelector<HTMLInputElement>("#app-name")!;
  const appProcessInput = host.querySelector<HTMLInputElement>("#app-process")!;
  const appPickList = host.querySelector<HTMLDivElement>("#app-pick-list")!;
  const appPathInput = host.querySelector<HTMLInputElement>("#app-path")!;
  const appHint = host.querySelector<HTMLDivElement>("#app-hint")!;

  /** 浏览选 exe：选了就顺手把名称和进程名填上。 */
  async function browseExe(): Promise<string> {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const picked = await open({
        title: L("选择应用", "Choose app"),
        multiple: false,
        filters: [{ name: L("程序", "Programs"), extensions: ["exe"] }],
      });
      if (!picked || typeof picked !== "string")
        return "";
      appPathInput.value = picked;
      const file = picked.split(/[\\/]/).pop() ?? picked;
      const base = file.replace(/\.exe$/i, "");
      if (!appProcessInput.value.trim())
        appProcessInput.value = file;
      if (!appNameInput.value.trim())
        appNameInput.value = base;
      return picked;
    } catch {
      return "";
    }
  }

  host.querySelector("#app-browse")?.addEventListener("click", () => void browseExe());

  const iconCache = new Map<string, string>();

  /** 应用图标：按 exe 路径取一次，失败就退回到首字圆形徽标。 */
  async function appIcon(profile: AppProfileRow): Promise<string> {
    const key = profile.path || profile.process;
    const cached = iconCache.get(key);
    if (cached !== undefined)
      return cached;
    let icon = "";
    if (profile.path) {
      try {
        icon = (await invoke<string | null>("kd_app_icon", { path: profile.path })) ?? "";
      } catch {
        icon = "";
      }
    }
    iconCache.set(key, icon);
    return icon;
  }

  function renderScopeList(): void {
    scopeList.innerHTML = `
      <button class="scope-chip app${activeScope === "" ? " active" : ""}" data-scope="" title="全局">
        <svg class="scope-globe" viewBox="0 0 24 24" fill="none" stroke="currentColor"
             stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
          <circle cx="12" cy="12" r="8.5"/>
          <path d="M3.5 12h17M12 3.5c2.4 2.3 3.6 5.2 3.6 8.5s-1.2 6.2-3.6 8.5c-2.4-2.3-3.6-5.2-3.6-8.5S9.6 5.8 12 3.5z"/>
        </svg>
      </button>` + appProfiles
      .map((profile) => {
        const cached = iconCache.get(profile.path || profile.process) ?? "";
        const glyph = cached
          ? `<img class="scope-ico" src="${cached}" alt="" />`
          : `<span class="scope-ico fallback">${profile.name.slice(0, 1)}</span>`;
        return `
          <button class="scope-chip app${activeScope === profile.id ? " active" : ""}"
                  data-scope="${profile.id}" title="${profile.name}">
            ${glyph}
            <span class="chip-x" data-drop="${profile.id}" title="删除这个应用">×</span>
          </button>`;
      })
      .join("");

    for (const chip of scopeList.querySelectorAll<HTMLButtonElement>("[data-scope]")) {
      chip.addEventListener("click", (event) => {
        if ((event.target as HTMLElement).closest("[data-drop]"))
          return;
        void switchScope(chip.dataset.scope ?? "");
      });
    }
    for (const drop of scopeList.querySelectorAll<HTMLElement>("[data-drop]")) {
      drop.addEventListener("click", (event) => {
        event.stopPropagation();
        void removeApp(drop.dataset.drop ?? "");
      });
    }

    // 图标异步补齐：拿到后只重绘一次。
    void (async () => {
      let changed = false;
      for (const profile of appProfiles) {
        if (iconCache.get(profile.path || profile.process))
          continue;
        const icon = await appIcon(profile);
        if (icon)
          changed = true;
      }
      if (changed)
        renderScopeList();
    })();
  }

  async function loadGlobalBindings(): Promise<void> {
    try {
      const document = await invoke<Record<string, unknown>>("read_bindings");
      const records = (document?.remote_settings as { records?: Record<string, unknown> })
        ?.records;
      // 只看当前这只遥控器自己的绑定，不借用别的设备。
      globalRecord = (records?.[currentDeviceId] as Record<string, unknown>) ?? {};
    } catch {
      globalRecord = {};
    }
  }

  async function loadProfiles(): Promise<void> {
    try {
      appProfiles = await invoke<AppProfileRow[]>("kd_app_profiles");
    } catch {
      appProfiles = [];
    }
    if (activeScope && !appProfiles.some((profile) => profile.id === activeScope))
      activeScope = "";
    renderScopeList();
  }

  const pickAction = (
    record: Record<string, unknown> | undefined,
    gesture: string,
    key: string,
  ): unknown => {
    if (!record)
      return undefined;
    if (gesture === "single_click") {
      const primary = record.bindings as Record<string, unknown> | undefined;
      return primary?.[key];
    }
    const secondary = record.secondary_bindings as
      | Record<string, Record<string, unknown>>
      | undefined;
    return secondary?.[gesture]?.[key];
  };

  /** 把全局记录和应用记录合并进卡片：应用里没写的键回落到全局。 */
  async function applyBindings(): Promise<void> {
    // 每次重算都重新读文件，否则刚写的映射不会立刻反映到卡片上。
    await loadGlobalBindings();
    let appRecord: Record<string, unknown> | undefined;
    if (activeScope) {
      try {
        appRecord = await invoke<Record<string, unknown>>("kd_app_bindings", {
          device: currentDeviceId,
          id: activeScope,
        });
      } catch {
        appRecord = undefined;
      }
    }
    for (const row of rows) {
      for (const gesture of row.gestures) {
        const fromApp = pickAction(appRecord, gesture.id, row.hotspot.id);
        const fromGlobal = pickAction(globalRecord, gesture.id, row.hotspot.id);
        const action = (fromApp ?? fromGlobal) as Parameters<typeof actionText>[0];
        gesture.action = action ? actionText(action) : "未设置";
        // 编辑面板要按原始动作对象渲染参数，这里必须同步写回
        gesture.raw = (action as import("../lib/executor").RawAction | undefined) ?? undefined;
        (gesture as Gesture & { inherited?: boolean }).inherited =
          Boolean(activeScope && !fromApp);
      }
    }
    renderCards();
    renderSelected();
    layoutLinks();
    // 编辑面板打开时，切换应用/保存后也要按新作用域重绘，否则还显示上一个应用的动作
    if (editorBody.childElementCount > 0 && selectedId) {
      const row = rows.find((entry) => entry.hotspot.id === selectedId);
      if (row) renderEditorBody(row);
    }
  }

  async function switchScope(scope: string): Promise<void> {
    activeScope = scope;
    renderScopeList();
    await applyBindings();
  }

  async function removeApp(id: string): Promise<void> {
    try {
      await invoke("kd_delete_app_profile", { id });
    } catch {
      return;
    }
    if (activeScope === id)
      activeScope = "";
    await loadProfiles();
    await applyBindings();
  }

  interface RunningApp {
    process: string;
    path: string;
    title: string;
  }

  /** 按当前作用域写回一条映射。 */
  function saveBinding(key: string, trigger: string, action: unknown): Promise<unknown> {
    if (activeScope) {
      return invoke("kd_set_app_binding", {
        device: currentDeviceId,
        id: activeScope,
        key,
        trigger,
        action,
      });
    }
    return invoke("kd_set_binding", { device: currentDeviceId, key, trigger, action });
  }

  const launchDialog = host.querySelector<HTMLDivElement>("#launch-dialog");
  const launchList = host.querySelector<HTMLDivElement>("#launch-list");

  /** 「启动应用…」：像添加应用一样弹出运行中应用列表。 */
  async function openLaunchPicker(
    row: KeyRow,
    gesture: Gesture,
  ): Promise<void> {
    if (!launchDialog || !launchList)
      return;
    launchList.innerHTML = `<div class="row-note">正在读取运行中的应用…</div>`;
    launchDialog.hidden = false;
    let apps: { process: string; path: string; title: string }[] = [];
    try {
      apps = await invoke("kd_running_apps");
    } catch (error) {
      launchList.innerHTML = `<div class="row-note">读取失败：${String(error)}</div>`;
      return;
    }
    if (!apps.length) {
      launchList.innerHTML = `<div class="row-note">没有正在运行的应用</div>`;
      return;
    }
    launchList.innerHTML = apps
      .map(
        (app, index) => `
          <button class="app-pick" data-launch="${index}" title="${app.path}">
            <span class="app-pick-ico" data-ico="${index}"></span>
            <span class="app-pick-text">
              <b>${app.title}</b>
              <em>${app.process}</em>
            </span>
          </button>`,
      )
      .join("");

    for (const button of launchList.querySelectorAll<HTMLButtonElement>("[data-launch]")) {
      const app = apps[Number(button.dataset.launch)];
      button.addEventListener("click", () => {
        const label = `启动应用：${app.process}`;
        gesture.action = label;
        void saveBinding(row.hotspot.id, gesture.id, {
          kind: "open_application",
          keys: [],
          target: app.path,
        })
          .then(() => applyBindings())
          .catch(() => undefined);
        launchDialog.hidden = true;
        renderEditorBody(row);
        renderCards();
        renderSelected();
        layoutLinks();
      });
      if (app?.path) {
        void invoke<string | null>("kd_app_icon", { path: app.path })
          .then((icon) => {
            const slot = button.querySelector<HTMLElement>("[data-ico]");
            if (slot && icon)
              slot.innerHTML = `<img src="${icon}" alt="" />`;
          })
          .catch(() => undefined);
      }
    }
  }

  host.querySelector("#launch-browse")?.addEventListener("click", () => {
    void (async () => {
      const row = rows.find((entry) => entry.hotspot.id === selectedId);
      const gesture = row?.gestures.find((entry) => entry.id === activeGesture);
      try {
        const { open } = await import("@tauri-apps/plugin-dialog");
        const picked = await open({
          title: L("选择要启动的程序", "Choose a program to launch"),
          multiple: false,
          filters: [{ name: L("程序", "Programs"), extensions: ["exe"] }],
        });
        if (!picked || typeof picked !== "string")
          return;
        const file = picked.split(/[\\/]/).pop() ?? picked;
        if (gesture)
          gesture.action = `启动应用：${file}`;
        await saveBinding(row!.hotspot.id, activeGesture, {
          kind: "open_application",
          keys: [],
          target: picked,
        });
        const dialog = host.querySelector<HTMLDivElement>("#launch-dialog");
        if (dialog)
          dialog.hidden = true;
        if (row)
          renderEditorBody(row);
        await applyBindings();
      } catch {
        // 选不出来就保持原样。
      }
    })();
  });

  host.querySelector("#launch-cancel")?.addEventListener("click", () => {
    const dialog = host.querySelector<HTMLDivElement>("#launch-dialog");
    if (dialog)
      dialog.hidden = true;
  });

  // 标题行右侧：全局图标 + 已添加的应用 + 「＋ 应用」，始终同一行。
  const scopeList = document.createElement("div");
  scopeList.className = "scope-list";
  scopeList.id = "scope-list";
  const addButton = document.createElement("button");
  addButton.className = "btn app-add";
  addButton.id = "app-add";
  addButton.textContent = "＋ 应用";
  addButton.addEventListener("click", () => void openAppDialog());
  // 页头槽位每次切页都会被 show() 清空；切回按键页时要重新挂回去，否则全局/应用入口会消失，
  // 按应用绑定就用不了了。
  function attachHeader(): void {
    const slot = document.querySelector<HTMLElement>("#header-actions");
    if (!slot || scopeList.parentElement === slot)
      return;
    slot.classList.add("scope-slot");
    slot.append(scopeList, addButton);
  }
  attachHeader();
  const onPageShown = (event: Event): void => {
    if ((event as CustomEvent<string>).detail !== "keys")
      return;
    attachHeader();
    // 设备页里重新录制后（键名、语音键用途、语音通道会变），切回按键页要重读设备档案，
    // 否则还按启动时那份旧数据渲染，语音键看不到「默认行为 / 自定义事件」。
    void (async () => {
      if (!currentDeviceId)
        return;
      try {
        await applyDevice(currentDeviceId);
        await applyBindings();
        if (selectedId) {
          if (rows.some((row) => row.hotspot.id === selectedId))
            openEditor(selectedId);
          else
            closeEditor();
        }
      } catch {
        // 读不到就保持当前显示。
      }
    })();
  };
  window.addEventListener("voxline:page-shown", onPageShown);

  async function openAppDialog(): Promise<void> {
    appHint.textContent = "";
    appNameInput.value = "";
    appProcessInput.value = "";
    appPathInput.value = "";
    appDialog.hidden = false;
    appPickList.innerHTML = `<div class="row-note">正在读取运行中的应用…</div>`;
    let apps: RunningApp[] = [];
    try {
      apps = await invoke<RunningApp[]>("kd_running_apps");
    } catch (error) {
      appHint.textContent = String(error);
    }
    const known = new Set(appProfiles.map((profile) => profile.process));
    const usable = apps.filter((app) => !known.has(app.process));
    if (!usable.length) {
      appPickList.innerHTML = `<div class="row-note">没有可添加的应用，展开下面手动填写。</div>`;
      return;
    }
    appPickList.innerHTML = usable
      .map(
        (app, index) => `
          <button class="app-pick" data-app="${index}" title="${app.path}">
            <span class="app-pick-ico" data-ico="${index}"></span>
            <span class="app-pick-text">
              <b>${app.title}</b>
              <em>${app.process}</em>
            </span>
          </button>`,
      )
      .join("");

    for (const button of appPickList.querySelectorAll<HTMLButtonElement>("[data-app]")) {
      const app = usable[Number(button.dataset.app)];
      button.addEventListener("click", () => {
        void createApp(friendlyName(app.title, app.process), app.process, app.path);
      });
      if (app?.path) {
        void invoke<string | null>("kd_app_icon", { path: app.path })
          .then((icon) => {
            const slot = button.querySelector<HTMLElement>("[data-ico]");
            if (slot && icon)
              slot.innerHTML = `<img src="${icon}" alt="" />`;
          })
          .catch(() => undefined);
      }
    }
  }

  function closeAppDialog(): void {
    appDialog.hidden = true;
  }

  /** 窗口标题往往很长（"*新文件 3 - Notepad++ [Administrator]"），取短名做标签。 */
  function friendlyName(title: string, process: string): string {
    const tail = title.split(" - ").pop() ?? title;
    const cleaned = tail.replace(/\s*\[[^\]]*\]\s*$/, "").trim();
    return cleaned || process.replace(/\.exe$/i, "");
  }

  async function createApp(name: string, process: string, path = ""): Promise<void> {
    try {
      // 只给了路径时，进程名从文件名补上，派发才能按前台进程匹配。
      const exeName = path ? (path.split(/[\/]/).pop() ?? "") : "";
      const resolvedProcess = process.trim() || exeName;
      const resolvedPath = path || "";
      // 新应用先继承一份全局映射，之后在这个副本上改，不影响全局。
      const seeded = JSON.parse(JSON.stringify(globalRecord ?? {})) as Record<string, unknown>;
      const created = await invoke<AppProfileRow>("kd_save_app_profile", {
        profile: { id: "", name, process: resolvedProcess, path: resolvedPath, bindings: seeded },
        device: currentDeviceId,
      });
      closeAppDialog();
      if (path) {
        try {
          const icon = (await invoke<string | null>("kd_app_icon", { path })) ?? "";
          if (icon)
            iconCache.set(path, icon);
        } catch {
          // 图标拿不到不影响创建。
        }
      }
      await loadProfiles();
      await switchScope(created.id);
    } catch (error) {
      appHint.textContent = String(error);
    }
  }

  async function submitManual(): Promise<void> {
    const name = appNameInput.value.trim();
    let process = appProcessInput.value.trim();
    const path = appPathInput.value.trim();
    if (!name) {
      appHint.textContent = "先填应用名称";
      return;
    }
    // 只填了路径也能用：进程名从路径里取。
    if (!process && path)
      process = path.split(/[\\/]/).pop() ?? "";
    if (!process) {
      appHint.textContent = "进程名不能为空，例如 wechat.exe（或填应用路径）";
      return;
    }
    await createApp(name, process, path);
  }

  host.querySelector("#app-cancel")?.addEventListener("click", () => closeAppDialog());
  host.querySelector("#app-manual-ok")?.addEventListener("click", () => void submitManual());
  appProcessInput.addEventListener("keydown", (event) => {
    if (event.key === "Enter")
      void submitManual();
  });

  const rightColumn = host.querySelector<HTMLDivElement>("#right-column")!;
  const links = host.querySelector<SVGSVGElement>("#links")!;
  const editor = host.querySelector<HTMLElement>("#editor")!;
  const editorMode = host.querySelector<HTMLDivElement>("#editor-mode")!;
  const editorBody = host.querySelector<HTMLDivElement>("#editor-body")!;
  const editorTitle = host.querySelector<HTMLHeadingElement>("#editor-title")!;

  const ACTION_GROUPS: { title: string; items: string[] }[] = [
    { title: "脚本", items: [] },
    { title: "按键操作", items: ["Escape", "回车", "退格", "方向上", "方向下", "方向左", "方向右", "tab", "space"] },
    { title: "鼠标操作", items: ["鼠标左键单击", "鼠标右键单击", "元素导航开关", "右键菜单"] },
    { title: "系统与媒体", items: ["显示桌面", "应用切换", "系统音量 +", "系统音量 −", "系统静音", "播放 / 暂停"] },
    {
      title: "语音",
      items: [
        "语音（按住说话）",
        "启动系统拾音",
        "点击开始/停止系统拾音",
        "语音模式切换",
        "虚拟麦克风为系统录音设置",
        "恢复系统录音设备",
      ],
    },
    { title: "应用", items: ["启动应用…"] },
    { title: "其他", items: ["未设置", "禁用"] },
  ];

  // 脚本库里的文件直接作为可绑定动作；没有脚本时这一组显示提示。
  void (async () => {
    const group = ACTION_GROUPS[0];
    try {
      const scripts = await invoke<{ name: string }[]>("kd_list_scripts");
      group.items = scripts.map((entry) => `脚本：${entry.name}`);
    } catch {
      group.items = [];
    }
    if (group.items.length === 0) group.items = ["（脚本库为空）"];
    if (editorBody.childElementCount > 0 && selectedId) {
      const row = rows.find((entry) => entry.hotspot.id === selectedId);
      if (row) renderEditorBody(row);
    }
  })();

  /** 中线 ±5% 是中间键，按上下顺序轮流分配；其余按中心分左右。 */
  function splitRows(): { left: KeyRow[]; right: KeyRow[] } {
    // 按热点在画布上的**实际显示位置**排序和分列（档案里的 cx/cy 可能与图片不符）。
    const stageRect = stage.getBoundingClientRect();
    const displayedCx = (row: KeyRow): number => {
      const element = stage.querySelector<HTMLElement>(`[data-key="${row.hotspot.id}"]`);
      if (element && stageRect.width > 0) {
        const rect = element.getBoundingClientRect();
        return (rect.left + rect.width / 2 - stageRect.left) / stageRect.width;
      }
      return row.hotspot.cx;
    };
    // 排序用几何锚点：扇形取弧段中点，圆形/矩形取中心。
    // 方向键四个扇形共用一个圆心，直接比 cy 会把上键排到左键后面。
    const anchorY = (row: KeyRow): number => {
      const shape = deviceShapes[row.hotspot.id];
      const cy = Number(shape?.cy ?? row.hotspot.cy);
      if (String(shape?.kind ?? "") === "sector") {
        const radius =
          (Number(shape?.r_in ?? 0.05) + Number(shape?.r_out ?? 0.1)) / 2;
        const mid =
          ((Number(shape?.start ?? 0) + Number(shape?.end ?? 90)) / 2) *
          (Math.PI / 180);
        // 半径按画布宽度归一化，纵坐标要换算回高度单位。
        const ratio = stageAspect > 0.2 ? stageAspect : 1;
        return cy + (radius / ratio) * Math.sin(mid);
      }
      return cy;
    };
    // 锚点 Y 四舍五入到 1% 再比，同一行（圆盘四个方向）保持档案里的原始顺序。
    const sorted = [...rows]
      .map((row, index) => ({ row, index, y: Math.round(anchorY(row) * 100) }))
      .sort((a, b) => a.y - b.y || a.index - b.index)
      .map((entry) => entry.row);
    const left: KeyRow[] = [];
    const right: KeyRow[] = [];
    const third = 1 / 3;
    let middleTurn = 0;
    for (const row of sorted) {
      const cx = displayedCx(row);
      if (cx < third) {
        left.push(row);
      } else if (cx > 1 - third) {
        right.push(row);
      } else {
        (middleTurn % 2 === 0 ? left : right).push(row);
        middleTurn += 1;
      }
    }
    return { left, right };
  }

  // 热点形状取自设备列表里的定义（圆 / 扇形环 / 矩形）。
  let deviceShapes: Record<string, Record<string, number | string>> = {};
  // 当前遥控器提供的热点（全部来自设备配置，没有内置布局）。
  let activeHotspots: Hotspot[] = [];
  // 图片实际宽高比，决定热点坐标的纵向换算。
  let stageAspect = 1005 / 258;


  function renderHotspots(): void {
    stage.querySelectorAll(".hotspot, .hotspot-sector").forEach((el) => el.remove());
    const stageWidth = stage.getBoundingClientRect().width || 140;
    const stageHeight = stageWidth * stageAspect;
    for (const hotspot of activeHotspots) {
      const shape = deviceShapes[hotspot.id];
      const kind = String(shape?.kind ?? "rect");
      if (kind === "sector") {
        const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
        svg.setAttribute("class", "hotspot-sector");
        svg.setAttribute("viewBox", `0 0 ${stageWidth} ${stageHeight}`);
        svg.style.position = "absolute";
        svg.style.inset = "0";
        const cx = Number(shape.cx ?? 0.5) * stageWidth;
        const cy = Number(shape.cy ?? 0.5) * stageHeight;
        const rOut = Number(shape.r_out ?? 0.1) * stageWidth;
        const rIn = Number(shape.r_in ?? 0.05) * stageWidth;
        const a1 = (Number(shape.start ?? 0) * Math.PI) / 180;
        const a2 = (Number(shape.end ?? 90) * Math.PI) / 180;
        const span = ((((Number(shape.end ?? 90) - Number(shape.start ?? 0)) % 360) + 360) % 360);
        const large = span > 180 ? 1 : 0;
        const pt = (r: number, a: number) =>
          `${cx + r * Math.cos(a)} ${cy + r * Math.sin(a)}`;
        const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
        path.setAttribute(
          "d",
          `M ${pt(rOut, a1)} A ${rOut} ${rOut} 0 ${large} 1 ${pt(rOut, a2)} L ${pt(rIn, a2)} A ${rIn} ${rIn} 0 ${large} 0 ${pt(rIn, a1)} Z`,
        );
        path.dataset.key = hotspot.id;
        path.addEventListener("click", () => openEditor(hotspot.id));
        path.addEventListener("mouseenter", () => setHover(hotspot.id));
        path.addEventListener("mouseleave", () => setHover(null));
        svg.appendChild(path);
        stage.appendChild(svg);
        continue;
      }
      const el = document.createElement("button");
      el.className = `hotspot${kind === "circle" ? " circle" : ""}`;
      el.dataset.key = hotspot.id;
      el.title = hotspot.label;
      // 键名是用户自己取的，不参与翻译
      el.setAttribute("data-raw", "");
      if (kind === "circle") {
        const rPx = Number(shape?.r ?? 0.05) * stageWidth;
        const cxPx = Number(shape?.cx ?? hotspot.cx) * stageWidth;
        const cyPx = Number(shape?.cy ?? hotspot.cy) * stageHeight;
        el.style.left = `${cxPx - rPx}px`;
        el.style.top = `${cyPx - rPx}px`;
        el.style.width = `${rPx * 2}px`;
        el.style.height = `${rPx * 2}px`;
      } else {
        const w = Number(shape?.w ?? hotspot.w);
        const h = Number(shape?.h ?? hotspot.h);
        const x = Number(shape?.x ?? hotspot.cx - hotspot.w / 2);
        const y = Number(shape?.y ?? hotspot.cy - hotspot.h / 2);
        el.style.left = `${x * 100}%`;
        el.style.top = `${y * 100}%`;
        el.style.width = `${w * 100}%`;
        el.style.height = `${h * 100}%`;
      }
      el.addEventListener("click", () => openEditor(hotspot.id));
      el.addEventListener("mouseenter", () => setHover(hotspot.id));
      el.addEventListener("mouseleave", () => setHover(null));
      stage.appendChild(el);
    }
  }

  /** 设备记录里的热点 → 按键页的 Hotspot（坐标按图形类型折算成中心点）。 */
  function hotspotFromButton(
    button: Record<string, number | string>,
    index: number,
  ): Hotspot {
    const kind = String(button.kind ?? "rect");
    let cx = 0.5;
    let cy = 0.5;
    let w = 0.1;
    let h = 0.1;
    if (kind === "circle") {
      cx = Number(button.cx ?? 0.5);
      cy = Number(button.cy ?? 0.5);
      const r = Number(button.r ?? 0.05);
      w = r * 2;
      h = r * 2;
    } else if (kind === "sector") {
      cx = Number(button.cx ?? 0.5);
      cy = Number(button.cy ?? 0.5);
      const rOut = Number(button.r_out ?? 0.1);
      w = rOut * 2;
      h = rOut * 2;
    } else {
      w = Number(button.w ?? 0.1);
      h = Number(button.h ?? 0.1);
      cx = Number(button.x ?? 0) + w / 2;
      cy = Number(button.y ?? 0) + h / 2;
    }
    const id = String(button.key ?? button.id ?? `key-${index}`) as KeyId;
    const role = String(button.role ?? "");
    return {
      id,
      label: String(button.label ?? id),
      cx,
      cy,
      w,
      h,
      ...(role === "voice" ? { role: "voice" as const } : {}),
    };
  }

  const DEVICE_KEY = "voxline.keys.device";
  /** 当前页面展示的遥控器（档案 id）：绑定读写都按它来。 */
  let currentDeviceId = "";

  /** 把整页切到某只遥控器：图片、热点、按键卡片全部来自它的配置。 */
  async function applyDevice(id: string): Promise<void> {
    const devices = await invoke<
      Array<{
        id: string;
        name: string;
        builtin_key?: string;
        buttons?: Array<Record<string, number | string>>;
      }>
    >("kd_list_custom_devices");
    const device = devices.find((item) => item.id === id) ?? devices[0];
    if (!device) return;
    window.localStorage.setItem(DEVICE_KEY, device.id);
    currentDeviceId = device.id;
    devicePicker.value = device.id;

    activeHotspots = [];
    deviceShapes = {};
    const nextRows: KeyRow[] = [];
    (device.buttons ?? []).forEach((button, index) => {
      const hotspot = hotspotFromButton(button, index);
      activeHotspots.push(hotspot);
      deviceShapes[hotspot.id] = button;
      // 自定义遥控器的键也要五个事件；只有语音键例外（按下 / 弹起）。
      const isVoice = String(button.role ?? "") === "voice" || hotspot.id === "mic";
      const template: Array<{ id: Gesture["id"]; label: string }> = isVoice
        ? [
            { id: "single_click", label: "单击" },
            { id: "press", label: "按下" },
            { id: "release", label: "弹起" },
          ]
        : [
            { id: "press", label: "按下" },
            { id: "release", label: "弹起" },
            { id: "single_click", label: "单击" },
            { id: "double_click", label: "双击" },
            { id: "long_press", label: "长按" },
          ];
      nextRows.push({
        hotspot,
        gestures: template.map((gesture) => ({ ...gesture, action: "未设置" })),
      });
    });
    if (nextRows.length > 0) rows = nextRows;

    try {
      const photo = await invoke<string>("kd_device_photo", { id: device.id });
      stageImage.src = photo;
      stageImage.alt = device.name;
      await new Promise<void>((resolve) => {
        if (stageImage.complete && stageImage.naturalWidth > 0) return resolve();
        stageImage.onload = () => resolve();
        stageImage.onerror = () => resolve();
      });
      if (stageImage.naturalWidth > 0) {
        const naturalW = stageImage.naturalWidth;
        const naturalH = stageImage.naturalHeight;
        stageAspect = naturalH / naturalW;
        stage.style.aspectRatio = `${naturalW} / ${naturalH}`;
        // 与设备列表同一规则：宽 ≤140、高 ≤500，按比例缩放，原图更小保持原样。
        const wrap = stage.parentElement;
        const availableW = wrap?.clientWidth || 140;
        const availableH = (wrap?.clientHeight || 500) - 8;
        const ratio = naturalW / naturalH;
        let width = Math.min(140, naturalW, availableW);
        let height = width / ratio;
        const heightCap = Math.min(500, naturalH, availableH);
        if (height > heightCap) {
          height = heightCap;
          width = height * ratio;
        }
        stage.style.width = `${Math.floor(width)}px`;
        stage.style.height = `${Math.floor(height)}px`;
      }
    } catch {
      // 没有图片时沿用当前底图，不影响热点编辑
    }

    // 先画热点，卡片排序才能按热点的实际坐标算（顺序依赖渲染位置）。
    renderHotspots();
    renderCards();
    renderSelected();
    relayoutAfterMotion();
    // 热点位置已定，重新排一次卡片（Y 坐标排序依赖真实坐标）。
    renderCards();
  }

  const KEY_ICONS: Record<string, string> = {
    up: '<path d="M12 19V5M5 12l7-7 7 7"/>',
    down: '<path d="M12 5v14M5 12l7 7 7-7"/>',
    left: '<path d="M19 12H5M12 5l-7 7 7 7"/>',
    right: '<path d="M5 12h14M12 5l7 7-7 7"/>',
    ok: '<circle cx="12" cy="12" r="7.5"/>',
    back: '<path d="M9 6l-4 6 4 6M5 12h13"/>',
    home: '<path d="M4 11l8-6 8 6v8a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 19z"/>',
    mic: '<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21M9 21h6"/>',
  };

  // 其余常见按键：按 id 精确匹配，再按关键字兜底（各机型 id 写法不一）。
  const EXTRA_KEYS: [RegExp, string][] = [
    [/home|主页/i, '<path d="M4 11l8-6.5 8 6.5v7.5a1.5 1.5 0 0 1-1.5 1.5h-4.5v-5h-4v5H5.5A1.5 1.5 0 0 1 4 18.5z"/>'],
    [/power|电源/i, '<path d="M12 3.5v8"/><path d="M7.2 6.4a7 7 0 1 0 9.6 0"/>'],
    [/volume_up|vol_up/i, '<path d="M4 9.5h3l4-3.5v12l-4-3.5H4z"/><path d="M15 9a4.2 4.2 0 0 1 0 6"/>'],
    [/volume_down|vol_down/i, '<path d="M4 9.5h3l4-3.5v12l-4-3.5H4z"/><path d="M15 10.5a2 2 0 0 1 0 3"/>'],
    [/mute|静音/i, '<path d="M4 9.5h3l4-3.5v12l-4-3.5H4z"/><path d="M15.5 9.5l4 5M19.5 9.5l-4 5"/>'],
    [/menu|菜单/i, '<path d="M4 7h16M4 12h16M4 17h16"/>'],
    [/youtube|netflix|tv|信源|source/i,
     '<rect x="3" y="5" width="18" height="14" rx="3"/><path d="M10 9.5l5 2.5-5 2.5z"/>'],
  ];

  void (async () => {
    try {
      const devices = await invoke<
        Array<{ id: string; name: string; builtin_key?: string }>
      >("kd_list_custom_devices");
      if (devices.length === 0) return;
      devicePicker.innerHTML = devices
        .map((device) => `<option value="${device.id}">${device.name}</option>`)
        .join("");
      const remembered = window.localStorage.getItem(DEVICE_KEY) ?? "";
      // 优先跟随「设备」页当前连接的遥控器（按名字匹配设备档案）。
      let connectedName = "";
      try {
        const status = await invoke<{ connected?: boolean; device?: string }>("kd_voice_status");
        if (status?.connected) connectedName = status.device ?? "";
      } catch {
        connectedName = "";
      }
      const connectedDevice = connectedName
        ? devices.find((device) => device.name === connectedName)
        : undefined;
      const initial = connectedDevice
        ? connectedDevice.id
        : devices.some((device) => device.id === remembered)
          ? remembered
          : devices[0].id;
      devicePicker.value = initial;
      devicePicker.addEventListener("change", () => {
        void applyDevice(devicePicker.value).then(() => applyBindings());
      });
      await applyDevice(initial);
      await loadGlobalBindings();
      await loadProfiles();
      await applyBindings();
    } catch {
      // 读不到设备定义时保持内置布局
    }
  })();

  // 每个键的小图标：按热点 id 取，认不出就用一个圆点。

  function keyIcon(id: string): string {
    let body = KEY_ICONS[id];
    if (!body) {
      for (const [pattern, markup] of EXTRA_KEYS) {
        if (pattern.test(id)) {
          body = markup;
          break;
        }
      }
    }
    return `<svg viewBox="0 0 24 24">${body ?? '<circle cx="12" cy="12" r="3.2"/>'}</svg>`;
  }

  /** 动作类型小图标：按键 / 脚本 / 宏 / 应用 / 鼠标 / 未设置。 */
  function actionIcon(action: string): string {
    const text = action ?? "";
    let body: string;
    if (text.startsWith("脚本：")) {
      body = '<path d="M9 7.5L5 12l4 4.5M15 7.5L19 12l-4 4.5"/>';
    } else if (text.startsWith("宏：")) {
      body = '<path d="M13 3L6 13h5l-1 8 7-10h-5z"/>';
    } else if (text.startsWith("启动")) {
      body = '<rect x="3.5" y="5" width="17" height="14" rx="3"/><path d="M8 11h8M8 15h5"/>';
    } else if (text.includes("鼠标") || text.includes("右键菜单")) {
      body = '<rect x="7" y="3" width="10" height="18" rx="5"/><path d="M12 7v4"/>';
    } else if (text === "未设置" || text === "" || text === "禁用") {
      body = '<circle cx="12" cy="12" r="3.2"/>';
    } else {
      body = '<rect x="3" y="6" width="18" height="12" rx="3"/><path d="M7 10h.01M11 10h.01M15 10h.01M8 14h8"/>';
    }
    return `<svg viewBox="0 0 24 24">${body}</svg>`;
  }


  /** 「绑定键值」可选的单个按键：值写进动作，标签给界面看。 */
  const BIND_KEYS: [string, string][] = [
    ["left", "左方向键"],
    ["right", "右方向键"],
    ["up", "上方向键"],
    ["down", "下方向键"],
    ["enter", "回车"],
    ["escape", "Esc"],
    ["backspace", "退格"],
    ["delete", "Delete"],
    ["tab", "Tab"],
    ["space", "空格"],
    ["home", "Home"],
    ["end", "End"],
    ["pageup", "PageUp"],
    ["pagedown", "PageDown"],
  ];

  /** 卡片上显示的键码名（和键盘上印的一样）。 */
  const KEY_CODE_NAMES: Record<string, string> = {
    left: "Left",
    right: "Right",
    up: "Up",
    down: "Down",
    enter: "Enter",
    escape: "Esc",
    backspace: "Backspace",
    delete: "Delete",
    tab: "Tab",
    space: "Space",
    home: "Home",
    end: "End",
    pageup: "PageUp",
    pagedown: "PageDown",
  };
  const bindKeyCode = (token: string): string => KEY_CODE_NAMES[token] ?? token;

  const escapeHtml = (text: string): string =>
    text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

  /** 已展开「显示更多事件」的键。 */
  const expandedKeys = new Set<string>();

  /** 语音键：设备档案里按钮的语义 id 可能是 mic / atvv / hid-xxxx，统一看 role。 */
  const isVoiceKey = (row: KeyRow): boolean =>
    row.hotspot.id === "mic" || row.hotspot.role === "voice";

  function rowMarkup(row: KeyRow): string {
    const raw = row.gestures.find((entry) => entry.id === "single_click")?.raw as
      | { kind?: string; keys?: string[] }
      | undefined;
    const bindKey = raw?.kind === "bind_key" ? String(raw.keys?.[0] ?? "") : "";
    const voiceDefault = raw?.kind === "voice_default";
    const voiceRow = isVoiceKey(row);

    // 只显示已设置动作的事件；语音键的 single_click 只用来存「默认行为」标记。
    const setGestures = row.gestures.filter(
      (gesture) =>
        gesture.action &&
        gesture.action !== "未设置" &&
        !(voiceRow && gesture.id === "single_click"),
    );
    // 折叠时最多 3 个；展开则全部显示。
    const expanded = expandedKeys.has(row.hotspot.id);
    const shown = expanded ? setGestures : setGestures.slice(0, 3);
    const more = setGestures.length > 3;

    const body = bindKey || voiceDefault
      ? ""
      : shown.length
        ? `<div class="cells" style="grid-template-columns: repeat(${shown.length}, 1fr)">
            ${shown
              .map(
                (gesture) => `
                <div class="cell set${(gesture as Gesture & { inherited?: boolean }).inherited ? " inherited" : ""}">
                  <span class="cell-label">${gesture.label}</span>
                  <span class="cell-value">${gesture.action}</span>
                </div>`,
              )
              .join("")}
          </div>`
        : "";

    // 超过 3 个时，按键名行右侧给一个展开/收起箭头。
    const arrow = more
      ? `<button class="row-more" data-more="${row.hotspot.id}" title="${expanded ? "收起" : "显示更多"}">${expanded ? "←" : "→"}</button>`
      : "";

    return `
      <div class="row${bindKey || voiceDefault ? " bind" : ""}" data-key="${row.hotspot.id}">
        <div class="row-head">
          <span class="row-ico">${keyIcon(isVoiceKey(row) ? "mic" : row.hotspot.id)}</span>
          <span class="row-name" data-raw>${row.hotspot.label}</span>
          ${bindKey ? `<span class="row-bind">-&gt; ${escapeHtml(bindKeyCode(bindKey))}</span>` : ""}
          ${voiceDefault ? `<span class="row-bind">默认行为</span>` : ""}
          ${arrow}
        </div>
        ${body}
      </div>`;
  }

  function renderCards(): void {
    const { left, right } = splitRows();
    leftColumn.innerHTML = `<div class="keys-col">${left.map(rowMarkup).join("")}</div>`;
    rightColumn.innerHTML = `<div class="keys-col">${right.map(rowMarkup).join("")}</div>`;

    for (const el of host.querySelectorAll<HTMLElement>(".row")) {
      const id = el.dataset.key as KeyId;
      el.addEventListener("click", () => openEditor(id));
      el.addEventListener("mouseenter", () => setHover(id));
      el.addEventListener("mouseleave", () => setHover(null));
    }

    // 展开/收起箭头：切记阻止冒泡，别把整行点开编辑器。
    for (const btn of host.querySelectorAll<HTMLButtonElement>("[data-more]")) {
      btn.addEventListener("click", (event) => {
        event.stopPropagation();
        const id = btn.dataset.more ?? "";
        if (expandedKeys.has(id)) expandedKeys.delete(id);
        else expandedKeys.add(id);
        renderCards();
        layoutLinks();
      });
    }
  }

  function setHover(id: KeyId | null): void {
    for (const el of host.querySelectorAll<HTMLElement>("[data-key]")) {
      el.classList.toggle("hover", el.dataset.key === id);
    }
    for (const path of links.querySelectorAll<SVGPathElement>("path")) {
      path.classList.toggle("active", path.dataset.key === id);
    }
  }

  function renderSelected(): void {
    for (const path of stage.querySelectorAll<SVGPathElement>(".hotspot-sector path"))
      path.classList.toggle("selected", path.dataset.key === selectedId);

    for (const el of host.querySelectorAll<HTMLElement>("[data-key]")) {
      el.classList.toggle("selected", el.dataset.key === selectedId);
    }
  }

  /** 开合动画结束后再重画连线：动画中途量到的位置是错的。 */
  let relayoutTimer = 0;
  function relayoutAfterMotion(): void {
    layoutLinks();
    window.clearTimeout(relayoutTimer);
    relayoutTimer = window.setTimeout(layoutLinks, 420);
    const finish = (): void => {
      workspace.removeEventListener("transitionend", onEnd);
      layoutLinks();
    };
    const onEnd = (event: TransitionEvent): void => {
      if (event.propertyName === "transform")
        finish();
    };
    workspace.addEventListener("transitionend", onEnd);
    window.setTimeout(() => workspace.removeEventListener("transitionend", onEnd), 600);
  }

  function layoutLinks(): void {
    const base = links.getBoundingClientRect();
    links.setAttribute("viewBox", `0 0 ${base.width} ${base.height}`);
    links.innerHTML = "";

    const { left } = splitRows();
    const leftIds = new Set(left.map((row) => row.hotspot.id));
    const touch = 6;

    for (const row of rows) {
      const hotspot = stage.querySelector<HTMLElement>(`[data-key="${row.hotspot.id}"]`);
      const card = host.querySelector<HTMLElement>(`.row[data-key="${row.hotspot.id}"]`);
      if (!hotspot || !card)
        continue;

      const h = hotspot.getBoundingClientRect();
      const c = card.getBoundingClientRect();
      const hx = h.left - base.left;
      const hy = h.top - base.top + h.height / 2;
      const cx = c.right - base.left;
      const cy = c.top - base.top + c.height / 2;

      let d: string;
      if (leftIds.has(row.hotspot.id)) {
        const endX = hx - touch;
        const bend = Math.max(22, (cx - endX) * 0.4);
        d = `M ${cx} ${cy} C ${cx + bend} ${cy}, ${endX - bend} ${hy}, ${endX} ${hy}`;
      } else {
        const startX = h.right - base.left + touch;
        const endX = c.left - base.left;
        const bend = Math.max(22, (endX - startX) * 0.4);
        d = `M ${startX} ${hy} C ${startX + bend} ${hy}, ${endX - bend} ${cy}, ${endX} ${cy}`;
      }

      const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
      path.setAttribute("d", d);
      path.dataset.key = row.hotspot.id;
      links.appendChild(path);
    }
  }

  const singleActionOf = (row: KeyRow): import("../lib/executor").RawAction | undefined =>
    row.gestures.find((entry) => entry.id === "single_click")?.raw;

  function renderEditorBody(row: KeyRow): void {
    const single = singleActionOf(row);
    const bind = single?.kind === "bind_key";
    const voiceKey = isVoiceKey(row);
    // 当前作用域自己配了「按下/弹起」时以它为准：即使单击继承了全局的默认行为，
    // 也要按自定义事件展示，否则应用里配好的按下/弹起会被默认行为盖住看不到。
    const scopedEdges = row.gestures.filter(
      (entry) =>
        (entry.id === "press" || entry.id === "release") &&
        !(entry as Gesture & { inherited?: boolean }).inherited &&
        entry.raw,
    );
    const voiceDefault =
      single?.kind === "voice_default" && !(activeScope && scopedEdges.length > 0);
    // 应用作用域里没有单独设置时，提示当前显示的是继承自全局的配置
    const inheritedNote =
      activeScope &&
      scopedEdges.length === 0 &&
      (row.gestures.find((entry) => entry.id === "single_click") as
        | (Gesture & { inherited?: boolean })
        | undefined)?.inherited
        ? '<div class="ke-note">这个应用没有单独设置这个键，下面显示的是继承自全局的配置。</div>'
        : "";

    // 语音键没有键值（走 ATVV 音频）：选项换成「默认行为 / 自定义事件」
    editorMode.hidden = false;
    editorMode.innerHTML = voiceKey
      ? `<button type="button" data-editor-mode="default" class="${voiceDefault ? "on" : ""}">默认行为</button>
         <button type="button" data-editor-mode="custom" class="${voiceDefault ? "" : "on"}">自定义事件</button>`
      : `<button type="button" data-editor-mode="custom" class="${bind || voiceDefault ? "" : "on"}">自定义事件</button>
         <button type="button" data-editor-mode="bind" class="${bind ? "on" : ""}">绑定键值</button>`;

    if (voiceDefault) {
      editorBody.innerHTML = `${inheritedNote}
        <div class="ke-note">语音键使用默认行为：按住说话、松开结束，交给系统的语音输入链路处理。</div>`;
      return;
    }

    if (bind) {
      const token = String((single as { keys?: string[] }).keys?.[0] ?? "left");
      editorBody.innerHTML = `${inheritedNote}
        <div class="ke-row">
          <span class="ke-label">绑定按键</span>
          <div class="ke-field">
            <select class="ke-input" id="ke-bind">
              ${BIND_KEYS.map(
                ([value, label]) =>
                  `<option value="${value}"${value === token ? " selected" : ""}>${label}</option>`,
              ).join("")}
            </select>
          </div>
        </div>
        <div class="ke-note">绑定后，这个遥控器按键就等于键盘上的那个键：单击＝按一下，双击＝连按两下，长按＝按住不放（系统连续重复），不用再单独设置单击/双击/长按。</div>`;
      editorBody.querySelector<HTMLSelectElement>("#ke-bind")?.addEventListener("change", (event) => {
        const value = (event.target as HTMLSelectElement).value;
        const next = { kind: "bind_key", keys: [value], previous: (single as { previous?: unknown })?.previous } as
          import("../lib/executor").RawAction;
        void saveBinding(row.hotspot.id, "single_click", next)
          .then(() => applyBindings())
          .catch(() => undefined);
        renderEditorBody(row);
        renderCards();
        layoutLinks();
      });
      return;
    }

    const visibleGestures = voiceKey
      ? row.gestures.filter((entry) => entry.id === "press" || entry.id === "release")
      : row.gestures;
    renderKeyEditor(editorBody, {
      gestures: visibleGestures.map((entry) => ({
        id: entry.id,
        label: entry.label,
        action: entry.action,
        raw: entry.raw,
      })),
      inheritedNote,
      active: activeGesture,
      onGesture: (id: string) => {
        activeGesture = id as Gesture["id"];
        if (lastSelected) lastSelected.gesture = activeGesture;
        renderEditorBody(row);
      },
      onSave: (raw: import("../lib/executor").RawAction) => {
        const gesture = row.gestures.find((entry) => entry.id === activeGesture);
        if (gesture)
          gesture.raw = raw;
        // 保存失败以前被静默吞掉，界面上表现为"点了没反应"；现在直接把错误显示出来。
        void saveBinding(row.hotspot.id, activeGesture, raw)
          .then(() => applyBindings())
          .catch((error) => {
            const note = document.createElement("div");
            note.className = "ke-note";
            note.style.color = "#b91c1c";
            note.textContent = L(`保存失败：${String(error)}（键 ${row.hotspot.id} / 手势 ${activeGesture}）`, `Save failed: ${String(error)} (key ${row.hotspot.id} / gesture ${activeGesture})`);
            editorBody.prepend(note);
          });
        renderEditorBody(row);
        renderCards();
        renderSelected();
        layoutLinks();
      },
      onClear: () => {
        // 删除当前手势的绑定：清掉本地缓存并写回后端。
        const target = row.gestures.find((entry) => entry.id === activeGesture);
        if (target) {
          target.raw = undefined;
          target.action = "未设置";
        }
        void invoke("kd_clear_binding", {
          device: currentDeviceId,
          key: row.hotspot.id,
          trigger: activeGesture,
        })
          .then(() => applyBindings())
          .catch((error) => {
            const note = document.createElement("div");
            note.className = "ke-note";
            note.style.color = "#b91c1c";
            note.textContent = `删除失败：${String(error)}`;
            editorBody.prepend(note);
          });
        renderEditorBody(row);
        renderCards();
        renderSelected();
        layoutLinks();
      },
      pickApp: (onPick: (app: { path: string; process: string; title: string }) => void) => pickApp(onPick),
    });
  }

  /** 复用「＋ 应用」的运行中进程列表；选完回调，不直接写绑定。 */
  function pickApp(onPick: (app: { path: string; process: string; title: string }) => void): void {
    if (!launchDialog || !launchList)
      return;
    launchList.innerHTML = `<div class="row-note">正在读取运行中的应用…</div>`;
    launchDialog.hidden = false;
    void invoke<{ process: string; path: string; title: string }[]>("kd_running_apps")
      .then((apps) => {
        if (!apps.length) {
          launchList.innerHTML = `<div class="row-note">没有正在运行的应用</div>`;
          return;
        }
        launchList.innerHTML = apps
          .map(
            (app, index) => `
              <button class="app-pick" data-launch="${index}" title="${app.path}">
                <span class="app-pick-ico" data-ico="${index}"></span>
                <span class="app-pick-text"><b>${app.title}</b><em>${app.process}</em></span>
              </button>`,
          )
          .join("");
        for (const button of launchList!.querySelectorAll<HTMLButtonElement>("[data-launch]")) {
          const app = apps[Number(button.dataset.launch)];
          button.addEventListener("click", () => {
            launchDialog!.hidden = true;
            onPick(app);
          });
          // 和「＋ 应用」的列表保持一致：显示应用图标
          if (app?.path) {
            void invoke<string | null>("kd_app_icon", { path: app.path })
              .then((icon) => {
                const slot = button.querySelector<HTMLElement>("[data-ico]");
                if (slot && icon)
                  slot.innerHTML = `<img src="${icon}" alt="" />`;
              })
              .catch(() => undefined);
          }
        }
      })
      .catch((error) => {
        launchList.innerHTML = `<div class="row-note">读取失败：${String(error)}</div>`;
      });
  }

  function openEditor(id: KeyId): void {
    try {
      openEditorInner(id);
    } catch (error) {
      // 以前异常会让面板静默打不开；现在直接显示出来。
      editorTitle.textContent = L(`打开 ${id} 失败`, `Failed to open ${id}`);
      const stack = (error as Error)?.stack ?? "";
      const lines = stack.split(String.fromCharCode(10)).slice(0, 5).join("<br>");
      editorBody.innerHTML = `<div class="ke-note" style="color:#b91c1c;word-break:break-all">${String(error)}<br>${lines}</div>`;
      editor.classList.add("open");
      workspace.classList.add("editing");
      page.classList.add("editing");
      console.error("[voxline] openEditor failed", id, error);
    }
  }

  function openEditorInner(id: KeyId): void {
    selectedId = id;
    // 找不到行时以前会抛异常、面板根本不打开（表现为「点了没反应」）。
    // 现在显式提示，便于定位是哪只键没有生成行。
    const row = rows.find((item) => item.hotspot.id === id);
    if (!lastSelected || lastSelected.id !== id)
      activeGesture = row && isVoiceKey(row) ? "press" : "single_click";
    else
      activeGesture = lastSelected.gesture;
    lastSelected = { id, gesture: activeGesture };
    if (!row) {
      editorTitle.textContent = `未找到按键：${id}（可用：${rows.map((item) => item.hotspot.id).join(", ")}）`;
      editorBody.innerHTML = `<div class="ke-note">这只键没有生成可编辑的行。请把这个提示告诉我。</div>`;
      editor.classList.add("open");
      return;
    }
    // 标题用「图标 + 按键名」，下面只放三个动作。
    editorTitle.innerHTML = `<span class="editor-ico">${keyIcon(row.hotspot.id)}</span><span data-raw>${row.hotspot.label}</span>`;
    renderEditorBody(row);
    renderSelected();
    workspace.classList.add("editing");
    page.classList.add("editing");
    editor.classList.add("open");
    relayoutAfterMotion();
  }

  editorMode.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("button[data-editor-mode]");
    if (!button || !selectedId)
      return;
    const row = rows.find((item) => item.hotspot.id === selectedId);
    if (!row)
      return;
    const single = singleActionOf(row);
    const mode = button.dataset.editorMode;
    const previous = (single as { previous?: unknown })?.previous as
      | import("../lib/executor").RawAction
      | undefined;
    let next: import("../lib/executor").RawAction;
    if (isVoiceKey(row)) {
      if (mode === "default" && single?.kind === "voice_default")
        return;
      if (mode === "custom" && single?.kind !== "voice_default")
        return;
      activeGesture = "press";
      next = mode === "default"
        ? ({ kind: "voice_default", previous: single } as import("../lib/executor").RawAction)
        : (previous ?? ({ kind: "disabled", keys: [] } as import("../lib/executor").RawAction));
    } else {
      const bind = single?.kind === "bind_key";
      const voiceDefault = single?.kind === "voice_default";
      const wantedBind = mode === "bind";
      // 已经是「自定义事件」才不用重复切；绑定是 voice_default 时点自定义事件要真的切过去。
      if (wantedBind ? bind : !bind && !voiceDefault)
        return;
      next = wantedBind
        ? ({ kind: "bind_key", keys: ["left"], previous: single } as import("../lib/executor").RawAction)
        : (previous ?? ({ kind: "disabled", keys: [] } as import("../lib/executor").RawAction));
    }
    void saveBinding(row.hotspot.id, "single_click", next)
      .then(() => applyBindings())
      .catch(() => undefined);
    const gesture = row.gestures.find((entry) => entry.id === "single_click");
    if (gesture)
      gesture.raw = next;
    renderEditorBody(row);
    renderCards();
    renderSelected();
    layoutLinks();
  });

  function closeEditor(): void {
    selectedId = null;
    lastSelected = null;
    workspace.classList.remove("editing");
    page.classList.remove("editing");
    editor.classList.remove("open");
    renderSelected();
    relayoutAfterMotion();
  }

  host.querySelector("#editor-close")!.addEventListener("click", closeEditor);

  // 旧版动作列表用的两个辅助函数，新编辑器不再调用；保留给后续复用。
  void actionIcon;
  void openLaunchPicker;


  renderHotspots();
  renderCards();
  layoutLinks();

  // 切页回来时恢复离开前的状态：正在编辑就重新打开那个键。
  {
    // host 本身就是 .page：清编辑态必须清它，而不是在它内部查找 .page。
    page.classList.remove("editing");
    workspace.classList.remove("editing");
    editor.classList.remove("open");
    if (lastSelected) {
      const target = lastSelected.id;
      // 行数据可能是异步加载的，分几次尝试恢复编辑面板。
      let attempts = 0;
      const restore = (): void => {
        attempts += 1;
        if (!rows.some((row) => row.hotspot.id === target)) {
          if (attempts < 6) window.setTimeout(restore, 120);
          else lastSelected = null;
          return;
        }
        openEditor(target);
        if (!editor.classList.contains("open") && attempts < 6)
          window.setTimeout(restore, 120);
      };
      window.setTimeout(restore, 40);
    }
  }

  // 切页时页面可能还没拿到真实尺寸，卡片会排成 0 宽；尺寸一正常就补一次渲染。
  const ensureCards = (): void => {
    const workspace = host.querySelector<HTMLElement>("#workspace");
    if (!workspace || workspace.clientWidth < 40)
      return;
    const row = host.querySelector<HTMLElement>(".row");
    if (row && row.getBoundingClientRect().width < 4)
      renderCards();
  };
  new ResizeObserver(() => {
    layoutLinks();
    ensureCards();
  }).observe(page);
  requestAnimationFrame(ensureCards);
  window.setTimeout(ensureCards, 300);
  window.setTimeout(ensureCards, 1200);

  // 卡片多时 workspace 内部滚动：连线跟着一起位移，否则会错位
  const syncConnectorsOnScroll = (): void => {
    const workspace = host.querySelector<HTMLElement>("#workspace");
    if (!workspace)
      return;
    workspace.addEventListener("scroll", () => {
      links.style.transform = `translateY(${-workspace.scrollTop}px)`;
    });
  };
  syncConnectorsOnScroll();

  return () => {
    window.removeEventListener("voxline:page-shown", onPageShown);
    scopeList.remove();
    addButton.remove();
    const slot = document.querySelector<HTMLElement>("#header-inline");
    if (slot)
      slot.innerHTML = "";
  };
}
