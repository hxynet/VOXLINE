import type { RawAction } from "../lib/executor";
import { invoke } from "@tauri-apps/api/core";
import { parseExports } from "../lib/script-exports";

/**
 * 按键动作编辑器。
 * 结构：顶部「单个动作 / 动作组合」→ 中间固定高度的动作区（内容多可滚动）
 * → 底部一行动作类型按钮（单个动作时选类型，动作组合时追加步骤）。
 */

export interface EditorGesture {
  id: string;
  label: string;
  action: string;
  raw?: RawAction;
}

export interface EditorOptions {
  gestures: EditorGesture[];
  active: string;
  onGesture: (id: string) => void;
  onSave: (raw: RawAction) => void;
  /** 删除当前手势的绑定（单个动作卡片右侧的 ×）。 */
  onClear?: () => void;
  /** 复用「＋ 应用」的进程选择器 */
  pickApp: (onPick: (app: { path: string; process: string; title: string }) => void) => void;
  /** 应用作用域下没有单独设置时，插在面板最前面的提示（HTML）。 */
  inheritedNote?: string;
}

interface KindDef {
  kind: string;
  label: string;
  icon: string;
}

const ICON = (paths: string): string =>
  `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">${paths}</svg>`;

/** 底部可选的动作类型（顺序即按钮顺序）。 */
const KINDS: KindDef[] = [
  { kind: "keys", label: "按键", icon: ICON('<rect x="2" y="6" width="20" height="12" rx="2.5"/><path d="M7 10h.01M12 10h.01M17 10h.01M7 14h10"/>') },
  { kind: "send_text", label: "发送文本", icon: ICON('<path d="M4 6h16M4 12h10M4 18h7"/>') },
  { kind: "open_application", label: "启动应用", icon: ICON('<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M8 9l4 3-4 3"/>') },
  { kind: "ui_click", label: "点击", icon: ICON('<path d="M6 3l12 7-5 1.5-2 5.5z"/>') },
  { kind: "voice", label: "语音输入", icon: ICON('<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>') },
  { kind: "run_script", label: "运行脚本", icon: ICON('<path d="M8 6l-4 6 4 6M16 6l4 6-4 6"/>') },
];

const MODIFIERS = ["ctrl", "shift", "alt", "win"] as const;
const KEYS = [
  "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M",
  "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
  "1", "2", "3", "4", "5", "6", "7", "8", "9", "0",
  "-", "=", "[", "]", "\\", ";", "'", ",", ".", "/", "`",
  "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
  "F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
  "Insert",
  "Tab", "Space", "Enter", "Esc", "Backspace", "Delete",
  "Up", "Down", "Left", "Right", "Home", "End", "PageUp", "PageDown",
];

const VOICE_KINDS = [
  "system_mic_toggle",
  "remote_voice_toggle",
  "voice_input_toggle",
  "local_asr_toggle",
] as const;
type VoiceKind = (typeof VOICE_KINDS)[number];
const isVoiceKind = (kind: string): kind is VoiceKind =>
  kind === "voice" || (VOICE_KINDS as readonly string[]).includes(kind);

/** 音源两个、处理两个：单动作和组合步骤共用同一个下拉列表。 */
const VOICE_OPTIONS: { value: string; label: string }[] = [
  { value: "system_mic_toggle", label: "开始或停止系统麦克风" },
  { value: "remote_voice_toggle", label: "开始或停止遥控器语音" },
  { value: "voice_input_toggle", label: "开始或停用语音输入法" },
  { value: "local_asr_toggle", label: "启用或停止本地模型识别" },
];


const kindOf = (raw: RawAction | undefined): string => raw?.kind ?? "disabled";
const display = (tokens: string[]): string =>
  tokens.map((t) => (t.length === 1 && /[a-z]/.test(t) ? t.toUpperCase() : t)).join("+");

function stepsOf(raw: RawAction | undefined): RawAction[] {
  const steps = (raw as { steps?: RawAction[] } | undefined)?.steps;
  return Array.isArray(steps) ? steps : [];
}

export function comboOf(raw: RawAction | undefined): string[] {
  return (raw?.keys ?? []).map((key) => key.toLowerCase());
}

/** 用户上次选的模式：单个动作 / 动作组合。默认单个动作，不跟着数据自动切换。 */
let preferredMode: "single" | "combo" = "single";

export function renderKeyEditor(root: HTMLElement, options: EditorOptions): void {
  const gesture = options.gestures.find((entry) => entry.id === options.active) ?? options.gestures[0];
  const raw = gesture.raw;
  const comboMode = preferredMode === "combo";
  const steps = stepsOf(raw);
  const currentKind = kindOf(raw);

  root.innerHTML = `
    ${options.inheritedNote ?? ""}
    <div class="ke-gestures">
      ${options.gestures
        .map(
          (entry) => `
            <button class="ke-gesture${entry.id === options.active ? " on" : ""}" data-gesture="${entry.id}">
              <span class="ke-g-label">${entry.label}</span>
              <span class="ke-g-value">${entry.action}</span>
              <span class="ke-g-dot${entry.action && entry.action !== "未设置" ? " has" : ""}"></span>
            </button>`,
        )
        .join("")}
    </div>

    <div class="ke-modes">
      <button class="ke-mode${comboMode ? "" : " on"}" data-mode="single">单个动作</button>
      <button class="ke-mode${comboMode ? " on" : ""}" data-mode="combo">动作组合</button>
    </div>

    <div class="ke-body" id="ke-body"></div>

    <div class="ke-kinds" id="ke-kinds">
      ${KINDS.map(
        (entry) => `
          <button class="ke-kind" data-kind="${entry.kind}">
            ${entry.icon}<span>${entry.label}</span>
          </button>`,
      ).join("")}
    </div>`;

  const body = root.querySelector<HTMLDivElement>("#ke-body")!;
  // 单个动作卡片右侧的 ×：清掉这个手势的单个动作（等于未设置）。
  body.addEventListener("click", (event) => {
    if ((event.target as HTMLElement).closest("#ke-single-clear")) {
      // 「×」是删除这个手势的绑定，而不是写一个空动作。
      if (options.onClear) options.onClear();
      else options.onSave({ kind: "keys", keys: [] } as RawAction);
    }
  });

  // 用 pointerdown 而不是 click：面板可能因为选中态重绘，
  // 按下与松开落在不同节点上时 click 不会触发。
  for (const button of root.querySelectorAll<HTMLButtonElement>("[data-gesture]"))
    button.addEventListener("pointerdown", (event) => {
      event.preventDefault();
      options.onGesture(button.dataset.gesture ?? "");
    });

  for (const button of root.querySelectorAll<HTMLButtonElement>("[data-mode]"))
    button.addEventListener("pointerdown", (event) => {
      event.preventDefault();
      if (button.dataset.mode === "combo") {
        preferredMode = "combo";
        // 切到组合时把当前单个动作作为第一步带过去，别丢用户已经设好的动作。
        const seeded =
          !comboMode && currentKind && currentKind !== "sequence"
            ? ([raw] as RawAction[])
            : steps;
        options.onSave({ kind: "sequence", steps: seeded } as RawAction);
      } else {
        preferredMode = "single";
        // 切回单个动作：保留第一步，其余丢弃（单个动作只允许一个）。
        const first = steps[0];
        options.onSave((first ?? { kind: "keys", keys: [] }) as RawAction);
      }
    });

  // 底部动作类型：单个动作＝换类型；动作组合＝追加一步。
  // 直接挂在每个按钮上（和手势按钮同一种做法），避免容器监听失效。
  const applyKind = (kind: string) => {
    if (comboMode) {
      // 「语音」是家族名，步骤里要存具体动作
      const stepKind = kind === "voice" ? "system_mic_toggle" : kind;
      options.onSave({ kind: "sequence", steps: [...steps, { kind: stepKind }] } as RawAction);
      return;
    }
    // 「语音」是一个家族：已在这个家族里就保持原来的具体动作
    if (kind === "voice") {
      options.onSave({ kind: isVoiceKind(currentKind) ? currentKind : "system_mic_toggle" } as RawAction);
      return;
    }
    // 单个动作：和组合一样是「点击添加」，直接覆盖（最多 1 个）。
    options.onSave({ kind } as RawAction);
  };

  for (const button of root.querySelectorAll<HTMLButtonElement>("#ke-kinds [data-kind]"))
    button.addEventListener("pointerdown", (event) => {
      event.preventDefault();
      applyKind(button.dataset.kind ?? "keys");
    });

  if (comboMode)
    renderCombo();
  else
    renderSingle();


  function renderSingle(): void {
    if (currentKind === "sequence") {
      if (steps.length === 0) {
        // 空的动作组合（比如切模式时产生的）当成"没设动作"，别吓唬用户。
        body.innerHTML = `<div class="ke-note">先在下面选择动作类型。</div>`;
        return;
      }
      // 数据里是动作组合、但用户切到了单个动作：点下面类型会替换成单个动作。
      body.innerHTML = `<div class="ke-note">当前是动作组合（${steps.length} 步）。在下面选择动作类型，会替换成单个动作。</div>`;
      return;
    }
    if (!KINDS.some((entry) => entry.kind === currentKind) && !isVoiceKind(currentKind)) {
      body.innerHTML = `<div class="ke-note">先在下面选择动作类型。</div>`;
      return;
    }
    // 和「动作组合」用同一套卡片渲染：一张卡片、没有拖动把手、✕ 直接删除绑定。
    renderCombo([(raw ?? { kind: "keys", keys: [] }) as RawAction], "single");
  }


  function renderCombo(list: RawAction[] = steps, mode: "combo" | "single" = "combo"): void {
    const labelOf = (kind: string): string => {
      if (isVoiceKind(kind))
        return "语音输入";
      if (kind === "delay")
        return "等待";
      return KINDS.find((entry) => entry.kind === kind)?.label ?? kind;
    };

    body.innerHTML = list.length
      ? `<div class="ke-steps" id="ke-steps">${list
          .map(
            (step, index) => `
              <div class="ke-step-card" ${mode === "single" ? "" : `draggable="true"`} data-step="${index}">
                ${mode === "single" ? "" : `<span class="ke-drag" title="拖动排序">⋮⋮</span>`}
                <span class="ke-step-type">${labelOf(kindOf(step))}</span>
                ${stepInputs(step, index)}
                <button class="ke-mini" ${mode === "single" ? `id="ke-single-clear"` : `data-del="${index}"`} title="删除">✕</button>
              </div>`,
          )
          .join("")}</div>`
      : `<div class="ke-note">还没有步骤。点下面的动作类型添加第一步。</div>`;

    const listBox = body.querySelector<HTMLDivElement>("#ke-steps");
    if (!listBox)
      return;

    const commit = (next: RawAction[]): void => {
      // 过滤空步骤，并按模式提交：单个动作只留一条，组合存成 sequence.steps。
      const cleaned = next.filter((step) => step && typeof step === "object" && kindOf(step));
      if (mode === "single")
        options.onSave((cleaned[0] ?? { kind: "keys", keys: [] }) as RawAction);
      else
        options.onSave({ kind: "sequence", steps: cleaned } as RawAction);
    };

    for (const input of listBox.querySelectorAll<HTMLInputElement>("[data-value-extra]"))
      input.addEventListener("change", () => {
        const index = Number(input.dataset.valueExtra);
        if (index < 0)
          return;
        const next: RawAction[] = [...list];
        next[index] = { ...(next[index] as Record<string, unknown>), kind: "ui_click", name: input.value } as RawAction;
        commit(next);
      });
    for (const input of listBox.querySelectorAll<HTMLInputElement>("[data-value]"))
      input.addEventListener("change", () => {
        const index = Number(input.dataset.value);
        const next: RawAction[] = [...list];
        next[index] = stepFromValue(kindOf(next[index]), input.value);
        commit(next);
      });
    for (const select of listBox.querySelectorAll<HTMLSelectElement>("[data-step-voice]")) {
      select.addEventListener("change", () => {
        const index = Number(select.dataset.stepVoice ?? -1);
        if (index < 0)
          return;
        const next: RawAction[] = [...list];
        next[index] = { kind: select.value } as RawAction;
        commit(next);
      });
    }
    for (const button of listBox.querySelectorAll<HTMLButtonElement>("[data-step-pad]")) {
      button.addEventListener("click", (event) => {
        const index = Number(button.dataset.stepPad ?? -1);
        if (index < 0)
          return;
        const current = (list[index].keys ?? []).map((key) => key.toLowerCase());
        openPad(event.currentTarget as HTMLElement, current, (keys) => {
          const next: RawAction[] = [...list];
          next[index] = { kind: "keys", keys };
          commit(next);
        });
      });
    }
    // 启动应用：复用「＋ 应用」的进程列表，并显示图标
    for (const button of listBox.querySelectorAll<HTMLButtonElement>("[data-step-app]")) {
      button.addEventListener("click", () => {
        const index = Number(button.dataset.stepApp ?? -1);
        if (index < 0)
          return;
        options.pickApp((app) => {
          const next: RawAction[] = [...list];
          next[index] = { kind: "open_application", target: app.path };
          commit(next);
        });
      });
    }
    for (const slot of listBox.querySelectorAll<HTMLElement>("[data-step-app-ico]")) {
      const index = Number(slot.dataset.stepAppIco ?? -1);
      const target = list[index]?.target ?? "";
      if (!target)
        continue;
      void invoke<string | null>("kd_app_icon", { path: target })
        .then((icon) => {
          if (icon)
            slot.innerHTML = `<img src="${icon}" alt="" />`;
        })
        .catch(() => undefined);
    }
    // 运行脚本：按导出函数名调用（函数名全局唯一，不再指定文件）
    for (const select of listBox.querySelectorAll<HTMLSelectElement>("[data-step-fn]")) {
      const index = Number(select.dataset.stepFn ?? -1);
      const step = list[index];
      const wanted = String((step as { fn?: string })?.fn ?? "");
      void invoke<{ name: string }[]>("kd_list_scripts")
        .then(async (scripts) => {
          const options: string[] = [];
          for (const entry of scripts) {
            try {
              const source = await invoke<string>("kd_read_script", { name: entry.name });
              for (const item of parseExports(source))
                options.push(
                  `<option value="${item.name}"${item.name === wanted ? " selected" : ""}>${item.name} — ${entry.name}</option>`,
                );
            } catch {
              // 读不到就跳过
            }
          }
          select.innerHTML = options.length ? options.join("") : `<option value="">（没有可用的导出函数）</option>`;
          if (wanted && [...select.options].some((option) => option.value === wanted)) {
            select.value = wanted;
          } else if (!wanted && select.options[0]?.value) {
            const next: RawAction[] = [...list];
            next[index] = { kind: "run_script", fn: select.options[0].value } as RawAction;
            commit(next);
          }
        })
        .catch(() => undefined);
      select.addEventListener("change", () => {
        const next: RawAction[] = [...list];
        next[index] = { kind: "run_script", fn: select.value } as RawAction;
        commit(next);
      });
    }
    // 点击控件的超时
    for (const input of listBox.querySelectorAll<HTMLInputElement>("[data-step-timeout]")) {
      input.addEventListener("change", () => {
        const index = Number(input.dataset.stepTimeout ?? -1);
        if (index < 0)
          return;
        const step = list[index];
        const ms = Number(input.value);
        const next: RawAction[] = [...list];
        next[index] = {
          ...step,
          kind: "ui_click",
          timeoutMs: Number.isFinite(ms) && ms > 0 ? ms : undefined,
        } as RawAction;
        commit(next);
      });
    }
    for (const button of listBox.querySelectorAll<HTMLButtonElement>("[data-step-clear]")) {
      button.addEventListener("click", () => {
        const index = Number(button.dataset.stepClear ?? -1);
        if (index < 0)
          return;
        const next: RawAction[] = [...list];
        next[index] = { kind: "keys", keys: [] };
        commit(next);
      });
    }
    for (const button of listBox.querySelectorAll<HTMLButtonElement>("[data-del]"))
      button.addEventListener("click", () => {
        const index = Number(button.dataset.del);
        commit(list.filter((_, position) => position !== index));
      });

    let dragging = -1;
    for (const card of listBox.querySelectorAll<HTMLElement>(".ke-step-card")) {
      card.addEventListener("dragstart", (event) => {
        dragging = Number(card.dataset.step);
        card.classList.add("dragging");
        event.dataTransfer?.setData("text/plain", String(dragging));
      });
      card.addEventListener("dragend", () => {
        card.classList.remove("dragging");
        for (const item of listBox.querySelectorAll(".ke-step-card"))
          item.classList.remove("drop-target");
      });
      card.addEventListener("dragover", (event) => {
        event.preventDefault();
        card.classList.add("drop-target");
      });
      card.addEventListener("dragleave", () => card.classList.remove("drop-target"));
      card.addEventListener("drop", (event) => {
        event.preventDefault();
        const target = Number(card.dataset.step);
        card.classList.remove("drop-target");
        if (dragging < 0 || dragging === target)
          return;
        const next: RawAction[] = [...list];
        const [moved] = next.splice(dragging, 1);
        next.splice(target, 0, moved);
        dragging = -1;
        commit(next);
      });
    }
  }
}

/** 步骤的参数输入：不同类型给一行（或两行）输入。 */
function stepInputs(step: RawAction, index: number): string {
  const rawKind = kindOf(step);
  const kind = rawKind === "voice" ? "system_mic_toggle" : rawKind;
  if (kind === "ui_click") {
    return `
      <input class="ke-step-value" data-value-extra="${index}" value="${escapeAttr(step.name ?? "")}" placeholder='选择器，如 Button[help~="开始"]' />
      <input class="ke-step-value ke-step-narrow" type="number" min="0" step="100" data-step-timeout="${index}"
             value="${(step as { timeoutMs?: number }).timeoutMs ?? ""}" placeholder="超时(ms)" />`;
  }
  if (isVoiceKind(kind)) {
    return `<select class="ke-input ke-step-value ke-step-voice" data-step-voice="${index}">
      ${VOICE_OPTIONS.map(
        (entry) =>
          `<option value="${entry.value}"${entry.value === kind ? " selected" : ""}>${entry.label}</option>`,
      ).join("")}
    </select>`;
  }
  if (kind === "keys") {
    const combo = display((step.keys ?? []).map((key) => key.toLowerCase()));
    return `<span class="hk-field ke-step-keys">
      <input class="hk-value" data-step-keys="${index}" readonly value="${escapeAttr(combo)}" placeholder="点右侧选择组合键" />
      <button type="button" class="hk-clear" data-step-clear="${index}" title="清除">×</button>
      <span class="hk-sep"></span>
      <button type="button" class="hk-trigger" data-step-pad="${index}" title="选择快捷键">
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="6" width="20" height="12" rx="2.5"/><path d="M6 10h.01M9.5 10h.01M13 10h.01M16.5 10h.01M6 13.5h.01M9.5 13.5h.01M13 13.5h.01M16.5 13.5h.01M8 16.5h8"/></svg>
      </button>
    </span>`;
  }
  if (kind === "open_application") {
    return `<span class="ke-app-ico" data-step-app-ico="${index}"></span>
      <input class="ke-step-value" data-step-app-name="${index}" readonly value="${escapeAttr(step.target ?? "")}" placeholder="未选择" />
      <button class="ke-btn" data-step-app="${index}">选择…</button>`;
  }
  if (kind === "run_script") {
    const fn = (step as { fn?: string }).fn ?? "";
    return `<select class="ke-step-value" data-step-fn="${index}"><option value="${escapeAttr(fn)}">${escapeAttr(fn || "读取中…")}</option></select>`;
  }
  return `<input class="ke-step-value" data-value="${index}" value="${escapeAttr(stepValue(step))}" placeholder="${stepPlaceholder(kind)}" />`;
}

/** 浮层里按键的显示名：长名字缩写，免得一行挤成一坨。 */
function padLabel(key: string): string {
  const short: Record<string, string> = {
    backspace: "Bksp",
    delete: "Del",
    insert: "Ins",
    pageup: "PgUp",
    pagedown: "PgDn",
    space: "空格",
    enter: "回车",
  };
  return short[key.toLowerCase()] ?? key;
}

function stepValue(step: RawAction): string {
  switch (kindOf(step)) {
    case "delay":
      return String((step as { ms?: number }).ms ?? 300);
    case "keys":
      return (step.keys ?? []).join("+");
    case "send_text":
      return step.text ?? "";
    case "open_application":
      return step.target ?? "";
    case "ui_click":
      return [step.window ?? "", step.name ?? ""].filter(Boolean).join(" | ");
    case "run_script":
      return step.script ?? "";
    default:
      return "";
  }
}

function stepFromValue(kind: string, value: string): RawAction {
  switch (kind) {
    case "delay":
      return { kind, ms: Math.max(0, Number(value) || 0) } as RawAction;
    case "keys":
      return { kind, keys: value.split("+").map((part) => part.trim()).filter(Boolean) };
    case "send_text":
      return { kind, text: value };
    case "open_application":
      return { kind, target: value };
    case "ui_click":
      return { kind, name: value };
    case "run_script":
      return { kind, script: value };
    default:
      return { kind };
  }
}

function stepPlaceholder(kind: string): string {
  switch (kind) {
    case "delay":
      return "等待毫秒";
    case "keys":
      return "ctrl+enter";
    case "send_text":
      return "要输入的文本";
    case "open_application":
      return "程序路径或名称";
    case "ui_click":
      return "窗口 | 控件名";
    case "run_script":
      return "脚本名";
    default:
      return "";
  }
}

const escapeAttr = (value: string): string => value.replace(/&/g, "&amp;").replace(/"/g, "&quot;");

/** 快捷键选择浮层：修饰键 + 字母数字 + 符号 + 功能键。 */
function openPad(anchor: HTMLElement, initial: string[], onDone: (keys: string[]) => void): void {
  document.querySelector("#ke-pad")?.remove();
  const pad = document.createElement("div");
  pad.id = "ke-pad";
  pad.className = "hk-popover ke-pad";
  pad.innerHTML = `
    <div class="ke-pad-top">
      <div class="hk-row ke-pad-mods">${MODIFIERS.map((key) => `<button class="hk-chip hk-mod" data-mod="${key}">${key[0].toUpperCase() + key.slice(1)}</button>`).join("")}</div>
      <div class="ke-pad-custom">
        <input class="ke-input" id="ke-pad-custom-input" maxlength="4" placeholder="自定义字符，如 ~ 或 §" />
        <button class="ke-btn" id="ke-pad-custom-add">加入</button>
      </div>
    </div>
    <div class="ke-pad-keys">${KEYS.map((key) => `<button class="hk-chip" data-key="${key.toLowerCase()}">${padLabel(key)}</button>`).join("")}</div>
    <div class="ke-pad-foot">
      <span class="ke-pad-preview" id="ke-pad-preview"></span>
      <button class="ke-btn" id="ke-pad-clear">清空</button>
      <button class="ke-btn primary" id="ke-pad-ok">确定</button>
    </div>`;
  document.body.appendChild(pad);

  let mods = initial.filter((token) => MODIFIERS.includes(token as (typeof MODIFIERS)[number]));
  let key = initial.find((token) => !MODIFIERS.includes(token as (typeof MODIFIERS)[number])) ?? "";

  const paint = (): void => {
    for (const button of pad.querySelectorAll<HTMLButtonElement>("[data-mod]"))
      button.classList.toggle("on", mods.includes(button.dataset.mod ?? ""));
    for (const button of pad.querySelectorAll<HTMLButtonElement>("[data-key]"))
      button.classList.toggle("on", (button.dataset.key ?? "") === key);
    const preview = pad.querySelector("#ke-pad-preview");
    if (preview)
      preview.textContent = display([...mods, ...(key ? [key] : [])]) || "（未选择）";
  };

  pad.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const mod = target.closest<HTMLElement>("[data-mod]");
    if (mod) {
      const name = mod.dataset.mod ?? "";
      mods = mods.includes(name) ? mods.filter((item) => item !== name) : [...mods, name];
      paint();
      return;
    }
    const keyButton = target.closest<HTMLElement>("[data-key]");
    if (keyButton) {
      const name = keyButton.dataset.key ?? "";
      key = key === name ? "" : name;
      paint();
    }
  });
  pad.querySelector("#ke-pad-clear")?.addEventListener("click", () => {
    mods = [];
    key = "";
    paint();
  });
  pad.querySelector("#ke-pad-custom-add")?.addEventListener("click", () => {
    const input = pad.querySelector<HTMLInputElement>("#ke-pad-custom-input");
    const text = (input?.value ?? "").trim();
    if (!text)
      return;
    key = text.length === 1 ? text : text.toLowerCase();
    if (input)
      input.value = "";
    paint();
  });
  pad.querySelector("#ke-pad-ok")?.addEventListener("click", () => {
    onDone([...MODIFIERS.filter((item) => mods.includes(item)), ...(key ? [key] : [])]);
    pad.remove();
  });

  const rect = anchor.getBoundingClientRect();
  const width = pad.offsetWidth;
  const height = pad.offsetHeight;
  const below = rect.bottom + 6;
  const above = rect.top - height - 6;
  // 下面放不下就翻到上面，避免被窗口底边裁切。
  pad.style.top = `${below + height <= window.innerHeight - 8 ? below : Math.max(8, above)}px`;
  pad.style.left = `${Math.max(8, Math.min(rect.right - width, window.innerWidth - width - 8))}px`;
  paint();

  const closeOnOutside = (event: MouseEvent): void => {
    const target = event.target as Node;
    if (!pad.contains(target) && target !== anchor) {
      pad.remove();
      document.removeEventListener("mousedown", closeOnOutside);
    }
  };
  document.addEventListener("mousedown", closeOnOutside);
}
