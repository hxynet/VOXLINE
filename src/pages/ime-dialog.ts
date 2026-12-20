import { invoke } from "@tauri-apps/api/core";
import { L } from "../i18n";

/**
 * 「输入法设置」模态对话框。
 *
 * 三行设置：切换方式 / 用的输入法（或切换快捷键）/ 语音输入快捷键，
 * 每行下面一行说明。快捷键用只读输入框 + 右侧图标弹出的浮动下拉层录入。
 */

type ImeEntry = { id: string; name: string; kind: string; active: boolean };
type PadTarget = "ime" | "voice";
type ImeMode = "none" | "profile" | "hotkey";

const MODIFIERS = ["ctrl", "shift", "win", "alt"] as const;
const LETTERS = "abcdefghijklmnopqrstuvwxyz".split("");
/** 数字与常用符号 */
const CHARS = [
  "1", "2", "3", "4", "5", "6", "7", "8", "9", "0",
  "-", "=", "[", "]", "\\", ";", "'", ",", ".", "/", "`",
  "!", "@", "#", "$", "%", "^", "&", "*", "(", ")", "_", "+",
  "{", "}", "|", ":", "<", ">", "?",
];
const SPECIALS = [
  { token: "space", label: "空格" },
  { token: "enter", label: "回车" },
  { token: "esc", label: "Esc" },
  { token: "tab", label: "Tab" },
  { token: "backspace", label: "退格" },
  { token: "delete", label: "Del" },
] as const;

const KEYBOARD_ICON = `<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="6" width="20" height="12" rx="2.5"/><path d="M6 10h.01M9.5 10h.01M13 10h.01M16.5 10h.01M6 13.5h.01M9.5 13.5h.01M13 13.5h.01M16.5 13.5h.01M8 16.5h8"/></svg>`;

const chip = (token: string, label: string): string =>
  `<button type="button" class="hk-chip" data-key="${token}">${label}</button>`;

const POPOVER_HTML = `
  <div class="hk-popover" id="hk-popover" hidden>
    <div class="hk-row hk-mods">
      ${MODIFIERS.map(
        (key) =>
          `<button type="button" class="hk-chip hk-mod" data-mod="${key}">${key[0].toUpperCase() + key.slice(1)}</button>`,
      ).join("")}
    </div>
    <div class="hk-grid">
      ${LETTERS.map((letter) => chip(letter, letter.toUpperCase())).join("")}
    </div>
    <div class="hk-grid hk-grid-chars">
      ${CHARS.map((char) => chip(char, char)).join("")}
    </div>
    <div class="hk-row hk-specials">
      ${SPECIALS.map((key) => chip(key.token, key.label)).join("")}
    </div>
    <div class="hk-tip">修饰键可多选，字母/符号只保留最后一个。点击输入框右侧的 × 清空。</div>
  </div>`;

export function mountImeDialog(host: HTMLElement): void {
  if (host.querySelector("#ime-dialog"))
    return;

  host.insertAdjacentHTML(
    "beforeend",
    `
    <div class="picker-backdrop ime-backdrop" id="ime-dialog">
      <div class="ime-panel">
        <div class="ime-head">
          <span class="ime-title">输入法设置</span>
          <button type="button" class="ime-x" id="ime-close" title="关闭">×</button>
        </div>

        <div class="ime-rows">
          <div class="ime-row" id="ime-source-row">
            <div class="ime-label" id="ime-source-label">输入方式</div>
            <div class="seg" id="ime-source-seg">
              <button type="button" data-source="ime">使用输入法</button>
              <button type="button" data-source="local">使用本地模型</button>
            </div>
          </div>
          <div class="ime-hint" id="ime-source-hint">本地模型直接输入文字，不再使用输入法。</div>
          <div id="ime-ime-panel">
          <div class="ime-row">
            <div class="ime-label" id="ime-mode-label">输入法切换方式</div>
            <div class="seg" id="ime-mode-seg">
              <button type="button" data-mode="none">无须切换输入法</button>
              <button type="button" data-mode="profile">系统 API</button>
              <button type="button" data-mode="hotkey">快捷键</button>
            </div>
          </div>
          <div class="ime-hint" id="ime-mode-hint">系统 API：直接让系统切到下面的输入法，不注入按键，也不会被输入法热键改掉。</div>

          <div class="ime-row" id="ime-name-row" hidden>
            <div class="ime-label">输入法名称</div>
            <div class="ime-control">
              <input class="hk-value ime-name-input" id="ime-custom-name" placeholder="外面卡片显示的名字，如 微信输入法" />
            </div>
          </div>

          <div class="ime-row" id="ime-target-row">
            <div class="ime-label" id="ime-target-label">使用的输入法</div>
            <div class="ime-control">
              <select id="ime-api-select"><option value="">读取中…</option></select>
              <div class="hk-field" id="ime-hotkey-panel" hidden>
                <input id="ime-hotkey" class="hk-value" readonly placeholder="点右侧按钮选择组合键" />
                <button type="button" class="hk-clear" data-clear="ime" title="清除">×</button>
                <span class="hk-sep"></span>
                <button type="button" class="hk-trigger" data-pad="ime" title="选择快捷键">${KEYBOARD_ICON}</button>
              </div>
            </div>
          </div>
          <div class="ime-hint" id="ime-target-hint"></div>
          <div class="ime-hint" id="ime-none-note" hidden>部分输入法只需要使用语音快捷键：按下语音键时它自己会切到对应输入法并开启语音输入，这里就不用再单独切换了。</div>

          <div class="ime-row">
            <div class="ime-label" id="ime-voice-label">语音输入快捷键</div>
            <div class="hk-field">
              <input id="ime-voice-key" class="hk-value" readonly placeholder="留空 = 不发送" />
              <button type="button" class="hk-clear" data-clear="voice" title="清除">×</button>
              <span class="hk-sep"></span>
              <button type="button" class="hk-trigger" data-pad="voice" title="选择快捷键">${KEYBOARD_ICON}</button>
            </div>
          </div>
          <div class="ime-hint" id="ime-voice-hint">切完输入法后再按它自己的语音键让语音框弹出来（微信输入法一般是 ctrl+win，搜狗在输入法设置里查）。留空表示只切输入法、不触发语音。</div>

          <div class="ime-row">
            <div class="ime-label" id="ime-hold-label">语音输入方式</div>
            <div class="seg" id="ime-hold-seg">
              <button type="button" data-hold="1">长按（按住说话）</button>
              <button type="button" data-hold="0">点击（按一下开始、再点一下结束）</button>
            </div>
          </div>
          <div class="ime-hint" id="ime-hold-hint">长按：开始录音时只发送按键按下，结束录音发送弹起——微信输入法就是这种。点击：开始点一下（按下+弹起），结束再点一下。</div>
          </div>
        </div>

        <div class="ime-foot">
          <button type="button" class="btn primary" id="ime-done">确认</button>
        </div>
      </div>
    </div>`,
  );

  // 下拉层挂在 body 上，浮在模态之上，不受对话框裁剪
  document.body.insertAdjacentHTML("beforeend", POPOVER_HTML);

  const dialog = host.querySelector<HTMLDivElement>("#ime-dialog")!;
  const modeSeg = host.querySelector<HTMLDivElement>("#ime-mode-seg")!;
  const modeHint = host.querySelector<HTMLDivElement>("#ime-mode-hint")!;
  const targetRow = host.querySelector<HTMLDivElement>("#ime-target-row")!;
  const targetLabel = host.querySelector<HTMLDivElement>("#ime-target-label")!;
  const noneNote = host.querySelector<HTMLDivElement>("#ime-none-note")!;
  const targetHint = host.querySelector<HTMLDivElement>("#ime-target-hint")!;
  const apiSelect = host.querySelector<HTMLSelectElement>("#ime-api-select")!;
  const hotkeyPanel = host.querySelector<HTMLDivElement>("#ime-hotkey-panel")!;
  const imeInput = host.querySelector<HTMLInputElement>("#ime-hotkey")!;
  const voiceInput = host.querySelector<HTMLInputElement>("#ime-voice-key")!;
  const holdSeg = host.querySelector<HTMLDivElement>("#ime-hold-seg")!;
  const sourceSeg = host.querySelector<HTMLDivElement>("#ime-source-seg")!;
  const sourceHint = host.querySelector<HTMLDivElement>("#ime-source-hint")!;
  const imePanel = host.querySelector<HTMLDivElement>("#ime-ime-panel")!;
  const popover = host.querySelector<HTMLDivElement>("#hk-popover")!;
  const nameRow = host.querySelector<HTMLDivElement>("#ime-name-row")!;
  const nameInput = host.querySelector<HTMLInputElement>("#ime-custom-name")!;

  let imes: ImeEntry[] = [];
  let padTarget: PadTarget = "ime";
  let padMods: string[] = [];
  let padKey = "";

  /** 对话框是常驻 DOM 的，静态文案要自己按当前语言刷新一遍。 */
  const applyStatic = (): void => {
    const title = dialog.querySelector<HTMLElement>(".ime-title");
    if (title)
      title.textContent = L("输入法设置", "Input method");
    const labels: Record<string, [string, string]> = {
      none: ["无须切换输入法", "No switching"],
      profile: ["系统 API", "System API"],
      hotkey: ["快捷键", "Shortcut"],
    };
    for (const button of modeSeg.querySelectorAll<HTMLButtonElement>("button[data-mode]")) {
      const entry = labels[button.dataset.mode ?? ""];
      if (entry)
        button.textContent = L(entry[0], entry[1]);
    }
    const modeLabel = dialog.querySelector<HTMLElement>("#ime-mode-label");
    if (modeLabel)
      modeLabel.textContent = L("输入法切换方式", "Switching method");
    const voiceHint = dialog.querySelector<HTMLElement>("#ime-voice-hint");
    if (voiceHint)
      voiceHint.textContent = L(
        "切完输入法后再按它自己的语音键让语音框弹出来（微信输入法一般是 ctrl+win，搜狗在输入法设置里查）。留空表示只切输入法、不触发语音。",
        "Press the input method's own voice shortcut afterwards (WeChat IME usually uses ctrl+win; check Sogou's settings). Leave empty to switch only, without triggering voice.",
      );
    const voiceLabel = dialog.querySelector<HTMLElement>("#ime-voice-label");
    if (voiceLabel)
      voiceLabel.textContent = L("语音输入快捷键", "Voice input shortcut");
    const sourceLabel = dialog.querySelector<HTMLElement>("#ime-source-label");
    if (sourceLabel)
      sourceLabel.textContent = L("输入方式", "Input source");
    for (const button of sourceSeg.querySelectorAll<HTMLButtonElement>("button[data-source]"))
      button.textContent =
        button.dataset.source === "local" ? L("使用本地模型", "Use local model") : L("使用输入法", "Use input method");
    const holdLabel = dialog.querySelector<HTMLElement>("#ime-hold-label");
    if (holdLabel)
      holdLabel.textContent = L("语音输入方式", "Voice input mode");
    const holdHint = dialog.querySelector<HTMLElement>("#ime-hold-hint");
    if (holdHint)
      holdHint.textContent = L(
        "长按：开始录音时只发送按键按下，结束录音发送弹起——微信输入法就是这种。点击：开始点一下（按下+弹起），结束再点一下。",
        "Hold: key down on start, key up on end (WeChat IME works this way). Tap: click to start (down + up), click again to end.",
      );
    for (const button of holdSeg.querySelectorAll<HTMLButtonElement>("button[data-hold]"))
      button.textContent =
        button.dataset.hold === "1"
          ? L("长按（按住说话）", "Hold to talk")
          : L("点击（按一下开始、再点一下结束）", "Tap (click to start, click again to end)");
    const done = dialog.querySelector<HTMLElement>("#ime-done");
    if (done)
      done.textContent = L("确认", "OK");
    imeInput.placeholder = L("点右侧按钮选择组合键", "Click the icon to pick keys");
    voiceInput.placeholder = L("留空 = 不发送", "Empty = send nothing");
    for (const button of dialog.querySelectorAll<HTMLElement>("[data-clear]"))
      button.title = L("清除", "Clear");
    for (const button of dialog.querySelectorAll<HTMLElement>("[data-pad]"))
      button.title = L("选择快捷键", "Pick keys");
    const tip = popover.querySelector<HTMLElement>(".hk-tip");
    if (tip)
      tip.textContent = L(
        "修饰键可多选，字母/符号只保留最后一个。点击输入框右侧的 × 清空。",
        "Modifiers can be combined; only the last letter or symbol is kept. Click × to clear.",
      );
  };

  let asrInstalled = false;

  const applyInputSource = (source: string): void => {
    const local = source === "local" && asrInstalled;
    for (const button of sourceSeg.querySelectorAll<HTMLButtonElement>("button[data-source]"))
      button.classList.toggle("on", button.dataset.source === (local ? "local" : "ime"));
    imePanel.hidden = local;
    if (!asrInstalled) {
      sourceHint.hidden = false;
      sourceHint.textContent = L(
        "尚未安装本地模型。请到「语音」页安装离线识别模型后，再在这里开启“使用本地模型”。",
        "The local model is not installed. Install it on the Voice page first.",
      );
    } else if (local) {
      sourceHint.hidden = false;
      sourceHint.textContent = L(
        "本地模型直接输入文字，不再使用输入法。",
        "The local model types text directly; the input method is not used.",
      );
    } else {
      sourceHint.hidden = true;
      sourceHint.textContent = "";
    }
  };

  const refreshSourceStatus = (): void => {
    void invoke<{ installed: boolean; input_source: string; voice_default?: boolean }>("kd_asr_install_status")
      .then((status) => {
        asrInstalled = status.installed;
        const localButton = sourceSeg.querySelector<HTMLButtonElement>('button[data-source="local"]');
        if (localButton) {
          localButton.disabled = !asrInstalled;
          localButton.classList.toggle("disabled", !asrInstalled);
        }
        applyInputSource(asrInstalled && status.input_source === "local" ? "local" : "ime");
        if (asrInstalled && status.input_source === "local" && status.voice_default === false) {
          sourceHint.hidden = false;
          sourceHint.textContent = L(
            "语音键当前是「自定义事件」，本地模型只接管「默认行为」，所以现在不会生效。",
            "The voice key uses custom events; the local model only applies to the default behavior.",
          );
        }
      })
      .catch(() => undefined);
  };
  refreshSourceStatus();

  sourceSeg.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("button[data-source]");
    if (!button)
      return;
    const source = button.dataset.source === "local" ? "local" : "ime";
    if (source === "local" && !asrInstalled)
      return;
    applyInputSource(source);
    save({ input_source: source });
  });

  const save = (patch: Record<string, unknown>): void => {
    void invoke("kd_save_app_settings", { patch })
      .then(() => notifyOutside())
      .catch(() => undefined);
  };

  /** 外面（设备页卡片）要按设置刷新标题。 */
  const notifyOutside = (): void => {
    window.dispatchEvent(new CustomEvent("ime-settings-changed"));
  };

  /** 显示形态：修饰键小写、字母大写（ctrl+alt+L） */
  const display = (tokens: string[]): string =>
    tokens
      .map((token) => (token.length === 1 && /[a-z]/.test(token) ? token.toUpperCase() : token))
      .join("+");

  const parse = (text: string): string[] =>
    text
      .split("+")
      .map((part) => part.trim().toLowerCase())
      .filter(Boolean);

  const sortCombo = (tokens: string[]): string[] => {
    const modifiers = MODIFIERS.filter((mod) => tokens.includes(mod));
    const rest = tokens.filter((token) => !MODIFIERS.includes(token as (typeof MODIFIERS)[number]));
    return [...modifiers, ...rest];
  };

  const setHold = (hold: boolean): void => {
    for (const button of holdSeg.querySelectorAll<HTMLButtonElement>("button[data-hold]"))
      button.classList.toggle("on", (button.dataset.hold === "1") === hold);
  };

  const setMode = (mode: ImeMode): void => {
    const api = mode === "profile";
    for (const button of modeSeg.querySelectorAll<HTMLButtonElement>("button"))
      button.classList.toggle("on", button.dataset.mode === mode);
    apiSelect.hidden = !api;
    hotkeyPanel.hidden = mode !== "hotkey";
    targetRow.hidden = mode === "none";
    targetHint.hidden = mode === "none";
    noneNote.hidden = mode !== "none";
    // 只有「无须切换输入法」和「快捷键」需要自己起名字；系统 API 直接用输入法自己的名字
    nameRow.hidden = mode === "profile";
    targetLabel.textContent = api
      ? L("使用的输入法", "Input method")
      : L("切换输入法快捷键", "Switching shortcut");
    modeHint.textContent = api
      ? L(
          "系统 API：直接让系统切到下面的输入法，不注入按键，也不会被输入法热键改掉。",
          "System API: switch to the input method below directly, without injecting keys.",
        )
      : mode === "hotkey"
        ? L(
            "快捷键：按下语音键时发送这组键，靠输入法自己的热键切换，适合不想指定具体输入法的情况。",
            "Shortcut: send these keys on press and let the input method switch itself.",
          )
        : L(
            "不使用任何切换动作，交给下面的语音输入快捷键完成。",
            "No switching action; the voice shortcut below does the job.",
          );
    if (mode !== "none") {
      targetHint.textContent = api
        ? L(
            "按下语音键、开始拾音之前，先把系统输入法切到这里选的那个。",
            "Switch to the selected input method before voice capture starts.",
          )
        : L(
            "按住语音键时会发送这组键：切输入法靠它，和下面的语音键互不影响。",
            "These keys are sent while holding the voice key; the voice shortcut below stays independent.",
          );
    }
    noneNote.textContent = L(
      "部分输入法只需要使用语音快捷键：按下语音键时它自己会切到对应输入法并开启语音输入，这里就不用再单独切换了。",
      "Some input methods switch to themselves and open voice input when their own voice shortcut is pressed, so no extra switching is needed here.",
    );
    save({ ime_mode: mode });
  };

  const refreshCurrent = async (): Promise<void> => {
    const current = await invoke<string | null>("kd_ime_current").catch(() => null);
    const entry = imes.find((item) => item.id === current);
    if (apiSelect.hidden)
      return;
    targetHint.textContent = entry
      ? L(
          `按下语音键、开始拾音之前，先把系统输入法切到「${entry.name}」这一支。`,
          `Switch to “${entry.name}” before voice capture starts.`,
        )
      : L(
          "按下语音键、开始拾音之前，先切到上面选中的输入法。",
          "Switch to the selected input method before voice capture starts.",
        );
  };

  const load = async (): Promise<void> => {
    const [settings, list] = await Promise.all([
      invoke<Record<string, unknown>>("kd_get_app_settings").catch(() => ({} as Record<string, unknown>)),
      invoke<ImeEntry[]>("kd_ime_list").catch(() => [] as ImeEntry[]),
    ]);
    imes = list;
    apiSelect.setAttribute("data-raw", "");
    const current = await invoke<string | null>("kd_ime_current").catch(() => null);
    const savedRaw = String(settings.ime_profile ?? "");
    const validSaved = list.some((item) => item.id === savedRaw) ? savedRaw : "";
    // 输入法必须有一个：没保存过（或保存的那个已经不在了）就用当前正在用的
    const saved = validSaved || current || list[0]?.id || "";
    apiSelect.innerHTML = [
      ...list.map((item) => `<option value="${item.id}">${item.name}</option>`),
      // 只给「真的存在过但在输入法」保留占位，避免把过期的键盘布局 id 也塞进来
      ...(savedRaw.startsWith("tsf:") && !validSaved
        ? [
            `<option value="${savedRaw}">${L("已保存的输入法（当前不可用）", "Saved input method (unavailable)")}</option>`,
          ]
        : []),
    ].join("");
    apiSelect.value = saved;
    if (saved && saved !== savedRaw)
      save({ ime_profile: saved });

    nameInput.value = String(settings.ime_display_name ?? "");
    imeInput.value = display(parse(String(settings.voice_hotkey ?? "")));
    voiceInput.value = display(parse(String(settings.voice_input_hotkey ?? "")));
    setHold(settings.voice_input_hold === false ? false : true);
    const rawMode = String(settings.ime_mode ?? "hotkey");
    setMode(rawMode === "profile" ? "profile" : rawMode === "none" ? "none" : "hotkey");
    void refreshCurrent();
  };

  const renderPopover = (): void => {
    for (const button of popover.querySelectorAll<HTMLButtonElement>("[data-mod]"))
      button.classList.toggle("on", padMods.includes(button.dataset.mod ?? ""));
    for (const button of popover.querySelectorAll<HTMLButtonElement>("[data-key]"))
      button.classList.toggle("on", padKey !== "" && button.dataset.key === padKey);
  };

  const commit = (): void => {
    const tokens = sortCombo([...padMods, ...(padKey ? [padKey] : [])]);
    const text = display(tokens);
    if (padTarget === "ime") {
      imeInput.value = text;
      save({ voice_hotkey: tokens.join("+") });
    } else {
      voiceInput.value = text;
      save({ voice_input_hotkey: tokens.join("+") });
    }
  };

  const openPad = (target: PadTarget, trigger: HTMLElement): void => {
    padTarget = target;
    padMods = [];
    padKey = "";
    for (const token of parse(target === "ime" ? imeInput.value : voiceInput.value)) {
      if (MODIFIERS.includes(token as (typeof MODIFIERS)[number]))
        padMods.push(token);
      else
        padKey = token;
    }
    renderPopover();
    popover.hidden = false;
    const rect = trigger.getBoundingClientRect();
    const width = popover.offsetWidth;
    const height = popover.offsetHeight;
    const left = Math.max(8, Math.min(rect.right - width, window.innerWidth - width - 8));
    const top = Math.min(rect.bottom + 6, window.innerHeight - height - 8);
    popover.style.top = `${Math.max(8, top)}px`;
    popover.style.left = `${left}px`;
  };

  const closePad = (): void => {
    popover.hidden = true;
  };

  // 「测试」：3 秒后注入这组键，留时间把焦点切回远程桌面窗口
  host.querySelector("#ime-hotkey-test")?.addEventListener("click", () => {
    const keys = parse(imeInput.value);
    const note = host.querySelector<HTMLDivElement>("#ime-hotkey-note");
    const button = host.querySelector<HTMLButtonElement>("#ime-hotkey-test");
    if (keys.length === 0) {
      if (note)
        note.textContent = L("先选一组快捷键再测试。", "Pick a shortcut first.");
      return;
    }
    let left = 3;
    if (button) {
      button.disabled = true;
      button.textContent = String(left);
    }
    if (note)
      note.textContent = L(
        `3 秒后发送 ${display(keys)}：现在把焦点切到远程桌面窗口。`,
        `Sending ${display(keys)} in 3s — focus the Remote Desktop window now.`,
      );
    const timer = window.setInterval(() => {
      left -= 1;
      if (left > 0) {
        if (button)
          button.textContent = String(left);
        return;
      }
      window.clearInterval(timer);
      if (button) {
        button.disabled = false;
        button.textContent = L("测试", "Test");
      }
      void invoke("kd_send_keys", { keys: display(keys).split("+") })
        .then(() => {
          if (note)
            note.textContent = L(
              `已发送 ${display(keys)}：看目标窗口的输入法有没有响应。`,
              `Sent ${display(keys)} — check whether the target input method reacts.`,
            );
        })
        .catch((error) => {
          if (note)
            note.textContent = L(`发送失败：${String(error)}`, `Send failed: ${String(error)}`);
        });
    }, 1000);
  });

  nameInput.addEventListener("change", () => {
    save({ ime_display_name: nameInput.value.trim() });
    notifyOutside();
  });

  modeSeg.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("button[data-mode]");
    if (!button)
      return;
    const mode = button.dataset.mode;
    setMode(mode === "profile" ? "profile" : mode === "none" ? "none" : "hotkey");
  });

  holdSeg.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("button[data-hold]");
    if (!button)
      return;
    const hold = button.dataset.hold === "1";
    setHold(hold);
    save({ voice_input_hold: hold });
  });

  apiSelect.addEventListener("change", () => {
    save({ ime_profile: apiSelect.value, ime_mode: "profile" });
    setMode("profile");
    void refreshCurrent();
  });

  dialog.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const trigger = target.closest<HTMLElement>("[data-pad]");
    if (trigger) {
      if (!popover.hidden && padTarget === trigger.dataset.pad)
        closePad();
      else
        openPad(trigger.dataset.pad === "voice" ? "voice" : "ime", trigger);
      return;
    }
    const clear = target.closest<HTMLElement>("[data-clear]");
    if (clear) {
      if (clear.dataset.clear === "voice") {
        voiceInput.value = "";
        save({ voice_input_hotkey: "" });
      } else {
        imeInput.value = "";
        save({ voice_hotkey: "" });
      }
    }
  });

  popover.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("button");
    if (!button)
      return;
    const mod = button.dataset.mod;
    if (mod) {
      padMods = padMods.includes(mod)
        ? padMods.filter((token) => token !== mod)
        : [...padMods, mod];
    } else {
      // 普通键只保留一个：点别的会替换，点自己取消
      const token = button.dataset.key ?? "";
      padKey = padKey === token ? "" : token;
    }
    renderPopover();
    commit();
  });

  document.addEventListener("mousedown", (event) => {
    if (popover.hidden)
      return;
    const target = event.target as HTMLElement;
    if (!popover.contains(target) && !target.closest("[data-pad]"))
      closePad();
  });

  const close = (): void => {
    closePad();
    dialog.classList.remove("open");
  };
  host.querySelector("#ime-close")?.addEventListener("click", close);
  host.querySelector("#ime-done")?.addEventListener("click", close);
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog)
      close();
  });

  host.addEventListener("click", (event) => {
    if ((event.target as HTMLElement).closest("[data-open-ime]")) {
      applyStatic();
      refreshSourceStatus();
      dialog.classList.add("open");
      void load();
    }
  });
}
