import { invoke } from "@tauri-apps/api/core";
import { L } from "../i18n";
import { voiceInputReadiness } from "../lib/voice-input-config";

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
        <div class="ime-required" id="ime-required" hidden>
          <div class="ime-required-title">先完成语音输入配置</div>
          <div class="ime-required-text">还没有可用的输入法或本地模型。请设置输入法的语音快捷键，或下载并启用本地模型。完成配置后才能开始使用。</div>
          <div class="ime-required-error" id="ime-required-error" hidden>尚未完成配置，请先设置语音输入快捷键，或安装并启用本地模型。</div>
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
          <div class="ime-model" id="ime-model-row" hidden>
            <div class="ime-model-copy">
              <div class="ime-label" id="ime-model-label">离线识别模型</div>
              <div class="ime-hint" id="ime-model-state">尚未安装（约 240 MB）</div>
            </div>
            <button type="button" class="btn primary ime-model-install" id="ime-model-install">下载并使用</button>
          </div>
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
      <div class="ime-onboarding-panel" id="ime-onboarding-panel" role="alertdialog" aria-modal="true" aria-labelledby="ime-onboarding-title" hidden>
        <div class="ime-onboarding-kicker">${L("VOXLINE · 语音输入初始化", "VOXLINE · Voice input setup")}</div>
        <div class="ime-onboarding-title" id="ime-onboarding-title">${L("请先安装输入法，或安装本地模型", "Install an input method or the local model first")}</div>
        <div class="ime-onboarding-lead">${L("没有检测到可用的输入法语音快捷键，也没有安装本地模型。语音键必须通过其中一种方式输入文字，请至少完成下面一项：", "No working input-method voice shortcut was found, and the local model is not installed. The voice key needs one of these backends to type text, so please complete at least one option below:")}</div>

        <section class="ime-choice">
          <div class="ime-choice-head">
            <span class="ime-choice-num">${L("方式一", "Option 1")}</span>
            <strong>${L("安装并配置输入法", "Install and set up an input method")}</strong>
            <span class="ime-choice-tag">${L("无需下载", "No download")}</span>
          </div>
          <ol class="ime-choice-steps">
            <li>${L("电脑上还没有中文输入法：打开 Windows「设置 → 时间和语言 → 语言和区域」，添加语言或输入法（例如微软拼音、搜狗输入法、微信输入法）并完成安装；已安装的输入法可在任务栏输入指示器确认。", "No Chinese input method yet? Open Windows Settings → Time & language → Language & region, add a language or input method (for example Microsoft Pinyin, Sogou or WeChat Input), and finish its installer. Check the taskbar input indicator for one that is already installed.")}</li>
            <li>${L("已有输入法：点下面的「去配置输入法」。在「语音输入快捷键」旁点键盘图标，按下该输入法开始语音的快捷键（微信输入法常见 Ctrl+Win；具体快捷键可在输入法的设置或帮助中查看）。如果还需要先切换输入法，可以再设置「切换输入法快捷键」。", "Already have one? Click Configure input method below. Next to Voice input shortcut, click the keyboard icon and press the shortcut that starts the input method's own voice input (WeChat Input commonly uses Ctrl+Win; check the input method's settings or help for its shortcut). If it also needs switching first, set Switching shortcut too.")}</li>
            <li>${L("设置好后点「开始使用」。", "Click Start using when the shortcuts are set.")}</li>
          </ol>
        </section>

        <section class="ime-choice">
          <div class="ime-choice-head">
            <span class="ime-choice-num">${L("方式二", "Option 2")}</span>
            <strong>${L("安装本地模型", "Install the local model")}</strong>
            <span class="ime-choice-tag">${L("约 240 MB", "About 240 MB")}</span>
          </div>
          <ol class="ime-choice-steps">
            <li>${L("点下面的「下载并安装本地模型」。电脑需要联网，下载期间请保持应用打开。", "Click Download and install local model below. You need an internet connection; keep the app open while it downloads.")}</li>
            <li>${L("应用会自动下载 SenseVoice-Small 离线识别模型并启用，不需要再配置输入法快捷键。", "VOXLINE downloads and enables the SenseVoice-Small offline recognition model automatically. No input-method shortcuts are needed.")}</li>
          </ol>
        </section>

        <div class="ime-onboarding-note">${L("必须至少完成以上一种方式，才能开始使用语音输入。", "Complete at least one option above to start using voice input.")}</div>
        <div class="ime-onboarding-actions">
          <button type="button" class="btn" id="ime-onboarding-use-ime">${L("去配置输入法", "Configure input method")}</button>
          <button type="button" class="btn primary" id="ime-onboarding-install-local">${L("下载并安装本地模型", "Download and install local model")}</button>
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
  const closeButton = host.querySelector<HTMLButtonElement>("#ime-close")!;
  const doneButton = host.querySelector<HTMLButtonElement>("#ime-done")!;
  const requiredBox = host.querySelector<HTMLDivElement>("#ime-required")!;
  const requiredErrorBox = host.querySelector<HTMLDivElement>("#ime-required-error")!;
  const modelRow = host.querySelector<HTMLDivElement>("#ime-model-row")!;
  const modelState = host.querySelector<HTMLDivElement>("#ime-model-state")!;
  const modelInstall = host.querySelector<HTMLButtonElement>("#ime-model-install")!;
  const mainPanel = dialog.querySelector<HTMLDivElement>(".ime-panel")!;
  const onboardingPanel = dialog.querySelector<HTMLDivElement>("#ime-onboarding-panel")!;
  const onboardingUseIme = dialog.querySelector<HTMLButtonElement>("#ime-onboarding-use-ime")!;
  const onboardingInstallLocal = dialog.querySelector<HTMLButtonElement>("#ime-onboarding-install-local")!;

  let imes: ImeEntry[] = [];
  let padTarget: PadTarget = "ime";
  let padMods: string[] = [];
  let padKey = "";
  let required = false;
  let requiredErrorShown = false;
  let onboardingPrompt = false;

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
    const requiredTitle = dialog.querySelector<HTMLElement>(".ime-required-title");
    if (requiredTitle)
      requiredTitle.textContent = L("先完成语音输入配置", "Set up voice input first");
    const requiredText = dialog.querySelector<HTMLElement>(".ime-required-text");
    if (requiredText)
      requiredText.textContent = L(
        "还没有可用的输入法或本地模型。请设置输入法的语音快捷键，或下载并启用本地模型。完成配置后才能开始使用。",
        "No input method or local model is ready yet. Set a voice shortcut for your input method, or download and enable the local model. You must finish setup before using VOXLINE.",
      );
    requiredErrorBox.textContent = L(
      "尚未完成配置，请先设置语音输入快捷键，或安装并启用本地模型。",
      "Setup is still incomplete. Set a voice shortcut or install and enable the local model first.",
    );
    doneButton.textContent = required ? L("开始使用", "Start using") : L("确认", "OK");
    const modelLabel = dialog.querySelector<HTMLElement>("#ime-model-label");
    if (modelLabel)
      modelLabel.textContent = L("离线识别模型", "Offline model");
    modelInstall.textContent = asrInstalled
      ? L("已安装", "Installed")
      : asrError ? L("重试下载", "Retry download") : L("下载并使用", "Download & use");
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
  let asrInstalling = false;
  let asrProgress = 0;
  let asrError = "";
  let asrVoiceDefault: boolean | undefined;
  let selectedSource: "ime" | "local" = "ime";
  let sourceInitialized = false;
  let asrPoll: number | undefined;
  let pendingSave: Promise<void> = Promise.resolve();

  const applyInputSource = (source: string): void => {
    const local = source === "local";
    for (const button of sourceSeg.querySelectorAll<HTMLButtonElement>("button[data-source]"))
      button.classList.toggle("on", button.dataset.source === (local ? "local" : "ime"));
    imePanel.hidden = local;
    modelRow.hidden = !local;
    if (!local) {
      sourceHint.hidden = true;
      sourceHint.textContent = "";
      return;
    }
    sourceHint.hidden = false;
    if (asrInstalling) {
      modelInstall.hidden = true;
      modelState.textContent = L(`正在下载… ${asrProgress}%`, `Downloading… ${asrProgress}%`);
      sourceHint.textContent = L(
        "正在下载离线识别模型，完成后会自动启用本地模型。下载期间请不要关闭窗口。",
        "Downloading the offline model. It will be enabled automatically; keep this window open while it downloads.",
      );
    } else if (asrInstalled) {
      modelInstall.hidden = true;
      modelState.textContent = L("已安装，可以使用", "Installed and ready");
      sourceHint.textContent = asrVoiceDefault === false
        ? L(
            "语音键当前是「自定义事件」，本地模型只接管「默认行为」，所以现在不会生效。请先把语音键恢复为默认行为。",
            "The voice key uses custom events; the local model only applies to the default behavior. Restore the voice key to its default behavior first.",
          )
        : L(
            "本地模型直接输入文字，不再使用输入法。",
            "The local model types text directly; the input method is not used.",
          );
    } else if (asrError) {
      modelInstall.hidden = false;
      modelState.textContent = L("尚未安装（约 240 MB）", "Not installed (about 240 MB)");
      sourceHint.textContent = L(
        `本地模型下载失败：${asrError}。请点击右侧按钮重试。`,
        `Local model download failed: ${asrError}. Use the button on the right to retry.`,
      );
    } else {
      modelInstall.hidden = false;
      modelState.textContent = L("尚未安装（约 240 MB）", "Not installed (about 240 MB)");
      sourceHint.textContent = L(
        "还没安装本地模型。点击「下载并使用」，下载完成后会自动启用，不需要再配置输入法快捷键。",
        "The local model is not installed. Click Download & use; it will be enabled automatically when ready, with no input-method shortcut needed.",
      );
    }
  };

  const refreshSourceStatus = (): void => {
    void invoke<{
      installed: boolean;
      installing?: boolean;
      progress?: number;
      error?: string;
      input_source: string;
      voice_default?: boolean;
    }>("kd_asr_install_status")
      .then((status) => {
        asrInstalled = status.installed;
        asrInstalling = status.installing === true;
        asrProgress = Number(status.progress ?? 0);
        asrError = status.error ?? "";
        asrVoiceDefault = status.voice_default;
        if (!sourceInitialized) {
          selectedSource = status.input_source === "local" ? "local" : "ime";
          sourceInitialized = true;
        }
        applyInputSource(selectedSource);
        window.clearTimeout(asrPoll);
        if (asrInstalling)
          asrPoll = window.setTimeout(() => void refreshSourceStatus(), 1000);
      })
      .catch(() => undefined);
  };

  const save = (patch: Record<string, unknown>): Promise<void> => {
    pendingSave = pendingSave
      .then(() => invoke("kd_save_app_settings", { patch }))
      .then(() => notifyOutside())
      .catch(() => undefined);
    return pendingSave;
  };

  /** 外面（设备页卡片）要按设置刷新标题。 */
  const notifyOutside = (): void => {
    window.dispatchEvent(new CustomEvent("ime-settings-changed"));
  };

  sourceSeg.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("button[data-source]");
    if (!button)
      return;
    const source = button.dataset.source === "local" ? "local" : "ime";
    selectedSource = source;
    sourceInitialized = true;
    applyInputSource(source);
    void save({ input_source: source });
  });

  const startLocalModelInstall = (): void => {
    if (asrInstalling)
      return;
    selectedSource = "local";
    sourceInitialized = true;
    asrError = "";
    applyInputSource("local");
    void (async () => {
      await save({ input_source: "local" });
      try {
        await invoke("kd_asr_install");
        refreshSourceStatus();
      } catch (error) {
        asrInstalling = false;
        asrError = String(error);
        applyInputSource("local");
      }
    })();
  };
  modelInstall.addEventListener("click", startLocalModelInstall);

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
    selectedSource = settings.input_source === "local" ? "local" : "ime";
    sourceInitialized = true;
    applyInputSource(selectedSource);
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

  const isVoiceInputConfiguredNow = async (): Promise<boolean> => {
    try {
      const [settings, status] = await Promise.all([
        invoke<Record<string, unknown>>("kd_get_app_settings"),
        invoke<{ installed?: boolean; input_source?: string }>("kd_asr_install_status"),
      ]);
      const readiness = voiceInputReadiness(settings, status);
      if (!readiness.preferredSource)
        return false;
      // At least one backend is configured. If the saved source points at the
      // other, unavailable one, switch to the ready backend automatically.
      const current = status.input_source
        ?? (typeof settings.input_source === "string" ? settings.input_source : "ime");
      if (current !== readiness.preferredSource) {
        await save({ input_source: readiness.preferredSource });
        refreshSourceStatus();
      }
      return true;
    } catch {
      // 读不到配置时宁可继续要求设置，不能让未配置的状态被放行。
      return false;
    }
  };

  const syncRequiredUi = (): void => {
    mainPanel.hidden = onboardingPrompt;
    onboardingPanel.hidden = !onboardingPrompt;
    requiredBox.hidden = !required;
    requiredErrorBox.hidden = !required || !requiredErrorShown;
    closeButton.hidden = required;
    dialog.classList.toggle("is-required", required);
    doneButton.textContent = required ? L("开始使用", "Start using") : L("确认", "OK");
  };

  const openSettings = (forceRequired: boolean): void => {
    required = forceRequired;
    requiredErrorShown = false;
    onboardingPrompt = false;
    sourceInitialized = false;
    closePad();
    applyStatic();
    syncRequiredUi();
    refreshSourceStatus();
    dialog.classList.add("open");
    void load();
  };

  const showRequiredPrompt = (): void => {
    required = true;
    requiredErrorShown = false;
    onboardingPrompt = true;
    closePad();
    syncRequiredUi();
    dialog.classList.add("open");
  };

  const close = async (): Promise<void> => {
    // 首次提示必须先选择一种安装/配置方式，不能直接关闭。
    if (onboardingPrompt)
      return;
    if (required) {
      // 等待刚选的快捷键/输入方式落盘，再按后端的真实状态判断。
      await pendingSave;
      if (!(await isVoiceInputConfiguredNow())) {
        requiredErrorShown = true;
        applyStatic();
        syncRequiredUi();
        refreshSourceStatus();
        return;
      }
      required = false;
      requiredErrorShown = false;
      syncRequiredUi();
    }
    closePad();
    dialog.classList.remove("open");
  };
  closeButton.addEventListener("click", () => {
    if (!required)
      void close();
  });
  doneButton.addEventListener("click", () => void close());
  onboardingUseIme.addEventListener("click", () => {
    void (async () => {
      await save({ input_source: "ime" });
      openSettings(true);
    })();
  });
  onboardingInstallLocal.addEventListener("click", () => {
    void (async () => {
      await save({ input_source: "local" });
      openSettings(true);
      startLocalModelInstall();
    })();
  });
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog)
      void close();
  });

  host.addEventListener("click", (event) => {
    if ((event.target as HTMLElement).closest("[data-open-ime]") && !required)
      openSettings(false);
  });

  // 每次进程启动（本对话框首次挂载）检查一次：既没有可用的输入法快捷键，
  // 也没有安装本地模型时，先弹出安装/配置说明；完成一种之前不能进入应用。
  void (async () => {
    if (!(await isVoiceInputConfiguredNow()))
      showRequiredPrompt();
  })();
}
