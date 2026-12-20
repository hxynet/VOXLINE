import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { watchVoiceStatus, type VoiceStatus } from "../lib/voice-status";
import {
  isVoiceStandby,
  loadSelection,
  refreshStandby,
  saveSelection,
  startVoiceStandby,
  stopVoiceStandby,
  type DeviceSelection,
} from "../lib/voice-service";
import { L, translateText } from "../i18n";
import {
  activateUpdateAction,
  ensureUpdaterVersion,
  getUpdateState,
  subscribeUpdates,
} from "../lib/updater";
import { mountPresetHelp, presetHelpButtonMarkup } from "../lib/preset-help";

/** 设备页：布局与 VOXLINE 原版一致（当前设备 / 三张状态卡 / 通用设置 / 软件协助）。 */
const ICON_IME = `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c2.5 2.6 2.5 15.4 0 18M12 3c-2.5 2.6-2.5 15.4 0 18"/></svg>`;
const ICON_KEYS = `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="6" width="20" height="12" rx="2.5"/><path d="M6 10h.01M9.5 10h.01M13 10h.01M16.5 10h.01M6 13.5h.01M9.5 13.5h.01M13 13.5h.01M16.5 13.5h.01M8 16.5h8"/></svg>`;
const ICON_INFO = `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8h.01"/></svg>`;

// 上次读到的设置：再次进入设备页时按真实值直接渲染，避免开关先显示默认值。
let cachedSettings: Record<string, unknown> | null = null;
let cachedAutostart: boolean | null = null;

export function mountDevice(host: HTMLElement): () => void {
  const state = {
    launchAtLogin: cachedAutostart ?? false,
    autoStartService: (cachedSettings?.autoStartService as boolean | undefined) ?? true,
    hideToTaskbar: (cachedSettings?.hideToTaskbar as boolean | undefined) ?? true,
    theme: "system",
    mic: "",
  };

  // 先按保存过的设置渲染开关，避免「重启后值丢了」。
  const applySwitchState = (key: keyof typeof state, on: boolean): void => {
    (state as Record<string, unknown>)[key] = on;
    const button = host.querySelector<HTMLButtonElement>(`[data-toggle="${key}"]`);
    if (!button)
      return;
    button.classList.toggle("on", on);
    button.setAttribute("aria-checked", String(on));
  };

  void (async () => {
    try {
      const settings = await invoke<Record<string, unknown>>("kd_get_app_settings");
      cachedSettings = settings ?? {};
      for (const key of ["autoStartService", "hideToTaskbar"] as const) {
        if (typeof settings?.[key] === "boolean")
          applySwitchState(key, settings[key] as boolean);
      }
      // 开机自启以注册表为准（设置里只是缓存）
      const registered = await invoke<boolean>("kd_autostart_state").catch(() => false);
      cachedAutostart = registered;
      applySwitchState("launchAtLogin", registered);
      await invoke("kd_save_app_settings", { patch: { launchAtLogin: registered } })
        .catch(() => undefined);
    } catch {
      // 读不到设置就用默认值。
    }
  })();

  host.innerHTML = `
    <div class="device-page dv">
      <section class="dv-hero">
        <img class="dv-hero-shot" id="dv-shot" src="/RC003-remote-body.png" alt="遥控器" />
        <div class="dv-hero-main">
          <div class="dv-hero-status">
            <span class="dv-label">当前设备</span>
            <span class="dv-pill" id="dv-state">未连接</span>
          </div>
          <div class="dv-hero-name" id="dv-name" data-raw>小米蓝牙遥控器 2 Pro</div>
        </div>
        <div class="dv-hero-actions">
          <button class="dv-icon-btn" id="dv-refresh" title="重新检查">⟳</button>
          <button class="dv-link" data-action="蓝牙设置">蓝牙设置 ↗</button>
          <button class="dv-btn" id="dv-log-view">查看日志</button>
          <button class="dv-btn primary" data-action="选择设备">选择设备</button>
        </div>
      </section>

      <section class="dv-cards">
        <div class="dv-card">
          <div class="dv-card-head">
            <span class="dv-card-icon" aria-hidden="true">${ICON_IME}</span>
            <button class="dv-card-action" data-open-ime>配置</button>
          </div>
          <div class="dv-card-title" id="dv-ime-title">输入法</div>
          <div class="dv-card-note">选择切换方式与语音输入快捷键</div>
        </div>
        <div class="dv-card">
          <div class="dv-card-head">
            <span class="dv-card-icon" aria-hidden="true">${ICON_KEYS}</span>
            <button class="dv-card-action" id="dv-stop">停止</button>
          </div>
          <div class="dv-card-title">按键侦听</div>
          <div class="dv-card-note">连接遥控器，接收按键和语音</div>
        </div>
        <div class="dv-card dv-update-card" id="dv-update-card">
          <div class="dv-card-head">
            <span class="dv-card-icon" aria-hidden="true">${ICON_INFO}</span>
            <button class="dv-card-action" id="dv-update-action">${L("检查更新", "Check updates")}</button>
          </div>
          <div class="dv-card-title">更新</div>
          <div class="dv-card-note" id="dv-update-note">${L("从 GitHub 获取更新", "Get updates from GitHub")}</div>
          <div class="dv-update-progress" id="dv-update-progress" hidden><span id="dv-update-bar"></span></div>
        </div>
      </section>

      <div class="dv-section">通用设置</div>
      <section class="dv-panel dv-grid">
        <div class="dv-item">
          <div><div class="dv-item-title">随 Windows 启动</div><div class="dv-item-note">登录后后台运行</div></div>
          ${switchMarkup("launchAtLogin", state.launchAtLogin)}
        </div>
        <div class="dv-item">
          <div><div class="dv-item-title">启动程序时自动运行服务</div><div class="dv-item-note">自动连接遥控器</div></div>
          ${switchMarkup("autoStartService", state.autoStartService)}
        </div>
        <div class="dv-item">
          <div><div class="dv-item-title">关闭窗口时隐藏到任务栏</div><div class="dv-item-note">保留右下角图标</div></div>
          ${switchMarkup("hideToTaskbar", state.hideToTaskbar)}
        </div>
        <div class="dv-item">
          <div><div class="dv-item-title">系统麦克风</div><div class="dv-item-note">「系统拾音」时使用</div></div>
          <select id="mic-select">
            <option value="">跟随系统默认</option>
          </select>
        </div>
      </section>

      <div class="dv-section">按键屏蔽</div>
      <section class="dv-panel">
        <div class="dv-item">
          <div><div class="dv-item-title" title="${L("经典蓝牙遥控器（如 AB Shutter3）：音量键不产生键盘消息，钩子拦不住，需要 HidHide。BLE 遥控器（如小米遥控器）：低层键盘钩子即可拦截，无需安装。", "Classic Bluetooth remotes (such as AB Shutter3): volume keys do not produce keyboard messages, so a hook cannot catch them — HidHide is required. BLE remotes (such as Xiaomi remotes): caught by a low-level keyboard hook, no install needed.")}">拦截遥控器按键</div><div class="dv-item-note" id="hidhide-note">检查中…</div></div>
          <div class="dv-actions">
            <button class="dv-link" id="hidhide-install" hidden>安装 ↗</button>
            <button class="dv-link" id="hidhide-uninstall" hidden>卸载</button>
            <button class="switch" id="hidhide-toggle" role="switch" aria-checked="false" hidden><span class="knob"></span></button>
          </div>
        </div>
      </section>

      <div class="dv-section">软件协助</div>
      <section class="dv-panel">
        <div class="dv-item">
          <div><div class="dv-item-title">配置备份 ${presetHelpButtonMarkup()}</div><div class="dv-item-note">设置、按键、应用方案、遥控器图片与热点、脚本打成一个压缩包</div></div>
          <div class="dv-actions">
            <button class="dv-link" id="backup-config">备份…</button>
            <button class="dv-link" id="restore-config">恢复…</button>
          </div>
        </div>
      </section>

      <div class="picker-backdrop" id="device-picker">
        <div class="picker-panel">
          <div class="picker-head">
            <span>选择设备</span>
            <button class="btn" id="picker-close">关闭</button>
          </div>
          <div class="row-note" id="picker-current">当前使用：小米蓝牙遥控器 2 Pro</div>
          <div class="picker-list" id="picker-list"><div class="row-note">正在读取设备…</div></div>
          <div class="picker-foot">
            <button class="btn" id="picker-refresh">刷新</button>
            <button class="btn primary" id="picker-use">使用此设备</button>
          </div>
          <div class="row-note">切换会结束录音，各设备设置分别保留。</div>
        </div>
      </div>

      <div class="picker-backdrop" id="event-log">
        <div class="picker-panel">
          <div class="picker-head">
            <span>事件日志</span>
            <button class="btn" id="log-close">关闭</button>
          </div>
          <div class="row-note" id="log-note">按下遥控器后在这里看手势记录。</div>
          <div class="picker-list" id="log-list"><div class="row-note">正在读取…</div></div>
          <div class="picker-foot">
            <button class="btn" id="log-refresh">刷新</button>
            <button class="btn" id="log-clear">清空</button>
          </div>
        </div>
      </div>
    </div>`;

  const picker = host.querySelector<HTMLDivElement>("#device-picker")!;
  const pickerList = host.querySelector<HTMLDivElement>("#picker-list")!;
  const statePill = host.querySelector<HTMLSpanElement>("#dv-state")!;
  let pickedId = "";
  let pickedName = "";
  let pickedKind: "ble" | "hid" = "ble";

  const nameLabel = host.querySelector("#dv-name")!;
  const pickerCurrent = host.querySelector("#picker-current")!;
  const shot = host.querySelector<HTMLImageElement>("#dv-shot")!;
  const DEVICE_KEY = "voxline.keys.device";
  let shownDeviceId = "";
  /** 选中的设备：界面显示和连接都只认它，不回退到别的设备。 */
  let selection: DeviceSelection | null = null;
  let hidTimer: number | null = null;
  /** 用户手动停掉了 HID 直读。 */
  let hidStopped = false;
  /** 刚选完的一小段时间内显示「连接中」，别一上来就显示未连接。 */
  let hidConnectingUntil = 0;
  const HID_CONNECTING_MS = 3000;

  type DeviceRow = { id: string; name: string };

  /** 设备卡片：显示这个遥控器的照片，并记住它是上次用的那只。 */
  /** 先把新图解码好再换 src，避免旧图→新图之间闪一下。 */
  async function swapShot(src: string): Promise<void> {
    if (shot.src === src)
      return;
    try {
      const preload = new Image();
      preload.src = src;
      await preload.decode();
    } catch {
      // 解码失败也照样换，浏览器会自己兜底。
    }
    shot.src = src;
  }

  async function showDevice(device: DeviceRow): Promise<void> {
    if (shownDeviceId === device.id)
      return;
    shownDeviceId = device.id;
    nameLabel.textContent = device.name;
    try {
      const photo = await invoke<string | null>("kd_device_photo", { id: device.id });
      await swapShot(photo ? photo : "/RC003-remote-body.png");
      shot.classList.toggle("is-blank", !photo);
    } catch {
      await swapShot("/RC003-remote-body.png");
    }
    window.localStorage.setItem(DEVICE_KEY, device.id);
  }

  type DeviceDetail = DeviceRow & {
    input?: { address?: string; hardware?: { vid?: string; pid?: string } };
  };

  // 输入法卡片标题：信源是本地模型时显示「本地模型」，否则显示输入法名字
  const imeTitle = host.querySelector<HTMLDivElement>("#dv-ime-title")!;
  const refreshImeTitle = async (): Promise<void> => {
    try {
      const settings = await invoke<Record<string, unknown>>("kd_get_app_settings");
      if (settings.input_source === "local") {
        imeTitle.textContent = L("本地模型", "Local model");
        return;
      }
      const mode = settings.ime_mode === "profile"
        ? "profile"
        : settings.ime_mode === "none" ? "none" : "hotkey";
      if (mode === "profile") {
        const list = await invoke<Array<{ id: string; name: string }>>("kd_ime_list").catch(() => []);
        const found = list.find((entry) => entry.id === settings.ime_profile);
        imeTitle.textContent = found?.name ?? "输入法";
        return;
      }
      const custom = String(settings.ime_display_name ?? "").trim();
      imeTitle.textContent = custom || "输入法";
    } catch {
      imeTitle.textContent = "输入法";
    }
  };
  void refreshImeTitle();
  window.addEventListener("ime-settings-changed", () => void refreshImeTitle());

  const stopButton = host.querySelector<HTMLButtonElement>("#dv-stop")!;
  let serviceConnected = false;
  /** 按键侦听的开关状态要落盘：重启后按上次保存的状态来。 */
  const persistListening = (enabled: boolean): void => {
    if (cachedSettings)
      cachedSettings.keyListening = enabled;
    void invoke("kd_save_app_settings", { patch: { keyListening: enabled } }).catch(() => undefined);
  };

  const refreshStopButton = (): void => {
    if (selection?.kind === "hid") {
      stopButton.textContent = hidStopped ? L("启用", "Enable") : L("停止", "Stop");
      return;
    }
    // 只看「是否在待命」：连接会不停地在 connecting/error 之间跳，
    // 用 connected 决定文案会跟着闪。
    stopButton.textContent = isVoiceStandby() ? L("停止", "Stop") : L("启用", "Enable");
  };

  /** 服务没在待命时不是「未连接」，而是用户自己把侦听关了。 */
  const pillLabel = (status: VoiceStatus): string => {
    if (status.state === "connecting")
      return L("连接中", "Connecting");
    if (status.state === "streaming")
      return L("接收语音中", "Streaming");
    if (status.connected)
      return L("已连接", "Connected");
    return isVoiceStandby() ? L("未连接", "Disconnected") : L("侦听未启用", "Listening off");
  };

  // ── 选中的设备：界面显示和连接都只认它 ──────────────────────────
  const setPill = (text: string, on: boolean, title = ""): void => {
    statePill.textContent = text;
    // title 是在挂载之后改的，MutationObserver 不会盯属性，这里手动翻一下后端给的详情。
    statePill.title = translateText(title);
    statePill.classList.toggle("on", on);
  };

  /** 蓝牙地址归一：系统给的 id 形如 `BluetoothLE#BluetoothLEac:74:b1:ee:9d:9f-75:ec:06:2b:b8:38`，
   *  只取末尾 12 位十六进制和设备档案里的 address 比。 */
  const normaliseAddress = (value: string): string =>
    (value.match(/[0-9a-f]/gi) ?? []).join("").slice(-12).toLowerCase();

  /** 选中设备的档案：HID 按硬件 VID/PID 或名字找；BLE 按蓝牙地址找（系统蓝牙名和档案名常常不一样）。 */
  async function findProfile(current: DeviceSelection): Promise<DeviceDetail | undefined> {
    try {
      const devices = await invoke<DeviceDetail[]>("kd_list_custom_devices");
      // 配置按型号共享：先用系统设备名推导型号 id 匹配（同型号换一台也能对上）。
      const modelId = await invoke<string>("kd_model_id", { name: current.name }).catch(() => "");
      if (modelId) {
        const byModel = devices.find((device) => device.id === modelId);
        if (byModel) return byModel;
      }
      if (current.kind === "hid") {
        const [vid, pid] = current.id.split(":");
        const byHardware = devices.find((device) =>
          device.input?.hardware?.vid?.toLowerCase() === vid?.toLowerCase()
          && device.input?.hardware?.pid?.toLowerCase() === pid?.toLowerCase());
        return byHardware ?? devices.find((device) => device.name === current.name);
      }
      const wanted = normaliseAddress(current.id);
      if (wanted.length === 12) {
        const byAddress = devices.find(
          (device) => normaliseAddress(device.input?.address ?? "") === wanted,
        );
        if (byAddress)
          return byAddress;
      }
      return devices.find((device) => device.name === current.name);
    } catch {
      return undefined;
    }
  }

  /** 把选中的设备显示出来：名字、照片、选择器里的「当前使用」。 */
  async function applySelection(): Promise<void> {
    if (!selection) {
      nameLabel.textContent = L("未选择设备", "No device selected");
      pickerCurrent.textContent = L("当前使用：未选择设备", "Current: none selected");
      shownDeviceId = "";
      await swapShot("/RC003-remote-body.png");
      shot.classList.remove("is-blank");
      return;
    }
    nameLabel.textContent = selection.name;
    pickerCurrent.textContent = `${L("当前使用：", "Current: ")}${selection.name}`;
    const profile = await findProfile(selection);
    if (profile) {
      await showDevice(profile);
      return;
    }
    // 没有档案就没有照片：退回默认图，但名字仍然是选中的设备。
    shownDeviceId = "";
    await swapShot("/RC003-remote-body.png");
    shot.classList.remove("is-blank");
  }

  /** 上次主动请求连接的时间：别太频繁，免得一直去戳蓝牙栈。 */
  let lastReconnectAt = 0;
  const RECONNECT_INTERVAL_MS = 30000;

  const refreshHidStatus = async (): Promise<void> => {
    if (selection?.kind !== "hid")
      return;
    const status = await invoke<{ connected: boolean; paired?: boolean }>("kd_hid_status")
      .catch(() => null);
    if (!status)
      return;
    if (hidStopped) {
      setPill(L("侦听未启用", "Listening off"), false);
      serviceConnected = false;
      refreshStopButton();
      return;
    }
    if (Date.now() < hidConnectingUntil) {
      setPill(L("连接中", "Connecting"), true);
      serviceConnected = true;
      refreshStopButton();
      return;
    }
    if (status.connected) {
      setPill(L("已连接", "Connected"), true);
    } else if (status.paired === false) {
      setPill(
        L("未配对", "Not paired"),
        false,
        L(
          "请先在系统蓝牙设置里配对这只遥控器",
          "Pair this remote in Windows Bluetooth settings first",
        ),
      );
    } else {
      setPill(
        L("未连接", "Disconnected"),
        false,
        L(
          "遥控器休眠时按一下按键即可唤醒；仍不行就在系统蓝牙里删除后重新配对",
          "Press any key to wake the remote; if it still fails, remove and re-pair it in Windows Bluetooth settings",
        ),
      );
      // 已配对但没连上：隔一阵主动请求一次连接（打开 HID 服务），排除「系统没去连」。
      const now = Date.now();
      if (now - lastReconnectAt > RECONNECT_INTERVAL_MS) {
        lastReconnectAt = now;
        void invoke("kd_hid_reconnect").catch(() => undefined);
      }
    }
    serviceConnected = status.connected;
    refreshStopButton();
  };

  const startHidPolling = (): void => {
    if (hidTimer !== null)
      window.clearInterval(hidTimer);
    void refreshHidStatus();
    hidTimer = window.setInterval(() => void refreshHidStatus(), 1000);
  };

  const stopHidPolling = (): void => {
    if (hidTimer !== null) {
      window.clearInterval(hidTimer);
      hidTimer = null;
    }
  };

  // 进页面先把选中的设备显示出来；HID 设备的状态靠 kd_hid_status 轮询。
  void (async () => {
    const settings = await invoke<Record<string, unknown>>("kd_get_app_settings")
      .catch(() => ({} as Record<string, unknown>));
    // 上次把按键侦听停掉了：重启后保持停止，设备页直接显示「侦听未启用」。
    if (settings.keyListening === false || settings.autoStartService === false)
      hidStopped = true;
    selection = await loadSelection();
    await refreshStandby();
    await applySelection();
    if (selection?.kind === "hid") {
      startHidPolling();
    } else {
      refreshStopButton();
      setPill(
        isVoiceStandby() ? L("未连接", "Disconnected") : L("侦听未启用", "Listening off"),
        false,
      );
    }
  })();

  let lastStatus: VoiceStatus | null = null;

  function updateVoice(status: VoiceStatus): void {
    lastStatus = status;
    refreshStopButton();
    // 选中的是 HID 设备：它的状态由 kd_hid_status 决定，BLE 状态不能覆盖界面。
    if (selection?.kind === "hid")
      return;
    // 只认选中设备的状态：连上了别的设备不算连接成功。
    if (selection && status.device && status.device !== selection.name) {
      setPill(L("未连接", "Disconnected"), false, status.detail);
      serviceConnected = false;
      return;
    }
    setPill(
      pillLabel(status),
      Boolean(status.connected) || status.state === "connecting",
      status.detail,
    );
    serviceConnected = Boolean(status.connected) || status.state === "connecting";
  }

  async function loadPickerDevices(): Promise<void> {
    pickerList.innerHTML = `<div class="row-note">正在读取已配对设备…</div>`;
    try {
      const [ble, hid] = await Promise.all([
        invoke<{ id: string; name: string }[]>("kd_voice_devices").catch(() => []),
        invoke<{ name: string; path: string; vid: string; pid: string; kind: string }[]>("kd_hid_devices")
          .catch(() => []),
      ]);
      const keywords = ["遥控", "rc", "mi", "remote", "google", "tv", "xiaomi", "shutter", "camera"];
      const filtered = ble.filter((device) =>
        keywords.some((keyword) => device.name.toLowerCase().includes(keyword)),
      );
      const paired = filtered.length ? filtered : ble;
      // 经典蓝牙遥控器（如 AB Shutter3）不在 BLE 配对列表里，但从 HID 集合能列出来。
      // HID 里如果和已配对的 BLE 设备同名，说明是同一只设备，不重复列。
      const knownNames = new Set(paired.map((device) => device.name.trim().toLowerCase()));
      const rows = [
        ...paired.map((device) => ({ kind: "ble" as const, id: device.id, name: device.name, badge: "已配对" })),
        ...hid
          .filter((device) => !knownNames.has(device.name.trim().toLowerCase()))
          .map((device) => ({
            kind: "hid" as const,
            id: `${device.vid}:${device.pid}`,
            name: device.name,
            badge: "HID",
          })),
      ];
      if (!rows.length) {
        pickerList.innerHTML = `<div class="row-note">没有可用的遥控器。经典蓝牙遥控器（如 AB Shutter3）按一下按键唤醒后，再点「刷新」。</div>`;
        return;
      }
      pickerList.innerHTML = rows
        .map(
          (device, index) => `
            <button class="picker-row${index === 0 ? " active" : ""}" data-pick="${device.id}" data-name="${device.name}" data-kind="${device.kind}">
              <span class="picker-name" data-raw>${device.name}</span>
              <span class="picker-badge">${device.badge}</span>
            </button>`,
        )
        .join("");
      // 默认选中当前设备，而不是第一项。
      const currentId = selection?.id ?? "";
      const currentName = (selection?.name ?? "").trim().toLowerCase();
      const matchIndex = rows.findIndex(
        (device) =>
          device.id === currentId ||
          (currentName && device.name.trim().toLowerCase() === currentName),
      );
      const initial = matchIndex >= 0 ? matchIndex : 0;
      pickedId = rows[initial].id;
      pickedName = rows[initial].name;
      pickedKind = rows[initial].kind;
      for (const row of pickerList.querySelectorAll<HTMLElement>("[data-pick]"))
        row.classList.toggle("active", row.dataset.pick === pickedId);
      for (const row of pickerList.querySelectorAll<HTMLElement>("[data-pick]"))
        row.addEventListener("click", () => {
          pickedId = row.dataset.pick ?? "";
          pickedName = row.dataset.name ?? "";
          pickedKind = row.dataset.kind === "hid" ? "hid" : "ble";
          for (const other of pickerList.querySelectorAll<HTMLElement>("[data-pick]"))
            other.classList.toggle("active", other === row);
        });
    } catch (error) {
      pickerList.innerHTML = `<div class="row-note">读取失败：${String(error)}</div>`;
    }
  }

  async function connect(force: boolean): Promise<void> {
    if (!pickedId) {
      picker.classList.add("open");
      await loadPickerDevices();
      return;
    }
    picker.classList.remove("open");
    if (pickedKind === "hid") {
      const [vid, pid] = pickedId.split(":");
      // 只连选中的设备：先把 BLE 那一头断掉，待命循环也停掉。
      stopVoiceStandby();
      await invoke("kd_voice_stop").catch(() => undefined);
      selection = { kind: "hid", id: pickedId, name: pickedName };
      hidStopped = false;
      persistListening(true);
      await saveSelection(selection);
      hidConnectingUntil = Date.now() + HID_CONNECTING_MS;
      setPill(L("连接中", "Connecting"), true);
      await applySelection();
      try {
        await invoke("kd_hid_connect", { vid, pid, name: pickedName });
        toast(host, L(`已接管 ${pickedName} 的按键`, `Now handling keys from ${pickedName}`));
      } catch (error) {
        toast(host, `连接失败：${String(error)}`);
      }
      startHidPolling();
      return;
    }
    // BLE：先断掉 HID 那一头，再只连选中的这只。
    stopHidPolling();
    await invoke("kd_hid_disconnect").catch(() => undefined);
    selection = { kind: "ble", id: pickedId, name: pickedName };
    await saveSelection(selection);
    persistListening(true);
    setPill(L("连接中", "Connecting"), true);
    await applySelection();
    try {
      await invoke("kd_voice_start", { deviceId: pickedId, deviceName: pickedName, force });
      toast(host, `已连接 ${pickedName}`);
    } catch (error) {
      toast(host, `连接失败：${String(error)}`);
    }
    // 之后断了由 Rust 侧待命自动重连；这里只把状态同步到界面。
    void refreshStandby();
  }

  stopButton.addEventListener("click", () => {
    void (async () => {
      if (selection?.kind === "hid") {
        // HID：只停/启直读，不换设备。
        if (hidStopped) {
          const [vid, pid] = selection.id.split(":");
          await invoke("kd_hid_connect", { vid, pid, name: selection.name }).catch(() => undefined);
          hidStopped = false;
          persistListening(true);
          hidConnectingUntil = Date.now() + HID_CONNECTING_MS;
          toast(host, L("已开始按键侦听", "Key listening started"));
        } else {
          await invoke("kd_hid_stop").catch(() => undefined);
          hidStopped = true;
          persistListening(false);
          toast(host, L("已停止按键侦听", "Key listening stopped"));
        }
        await refreshHidStatus();
        // 停止侦听是总开关：按键拦截、HidHide 也一起停，说明文字要跟着刷新。
        void hidhideStatus();
        return;
      }
      // 正在待命（哪怕还没连上）也算开着，点「停止」就要真的停下来。
      if (serviceConnected || isVoiceStandby()) {
        stopVoiceStandby();
        try {
          await invoke("kd_voice_stop");
          // 总开关：除了语音链路，按键拦截 / HidHide / HID 直读也一起停掉。
          await invoke("kd_stop_listening").catch(() => undefined);
          if (lastStatus)
            updateVoice(lastStatus);
          // 可能刚有一轮重连在途中，稍等再确认一次是否真的断了
          await new Promise((resolve) => setTimeout(resolve, 900));
          const after = await invoke<{ connected?: boolean }>("kd_voice_status").catch(() => null);
          if (after?.connected)
            await invoke("kd_voice_stop");
          persistListening(false);
          void refreshStandby();
          toast(host, L("已停止按键侦听", "Key listening stopped"));
        } catch (error) {
          toast(host, `${L("停止失败：", "Stop failed: ")}${String(error)}`);
        }
        return;
      }
      stopButton.disabled = true;
      persistListening(true);
      setPill(L("连接中", "Connecting"), true);
      // 连接和重试都交给 Rust 侧待命：连不上时遥控器按一下就会自动连上。
      startVoiceStandby();
      await refreshStandby();
      stopButton.disabled = false;
      toast(
        host,
        L(
          "已开始按键侦听：遥控器没连上时按一下就会自动连",
          "Key listening started: press any key on the remote if it is not connected",
        ),
      );
    })();
  });

  const hidhideNote = host.querySelector<HTMLElement>("#hidhide-note");
  const hidhideInstall = host.querySelector<HTMLButtonElement>("#hidhide-install");
  const hidhideToggle = host.querySelector<HTMLButtonElement>("#hidhide-toggle");
  type HidHideStatus = {
    installed: boolean;
    enabled?: boolean;
    cloaked: boolean;
    shielded?: { vid: string; pid: string } | null;
    keyboard_shield?: boolean;
  };
  const hidhideStatus = async (): Promise<HidHideStatus> => {
    const status = await invoke<HidHideStatus>("kd_hidhide_status")
      .catch(() => ({ installed: false, enabled: false, cloaked: false }) as HidHideStatus);
    if (hidhideNote) {
      // 钩子（按键拦截）默认随设备连接布防；HidHide 是可选项，单独开关。
      const hook = status.keyboard_shield
        ? L("按键拦截已开启", "Key interception on")
        : L("按键拦截未开启", "Key interception off");
      const hide = !status.installed
        ? L("HidHide 未安装（可选）", "HidHide not installed (optional)")
        : status.enabled
          ? (status.cloaked
            ? L("HidHide 已启用", "HidHide enabled")
            : L("HidHide 已启用 · 隐藏开关未打开", "HidHide enabled · cloaking is off"))
          : L("HidHide 未启用（可选）", "HidHide off (optional)");
      hidhideNote.textContent = `${hook} · ${hide}`;
      hidhideNote.classList.toggle("warn", !status.installed && Boolean(status.enabled));
    }
    // 不按设备类型隐藏控件：一律可装、可开关，只在提示里说明什么设备需要它。
    // （判断写死会误伤新设备；让用户看提示自己决定更稳妥。）
    const detected = await invoke<{ transport?: string }>("kd_hidhide_needed").catch(() => null);
    const transportLabel =
      detected?.transport === "classic"
        ? L("经典蓝牙", "classic BT")
        : detected?.transport === "ble"
          ? L("BLE", "BLE")
          : "";
    if (hidhideNote) {
      const hint = L("可选：按键漏到系统时再装", "Optional: install if keys leak");
      hidhideNote.textContent = [hidhideNote.textContent, transportLabel, hint]
        .filter(Boolean)
        .join(" · ");
    }
    if (hidhideInstall) hidhideInstall.hidden = status.installed;
    const uninstall = host.querySelector<HTMLButtonElement>("#hidhide-uninstall");
    if (uninstall) uninstall.hidden = !status.installed;
    if (hidhideToggle) {
      hidhideToggle.hidden = !status.installed;
      hidhideToggle.classList.toggle("on", Boolean(status.enabled));
      hidhideToggle.setAttribute("aria-checked", String(Boolean(status.enabled)));
      hidhideToggle.disabled = !status.installed;
    }
    return status;
  };
  const currentHidInstance = async (): Promise<string> => {
    const settings = await invoke<Record<string, unknown>>("kd_get_app_settings").catch(
      () => ({} as Record<string, unknown>),
    );
    const hid = settings["hid_device"] as { vid?: string; pid?: string } | undefined;
    let vid = String(hid?.vid ?? "");
    let pid = String(hid?.pid ?? "");
    // 当前选中的是 BLE 遥控器（没走 HID 接管）时，按档案里的硬件 VID/PID 找它的 HID 集合。
    if ((!vid || !pid) && selection) {
      const profile = await findProfile(selection);
      vid = String(profile?.input?.hardware?.vid ?? vid);
      pid = String(profile?.input?.hardware?.pid ?? pid);
    }
    if (vid && pid) {
      const found = await invoke<string | null>("kd_hidhide_instance", { vid, pid }).catch(() => null);
      if (found) return found;
    }
    const devices = await invoke<Array<{ vid: string; pid: string; path: string; instance: string }>>(
      "kd_hid_devices",
    ).catch(() => []);
    const hit = devices.find((item) => item.vid === vid && item.pid === pid) ?? devices[0];
    // HidHide 按设备实例路径隐藏，接口路径（\\?\HID#…）它不认。
    return hit?.instance || hit?.path || "";
  };
  hidhideInstall?.addEventListener("click", () => {
    // 下载最新安装包并直接启动（安装程序自己会要管理员权限）。
    void (async () => {
      if (hidhideInstall) hidhideInstall.disabled = true;
      try {
        const path = await invoke<string>("kd_install_hidhide");
        toast(host, L(`已下载安装包，请在安装向导里完成安装：${path}`, `Installer downloaded; finish the installation in the wizard: ${path}`));
      } catch (error) {
        toast(host, L(`下载安装包失败：${String(error)}`, `Failed to download the installer: ${String(error)}`));
      } finally {
        if (hidhideInstall) hidhideInstall.disabled = false;
    	  }
      await hidhideStatus();
    })();
  });
  host.querySelector("#hidhide-uninstall")?.addEventListener("click", () => {
    void (async () => {
      try {
        await invoke("kd_hidhide_uninstall");
        toast(host, L("已卸载 HidHide（需重启生效）", "HidHide uninstalled (restart required)"));
      } catch (error) {
        toast(host, L(`卸载失败：${String(error)}`, `Uninstall failed: ${String(error)}`));
      }
      await hidhideStatus();
    })();
  });
  hidhideToggle?.addEventListener("click", () => {
    void (async () => {
      const instance = await currentHidInstance();
      if (!instance) {
        toast(host, L(
          "先在「选择设备」里连接一只遥控器",
          "Connect a remote in \"Select device\" first",
        ));
        return;
      }
      const next = !hidhideToggle.classList.contains("on");
      try {
        await invoke("kd_hidhide_shield", { instance, hide: next });
        toast(host, next
          ? L("已启用 HidHide 隐藏", "HidHide hiding enabled")
          : L("已停用 HidHide 隐藏", "HidHide hiding disabled"));
      } catch (error) {
        toast(host, L(`切换失败：${String(error)}`, `Switch failed: ${String(error)}`));
      }
      await hidhideStatus();
    })();
  });
  void hidhideStatus();

  host.querySelector("#dv-refresh")?.addEventListener("click", () => {
    if (selection?.kind === "hid") {
      void refreshHidStatus();
      return;
    }
    void invoke<VoiceStatus>("kd_voice_status").then((status) => {
      updateVoice(status);
      toast(host, status.detail || "遥控器服务未连接");
    }).catch((error) => toast(host, `检查失败：${String(error)}`));
  });

  host.querySelector('[data-action="蓝牙设置"]')?.addEventListener("click", () => {
    void invoke("kd_launch_app", { target: "ms-settings:bluetooth" }).catch(() => undefined);
  });

  host.querySelector('[data-action="选择设备"]')?.addEventListener("click", () => {
    picker.classList.add("open");
    void loadPickerDevices();
  });

  host.querySelector("#picker-close")?.addEventListener("click", () => {
    picker.classList.remove("open");
  });
  host.querySelector("#picker-refresh")?.addEventListener("click", () => {
    void loadPickerDevices();
  });
  host.querySelector("#picker-use")?.addEventListener("click", () => {
    void connect(false);
  });

  // ── 事件日志弹窗 ──
  const logModal = host.querySelector<HTMLElement>("#event-log")!;
  const logList = host.querySelector<HTMLElement>("#log-list")!;
  const logNote = host.querySelector<HTMLElement>("#log-note")!;

  const GESTURE_LABEL: Record<string, string> = {
    press: "按下",
    release: "抬起",
    single_click: "单击",
    double_click: "双击",
    long_press: "长按",
  };

  function renderEventLog(entries: Array<Record<string, unknown>>): void {
    if (!entries.length) {
      logList.innerHTML = `<div class="row-note">还没有记录，按一下遥控器再来刷新。</div>`;
      logNote.textContent = "空";
      return;
    }
    // 最新的排在上面
    const newest = entries.slice().reverse().slice(0, 200);
    logNote.textContent = L(`共 ${entries.length} 条，显示最新 ${newest.length} 条`, `${entries.length} records, showing the newest ${newest.length}`);
    logList.innerHTML = newest
      .map((entry) => {
        const ts = Number(entry.ts ?? 0);
        const time = ts ? new Date(ts).toLocaleTimeString("zh-CN", { hour12: false }) : "";
        const event = String(entry.event ?? "");
        const data = (entry.data ?? {}) as Record<string, unknown>;
        let detail = "";
        if (event === "gesture") {
          const gesture = GESTURE_LABEL[String(data.gesture ?? "")] ?? String(data.gesture ?? "");
          const key = String(data.key ?? "");
          detail = key ? `${key} · ${gesture}` : gesture;
        } else {
          detail = event;
        }
        return `<div class="row-note" style="font-family:monospace">${time}  ${detail}</div>`;
      })
      .join("");
  }

  async function loadEventLog(): Promise<void> {
    logList.innerHTML = `<div class="row-note">正在读取…</div>`;
    try {
      const entries = await invoke<Array<Record<string, unknown>>>("kd_read_event_log", {
        device: selection?.id ?? "",
        limit: 500,
      });
      renderEventLog(entries);
    } catch (error) {
      logList.innerHTML = `<div class="row-note">读取失败：${String(error)}</div>`;
    }
  }

  host.querySelector("#dv-log-view")?.addEventListener("click", () => {
    logModal.classList.add("open");
    logNote.textContent = selection?.name || "未选择设备";
    void loadEventLog();
  });
  host.querySelector("#log-close")?.addEventListener("click", () => {
    logModal.classList.remove("open");
  });
  host.querySelector("#log-refresh")?.addEventListener("click", () => {
    void loadEventLog();
  });
  host.querySelector("#log-clear")?.addEventListener("click", () => {
    void invoke("kd_clear_event_log", { device: selection?.id ?? "" })
      .then(() => loadEventLog())
      .catch((error) => {
        logList.innerHTML = `<div class="row-note">清空失败：${String(error)}</div>`;
      });
  });
  logModal.addEventListener("click", (event) => {
    if (event.target === logModal) logModal.classList.remove("open");
  });

  for (const button of host.querySelectorAll<HTMLButtonElement>("[data-toggle]")) {
    button.addEventListener("click", () => {
      const key = button.dataset.toggle as keyof typeof state;
      const next = !state[key];
      state[key] = next as never;
      button.classList.toggle("on", next);
      button.setAttribute("aria-checked", String(next));
      void invoke("kd_save_app_settings", { patch: { [String(key)]: next } }).catch(() => undefined);
      // 开机自启要落到注册表 Run 键，设置文件只是缓存。
      if (key === "launchAtLogin") {
        void (async () => {
          try {
            const actual = await invoke<boolean>("kd_set_autostart", { enabled: next });
            applySwitchState("launchAtLogin", actual);
            await invoke("kd_save_app_settings", { patch: { launchAtLogin: actual } })
              .catch(() => undefined);
            toast(host, actual ? "已设为开机自启" : "已取消开机自启");
          } catch (error) {
            applySwitchState("launchAtLogin", !next);
            toast(host, L(`设置开机自启失败：${String(error)}`, `Failed to set autostart: ${String(error)}`));
          }
        })();
      }
    });
  }


  const micSelect = host.querySelector<HTMLSelectElement>("#mic-select");
  if (micSelect) {
    // 系统麦克风：列表来自 cpal 的录音设备，选择写进 settings.system_mic。
    void (async () => {
      try {
        const [devices, settings] = await Promise.all([
          invoke<string[]>("kd_input_devices"),
          invoke<Record<string, unknown>>("kd_get_app_settings"),
        ]);
        const current = String(settings?.system_mic ?? "");
        micSelect.innerHTML = `<option value="">跟随系统默认</option>${devices
          .map((name) => `<option value="${name}">${name}</option>`)
          .join("")}`;
        micSelect.value = devices.includes(current) ? current : "";
      } catch {
        // 读不到设备就只留「跟随系统默认」。
      }
    })();
    micSelect.addEventListener("change", () => {
      void invoke("kd_save_app_settings", { patch: { system_mic: micSelect.value } })
        .catch(() => undefined);
    });
  }

  host.querySelector("#backup-config")?.addEventListener("click", () => {
    void (async () => {
      const destination = await save({
        title: L("备份配置", "Back up configuration"),
        defaultPath: `voxline-backup-${Date.now()}.zip`,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (!destination)
        return;
      try {
        const path = await invoke<string>("kd_backup_config", { destination });
        toast(host, `已备份到 ${path}`);
      } catch (error) {
        toast(host, `备份失败：${String(error)}`);
      }
    })();
  });

  host.querySelector("#restore-config")?.addEventListener("click", () => {
    void (async () => {
      const source = await open({
        title: L("恢复配置", "Restore configuration"),
        multiple: false,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (!source || typeof source !== "string")
        return;
      try {
        const count = await invoke<number>("kd_restore_config", { source });
        toast(host, L(`已恢复 ${count} 个文件，正在重新加载…`, `Restored ${count} files, reloading…`));
        window.setTimeout(() => window.location.reload(), 900);
      } catch (error) {
        toast(host, `恢复失败：${String(error)}`);
      }
    })();
  });

  const updateAction = host.querySelector<HTMLButtonElement>("#dv-update-action")!;
  const updateNote = host.querySelector<HTMLDivElement>("#dv-update-note")!;
  const updateProgress = host.querySelector<HTMLDivElement>("#dv-update-progress")!;
  const updateBar = host.querySelector<HTMLSpanElement>("#dv-update-bar")!;

  function renderUpdateCard(): void {
    const current = getUpdateState();
    const version = current.currentVersion;
    let action = L("检查更新", "Check updates");
    let note = version
      ? L(`当前 v${version} · 从 GitHub 获取更新`, `Current v${version} · Updates from GitHub`)
      : L("从 GitHub 获取更新", "Get updates from GitHub");
    let disabled = false;
    let showProgress = false;
    let progress = "0%";
    let indeterminate = false;
    switch (current.phase) {
      case "checking":
        action = L("检查中…", "Checking…");
        note = L("正在检查 GitHub 上的更新…", "Checking GitHub for updates…");
        disabled = true;
        showProgress = true;
        indeterminate = true;
        break;
      case "up-to-date": {
        action = L("重新检查", "Check again");
        const latest = current.currentVersion ?? current.latestVersion;
        note = latest
          ? L(`已是最新版本 v${latest}`, `You're on the latest version (v${latest})`)
          : L("已是最新版本", "You're on the latest version");
        break;
      }
      case "available":
        action = L("下载并安装", "Download & install");
        note = version && current.latestVersion
          ? L(`发现新版本 v${current.latestVersion}（当前 v${version}）`, `Version v${current.latestVersion} is available (current v${version})`)
          : current.latestVersion
            ? L(`发现新版本 v${current.latestVersion}`, `Version v${current.latestVersion} is available`)
            : L("发现新版本", "An update is available");
        break;
      case "downloading": {
        action = L("下载中…", "Downloading…");
        disabled = true;
        showProgress = true;
        const prefix = current.latestVersion
          ? L(`正在下载 v${current.latestVersion}…`, `Downloading v${current.latestVersion}…`)
          : L("正在下载更新…", "Downloading update…");
        if (current.totalBytes && current.totalBytes > 0) {
          const percent = Math.max(0, Math.min(100, Math.round((current.downloadedBytes * 100) / current.totalBytes)));
          progress = `${percent}%`;
          note = `${prefix} ${percent}%`;
        } else if (current.downloadedBytes > 0) {
          indeterminate = true;
          note = `${prefix} ${(current.downloadedBytes / 1048576).toFixed(1)} MB`;
        } else {
          indeterminate = true;
          note = prefix;
        }
        break;
      }
      case "installing":
        action = L("正在安装…", "Installing…");
        note = L("下载完成，正在安装并重启…", "Download complete. Installing and restarting…");
        disabled = true;
        showProgress = true;
        progress = "100%";
        break;
      case "error":
        if (current.failedAction === "install") {
          action = L("重试下载", "Retry download");
          note = L(`下载或安装失败：${current.error ?? ""}`, `Download or install failed: ${current.error ?? ""}`);
        } else {
          action = L("重试检查", "Retry check");
          note = L(`检查更新失败：${current.error ?? ""}`, `Update check failed: ${current.error ?? ""}`);
        }
        break;
      default:
        break;
    }
    updateAction.textContent = action;
    updateAction.disabled = disabled;
    updateAction.setAttribute("aria-busy", String(disabled));
    updateNote.textContent = note;
    updateNote.title = current.phase === "available" && current.notes ? current.notes : "";
    updateProgress.hidden = !showProgress;
    updateProgress.classList.toggle("indeterminate", indeterminate);
    updateBar.style.width = progress;
  }

  const stopUpdates = subscribeUpdates(renderUpdateCard);
  const stopPresetHelp = mountPresetHelp(host);
  renderUpdateCard();
  void ensureUpdaterVersion();
  updateAction.addEventListener("click", () => {
    void activateUpdateAction();
  });

  const stopVoice = watchVoiceStatus(updateVoice);
  return () => {
    stopUpdates();
    stopPresetHelp();
    stopVoice();
  };
}

function switchMarkup(key: string, checked: boolean): string {
  return `
    <button class="switch${checked ? " on" : ""}" data-toggle="${key}"
            role="switch" aria-checked="${checked}">
      <span class="knob"></span>
    </button>`;
}

/** 页面内的轻提示，用来标记“界面已有、后端未接”的动作。 */
export function toast(host: HTMLElement, text: string): void {
  const el = document.createElement("div");
  el.className = "toast";
  el.textContent = text;
  host.appendChild(el);
  requestAnimationFrame(() => el.classList.add("show"));
  setTimeout(() => {
    el.classList.remove("show");
    setTimeout(() => el.remove(), 250);
  }, 2200);
}
