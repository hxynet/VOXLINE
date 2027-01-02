import { invoke } from "@tauri-apps/api/core";
import { ask, open } from "@tauri-apps/plugin-dialog";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { ICON_GROUPS, iconMarkup } from "../lib/icons";
import { L } from "../i18n";
import { mountPresetHelp, presetHelpButtonMarkup } from "../lib/preset-help";
import {
  realVoiceUsage,
  recordedUsageFromVk,
  recordingShowsVoice,
} from "../lib/signal-recording";

type ShapeKind = "rect" | "circle" | "sector";

interface DeviceHotspot {
  id: string;
  label: string;
  kind: ShapeKind;
  x?: number;
  y?: number;
  w?: number;
  h?: number;
  cx?: number;
  cy?: number;
  r?: number;
  r_in?: number;
  r_out?: number;
  start?: number;
  end?: number;
  usage?: number;
  /** 直读 HID 报告时自动识别的 Usage Page（如 0x0C = Consumer Control）。 */
  usage_page?: number;
  /** 键名（写入 key_bindings 用的 id），默认等于 id。 */
  key?: string;
  /** 图标：任意单字/表情，画在热点中心。 */
  icon?: string;
  /** 已录到按键信号：颜色和状态都跟它走。 */
  recorded?: boolean;
  /** 录到的是哪一类信号：HID 按键值，还是 ATVV 语音键事件。 */
  signal?: "hid" | "atvv";
  /** 录到时信号来自哪条通道：滤镜上报的 usage / 系统翻译的 VK / HID 直读槽位 / ATVV 事件。 */
  source?: "usage" | "vk" | "index" | "atvv";
  /** 这个热点是不是语音键；不填时沿用旧数据约定（id 为 mic）。 */
  role?: "voice" | "normal";
  /** 语音键是否支持「按一下开始、再按一下停止」（旧字段，保留兼容）。 */
  voiceClick?: boolean;
  /** 语音键用法：按住说话 / 点按开关 / 两者都支持。 */
  voiceMode?: "hold" | "click" | "both";
  /** 矩形圆角：占短边的比例，0..0.5。 */
  radius?: number;
}

interface CustomDevice {
  id: string;
  name: string;
  photo?: string;
  builtin_key?: string;
  buttons?: DeviceHotspot[];
  input?: DeviceInput;
}

/** 设备档案里的输入参数：这只遥控器在 Windows 里的栈和报告格式。 */
interface DeviceInput {
  kind: "hid_gatt" | "atvv" | "unsupported";
  address: string;
  hardware: { vid: string; pid: string; rev: string };
  service: string;
  report: { length: number; prefix: string; offset: number; width: number; slots: number };
  voice_usage: number;
}

function hotspotTone(hotspot: DeviceHotspot): { stroke: string; fill: string } {
  // 跟侧栏一致：描边用「选中色」(--ink)，填充用「未选中色」(--text-secondary)。
  // 已录制的热点描边更实，未录制的淡一档，仍然同一套主题色。
  // 描边/填充都取「压在照片上也看得清」的主题色（每套主题单独算过对比度）
  return hotspot.recorded
    ? {
      stroke: "var(--hotspot-stroke)",
      fill: "color-mix(in srgb, var(--hotspot-stroke) 22%, transparent)",
    }
    : {
      stroke: "color-mix(in srgb, var(--hotspot-stroke) 55%, transparent)",
      fill: "color-mix(in srgb, var(--hotspot-stroke) 10%, transparent)",
    };
}

/** 内置 RC003 的 HID usage（与设备固件一致，用于把内置机型灌成自定义设备）。 */
/** 录制状态文案：已录制显示录到的内容，未录制显示将要监听的信号。 */
function channelLabel(source?: string): string {
  return source === "usage"
    ? L("（底层报文 usage）", " (raw report usage)")
    : source === "vk"
      ? L("（系统按键翻译）", " (system key translation)")
      : source === "index"
        ? L("（HID 直读槽位）", " (direct HID slot)")
        : source === "atvv"
          ? L("（ATVV 事件）", " (ATVV event)")
          : "";
}

/** 标准 HID Usage Page 的名称；用于展示录制时自动识别出的信号类型。 */
function hidUsagePageLabel(page: number): string {
  const names: Record<number, string> = {
    0x01: "Generic Desktop",
    0x07: "Keyboard/Keypad",
    0x09: "Button",
    0x0b: "Telephony",
    0x0c: "Consumer Control",
  };
  const hex = page.toString(16).toUpperCase().padStart(2, "0");
  return `${names[page] ?? "Usage Page"}（0x${hex}）`;
}

function describeSignal(hotspot: DeviceHotspot): string {
  const channel = channelLabel(hotspot.source);
  if (hotspot.recorded) {
    const page = hotspot.usage_page === undefined
      ? ""
      : ` ${hidUsagePageLabel(Number(hotspot.usage_page))}`;
    return hotspot.signal === "atvv"
      ? L(`已录制：ATVV 语音键事件${channel}`, `Recorded: ATVV voice key event${channel}`)
      : L(
          `已录制：HID${page} usage 0x${Number(hotspot.usage ?? 0).toString(16).toUpperCase()}${channel}`,
          `Recorded: HID${page} usage 0x${Number(hotspot.usage ?? 0).toString(16).toUpperCase()}${channel}`,
        );
  }
  if (hotspot.signal === "atvv")
    return L("还没录制（将监听 ATVV 语音键）", "Not recorded yet (listening for ATVV voice key)");
  if (hotspot.signal === "hid")
    return L("还没录制（将监听 HID 按键）", "Not recorded yet (listening for HID keys)");
  return L("还没录制（HID 与 ATVV 同时监听）", "Not recorded yet (listening for HID and ATVV)");
}


/** 映射键由录制信息派生：HID usage → hid-xxxx，ATVV 语音键 → atvv。改名不影响它。 */
function deriveSignalKey(signal?: string, usage?: number): string {
  if (signal === "atvv")
    return "atvv";
  if (typeof usage === "number" && Number.isFinite(usage) && usage > 0)
    return `hid-${usage.toString(16).padStart(4, "0")}`;
  return "";
}

export function mountDevices(host: HTMLElement): () => void {
  let devices: CustomDevice[] = [];
  let selectedId = "";
  let selectedIndex = -1;
  let photo = "";
  // 画布上照片的实际显示尺寸：属性面板用像素编辑，保存时归一化。
  let canvasW = 1;
  let canvasH = 1;
  let canvasRatio = 0;
  // 正在录制信号的热点 id，以及它的解绑函数。
  let recordingId: string | null = null;
  let recordingUnlisten: UnlistenFn | null = null;
  let recordingVoiceUnlisten: UnlistenFn | null = null;
  let recordingRawUnlisten: UnlistenFn | null = null;
  // 录制时如果语音链路原本就通着，结束时不能把它一起关掉。
  let recordingOwnsVoice = false;
  let recordingHint = "";
  /** 录制成功后的常驻提示：停止录制会清空 recordingHint，这里保留给用户看结果。 */
  let lastRecordHint = "";
  // 右侧面板分两页：热点属性 / 信号录制。
  let propsTab: "shape" | "record" = "shape";
  // 尺寸下限（画布像素）：避免一个手滑把图形改到看不见。
  const MIN_SIZE_PX = 8;
  const MIN_RADIUS_PX = 4;

  host.innerHTML = `
    <div class="devices-page">
      <aside class="card dev-list">
        <div class="list-head">设备 ${presetHelpButtonMarkup()}</div>
        <div id="dev-items" class="list-items"></div>
        <button class="btn" id="dev-add">+ 添加遥控器</button>
      </aside>
      <section class="dev-center">
        <div class="dev-canvas card" id="dev-canvas"></div>
        <div class="dev-shape-bar" id="dev-shape-bar"></div>
      </section>
      <aside class="card dev-props" id="dev-props"></aside>
    </div>
    <div class="name-dialog" id="detect-dialog" hidden>
      <div class="name-panel detect-panel">
        <div class="detect-head">
          <div class="name-title">添加遥控器</div>
        </div>
        <div class="detect-main">
          <img class="detect-preview" id="detect-preview" alt="" />
          <div class="name-hint" id="detect-hint">请先连接设备并点击设备上的任何按键</div>
          <div class="detect-status" id="detect-status"></div>
        </div>
        <div class="detect-foot">
          <button class="btn" id="detect-cancel">取消</button>
          <button class="btn" id="detect-redetect">重新检测</button>
          <button class="btn primary" id="detect-ok" disabled>确认</button>
        </div>
      </div>
    </div>`;

  const itemsEl = host.querySelector<HTMLDivElement>("#dev-items")!;
  const canvas = host.querySelector<HTMLDivElement>("#dev-canvas")!;
  const bar = host.querySelector<HTMLDivElement>("#dev-shape-bar")!;
  const props = host.querySelector<HTMLElement>("#dev-props")!;
  const stopPresetHelp = mountPresetHelp(host);

  const current = (): CustomDevice | undefined =>
    devices.find((device) => device.id === selectedId);

  /** 结束录制：解绑所有链路，按钮恢复。 */
  async function stopSignalRecording(): Promise<void> {
    if (pendingFinish !== null) {
      window.clearTimeout(pendingFinish.timer);
      pendingFinish = null;
    }
    recordingUnlisten?.();
    recordingUnlisten = null;
    recordingVoiceUnlisten?.();
    recordingVoiceUnlisten = null;
    recordingRawUnlisten?.();
    recordingRawUnlisten = null;
    const wasRecording = recordingId;
    recordingId = null;
    recordingHint = "";
    // 先复位界面，再在后台清后端：GATT 卡住时也不会一直停在「正在录制」。
    if (wasRecording) {
      renderProps();
      renderCanvas();
    }
    // 必须等这几个命令落地：否则 stop 会在 start 之后执行，把刚开的监听关掉。
    await withTimeout(
      invoke("kd_set_dispatch_muted", { muted: false }),
      800,
      undefined,
    );
    await withTimeout(invoke("kd_stop_signal_watch"), 800, undefined);
    await withTimeout(invoke("kd_stop_raw_signal_watch"), 800, undefined);
    if (unifiedPoll !== null) {
      window.clearInterval(unifiedPoll);
      unifiedPoll = null;
    }
    if (unifiedTimer !== null) {
      window.clearTimeout(unifiedTimer);
      unifiedTimer = null;
    }
    if (unifiedWatchdog !== null) {
      window.clearInterval(unifiedWatchdog);
      unifiedWatchdog = null;
    }
    await withTimeout(invoke("voice_detect_cancel"), 800, undefined);
    if (recordingOwnsVoice) {
      await withTimeout(invoke("kd_voice_stop"), 1500, undefined);
      recordingOwnsVoice = false;
    }
  }

  function markRecorded(
    hotspot: DeviceHotspot,
    signal: "hid" | "atvv",
    usage?: number,
    source?: "usage" | "vk" | "index" | "atvv",
    usagePage?: number,
  ): void {
    hotspot.recorded = true;
    hotspot.signal = signal;
    // 按普通键录下来的，就不能再带着之前的「语音键」标记。
    hotspot.role = "normal";
    if (source) (hotspot as DeviceHotspot & { source?: string }).source = source;
    if (signal === "hid" && Number.isFinite(usage ?? NaN)) hotspot.usage = Number(usage);
    if (signal === "hid" && source === "usage" && Number.isFinite(usagePage ?? NaN)) {
      hotspot.usage_page = Number(usagePage);
    } else {
      delete hotspot.usage_page;
    }
    // 映射键跟着录制到的信号走（改名 / 改坐标都不影响它）。
    const derivedKey = deriveSignalKey(signal, Number(usage ?? NaN));
    if (derivedKey) hotspot.key = derivedKey;
    lastRecordHint =
      signal === "atvv"
        ? L(`录制成功：ATVV 语音键事件${channelLabel(source)}`, `Recorded: ATVV voice key event${channelLabel(source)}`)
        : L(
            `录制成功：HID${source === "usage" && Number.isFinite(usagePage ?? NaN) ? " " + hidUsagePageLabel(Number(usagePage)) : ""} usage 0x${Number(usage ?? 0).toString(16).toUpperCase()}${channelLabel(source)}`,
            `Recorded: HID${source === "usage" && Number.isFinite(usagePage ?? NaN) ? " " + hidUsagePageLabel(Number(usagePage)) : ""} usage 0x${Number(usage ?? 0).toString(16).toUpperCase()}${channelLabel(source)}`,
          );
    persist();
  }

  // ── 一次按下可能录到多个信号：全部收成候选，结算后让用户选 ──────────────
  interface RecordCandidate {
    signal: "hid" | "atvv";
    usage?: number;
    page?: number;
    source: "usage" | "vk" | "index" | "atvv";
  }
  let recordCandidates: RecordCandidate[] = [];
  let pendingFinish: { apply: () => void; priority: number; timer: number } | null = null;
  /** 多个信号同时到达时的优先顺序：usage 最准（档案存的就是它），其次 HID 直读槽位，最后才是系统翻译的 VK。 */
  const FINISH_PRIORITY: Record<string, number> = { usage: 3, index: 2, vk: 1 };

  /** 新来的信号是否比当前记录的更该作为这个键的信号（自动选，不问用户）。 */
  function preferSignal(current: string | undefined, next: "usage" | "vk" | "index"): boolean {
    return (FINISH_PRIORITY[next] ?? 0) > (FINISH_PRIORITY[current ?? ""] ?? 0);
  }

  function noteUnifiedSignal(
    capture: UnifiedCapture,
    usage: number,
    source: "usage" | "vk" | "index",
    page?: number,
  ): void {
    if (capture.usage === undefined || preferSignal(capture.source, source)) {
      capture.usage = usage;
      capture.source = source;
      if (source === "usage" && Number.isFinite(page ?? NaN)) capture.page = Number(page);
    }
  }

  function candidateKey(candidate: RecordCandidate): string {
    return `${candidate.signal}:${candidate.source}:${candidate.page ?? ""}:${candidate.usage ?? ""}`;
  }

  /** 本次录制是否已经尝试识别型号。 */
  let adoptTried = false;

  /** 重新读取设备列表并选中指定设备（型号识别改名后刷新界面）。 */
  async function reloadDevices(preferredId?: string): Promise<void> {
    try {
      devices = await invoke<CustomDevice[]>("kd_list_custom_devices");
    } catch {
      return;
    }
    renderList();
    const target = preferredId && devices.some((device) => device.id === preferredId)
      ? preferredId
      : (devices[0]?.id ?? "");
    if (target)
      await selectDevice(target);
  }

  /** 录制到第一个信号时，从系统设备反查型号：更新设备名并把目录改成型号 id。 */
  function adoptModelFromSignal(): void {
    if (adoptTried) return;
    adoptTried = true;
    void (async () => {
      try {
        const source = await invoke<{ name?: string } | null>("kd_last_signal_device");
        const systemName = (source?.name ?? "").trim();
        if (!systemName || !selectedId) return;
        const adopted = await invoke<{ id: string; merged?: boolean }>("kd_adopt_device_model", {
          deviceId: selectedId,
          systemName,
        });
        if (adopted.id && adopted.id !== selectedId) {
          await reloadDevices(adopted.id);
        }
      } catch {
        // 识别失败不打断录制，保持原样。
      }
    })();
  }

  function noteCandidate(candidate: RecordCandidate): void {
    adoptModelFromSignal();
    const key = candidateKey(candidate);
    if (recordCandidates.some((item) => candidateKey(item) === key)) return;
    recordCandidates = [...recordCandidates, candidate];
  }

  /** 多个候选里按优先级自动挑一个（usage > 槽位 > VK），不需要用户选。 */
  function pickBestCandidate(candidates: RecordCandidate[]): RecordCandidate | undefined {
    let best: RecordCandidate | undefined;
    for (const candidate of candidates) {
      if (!best || (FINISH_PRIORITY[candidate.source] ?? 0) > (FINISH_PRIORITY[best.source] ?? 0)) {
        best = candidate;
      }
    }
    return best;
  }

  /** 一次按下可能连发几个信号（AB Shutter3 的安卓键）：等一小会儿把候选收齐再结算。 */
  function scheduleFinish(
    apply: () => void,
    source: "usage" | "vk" | "index",
    delay = 320,
  ): void {
    const priority = FINISH_PRIORITY[source] ?? 0;
    // 已经有更准的信号在等结算：这条只当候选，不再覆盖。
    if (pendingFinish && pendingFinish.priority > priority) return;
    if (pendingFinish) window.clearTimeout(pendingFinish.timer);
    const timer = window.setTimeout(() => {
      pendingFinish = null;
      void (async () => {
        apply();
        await stopSignalRecording();
        renderCanvas();
        renderProps();
      })();
    }, delay);
    pendingFinish = { apply, priority, timer };
  }

  /**
   * 开始录制。mode:
   * - hid：只监听按键边沿
   * - atvv：只等 ATVV 语音事件
   * - auto：两条一起听
   */
  async function startSignalRecording(
    hotspot: DeviceHotspot,
    mode: "hid" | "atvv" | "auto",
  ): Promise<void> {
    // 只有当「正在录的是别的热点」时才需要清场；
    // 这里无条件 stop 会把 startUnifiedRecording 刚设好的状态和哨兵一起清掉。
    if (recordingId !== null && recordingId !== hotspot.id) {
      await stopSignalRecording();
    }
    // 录制时只观察：别让这个键绑定的动作真的打到前台程序里。
    await invoke("kd_set_dispatch_muted", { muted: true }).catch(() => undefined);
    recordingId = hotspot.id;
    // 每次开始录制清掉上一次的“已识别”标记，首次收到信号时识别型号。
    adoptTried = false;
    recordCandidates = [];
    lastRecordHint = "";
    recordingHint = "正在等待信号…";
    renderProps();

    let hidReady = false;
    if (mode !== "atvv") {
      try {
        await invoke("kd_start_signal_watch");
        hidReady = true;
      } catch (error) {
        recordingHint = L(`HID 监听失败：${String(error)}`, `HID watch failed: ${String(error)}`);
      }
      // 同一个键可能同时来 VK 和 usage（滤镜上报）。先等一小会儿，
      // 有 usage 就用 usage（档案存的就是它），没有才退回 VK。
      let pendingVk: { code: number; timer: number } | null = null;
      recordingUnlisten = await listen<number>("kd-signal", (event) => {
        const code = recordedUsageFromVk(Number(event.payload));
        noteCandidate({ signal: "hid", usage: code, source: "vk" });
        if (unified) {
          noteUnifiedSignal(unified, code, "vk");
          unified.downAt ??= Date.now();
          return;
        }
        if (pendingVk !== null) window.clearTimeout(pendingVk.timer);
        const timer = window.setTimeout(() => {
          pendingVk = null;
          scheduleFinish(() => markRecorded(hotspot, "hid", code, "vk"), "vk");
        }, 80);
        pendingVk = { code, timer };
      });
      // 原始输入：Windows 没把按键翻译成 VK 时只有这条路能录到。
      await withTimeout(invoke("kd_stop_raw_signal_watch"), 800, undefined);
      await invoke("kd_start_raw_signal_watch", { address: null }).catch((error) => {
        recordingHint = L(`原始输入监听失败：${String(error)}`, `Raw input watch failed: ${String(error)}`);
      });
      recordingRawUnlisten = await listen<{
        kind?: string;
        vk?: number;
        down?: boolean;
        hex?: string;
        index?: number;
        usage?: number;
        page?: number;
      }>("kd-signal-raw", (event) => {
        const payload = event.payload;
        if (payload.kind === "usage") {
          if (pendingVk !== null) {
            window.clearTimeout(pendingVk.timer);
            pendingVk = null;
          }
          const usage = Number(payload.usage ?? 0);
          const page = Number(payload.page ?? 0) || undefined;
          if (payload.down) noteCandidate({ signal: "hid", usage, page, source: "usage" });
          if (unified) {
            if (payload.down) {
              unified.hits += 1;
              noteUnifiedSignal(unified, usage, "usage", page);
              unified.voiceHeld = true;
              if (unifiedTimer !== null) {
                window.clearTimeout(unifiedTimer);
                unifiedTimer = null;
              }
              if (unified.pressLineTimer !== undefined) {
                window.clearTimeout(unified.pressLineTimer);
                unified.pressLineTimer = undefined;
              }
              unified.downAt = Date.now();
              unified.framesAtDown = unified.frames;
              logPressLine(unified, L(`监测到遥控器键按下（page ${page === undefined ? "?" : "0x" + page.toString(16).toUpperCase()} · usage 0x${usage.toString(16).toUpperCase()}）`, `Remote key down (page ${page === undefined ? "?" : "0x" + page.toString(16).toUpperCase()} · usage 0x${usage.toString(16).toUpperCase()})`));
            } else if (unified.usage === usage) {
              unified.voiceHeld = false;
              unified.upAt = Date.now();
              if (!unified.releaseLogged) {
                unified.releaseLogged = true;
                pushRecordLine(L("监测到遥控器键弹起", "Remote key up"));
              }
              window.setTimeout(() => {
                void finishUnified(hotspot);
              }, 250);
            }
            return;
          }
          if (!payload.down) return;
          scheduleFinish(() => markRecorded(hotspot, "hid", usage, "usage", page), "usage");
          return;
        }
        if (payload.kind === "hid-index") {
          const index = Number(payload.index ?? 0);
          if (payload.down) noteCandidate({ signal: "hid", usage: index, source: "index" });
          if (unified) {
            if (payload.down) {
              unified.hits += 1;
              noteUnifiedSignal(unified, index, "index");
              unified.downAt = Date.now();
              unified.framesAtDown = unified.frames;
              pushRecordLine(L(`监测到遥控器键按下（槽位 ${index}）`, `Remote key down (slot ${index})`));
            } else if (unified.usage === index) {
              unified.upAt = Date.now();
              pushRecordLine(L("监测到遥控器键弹起", "Remote key up"));
              window.setTimeout(() => {
                void finishUnified(hotspot);
              }, 250);
            }
            return;
          }
          if (!payload.down) return;
          scheduleFinish(() => markRecorded(hotspot, "hid", index, "index"), "index");
          return;
        }
        if (payload.kind === "voice") {
          if (payload.down) noteCandidate({ signal: "atvv", source: "atvv" });
          if (!unified) return;
          if (payload.down) {
            unified.hits += 1;
            unified.atvv = true;
            if (!unified.voiceDown) {
              unified.voiceDown = true;
              pushRecordLine(L("监测到遥控器键按下（语音键）", "Remote key down (voice key)"));
            }
          } else if (unified.voiceDown) {
            unified.voiceDown = false;
            if (!unified.releaseLogged) {
              unified.releaseLogged = true;
              pushRecordLine(L("监测到遥控器键弹起（语音键）", "Remote key up (voice key)"));
            }
            // 真实松开边沿：稍等一下让最后几帧音频进来，然后结算。
            window.setTimeout(() => {
              if (unified) void finishUnified(hotspot);
            }, 300);
          }
          return;
        }
        if (payload.kind === "hid" || payload.kind === "atvv") {
          // 普通 HID 报文（例如快门键的 03000200）不是语音键，只提示收到了什么。
          if (payload.kind === "hid") {
            recordingHint = L(`收到 HID 报文 ${payload.hex ?? ""}`, `HID report received ${payload.hex ?? ""}`);
            renderProps();
            return;
          }
          if (unified) {
            noteCandidate({ signal: "atvv", source: "atvv" });
            // 语音键常常不产生 usage 边沿，只能靠 ATVV 报文判断：
            // 收到就记「这是语音键」，报文停 1.2 秒视为松手，再结算。
            unified.atvv = true;
            unified.lastAtvv = Date.now();
            const capture = unified;
            capture.voiceHeard = true;
            if (!capture.voiceDown) {
              capture.voiceDown = true;
              if (!capture.loggedDown && capture.pressLineTimer === undefined) {
                // usage 边沿比音频慢几十毫秒：先等它，等不到再写 ATVV 这条。
                capture.pressLineTimer = window.setTimeout(() => {
                  const current = unified;
                  if (!current) return;
                  current.pressLineTimer = undefined;
                  logPressLine(current, L("监测到遥控器键按下（语音键 · ATVV）", "Remote key down (voice key · ATVV)"));
                }, 150);
              }
            }
            // 已经写过按下时，语音这行立刻补上；否则等按下那行写完再补。
            if (capture.loggedDown && !capture.voiceLogged) {
              capture.voiceLogged = true;
              pushRecordLine(L("监测到语音输入", "Voice input detected"));
            }
            if (unifiedTimer !== null) window.clearTimeout(unifiedTimer);
            const scheduleAtvvFallback = (): void => {
              unifiedTimer = window.setTimeout(() => {
                unifiedTimer = null;
                const capture = unified;
                if (!capture) return;
                // 底层报文明确看到语音键还按着：不能当成松手，继续等。
                if (capture.voiceHeld) {
                  scheduleAtvvFallback();
                  return;
                }
                if (capture.voiceDown) {
                  // 没收到真实 MIC_CLOSE 才用静默兜底，避免重复两行。
                  capture.voiceDown = false;
                  if (!capture.releaseLogged) {
                    capture.releaseLogged = true;
                    pushRecordLine(L("监测到遥控器键弹起（语音键 · 兜底）", "Remote key up (voice key · fallback)"));
                  }
                }
                void finishUnified(hotspot, L("松开后没有收到音频帧", "No audio frames after release"));
              }, 1200);
            };
            scheduleAtvvFallback();
            return;
          }
          recordingHint = L(`收到 ATVV 报文 ${payload.hex ?? ""}`, `ATVV report received ${payload.hex ?? ""}`);
          renderProps();
          return;
        }
        if (unified) {
          const rawVk = Number(payload.vk ?? 0);
          const code = recordedUsageFromVk(rawVk);
          if (payload.down) {
            unified.hits += 1;
            noteUnifiedSignal(unified, code, "vk");
            unified.downAt = Date.now();
            unified.framesAtDown = unified.frames;
            if (!unified.loggedDown) {
              unified.loggedDown = true;
              pushRecordLine(L(`监测到遥控器键按下（vk 0x${rawVk.toString(16).toUpperCase()}）`, `Remote key down (vk 0x${rawVk.toString(16).toUpperCase()})`));
            }
          } else if (unified.usage === code) {
            pushRecordLine(L("监测到遥控器键弹起", "Remote key up"));
            unified.upAt = Date.now();
            window.setTimeout(() => {
              void finishUnified(hotspot);
            }, 250);
          }
          return;
        }
        if (!payload.down) return;
        void (async () => {
          markRecorded(hotspot, "hid", recordedUsageFromVk(Number(payload.vk)));
          await stopSignalRecording();
        })();
      });
    }

    if (mode !== "hid") {
      try {
        const devices = await invoke<{ id: string; name: string }[]>("kd_voice_devices");
        if (devices.length === 0) {
          recordingHint = L("没有找到 ATVV 遥控器", "No ATVV remote found");
          if (mode === "atvv") {
            await stopSignalRecording();
            props.innerHTML = `<div class="row-note">${L("没有找到 ATVV 遥控器：先配对，再按住「返回 + 主页」进入配对模式。", "No ATVV remote found: pair it first, then hold Back + Home to enter pairing mode.")}</div>`;
            return;
          }
        } else {
          const before = await invoke<{ connected?: boolean }>("kd_voice_status").catch(
            () => ({ connected: false }),
          );
          recordingOwnsVoice = !before?.connected;
          if (recordingOwnsVoice) {
            await invoke("kd_voice_start", {
              deviceId: devices[0].id,
              deviceName: devices[0].name,
            });
          }
          recordingHint =
            mode === "auto"
              ? "正在等待信号…（HID + ATVV 双通道）"
              : L(`已连接 ${devices[0].name}，等待语音键…`, `Connected to ${devices[0].name}, waiting for the voice key…`);
          recordingVoiceUnlisten = await listen<{ state: string }>("kd-voice", (event) => {
            const voiceState = event.payload.state;
            if (unified && (voiceState === "idle" || voiceState === "closed")) {
              window.setTimeout(() => {
                if (unified) void finishUnified(hotspot);
              }, 600);
              return;
            }
            if (voiceState !== "opening") return;
            // 统一直录时语音键按下只是「这是语音键」的线索，要等松手再结算，
            // 否则已经配成语音键的按键一按下录制就退出了。
            if (unified) {
              unified.atvv = true;
              // 这里只是报文，不算音频帧。
              if (!unified.voiceDown) {
                unified.voiceDown = true;
                pushRecordLine(L("监测到遥控器键按下（语音键 · ATVV）", "Remote key down (voice key · ATVV)"));
              }
              return;
            }
            void (async () => {
              markRecorded(hotspot, "atvv");
              await stopSignalRecording();
            })();
          });
        }
      } catch (error) {
        recordingHint = L(`ATVV 监听失败：${String(error)}`, `ATVV watch failed: ${String(error)}`);
      }
    }

    if (!hidReady && mode === "hid") recordingHint = L("HID 监听没能启动", "HID watch did not start");
    renderProps();
  }

    function persist(): Promise<void> {
        const device = current();
        if (!device)
            return Promise.resolve();
        return invoke("kd_set_custom_device_buttons", {
            id: device.id,
            buttons: device.buttons ?? [],
        }).then(() => undefined).catch((error) => {
            props.innerHTML = `<div class="row-note">保存失败：${String(error)}</div>`;
        });
    }

    function renderList() {
        itemsEl.innerHTML = devices
            .map((device) => `
          <div class="list-item${device.id === selectedId ? " active" : ""}" data-device="${device.id}">
            <span class="list-name">${device.name}</span>
            <span class="macro-count">${(device.buttons ?? []).length}</span>
            <span class="list-tools">
              <span class="list-tool" data-rename="${device.id}" title="重命名">✎</span>
              <span class="list-tool" data-remove="${device.id}" title="删除">✕</span>
            </span>
          </div>`)
            .join("");
        for (const item of itemsEl.querySelectorAll("[data-device]"))
            item.addEventListener("click", (event) => {
                if ((event.target as HTMLElement | null)?.closest(".list-tool"))
                    return;
                void selectDevice((item as HTMLElement).dataset.device ?? "");
            });
        for (const tool of itemsEl.querySelectorAll("[data-rename]"))
            tool.addEventListener("click", (event) => {
                event.stopPropagation();
                startRename((tool as HTMLElement).dataset.rename ?? "");
            });
        for (const tool of itemsEl.querySelectorAll("[data-remove]"))
            tool.addEventListener("click", (event) => {
                event.stopPropagation();
                void removeDevice((tool as HTMLElement).dataset.remove ?? "");
            });
    }

    async function selectDevice(id: any) {
        await stopSignalRecording();
        selectedId = id;
        selectedIndex = -1;
        // 换设备要重新按图片比例定尺寸，不能沿用上一个设备的缓存。
        canvasRatio = 0;
        canvas.style.width = "";
        canvas.style.height = "";
        renderList();
        const device = current();
        if (!device) {
            canvas.innerHTML = `<div class="dev-empty">先在左侧选择或添加一个自定义遥控器</div>`;
            bar.innerHTML = "";
            props.innerHTML = `<div class="row-note">内置机型的热点由程序内置，不能在这里编辑。</div>`;
            return;
        }
        try {
            photo = await invoke("kd_device_photo", { id });
        }
        catch {
            photo = "";
        }
        renderCanvas();
        renderBar();
        renderProps();
        renderProps();
    }

    function shapeBox(hotspot: any) {
        if (hotspot.kind === "circle") {
            const r = hotspot.r ?? 0.05;
            return {
                left: (hotspot.cx ?? 0.5) - r,
                top: (hotspot.cy ?? 0.5) - r,
                width: r * 2,
                height: r * 2,
            };
        }
        if (hotspot.kind === "sector") {
            const r = hotspot.r_out ?? 0.1;
            return {
                left: (hotspot.cx ?? 0.5) - r,
                top: (hotspot.cy ?? 0.5) - r,
                width: r * 2,
                height: r * 2,
            };
        }
        return {
            left: hotspot.x ?? 0.4,
            top: hotspot.y ?? 0.4,
            width: hotspot.w ?? 0.2,
            height: hotspot.h ?? 0.1,
        };
    }

    function sectorPath(hotspot: any, width: any, height: any) {
        const cx = (hotspot.cx ?? 0.5) * width;
        const cy = (hotspot.cy ?? 0.5) * height;
        const rOut = (hotspot.r_out ?? 0.1) * width;
        const rIn = (hotspot.r_in ?? 0.05) * width;
        const a1 = ((hotspot.start ?? 0) * Math.PI) / 180;
        const a2 = ((hotspot.end ?? 90) * Math.PI) / 180;
        const span = ((((hotspot.end ?? 90) - (hotspot.start ?? 0)) % 360) + 360) % 360;
        const large = span > 180 ? 1 : 0;
        const p = (radius: number, angle: number) =>
            `${cx + radius * Math.cos(angle)} ${cy + radius * Math.sin(angle)}`;
        return `M ${p(rOut, a1)} A ${rOut} ${rOut} 0 ${large} 1 ${p(rOut, a2)} L ${p(rIn, a2)} A ${rIn} ${rIn} 0 ${large} 0 ${p(rIn, a1)} Z`;
    }

    function renderCanvas() {
        const device = current();
        if (!device || !photo) {
            const deviceId = device?.id ?? selectedId;
            canvas.innerHTML = `<div class="dev-empty">
        <div>这个设备还没有遥控器图片</div>
        <button class="btn" id="pick-photo">选择图片</button>
      </div>`;
            canvas.querySelector("#pick-photo")?.addEventListener("click", () => {
                void (async () => {
                    const file = await open({
                        title: L("选择遥控器图片", "Choose remote picture"),
                        multiple: false,
                        filters: [{ name: L("图片", "Images"), extensions: ["png", "jpg", "jpeg"] }],
                    });
                    if (!file || typeof file !== "string")
                        return;
                    try {
                        await invoke("kd_set_device_photo", { id: deviceId, photo: file });
                        await selectDevice(deviceId);
                    }
                    catch (error) {
                        props.innerHTML = `<div class="row-note">设置图片失败：${String(error)}</div>`;
                    }
                })();
            });
            return;
        }
        const rect = canvas.getBoundingClientRect();
        const width = Math.max(1, rect.width);
        const height = Math.max(1, rect.height);
        canvasW = width;
        canvasH = height;
        canvas.innerHTML = `
      <img src="${photo}" alt="遥控器" />
      ${(device.buttons ?? [])
            .map((hotspot, index) => {
            if (hotspot.kind === "sector") {
                const tone = hotspotTone(hotspot);
                const color = tone.stroke;
                const cx = (hotspot.cx ?? 0.5) * width;
                const cy = (hotspot.cy ?? 0.5) * height;
                const mid = ((((hotspot.start ?? 0) + (hotspot.end ?? 90)) / 2) * Math.PI) / 180;
                const midRadius = (((hotspot.r_in ?? 0.05) + (hotspot.r_out ?? 0.1)) / 2) * width;
                return `<svg class="dev-sector${index === selectedIndex ? " selected" : ""}"
                         viewBox="0 0 ${width} ${height}" preserveAspectRatio="none"
                         data-hotspot="${index}">
                      <path d="${sectorPath(hotspot, width, height)}"
                            style="fill:${tone.fill};stroke:${tone.stroke}" />
                      ${hotspot.icon
                    ? iconMarkup(hotspot.icon, color, 14).replace("<svg ", `<svg x="${cx + midRadius * Math.cos(mid) - 7}"
                                   y="${cy + midRadius * Math.sin(mid) - 7}" `)
                    : ""}
                    </svg>`;
            }
            const box = shapeBox(hotspot);
            const tone = hotspotTone(hotspot);
            const color = tone.stroke;
            if (hotspot.kind === "circle") {
                // 用像素定圆：宽高相等才不会被画布比例拉成椭圆。
                const rPx = (hotspot.r ?? 0.05) * canvasW;
                const cxPx = (hotspot.cx ?? 0.5) * canvasW;
                const cyPx = (hotspot.cy ?? 0.5) * canvasH;
                return `<div class="dev-hotspot circle${index === selectedIndex ? " selected" : ""}"
                         data-hotspot="${index}"
                         style="left:${cxPx - rPx}px;top:${cyPx - rPx}px;
                                width:${rPx * 2}px;height:${rPx * 2}px;
                                border-color:${color};background:${tone.fill}">
                    ${iconMarkup(hotspot.icon, color)}
                  </div>`;
            }
            const boxPx = Math.min(box.width * canvasW, box.height * canvasH);
            const cornerPx = Math.round((hotspot.radius ?? 0) * boxPx);
            return `<div class="dev-hotspot${index === selectedIndex ? " selected" : ""}"
                       data-hotspot="${index}"
                       style="left:${box.left * 100}%;top:${box.top * 100}%;
                              width:${box.width * 100}%;height:${box.height * 100}%;
                              border-radius:${cornerPx}px;
                              border-color:${color};background:${tone.fill}">
                    ${iconMarkup(hotspot.icon, color)}
                  </div>`;
        })
            .join("")}`;
        for (const el of canvas.querySelectorAll("[data-hotspot]")) {
            el.addEventListener("click", (event) => {
                event.stopPropagation();
                selectedIndex = Number((el as HTMLElement).dataset.hotspot);
                renderCanvas();
                renderProps();
            });
            el.addEventListener("pointerdown", (event) => {
                event.stopPropagation();
                event.preventDefault();
                startDrag(event as PointerEvent, Number((el as HTMLElement).dataset.hotspot), el as HTMLElement);
            });
        }
        // 图片加载完再按比例定尺寸，然后用新尺寸重画热点。
        const img = canvas.querySelector("img");
        if (img) {
            const apply = () => {
                if (img.naturalWidth > 0 && canvasRatio !== img.naturalWidth / img.naturalHeight) {
                    canvasRatio = img.naturalWidth / img.naturalHeight;
                    sizeCanvasToImage(img.naturalWidth, img.naturalHeight);
                    // 先拿到新尺寸再决定是否要夹坐标
                    const sized = canvas.getBoundingClientRect();
                    canvasW = Math.max(1, sized.width);
                    canvasH = Math.max(1, sized.height);
                    // 尺寸确定后把历史数据里越界的热点收回画布。
                    const box = canvas.getBoundingClientRect();
                    canvasW = Math.max(1, box.width);
                    canvasH = Math.max(1, box.height);
                    let fixed = false;
                    for (const hotspot of device.buttons ?? []) {
                        const before = JSON.stringify([hotspot.x, hotspot.y, hotspot.cx, hotspot.cy, hotspot.w, hotspot.h]);
                        clampInside(hotspot);
                        if (before !== JSON.stringify([hotspot.x, hotspot.y, hotspot.cx, hotspot.cy, hotspot.w, hotspot.h]))
                            fixed = true;
                    }
                    if (fixed)
                        persist();
                    window.setTimeout(() => renderCanvas(), 0);
                }
            };
            if (img.complete)
                apply();
            else
                img.addEventListener("load", apply, { once: true });
        }
    }

    function ensureCanvasSized() {
        const img = canvas.querySelector("img");
        if (!img || img.naturalWidth === 0)
            return;
        if (canvasRatio === img.naturalWidth / img.naturalHeight)
            return;
        canvasRatio = img.naturalWidth / img.naturalHeight;
        sizeCanvasToImage(img.naturalWidth, img.naturalHeight);
    }

    function startRename(id: any) {
        const device = devices.find((entry) => entry.id === id);
        const row = itemsEl.querySelector(`[data-device="${id}"]`);
        if (!device || !row)
            return;
        row.classList.add("editing");
        row.innerHTML = `<input class="list-rename" value="${device.name}" />`;
        const input = row.querySelector<HTMLInputElement>(".list-rename");
        input?.focus();
        input?.select();
        let done = false;
        const commit = (save: boolean): void => {
            if (done)
                return;
            done = true;
            const name = input?.value.trim() ?? "";
            if (!save || !name || name === device.name) {
                renderList();
                return;
            }
            device.name = name;
            void invoke("kd_rename_custom_device", { id, name })
                .then(() => {
                renderList();
                if (id === selectedId)
                    renderProps();
            })
                .catch((error) => {
                device.name = "";
                renderList();
                props.innerHTML = `<div class="row-note">重命名失败：${String(error)}</div>`;
            });
        };
        input?.addEventListener("keydown", (event) => {
            if (event.key === "Enter")
                commit(true);
            else if (event.key === "Escape")
                commit(false);
        });
        input?.addEventListener("blur", () => commit(true));
    }

    async function removeDevice(id: any) {
        const device = devices.find((entry) => entry.id === id);
        if (!device)
            return;
        // 确认框当前是异步 API，必须等用户的选择；同步 if(window.confirm(...))
        // 会把 Promise 当作真值，导致弹框刚出现设备就已经被删掉。
        const confirmed = await ask(
            L(`删除「${device.name}」？热点和录制状态都会一起删掉。`, `Delete "${device.name}"? Its hotspots and recordings will be removed too.`),
            {
                title: L("删除设备", "Delete device"),
                kind: "warning",
                okLabel: L("删除", "Delete"),
                cancelLabel: L("取消", "Cancel"),
            },
        );
        if (!confirmed)
            return;
        try {
            await invoke("kd_delete_custom_device", { id });
        }
        catch (error) {
            props.innerHTML = `<div class="row-note">删除失败：${String(error)}</div>`;
            return;
        }
        devices = devices.filter((entry) => entry.id !== id);
        if (selectedId === id) {
            await stopSignalRecording();
            selectedId = "";
            selectedIndex = -1;
            photo = "";
            canvas.innerHTML = `<div class="dev-empty">先在左侧选择或添加一个自定义遥控器</div>`;
            bar.innerHTML = "";
            props.innerHTML = `<div class="row-note">已删除该设备</div>`;
        }
        renderList();
        if (!selectedId && devices.length > 0)
            await selectDevice(devices[0].id);
    }

    function sizeCanvasToImage(width: any, height: any) {
        const host = canvas.parentElement;
        if (!host)
            return;
        const availableW = host.clientWidth;
        const availableH = host.clientHeight - 44; // 给底部按钮留位置
        if (availableW <= 0 || availableH <= 0)
            return;
        const ratio = width / height;
        let drawW = availableW;
        let drawH = drawW / ratio;
        if (drawH > availableH) {
            drawH = availableH;
            drawW = drawH * ratio;
        }
        canvas.style.width = `${Math.floor(drawW)}px`;
        canvas.style.height = `${Math.floor(drawH)}px`;
    }

  // ── 统一录制：短按 = 普通键；按住说话 = 语音键 ───────────────────────
  interface UnifiedCapture {
    usage?: number;
    /** 报告描述符/直读解析得到的 Usage Page；系统翻译的 VK 没有这个信息。 */
    page?: number;
    /** 这个信号是怎么来的：滤镜上报的 usage / Windows 翻译的 VK / HID 直读槽位。 */
    source?: "usage" | "vk" | "index";
    downAt?: number;
    upAt?: number;
    frames: number;
    /** 按键按下那一刻已有多少音频帧：只有按住期间新增的帧才算语音。 */
    framesAtDown?: number;
    atvv?: boolean;
    lastAtvv?: number;
    /** 收到的信号条数，面板上实时显示，便于判断监听有没有工作。 */
    hits: number;
    /** 最后一次收到任何信号的时间戳，用于「5 秒无消息」超时。 */
    lastAt: number;
    /** 语音键是否已按下（ATVV 控制通道没有 HID 边沿，只能自己按报文推）。 */
    voiceDown?: boolean;
    /** 一次按下只写一行日志（VK 和 usage 会重复上报）。 */
    loggedDown?: boolean;
    /** 底层报文里看到语音键仍按着（此时不能按 ATVV 静音兜底判松手）。 */
    voiceHeld?: boolean;
    /** 松手日志只写一次（usage 抬起 / ATVV 事件 / 静音兜底可能各来一次）。 */
    releaseLogged?: boolean;
    /** ATVV 的「按下」日志先缓一下，让带 usage 值的那条优先。 */
    pressLineTimer?: number;
    /** 已经收到过语音帧；语音那行只在「按下」之后写一次。 */
    voiceHeard?: boolean;
    voiceLogged?: boolean;
  }
  let unified: UnifiedCapture | null = null;
  let unifiedPoll: number | null = null;
  let unifiedTimer: number | null = null;
  let unifiedWatchdog: number | null = null;
  // 只读调试入口：排查录制卡住时用，不影响正常逻辑。
  const voxLog: string[] = [];
  (window as unknown as Record<string, unknown>).__voxLog = voxLog;
  const mark = (text: string): void => {
    voxLog.push(`${Date.now() % 100000} ${text}`);
  };

  (window as unknown as Record<string, unknown>).__voxRecordState = (): unknown => ({
    recordingId,
    unified: unified ? { hits: unified.hits, frames: unified.frames, idle: Date.now() - unified.lastAt } : null,
    lines: recordLines.length,
    watchdog: unifiedWatchdog,
  });

  /** 后台命令可能被 GATT 卡住，等不到结果就按兜底值继续，别让 UI 停住。 */
  function withTimeout<T>(task: Promise<T>, ms: number, fallback: T): Promise<T> {
    return Promise.race([
      task,
      new Promise<T>((resolve) => {
        window.setTimeout(() => resolve(fallback), ms);
      }),
    ]).catch(() => fallback);
  }

  /** 录制面板下方的消息文本（按下/弹起/语音）。 */
  let recordLines: string[] = [];

  /** 往录制面板下方追加一行消息，只更新那一块，不重画整个面板。 */
  function pushRecordLine(text: string): void {
    if (unified) unified.lastAt = Date.now();
    const stamp = new Date().toLocaleTimeString("zh-CN", { hour12: false });
    recordLines = [...recordLines, `${stamp}  ${text}`].slice(-8);
    const box = props.querySelector<HTMLElement>("#record-log");
    if (box) {
      box.innerHTML = recordLines.map((line) => `<div>${line}</div>`).join("");
      box.scrollTop = box.scrollHeight;
    } else {
      renderProps();
    }
  }

  /** 录制一个键：同时听按键边沿和 ATVV 音频，按结果自动归类。 */
  async function startUnifiedRecording(hotspot: DeviceHotspot): Promise<void> {
    mark("start: enter");
    await stopSignalRecording();
    mark("start: stopped old");
    recordLines = [];
    unified = { frames: 0, hits: 0, lastAt: Date.now() };
    recordingId = hotspot.id;
    lastRecordHint = "";
    recordingHint = L("请按一下遥控器按键；按住期间遥控器送出了麦克风音频才算语音键", "Press a key on the remote; while held, the remote must send microphone audio to count as the voice key");
    renderProps();
    mark("start: rendered");

    // 先挂哨兵再启动监听：监听如果抛错，也不会永远停在「正在录制」。
    if (unifiedWatchdog !== null) window.clearInterval(unifiedWatchdog);
    unifiedWatchdog = window.setInterval(() => {
      if (!unified) return;
      const idle = Date.now() - unified.lastAt;
      if (idle > 8000) {
        // 结算流程被后端卡住时，这里硬性收尾，避免一直停在「正在录制」。
        window.clearInterval(unifiedWatchdog ?? undefined);
        unifiedWatchdog = null;
        pushRecordLine(L("结算超时，已强制结束录制", "Settle timed out; recording was forced to end"));
        void stopSignalRecording();
        renderProps();
        return;
      }
      if (idle < 5000) return;
      void finishUnified(hotspot, L("5 秒内没有收到新的信号，录制已结束", "No new signal within 5 seconds; recording has ended"));
    }, 500);
    mark(`start: watchdog=${unifiedWatchdog}`);

    // 语音帧统计从录制一开始就打开：ATVV 连接可能要到下面的
    // startSignalRecording() 才建立，不能等连接好了才开始计数。
    try {
      await invoke("voice_detect_start", { deviceId: selectedId });
      unifiedPoll = window.setInterval(() => {
        void (async () => {
          if (!unified) return;
          try {
            const info = await invoke<{ frames?: number }>("voice_detect_status");
            if (Number(info?.frames ?? 0) > unified.frames)
              unified.frames = Number(info.frames ?? 0);
          } catch {
            // 轮询失败不影响按键录制。
          }
        })();
      }, 300);
    } catch {
      // 没有语音通道也能录普通键。
    }

    try {
      await startSignalRecording(hotspot, "auto");
    } catch (error) {
      pushRecordLine(L(`启动监听失败：${String(error)}`, `Failed to start watching: ${String(error)}`));
    }
    recordingHint = unifiedPoll
      ? L("请按一下遥控器按键；如果是语音键，按住说一句话再松开", "Press a key on the remote; if it is the voice key, hold it, say a sentence and release")
      : L("请按一下遥控器按键", "Press a key on the remote");
    renderProps();

  }

  /** 结算：有音频 → 语音键；只有短按 → 普通键。 */
  /** 写「按下」那一行；如果这期间已经收到语音帧，紧接着补「语音输入」一行。 */
  function logPressLine(capture: UnifiedCapture, text: string): void {
    if (capture.loggedDown) return;
    capture.loggedDown = true;
    pushRecordLine(text);
    if (capture.voiceHeard && !capture.voiceLogged) {
      capture.voiceLogged = true;
      pushRecordLine(L("监测到语音输入", "Voice input detected"));
    }
  }

  async function finishUnified(
    hotspot: DeviceHotspot,
    fallbackHint = "",
  ): Promise<void> {
    if (!unified) return;
    // 最迟 6 秒一定收尾：即使后面某一步命令卡住，也不会停在「正在录制」。
    const guard = window.setTimeout(() => {
      if (recordingId === hotspot.id) {
        void stopSignalRecording();
      }
    }, 6000);
    const capture = unified;
    unified = null;
    if (unifiedPoll !== null) {
      window.clearInterval(unifiedPoll);
      unifiedPoll = null;
    }
    // 多等一会儿，让松手瞬间的音频帧也能算进来。
    await new Promise((resolve) => setTimeout(resolve, 400));
    // 松手后补读一次统计，把最后几帧也算进来。识别本身同时接受 ATVV
    // 语音指示（不依赖计数），这样连接晚于录制开始也不会误判成普通键。
    try {
      const info = await withTimeout(
        invoke<{ frames?: number }>("voice_detect_status"),
        1500,
        { frames: 0 },
      );
      capture.frames = Math.max(capture.frames, Number(info?.frames ?? 0));
    } catch {
      // 读不到就按已有的帧数处理。
    }

    const duringHold = capture.frames - (capture.framesAtDown ?? 0);
    const voiceSignal = recordingShowsVoice(capture);
    if (!voiceSignal && capture.frames > 0 && duringHold <= 0) {
      recordingHint = L(`按住期间没有新的音频（共 ${capture.frames} 帧，都是按下之前的），按普通按键录制`, `No new audio while held (${capture.frames} frames in total, all from before the press); recording as a normal key`);
    }
    if (voiceSignal) {
      // 系统把语音键翻译成 F5（VK 0x74）时，这个值不是 HID usage。
      // 只有底层报文给出的真实 usage 才能写进 voice_usage；其余按 ATVV 键处理。
      const usage = realVoiceUsage(capture);
      try {
        await withTimeout(
          invoke("voice_key_apply", {
            deviceId: selectedId,
            usage,
            trigger: usage === null ? "atvv" : "usage",
          }),
          3000,
          undefined,
        );
        devices = await withTimeout(
          invoke<CustomDevice[]>("kd_list_custom_devices"),
          3000,
          devices,
        );
        // 上面刚重新读过设备列表，这里要改「重新读回来的那个热点」并落盘，
        // 否则只写了 role，卡片上看不到已录制。
        const fresh = devices
          .find((device) => device.id === selectedId)
          ?.buttons?.find(
            (button) => String(button.id ?? button.key ?? "") === hotspot.id,
          ) as DeviceHotspot | undefined;
        const target = fresh ?? hotspot;
        target.role = "voice";
        target.recorded = true;
        target.source = usage === null
          ? "atvv"
          : capture.source === "usage" ? "usage" : "vk";
        if (usage === null) {
          target.signal = "atvv";
          target.key = "atvv";
          // 之前误录成普通键时留下的 F5/usage 不能继续挂在语音键上。
          delete target.usage;
        } else {
          target.signal = "hid";
          target.usage = usage;
          target.key = `hid-${usage.toString(16).padStart(4, "0")}`;
          if (capture.source === "usage" && capture.page !== undefined) target.usage_page = capture.page;
          else delete target.usage_page;
        }
        // 等待保存完成，确保 role/key 的重命名先于结束录制落盘。
        await persist();
        const frameText = capture.frames > 0
          ? L(`${capture.frames} 帧音频`, `${capture.frames} audio frames`)
          : L("ATVV 语音事件", "ATVV voice event");
        recordingHint = usage === null
          ? L(`已识别为语音键（ATVV，${frameText}）`, `Detected as the voice key (ATVV, ${frameText})`)
          : L(`已识别为语音键（usage 0x${usage.toString(16).toUpperCase()}，${frameText}）`, `Detected as the voice key (usage 0x${usage.toString(16).toUpperCase()}, ${frameText})`);
        lastRecordHint = recordingHint;
      } catch (error) {
        recordingHint = L(`写入语音键失败：${String(error)}`, `Failed to save the voice key: ${String(error)}`);
      }
      recordCandidates = [];
      window.clearTimeout(guard);
      await stopSignalRecording();
      renderCanvas();
      renderProps();
      return;
    }

    if (capture.usage !== undefined) {
      recordCandidates = [];
      markRecorded(hotspot, "hid", capture.usage, capture.source ?? "usage", capture.page);
      window.clearTimeout(guard);
      await stopSignalRecording();
      renderCanvas();
      renderProps();
      return;
    }
    // 兜底：统一捕获里没有（例如抬起事件丢了），从收到的候选里按优先级自动挑一个。
    const chosen = pickBestCandidate(recordCandidates);
    recordCandidates = [];
    if (chosen) {
      markRecorded(hotspot, chosen.signal, chosen.usage, chosen.source, chosen.page);
      window.clearTimeout(guard);
      await stopSignalRecording();
      renderCanvas();
      renderProps();
      return;
    }

    window.clearTimeout(guard);
    await stopSignalRecording();
    // 只更新提示，不要替换整块面板，否则用户会以为界面坏了。
    const message = fallbackHint || L("没有收到信号，请再试一次", "No signal received; try again");
    recordingHint = message;
    pushRecordLine(message);
    renderProps();
  }

  /** 把图形整个收进画布：右上角是 (1,1)，允许范围内再夹一次坐标。 */
  function clampInside(hotspot: DeviceHotspot): void {
    // 画布还没量出真实尺寸（首次渲染、切设备瞬间）时绝不能夹：
    // 用 1px 当基准会把 r/w 算成半径本身，把热点全挤到边角并写回档案。
    if (canvasW < 40 || canvasH < 40)
      return;
    const w = canvasW;
    const h = canvasH;
    if (hotspot.kind === "rect") {
      hotspot.w = Math.max(MIN_SIZE_PX / w, Math.min(1, hotspot.w ?? 0.2));
      hotspot.h = Math.max(MIN_SIZE_PX / h, Math.min(1, hotspot.h ?? 0.2));
      hotspot.x = Math.max(0, Math.min(1 - hotspot.w, hotspot.x ?? 0));
      hotspot.y = Math.max(0, Math.min(1 - hotspot.h, hotspot.y ?? 0));
      return;
    }
    const rPx =
      (hotspot.kind === "circle" ? hotspot.r ?? 0.05 : hotspot.r_out ?? 0.1) * w;
    const rx = rPx / w;
    const ry = rPx / h;
    hotspot.cx = Math.max(rx, Math.min(1 - rx, hotspot.cx ?? 0.5));
    hotspot.cy = Math.max(ry, Math.min(1 - ry, hotspot.cy ?? 0.5));
  }

  /** 拖动热点：按住移动，松手后写回归一化坐标。 */
  function startDrag(event: PointerEvent, index: number, el: HTMLElement): void {
    const device = current();
    const hotspot = device?.buttons?.[index];
    if (!device || !hotspot)
      return;
    selectedIndex = index;
    // 拖动按画布当前的显示尺寸换算，别用渲染时缓存的像素尺寸。
    const rect = canvas.getBoundingClientRect();
    const width = Math.max(1, rect.width);
    const height = Math.max(1, rect.height);
    canvasW = width;
    canvasH = height;
    const startX = event.clientX;
    const startY = event.clientY;
    const baseX = hotspot.kind === "rect" ? (hotspot.x ?? 0) : (hotspot.cx ?? 0.5);
    const baseY = hotspot.kind === "rect" ? (hotspot.y ?? 0) : (hotspot.cy ?? 0.5);
    let moved = false;

    const applyStyle = (): void => {
      if (hotspot.kind === "sector") {
        const path = el.querySelector("path");
        if (path)
          path.setAttribute("d", sectorPath(hotspot, canvasW, canvasH));
        const text = el.querySelector("text");
        if (text) {
          const mid = ((((hotspot.start ?? 0) + (hotspot.end ?? 90)) / 2) * Math.PI) / 180;
          const midRadius = (((hotspot.r_in ?? 0.05) + (hotspot.r_out ?? 0.1)) / 2) * canvasW;
          text.setAttribute("x", String((hotspot.cx ?? 0.5) * canvasW + midRadius * Math.cos(mid)));
          text.setAttribute("y", String((hotspot.cy ?? 0.5) * canvasH + midRadius * Math.sin(mid)));
        }
        return;
      }
      if (hotspot.kind === "circle") {
        const rPx = (hotspot.r ?? 0.05) * canvasW;
        el.style.left = `${(hotspot.cx ?? 0.5) * canvasW - rPx}px`;
        el.style.top = `${(hotspot.cy ?? 0.5) * canvasH - rPx}px`;
        return;
      }
      const box = shapeBox(hotspot);
      el.style.left = `${box.left * 100}%`;
      el.style.top = `${box.top * 100}%`;
    };

    const onMove = (move: PointerEvent): void => {
      const dx = (move.clientX - startX) / width;
      const dy = (move.clientY - startY) / height;
      if (Math.abs(dx) > 0.002 || Math.abs(dy) > 0.002)
        moved = true;
      if (hotspot.kind === "rect") {
        hotspot.x = Math.max(0, Math.min(1 - (hotspot.w ?? 0), baseX + dx));
        hotspot.y = Math.max(0, Math.min(1 - (hotspot.h ?? 0), baseY + dy));
      } else {
        hotspot.cx = Math.max(0, Math.min(1, baseX + dx));
        hotspot.cy = Math.max(0, Math.min(1, baseY + dy));
      }
      applyStyle();
    };

    const onUp = (): void => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      if (moved) {
        clampInside(hotspot);
        persist();
        renderCanvas();
      }
      renderProps();
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  }

  /** 复制热点：在原图形右下方偏移 8px 放一份，并选中新的一份。 */
  function duplicateHotspot(hotspot: DeviceHotspot): void {
    const device = current();
    if (!device)
      return;
    const used = new Set((device.buttons ?? []).map((item) => item.id));
    let seq = (device.buttons ?? []).length + 1;
    while (used.has(`b${seq}`))
      seq += 1;
    const copy: DeviceHotspot = JSON.parse(JSON.stringify(hotspot));
    copy.id = `b${seq}`;
    copy.label = L(`${hotspot.label} 副本`, `${hotspot.label} copy`);
    copy.key = hotspot.key;
    ensureCanvasSized();
    const box = canvas.getBoundingClientRect();
    const dx = 8 / Math.max(1, box.width);
    const dy = 8 / Math.max(1, box.height);
    if (copy.kind === "rect") {
      copy.x = Math.min(1 - (copy.w ?? 0), (copy.x ?? 0) + dx);
      copy.y = Math.min(1 - (copy.h ?? 0), (copy.y ?? 0) + dy);
    } else {
      copy.cx = Math.min(1, (copy.cx ?? 0.5) + dx);
      copy.cy = Math.min(1, (copy.cy ?? 0.5) + dy);
    }
    clampInside(copy);

    device.buttons = [...(device.buttons ?? []), copy];
    selectedIndex = device.buttons.length - 1;
    persist();
    renderCanvas();
    renderProps();
    renderList();
  }

  function renderBar(): void {
    const device = current();
    if (!device) {
      bar.innerHTML = "";
      return;
    }
    bar.innerHTML = `
      <button class="btn" data-add-shape="rect">+ 矩形</button>
      <button class="btn" data-add-shape="circle">+ 圆形</button>
      <button class="btn" data-add-shape="sector">+ 扇形环</button>
      <button class="btn" id="change-photo">更换图片</button>`;
    bar.querySelector("#change-photo")?.addEventListener("click", () => {
      void (async () => {
        const file = await open({
          title: L("选择遥控器图片", "Choose remote picture"),
          multiple: false,
          filters: [{ name: L("图片", "Images"), extensions: ["png", "jpg", "jpeg", "webp"] }],
        });
        if (!file || typeof file !== "string") return;
        try {
          await invoke("kd_set_device_photo", { id: device.id, photo: file });
          await selectDevice(device.id);
        } catch (error) {
          props.innerHTML = `<div class="row-note">更换图片失败：${String(error)}</div>`;
        }
      })();
    });
    for (const button of bar.querySelectorAll<HTMLButtonElement>("[data-add-shape]"))
      button.addEventListener("click", () => {
        const kind = (button.dataset.addShape ?? "rect") as ShapeKind;
        // 现测量画布：图片刚加载完时缓存的尺寸可能是旧的。
        ensureCanvasSized();
        const box = canvas.getBoundingClientRect();
        const sizeW = Math.max(1, box.width);
        const sizeH = Math.max(1, box.height);
        const next = (device.buttons ?? []).length + 1;
        const hotspot: DeviceHotspot =
          kind === "circle"
            ? { id: `b${next}`, label: L(`圆形 ${next}`, `Circle ${next}`), kind, cx: 0.5, cy: 0.5, r: 15 / sizeW }
            : kind === "sector"
              ? {
                  id: `b${next}`,
                  label: L(`扇形环 ${next}`, `Arc ${next}`),
                  kind,
                  cx: 0.5,
                  cy: 0.4,
                  r_in: 15 / sizeW,
                  r_out: 40 / sizeW,
                  start: 0,
                  end: 90,
                }
              : {
                  id: `b${next}`,
                  label: L(`矩形 ${next}`, `Rect ${next}`),
                  kind,
                  x: 0.4,
                  y: 0.4,
                  w: 60 / sizeW,
                  h: 60 / sizeH,
                  radius: 0.12,
                };
        device.buttons = [...(device.buttons ?? []), hotspot];
        selectedIndex = device.buttons.length - 1;
        persist();
        renderCanvas();
        renderProps();
        renderList();
      });
  }


  function renderProps(): void {
    const device = current();
    if (!device) {
      props.innerHTML = `<div class="row-note">选择自定义遥控器后可编辑热点</div>`;
      return;
    }
    const hotspot = device.buttons?.[selectedIndex];
    if (!hotspot) {
      props.innerHTML = `
        <div class="prop-head" data-raw>${device.name}</div>
        <div class="row-note">点图片上的热点，或用下面的按钮新增一个。</div>
        `;
      return;
    }
    // 归一化值 ↔ 画布像素：编辑用整数像素，写盘用 0..1 分数。
    const toPx = (value: number | undefined, axis: "x" | "y"): number =>
      Math.round((value ?? 0) * (axis === "x" ? canvasW : canvasH));
    const fromPx = (value: number, axis: "x" | "y"): number =>
      Math.max(0, Math.min(1, value / (axis === "x" ? canvasW : canvasH)));

    const field = (key: keyof DeviceHotspot, label: string, axis: "x" | "y" = "x") => `
      <label class="prop-row">
        <span>${label}</span>
        <input type="number" step="1" data-field="${key}" data-axis="${axis}"
               value="${toPx(hotspot[key] as number, axis)}" />
      </label>`;

    const isVoice = (hotspot.role ?? (hotspot.id === "mic" || hotspot.key === "mic" ? "voice" : "normal")) === "voice";
    const tabBar = `
      <div class="prop-tabs">
        <button class="prop-tab${propsTab === "shape" ? " active" : ""}" data-tab="shape">热点属性</button>
        <button class="prop-tab${propsTab === "record" ? " active" : ""}" data-tab="record">信号录制</button>
      </div>`;
    props.innerHTML = `
      ${tabBar}
      ${
        propsTab === "record"
          ? `<div class="prop-tab-body">
             <button class="btn record-btn${recordingId === hotspot.id ? " recording" : ""}" id="record-signal"
                     title="${recordingId === hotspot.id ? "再次点击停止录制" : "开始录制信号"}">
               ${recordingId === hotspot.id ? `<span class="rec-dot"></span>${L("正在录制", "Recording")}` : "录制信号"}
             </button>
             <div class="row-note">${recordingId === hotspot.id ? (recordingHint || L("正在等待信号…", "Waiting for signal…")) : lastRecordHint}</div>
             <div class="record-log" id="record-log">${recordLines.map((line) => `<div>${line}</div>`).join("")}</div>
             <div class="row-note" id="record-hint" hidden></div>
             <div class="prop-grid">
               <div class="prop-row">
                 <span>按钮用途</span>
                 <span class="prop-readonly" id="hotspot-role-readout">
                   ${isVoice ? "语音键" : "普通键"}
                   <em>${isVoice ? "按住时检测到语音" : "按检测到的信号自动判定"}</em>
                 </span>
               </div>
               ${
                 isVoice
                   ? `<label class="prop-row">
                 <span>语音用法</span>
                 <select id="voice-click">
                   <option value="hold"${(hotspot.voiceMode ?? (hotspot.voiceClick ? "click" : "hold")) === "hold" ? " selected" : ""}>长按说话</option>
                   <option value="click"${(hotspot.voiceMode ?? (hotspot.voiceClick ? "click" : "hold")) === "click" ? " selected" : ""}>按一下开始/停止</option>
                   <option value="both"${(hotspot.voiceMode ?? (hotspot.voiceClick ? "click" : "hold")) === "both" ? " selected" : ""}>两者都支持</option>
                 </select>
               </label>`
                   : ""
               }
             </div>
             <div class="row-note">${describeSignal(hotspot)}</div>
           </div>`
          : `<div class="prop-tab-body">
      <div class="row-note">坐标原点在图片左上角；超出画布的数值会自动收回。</div>
      <div class="prop-grid">
        <label class="prop-row">
          <span>图标</span>
          <button class="icon-trigger" id="icon-trigger">${hotspot.icon ? iconMarkup(hotspot.icon, "#141414", 18) : "选择图标"}</button>
        </label>
        <label class="prop-row">
          <span>名称</span>
          <input type="text" data-field="label" value="${hotspot.label}" />
        </label>
      </div>
      ${
        hotspot.kind === "rect"
          ? `<div class="prop-grid">
              ${field("x", "X", "x")}${field("y", "Y", "y")}
              ${field("w", "宽", "x")}${field("h", "高", "y")}
              <label class="prop-row"><span>圆角</span>
                <input type="number" step="1" data-field="radius" data-corner="1"
                       value="${Math.round((hotspot.radius ?? 0) * Math.min((hotspot.w ?? 0) * canvasW, (hotspot.h ?? 0) * canvasH))}" />
              </label>
            </div>`
          : hotspot.kind === "circle"
            ? `<div class="prop-grid">
                ${field("cx", "中心 X", "x")}${field("cy", "中心 Y", "y")}
                ${field("r", "半径", "x")}
              </div>`
            : `<div class="prop-grid">
                ${field("cx", "中心 X", "x")}${field("cy", "中心 Y", "y")}
                ${field("r_in", "内半径", "x")}${field("r_out", "外半径", "x")}
                <label class="prop-row"><span>起始角度</span>
                  <input type="number" step="1" data-field="start" data-angle="1"
                         value="${Math.round(hotspot.start ?? 0)}" /></label>
                <label class="prop-row"><span>结束角度</span>
                  <input type="number" step="1" data-field="end" data-angle="1"
                         value="${Math.round(hotspot.end ?? 90)}" /></label>
              </div>`
      }
      </div>`
      }
      <div class="prop-actions">
        <button class="btn" id="prop-duplicate">复制热点</button>
        <button class="btn" id="prop-delete">删除热点</button>
      </div>`;

    for (const tab of props.querySelectorAll<HTMLElement>(".prop-tab")) {
      tab.addEventListener("click", () => {
        const next = (tab.dataset.tab ?? "shape") as "shape" | "record";
        if (next === propsTab) return;
        propsTab = next;
        renderProps();
      });
    }

    for (const input of props.querySelectorAll<HTMLInputElement>("[data-field]")) {
      input.addEventListener("change", () => {
        const key = input.dataset.field as keyof DeviceHotspot;
        if (key === "label" || key === "key" || key === "icon") {
          (hotspot[key] as string) = input.value;
        } else if (key === "usage") {
          // 手填键值等同于录到信号，颜色跟着变；清零则回到未录制。
          const usage = Number(input.value);
          hotspot.usage = Number.isFinite(usage) ? usage : 0;
          hotspot.recorded = (hotspot.usage ?? 0) > 0;
        } else if (input.dataset.corner) {
          const shortSide = Math.min((hotspot.w ?? 0) * canvasW, (hotspot.h ?? 0) * canvasH) || 1;
          hotspot.radius = Math.max(0, Math.min(0.5, Number(input.value) / shortSide));
        } else if (input.dataset.angle) {
          (hotspot[key] as number) = Number(input.value);
        } else {
          const axis = (input.dataset.axis ?? "x") as "x" | "y";
          const size = axis === "x" ? canvasW : canvasH;
          const value = fromPx(Number(input.value), axis);
          const minSize = MIN_SIZE_PX / size;
          const minRadius = MIN_RADIUS_PX / canvasW;
          if (key === "w" || key === "h")
            (hotspot[key] as number) = Math.max(minSize, value);
          else if (key === "r")
            hotspot.r = Math.max(minRadius, value);
          else if (key === "r_out")
            hotspot.r_out = Math.max((hotspot.r_in ?? 0) + minRadius, value);
          else if (key === "r_in")
            hotspot.r_in = Math.min(
              Math.max(0, value),
              Math.max(0, (hotspot.r_out ?? 0) - minRadius),
            );
          else
            (hotspot[key] as number) = value;
          clampInside(hotspot);
        }
        persist();
        renderCanvas();
        renderProps();
        renderList();
      });
    }
    props.querySelector("#voice-click")?.addEventListener("change", (event) => {
      const mode = (event.target as HTMLSelectElement).value as "hold" | "click" | "both";
      hotspot.voiceMode = mode;
      // 旧字段同步写一份，避免老版本读到不一致的状态
      hotspot.voiceClick = mode !== "hold";
      persist();
      renderProps();
    });
    props.querySelector("#record-signal")?.addEventListener("click", () => {
      void (async () => {
        if (recordingId === hotspot.id) {
          await stopSignalRecording();
          return;
        }
        // 一个按钮搞定：短按记为普通键，按住说话记为语音键。
        try {
          await startUnifiedRecording(hotspot);
        } catch (error) {
          mark(`start failed: ${String(error)}`);
          pushRecordLine(L(`录制启动失败：${String(error)}`, `Failed to start recording: ${String(error)}`));
          await stopSignalRecording();
        }
      })();
    });

    props.querySelector("#icon-trigger")?.addEventListener("click", () => {
      openIconPicker(hotspot);
    });
    props.querySelector("#prop-duplicate")?.addEventListener("click", () => {
      duplicateHotspot(hotspot);
    });
    props.querySelector("#prop-delete")?.addEventListener("click", () => {
      device.buttons?.splice(selectedIndex, 1);
      selectedIndex = -1;
      persist();
      renderCanvas();
      renderProps();
      renderList();
    });

  }

  /** 图标选择器：分组 + 搜索 + 多行多列点选。 */
  let pickerEl: HTMLDivElement | null = null;

  function buildPicker(): HTMLDivElement {
    const overlay = document.createElement("div");
    overlay.className = "icon-picker";
    overlay.innerHTML = `
      <div class="icon-picker-panel">
        <div class="icon-picker-head">
          <span>选择图标</span>
          <input class="icon-search" id="icon-search" placeholder="搜索（英文关键词）" />
          <button class="btn" id="icon-close">关闭</button>
        </div>
        <div class="icon-cats" id="icon-cats"></div>
        <div class="icon-grid" id="icon-grid"></div>
      </div>`;
    document.body.appendChild(overlay);
    return overlay;
  }

  function openIconPicker(hotspot: DeviceHotspot): void {
    pickerEl ??= buildPicker();
    pickerEl.classList.add("open");
    const grid = pickerEl.querySelector<HTMLDivElement>("#icon-grid")!;
    const cats = pickerEl.querySelector<HTMLDivElement>("#icon-cats")!;
    const search = pickerEl.querySelector<HTMLInputElement>("#icon-search")!;
    search.value = "";

    let activeGroup = 0;

    const paint = (): void => {
      const keyword = search.value.trim().toLowerCase();
      const items = keyword
        ? ICON_GROUPS.flatMap((group) => group.icons).filter((icon) =>
            `${icon.id} ${icon.name}`.toLowerCase().includes(keyword),
          )
        : (ICON_GROUPS[activeGroup]?.icons ?? []);
      grid.innerHTML = items
        .map(
          (icon) =>
            `<button class="icon-cell" data-icon="${icon.id}" title="${icon.name}">
               ${iconMarkup(icon.id, "#141414", 20)}
             </button>`,
        )
        .join("");
      for (const cell of grid.querySelectorAll<HTMLButtonElement>("[data-icon]"))
        cell.addEventListener("click", () => {
          hotspot.icon = cell.dataset.icon ?? "";
          persist();
          close();
          renderCanvas();
          renderProps();
        });
    };

    const close = (): void => {
      pickerEl?.classList.remove("open");
    };

    cats.innerHTML = ICON_GROUPS.map(
      (group, index) =>
        `<button class="icon-cat${index === activeGroup ? " active" : ""}" data-cat="${index}">${group.name}</button>`,
    ).join("");
    for (const button of cats.querySelectorAll<HTMLButtonElement>("[data-cat]"))
      button.addEventListener("click", () => {
        activeGroup = Number(button.dataset.cat);
        search.value = "";
        for (const other of cats.querySelectorAll<HTMLButtonElement>("[data-cat]"))
          other.classList.toggle("active", other === button);
        paint();
      });

    search.oninput = () => paint();
    pickerEl.querySelector("#icon-close")!.addEventListener("click", close);
    pickerEl.onclick = (event) => {
      if (event.target === pickerEl)
        close();
    };
    paint();
  }

  // ── 添加遥控器：选图后等设备信号，识别到系统设备名才允许确认 ──
  const detectDialog = host.querySelector<HTMLDivElement>("#detect-dialog")!;
  const detectHint = host.querySelector<HTMLDivElement>("#detect-hint")!;
  const detectStatus = host.querySelector<HTMLDivElement>("#detect-status")!;
  const detectOk = host.querySelector<HTMLButtonElement>("#detect-ok")!;
  const detectRedetect = host.querySelector<HTMLButtonElement>("#detect-redetect")!;
  const detectCancel = host.querySelector<HTMLButtonElement>("#detect-cancel")!;
  const detectPreview = host.querySelector<HTMLImageElement>("#detect-preview")!;
  let detectUnlisten: UnlistenFn | null = null;
  let detectFile: string | null = null;
  let detectName: string | null = null;
  let detectResolve: ((value: { file: string; name: string } | null) => void) | null = null;

  function stopDetectWatch(): void {
    detectUnlisten?.();
    detectUnlisten = null;
    void invoke("kd_stop_raw_signal_watch").catch(() => undefined);
  }

  /** 开始/重新检测：清空上次结果、禁用确认，等下一个原始输入信号。 */
  async function startDetectWatch(): Promise<void> {
    stopDetectWatch();
    detectName = null;
    detectStatus.textContent = "";
    detectStatus.classList.remove("ok");
    detectOk.disabled = true;
    detectHint.textContent = L("请先连接设备并点击设备上的任何按键", "Connect the device and press any key on it");
    try {
      await invoke("kd_start_raw_signal_watch", { address: null });
    } catch (error) {
      detectHint.textContent = L(`监听失败：${String(error)}`, `Listen failed: ${String(error)}`);
      return;
    }
    detectUnlisten = await listen("kd-signal-raw", () => {
      void (async () => {
        if (detectName) return;
        const source = await invoke<{ name?: string } | null>("kd_last_signal_device").catch(() => null);
        const name = (source?.name ?? "").trim();
        if (!name) return;
        detectName = name;
        detectStatus.textContent = L(`已接收到信息，设备：${name}`, `Received, device: ${name}`);
        detectStatus.classList.add("ok");
        detectOk.disabled = false;
        stopDetectWatch();
      })();
    });
  }

  function closeDetectDialog(result: { file: string; name: string } | null): void {
    stopDetectWatch();
    detectDialog.hidden = true;
    const resolve = detectResolve;
    detectResolve = null;
    resolve?.(result);
  }

  detectOk.addEventListener("click", () => {
    if (!detectFile || !detectName) return;
    closeDetectDialog({ file: detectFile, name: detectName });
  });
  detectCancel.addEventListener("click", () => closeDetectDialog(null));
  detectRedetect.addEventListener("click", () => { void startDetectWatch(); });

  host.querySelector("#dev-add")!.addEventListener("click", () => {
    void (async () => {
      const file = await open({
        title: L("选择遥控器图片", "Choose remote picture"),
        multiple: false,
        filters: [{ name: L("图片", "Images"), extensions: ["png", "jpg", "jpeg"] }],
      });
      if (!file || typeof file !== "string")
        return;
      // 左侧预览：本地路径转 data URL 才能显示。
      detectPreview.src = "";
      void invoke<string>("kd_image_data_url", { path: file })
        .then((url) => { if (detectFile === file) detectPreview.src = url; })
        .catch(() => undefined);
      detectFile = file;
      detectName = null;
      detectStatus.textContent = "";
      detectStatus.classList.remove("ok");
      detectOk.disabled = true;
      detectDialog.hidden = false;
      const picked = new Promise<{ file: string; name: string } | null>((resolve) => {
        detectResolve = resolve;
      });
      await startDetectWatch();
      const result = await picked;
      if (!result)
        return;
      try {
        // 名字直接用检测到的系统设备名；再归到型号目录（同型号已存在会合并）。
        const device = await invoke<CustomDevice>("kd_add_custom_device", { name: result.name, photo: result.file });
        const adopted = await invoke<{ id: string }>("kd_adopt_device_model", {
          deviceId: device.id,
          systemName: result.name,
        }).catch(() => ({ id: device.id }));
        devices = await invoke<CustomDevice[]>("kd_list_custom_devices");
        renderList();
        await selectDevice(adopted.id || device.id);
      } catch (error) {
        props.innerHTML = `<div class="row-note">添加失败：${String(error)}</div>`;
      }
    })();
  });

  void (async () => {
    try {
      devices = await invoke<CustomDevice[]>("kd_list_custom_devices");
    } catch (error) {
      devices = [];
      canvas.innerHTML = `<div class="dev-empty">设备列表加载失败：${String(error)}</div>`;
      return;
    }
    renderList();
    if (devices.length > 0)
      await selectDevice(devices[0].id);
    else {
      canvas.innerHTML = `<div class="dev-empty">还没有遥控器，点左下角「+ 添加遥控器」</div>`;
      props.innerHTML = `<div class="row-note">选择设备后可编辑热点和录制信号。</div>`;
    }
  })();
  return stopPresetHelp;
}
