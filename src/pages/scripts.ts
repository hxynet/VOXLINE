import * as monaco from "monaco-editor";
import editorWorker from "monaco-editor/esm/vs/editor/editor.worker?worker";
import tsWorker from "monaco-editor/esm/vs/language/typescript/ts.worker?worker";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { transform } from "sucrase";
import { startScript } from "../lib/script-runner";
import { exportOwners, scriptProblem } from "../lib/script-exports";
import { L } from "../i18n";

/** 保存时顺带写一份编译产物（`.js`）：后台脚本引擎只认 JS，源码仍是 TypeScript。 */
async function writeCompiled(name: string, source: string): Promise<void> {
  if (!name.endsWith(".ts")) return;
  try {
    const { code } = transform(source, { transforms: ["typescript"] });
    await invoke("kd_write_script_compiled", {
      name: name.replace(/\.ts$/, ".js"),
      source: code,
    });
  } catch (error) {
    console.warn("[scripts] 编译产物写入失败", error);
  }
}

self.MonacoEnvironment = {
  getWorker(_moduleId: string, label: string) {
    if (label === "typescript" || label === "javascript")
      return new tsWorker();
    return new editorWorker();
  },
};

const API_DECLARATION = `
declare function log(...values: unknown[]): void;
declare function sleep(ms: number): Promise<void>;
declare function sendKeys(...keys: string[]): void;
declare function sendText(text: string): void;
declare function launchApp(target: string): void;
declare function foregroundTitle(): string;
`;

interface ScriptEntry {
  name: string;
}

interface Tab {
  name: string;
  content: string;
  saved: string;
}

interface CallFrame {
  functionName: string;
  line: number;
}

// 与调试客户端一致的调试控制符号。
const TREE_ICON = `<svg viewBox="138 138 748 748" width="10" height="10" fill="currentColor" aria-hidden="true"><path d="M213.333333 138.666667A74.666667 74.666667 0 0 0 138.666667 213.333333v85.333334c0 41.216 33.450667 74.666667 74.666666 74.666666h53.333334V725.333333c0 41.216 33.450667 74.666667 74.666666 74.666667h224V810.666667c0 41.216 33.450667 74.666667 74.666667 74.666666h170.666667A74.666667 74.666667 0 0 0 885.333333 810.666667v-85.333334A74.666667 74.666667 0 0 0 810.666667 650.666667h-170.666667A74.666667 74.666667 0 0 0 565.333333 725.333333v10.666667H341.333333a10.666667 10.666667 0 0 1-10.666666-10.666667v-224h234.666666V512c0 41.216 33.450667 74.666667 74.666667 74.666667h170.666667A74.666667 74.666667 0 0 0 885.333333 512v-85.333333A74.666667 74.666667 0 0 0 810.666667 352h-170.666667A74.666667 74.666667 0 0 0 565.333333 426.666667v10.666666h-234.666666v-64H384A74.666667 74.666667 0 0 0 458.666667 298.666667V213.333333A74.666667 74.666667 0 0 0 384 138.666667H213.333333zM202.666667 213.333333A10.666667 10.666667 0 0 1 213.333333 202.666667h170.666667a10.666667 10.666667 0 0 1 10.666667 10.666666v85.333334a10.666667 10.666667 0 0 1-10.666667 10.666666H213.333333A10.666667 10.666667 0 0 1 202.666667 298.666667V213.333333z m426.666666 213.333334a10.666667 10.666667 0 0 1 10.666667-10.666667h170.666667a10.666667 10.666667 0 0 1 10.666666 10.666667v85.333333a10.666667 10.666667 0 0 1-10.666666 10.666667h-170.666667a10.666667 10.666667 0 0 1-10.666667-10.666667v-85.333333z m0 298.666666a10.666667 10.666667 0 0 1 10.666667-10.666666h170.666667a10.666667 10.666667 0 0 1 10.666666 10.666666v85.333334a10.666667 10.666667 0 0 1-10.666666 10.666666h-170.666667a10.666667 10.666667 0 0 1-10.666667-10.666666v-85.333334z"/></svg>`;

const PROBE_ICON = `<svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><circle cx="8" cy="8" r="3.2"/><path d="M8 1v2.4M8 12.6V15M1 8h2.4M12.6 8H15" stroke-linecap="round"/></svg>`;

const ICON_ATTRS = 'viewBox="0 0 16 16" width="16" height="16" fill="currentColor" aria-hidden="true"';
const DEBUG_ICONS = {
  continue: `<svg ${ICON_ATTRS}><path d="M4 2.5v11l9-5.5z"/></svg>`,
  over: `<svg ${ICON_ATTRS}><path d="M10.5 3.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z"/><path d="M2.5 4.5h6v1h-6z"/><path d="M6 9.5l2.5-2.5L11 9.5z"/><path d="M8.5 7.5h1V12h-1z"/></svg>`,
  into: `<svg ${ICON_ATTRS}><path d="M8.5 2.5h-1v6.9L5.2 7.1 4.5 7.8 8 11.3l3.5-3.5-.7-.7-2.3 2.3z"/><path d="M3.5 12.5h9v1h-9z"/></svg>`,
  out: `<svg ${ICON_ATTRS}><path d="M8.5 11.4V4.5L6.2 6.8 5.5 6.1 8 3.6l2.5 2.5-.7.7-1.3-1.3v5.9z"/><path d="M3.5 12.5h9v1h-9z"/></svg>`,
  pause: `<svg ${ICON_ATTRS}><path d="M5 3h2v10H5zM9 3h2v10H9z"/></svg>`,
  stop: `<svg ${ICON_ATTRS}><path d="M4 4h8v8H4z"/></svg>`,
};

let editor: monaco.editor.IStandaloneCodeEditor | null = null;
/** 上次选中的标签名：切语言重挂载后回到同一个脚本。 */
let rememberedTab: string | null = null;

export function mountScripts(host: HTMLElement): void {
  const tabs: Tab[] = [];
  const breakpoints = new Set<number>();
  let active = -1;
  let running = false;

  host.innerHTML = `
    <div class="scripts-page">
      <div class="script-tabs-wrap">
        <button class="tab-scroll prev" id="tab-prev" aria-label="向左滚动">‹</button>
        <div class="script-tabs" id="script-tabs"></div>
        <button class="tab-scroll next" id="tab-next" aria-label="向右滚动">›</button>
      </div>
      <div class="name-dialog" id="confirm-dialog" hidden>
        <div class="name-panel">
          <div class="name-title" id="confirm-title">删除脚本</div>
          <div class="confirm-text" id="confirm-text"></div>
          <div class="name-foot">
            <button class="btn" id="confirm-cancel">取消</button>
            <button class="btn danger" id="confirm-ok">删除</button>
          </div>
        </div>
      </div>
      <div class="name-dialog" id="name-dialog" hidden>
        <div class="name-panel">
          <div class="name-title" id="name-title">新建脚本</div>
          <input class="name-input" id="name-input" spellcheck="false" />
          <div class="name-hint" id="name-hint"></div>
          <div class="name-foot">
            <button class="btn" id="name-cancel">取消</button>
            <button class="btn primary" id="name-ok">确定</button>
          </div>
        </div>
      </div>
      <div class="name-dialog" id="call-dialog" hidden>
        <div class="name-panel call-panel">
          <div class="name-title">调试调用</div>
          <div class="name-hint">选择要调用的函数；有参数就填上，没有直接开始。</div>
          <select class="name-input" id="call-fn"></select>
          <div class="call-params" id="call-params"></div>
          <div class="name-foot">
            <button class="btn" id="call-cancel">取消</button>
            <button class="btn primary" id="call-ok">开始调试</button>
          </div>
        </div>
      </div>
      <div class="dbg-hover" id="dbg-hover" hidden></div>
      <section class="script-main">
        <div class="script-toolbar">
          <span class="script-name" id="script-name">未选择脚本</span>
          <div class="debug-controls" id="debug-controls">
            <button class="btn icon" id="dbg-continue" title="调试" aria-label="调试">${DEBUG_ICONS.continue}<span class="dbg-label">调试</span></button>
            <button class="btn icon" id="dbg-over" title="单步跳过" aria-label="单步跳过" disabled>${DEBUG_ICONS.over}</button>
            <button class="btn icon" id="dbg-into" title="单步进入" aria-label="单步进入" disabled>${DEBUG_ICONS.into}</button>
            <button class="btn icon" id="dbg-out" title="单步跳出" aria-label="单步跳出" disabled>${DEBUG_ICONS.out}</button>
            <button class="btn icon" id="dbg-pause" title="暂停" aria-label="暂停" disabled>${DEBUG_ICONS.pause}</button>
            <button class="btn icon" id="dbg-stop" title="停止" aria-label="停止" disabled>${DEBUG_ICONS.stop}</button>
          </div>
          <div class="toolbar-actions">
            <button class="btn" id="save-script">保存</button>
          </div>
        </div>
        <div class="editor-host" id="editor-host"></div>
        <div class="debug-panel" id="debug-panel" hidden>
          <div class="debug-head">调用栈</div>
          <div class="debug-stack" id="debug-stack"></div>
        </div>
        <div class="script-output">
          <div class="output-head">输出</div>
          <pre id="script-output-text"></pre>
        </div>
      </section>
    </div>`;

  const tabsEl = host.querySelector<HTMLDivElement>("#script-tabs")!;
  const nameEl = host.querySelector<HTMLSpanElement>("#script-name")!;
  const outputEl = host.querySelector<HTMLPreElement>("#script-output-text")!;
  const debugPanel = host.querySelector<HTMLDivElement>("#debug-panel")!;
  const debugStack = host.querySelector<HTMLDivElement>("#debug-stack")!;
  const editorHost = host.querySelector<HTMLDivElement>("#editor-host")!;

  monaco.languages.typescript.typescriptDefaults.setCompilerOptions({
    target: monaco.languages.typescript.ScriptTarget.ES2020,
    module: monaco.languages.typescript.ModuleKind.ESNext,
    strict: false,
    allowNonTsExtensions: true,
  });
  monaco.languages.typescript.typescriptDefaults.addExtraLib(
    API_DECLARATION,
    "file:///voxline.d.ts",
  );

  // 编辑器主题跟着外壳走：底色/字色直接取当前主题变量，切换时重设。
  const prefersDark = (): boolean =>
    document.documentElement.dataset.mode === "dark";
  const cssValue = (name: string): string =>
    getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  const applyEditorTheme = (): void => {
    const background = cssValue("--surface") || "#ffffff";
    const foreground = cssValue("--ink") || "#141414";
    const line = cssValue("--line") || "#e6e6e6";
    const inset = cssValue("--inset") || background;
    monaco.editor.defineTheme("voxline", {
      base: prefersDark() ? "vs-dark" : "vs",
      inherit: true,
      rules: [],
      colors: {
        "editor.background": background,
        "editor.foreground": foreground,
        "editor.lineHighlightBackground": inset,
        "editorLineNumber.foreground": line,
        "editorGutter.background": background,
        "editorWidget.background": background,
      },
    });
    monaco.editor.setTheme("voxline");
  };
  editor = monaco.editor.create(editorHost, {
    value: "",
    language: "typescript",
    theme: "voxline",
    automaticLayout: true,
    glyphMargin: true,
    fontSize: 13,
    minimap: { enabled: false },
    scrollBeyondLastLine: false,
    tabSize: 2,
  });

  const createdEditor = editor;

  applyEditorTheme();
  const themeObserver = new MutationObserver(() => applyEditorTheme());
  themeObserver.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-theme", "data-mode"],
  });

  editor.onDidChangeModelContent(() => {
    if (active >= 0)
      tabs[active].content = editor?.getValue() ?? "";
  });

  let breakpointDecorations: monaco.editor.IEditorDecorationsCollection | null = null;
  let pausedDecorations: monaco.editor.IEditorDecorationsCollection | null = null;

  function renderBreakpoints(): void {
    breakpointDecorations?.clear();
    breakpointDecorations = editor!.createDecorationsCollection(
      [...breakpoints].map((line) => ({
        range: new monaco.Range(line, 1, line, 1),
        options: { glyphMarginClassName: "breakpoint-glyph" },
      })),
    );
  }

  function markPausedLine(line: number): void {
    pausedDecorations?.clear();
    if (!editor || line <= 0)
      return;
    pausedDecorations = editor.createDecorationsCollection([
      {
        range: new monaco.Range(line, 1, line, 1),
        options: { isWholeLine: true, className: "paused-line" },
      },
    ]);
    editor.revealLineInCenter(line);
  }

  editor.onMouseDown((event) => {
    const type = event.target.type;
    if (
      type !== monaco.editor.MouseTargetType.GUTTER_GLYPH_MARGIN
      && type !== monaco.editor.MouseTargetType.GUTTER_LINE_NUMBERS
    )
      return;
    const line = event.target.position?.lineNumber;
    if (!line)
      return;
    if (breakpoints.has(line))
      breakpoints.delete(line);
    else
      breakpoints.add(line);
    renderBreakpoints();
    const sorted = [...breakpoints].sort((a, b) => a - b);
    setOutput(
      sorted.length === 0
        ? L("没有断点", "No breakpoints")
        : L(
            `断点：${sorted.map((n) => `第 ${n} 行`).join("、")}`,
            `Breakpoints: ${sorted.map((n) => `line ${n}`).join(", ")}`,
          ),
    );
  });

  const appendOutput = (text: string): void => {
    outputEl.textContent = `${outputEl.textContent ?? ""}${text}\n`;
    outputEl.scrollTop = outputEl.scrollHeight;
  };
  const setOutput = (text: string): void => {
    outputEl.textContent = text;
  };

  const dialog = host.querySelector<HTMLDivElement>("#name-dialog")!;
  const dialogTitle = host.querySelector<HTMLDivElement>("#name-title")!;
  const dialogInput = host.querySelector<HTMLInputElement>("#name-input")!;
  const dialogHint = host.querySelector<HTMLDivElement>("#name-hint")!;
  let dialogResolve: ((value: string | null) => void) | null = null;

  function closeDialog(value: string | null): void {
    dialog.hidden = true;
    const resolve = dialogResolve;
    dialogResolve = null;
    resolve?.(value);
  }

  /** 输入脚本名的对话框：返回去掉首尾空白并补全扩展名的名字，取消返回 null。 */
  function askScriptName(title: string, initial: string): Promise<string | null> {
    dialogTitle.textContent = title;
    dialogInput.value = initial;
    dialogHint.textContent = "";
    dialog.hidden = false;
    dialogInput.focus();
    const dot = initial.lastIndexOf(".");
    dialogInput.setSelectionRange(0, dot > 0 ? dot : initial.length);
    return new Promise((resolve) => {
      dialogResolve = resolve;
    });
  }

  function submitDialog(): void {
    const raw = dialogInput.value.trim();
    if (!raw) {
      dialogHint.textContent = L("脚本名不能为空", "Script name cannot be empty");
      return;
    }
    const name = /\.(ts|js)$/.test(raw) ? raw : `${raw}.ts`;
    if (tabs.some((tab) => tab.name === name) && name !== tabs[active]?.name) {
      dialogHint.textContent = L(`已经有 ${name} 了`, `${name} already exists`);
      return;
    }
    closeDialog(name);
  }

  dialogInput.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      submitDialog();
    } else if (event.key === "Escape") {
      event.preventDefault();
      closeDialog(null);
    }
  });
  host.querySelector("#name-ok")?.addEventListener("click", () => submitDialog());
  host.querySelector("#name-cancel")?.addEventListener("click", () => closeDialog(null));

  const confirmDialog = host.querySelector<HTMLDivElement>("#confirm-dialog")!;
  const confirmText = host.querySelector<HTMLDivElement>("#confirm-text")!;
  let confirmResolve: ((value: boolean) => void) | null = null;

  function askConfirm(message: string): Promise<boolean> {
    confirmText.textContent = message;
    confirmDialog.hidden = false;
    return new Promise((resolve) => {
      confirmResolve = resolve;
    });
  }

  function closeConfirm(value: boolean): void {
    confirmDialog.hidden = true;
    const resolve = confirmResolve;
    confirmResolve = null;
    resolve?.(value);
  }

  host.querySelector("#confirm-ok")?.addEventListener("click", () => closeConfirm(true));
  host.querySelector("#confirm-cancel")?.addEventListener("click", () => closeConfirm(false));
  confirmDialog.addEventListener("click", (event) => {
    if (event.target === confirmDialog) closeConfirm(false);
  });

  async function renameTab(index: number): Promise<void> {
    const tab = tabs[index];
    if (!tab) return;
    const next = await askScriptName(L("重命名脚本", "Rename script"), tab.name);
    if (!next || next === tab.name) return;
    const content = index === active ? editor?.getValue() ?? tab.content : tab.content;
    try {
      await invoke("kd_rename_script", { oldName: tab.name, newName: next });
      await invoke("kd_write_script", { name: next, source: content }).catch(() => undefined);
      await writeCompiled(next, content);
      tab.name = next;
      tab.content = content;
      tab.saved = content;
      if (index === active) nameEl.textContent = next;
      renderTabs();
      setOutput(L(`已重命名为 ${next}`, `Renamed to ${next}`));
    } catch (error) {
      setOutput(L(`重命名失败：${String(error)}`, `Rename failed: ${String(error)}`));
    }
  }

  function updateTabScroll(): void {
    const prev = host.querySelector<HTMLButtonElement>("#tab-prev");
    const next = host.querySelector<HTMLButtonElement>("#tab-next");
    const wrap = host.querySelector<HTMLDivElement>(".script-tabs-wrap");
    if (!prev || !next || !wrap) return;
    const overflow = tabsEl.scrollWidth > tabsEl.clientWidth + 2;
    wrap.classList.toggle("scrollable", overflow);
    prev.disabled = !overflow || tabsEl.scrollLeft <= 1;
    next.disabled = !overflow || tabsEl.scrollLeft >= tabsEl.scrollWidth - tabsEl.clientWidth - 1;
  }

  function scrollTabs(direction: number): void {
    tabsEl.scrollBy({ left: direction * Math.max(120, tabsEl.clientWidth * 0.6), behavior: "smooth" });
  }

  host.querySelector("#tab-prev")?.addEventListener("click", () => scrollTabs(-1));
  host.querySelector("#tab-next")?.addEventListener("click", () => scrollTabs(1));
  tabsEl.addEventListener("scroll", () => updateTabScroll());

  function renderTabs(): void {
    tabsEl.innerHTML = `
      ${tabs
        .map(
          (tab, index) => `
            <button class="script-tab${index === active ? " active" : ""}" data-tab="${index}">
              <span class="tab-label" data-tab-label="${index}" title="双击重命名">${tab.name}${tab.content !== tab.saved ? " •" : ""}</span>
              <span class="tab-close" data-close="${index}">×</span>
            </button>`,
        )
        .join("")}
      <button class="script-tab add" id="new-tab">+</button>`;

    for (const button of tabsEl.querySelectorAll<HTMLButtonElement>("[data-tab]")) {
      button.addEventListener("click", () => {
        const index = Number(button.dataset.tab);
        if (index !== active)
          selectTab(index);
      });
    }
    for (const label of tabsEl.querySelectorAll<HTMLSpanElement>("[data-tab-label]")) {
      label.addEventListener("dblclick", (event) => {
        event.stopPropagation();
        event.preventDefault();
        void renameTab(Number(label.dataset.tabLabel));
      });
    }
    for (const close of tabsEl.querySelectorAll<HTMLSpanElement>("[data-close]")) {
      close.addEventListener("click", (event) => {
        event.stopPropagation();
        void requestCloseTab(Number(close.dataset.close));
      });
    }
    tabsEl.querySelector("#new-tab")?.addEventListener("click", () => {
      void newTab();
    });
    requestAnimationFrame(() => updateTabScroll());
  }

  function selectTab(index: number): void {
    if (index < 0 || index >= tabs.length)
      return;
    active = index;
    rememberedTab = tabs[index].name;
    nameEl.textContent = tabs[index].name;
    editor?.setValue(tabs[index].content);
    renderTabs();
  }

  /** × 按钮是真的删文件，先确认再动手。 */
  async function requestCloseTab(index: number): Promise<void> {
    const tab = tabs[index];
    if (!tab) return;
    const dirty = index === active
      ? (editor?.getValue() ?? tab.content) !== tab.saved
      : tab.content !== tab.saved;
    const extra = dirty ? L("未保存的修改也会一起丢掉。", "Unsaved changes will be lost too.") : "";
    const ok = await askConfirm(
      L(
        `删除脚本 ${tab.name}？文件会从磁盘移除。${extra}`,
        `Delete script ${tab.name}? The file will be removed from disk. ${extra}`,
      ),
    );
    if (!ok) return;
    try {
      await invoke("kd_delete_script", { name: tab.name });
    } catch (error) {
      setOutput(L(`删除失败：${String(error)}`, `Delete failed: ${String(error)}`));
      return;
    }
    closeTab(index);
    setOutput(L(`已删除 ${tab.name}`, `Deleted ${tab.name}`));
  }

  function closeTab(index: number): void {
    if (index < 0 || index >= tabs.length)
      return;
    tabs.splice(index, 1);
    if (tabs.length === 0) {
      active = -1;
      nameEl.textContent = L("未选择脚本", "No script selected");
      editor?.setValue("");
      renderTabs();
      return;
    }
    selectTab(Math.min(index, tabs.length - 1));
  }

  async function newTab(): Promise<void> {
    const asked = await askScriptName(
      L("新建脚本", "New script"),
      `script-${Date.now().toString().slice(-5)}.ts`,
    );
    if (!asked) return;
    const name = asked;
    const source = L(
      "// 用 export 导出函数：每个函数不能有参数，函数名不能和别的脚本重名\n" +
        "export async function run(): Promise<void> {\n" +
        '  log("开始");\n' +
        "}\n",
      "// Export functions with export: no parameters, and names must be unique across scripts\n" +
        "export async function run(): Promise<void> {\n" +
        '  log("start");\n' +
        "}\n",
    );
    await invoke("kd_write_script", { name, source }).catch(() => undefined);
    await writeCompiled(name, source);
    tabs.push({ name, content: source, saved: source });
    selectTab(tabs.length - 1);
  }

  /** 保存前校验：必须有导出函数、每个函数一个参数、函数名不能和别的脚本重名。 */
  async function validateScript(name: string, source: string): Promise<string | null> {
    const own = scriptProblem(source);
    if (own)
      return own;
    let list: { name: string }[] = [];
    try {
      list = await invoke<{ name: string }[]>("kd_list_scripts");
    } catch {
      list = [];
    }
    const others: { name: string; source: string }[] = [];
    for (const entry of list) {
      if (entry.name === name)
        continue;
      try {
        others.push({ name: entry.name, source: await invoke<string>("kd_read_script", { name: entry.name }) });
      } catch {
        // 读不到的脚本不参与重名判断
      }
    }
    const owners = exportOwners([...others, { name, source }]);
    for (const [fnName, files] of owners) {
      if (files.length > 1 && files.includes(name))
        return L(
          `函数 ${fnName} 与其他脚本重名：${files.filter((file) => file !== name).join("、")}`,
          `Function ${fnName} is also exported by ${files.filter((file) => file !== name).join(", ")}`,
        );
    }
    return null;
  }

  host.querySelector("#save-script")!.addEventListener("click", () => {
    void (async () => {
      if (!editor || active < 0)
        return;
      const tab = tabs[active];
      tab.content = editor.getValue();
      const problem = await validateScript(tab.name, tab.content);
      if (problem) {
        setOutput(`保存失败：${problem}`);
        return;
      }
      try {
        await invoke("kd_write_script", { name: tab.name, source: tab.content });
        await writeCompiled(tab.name, tab.content);
        tab.saved = tab.content;
        renderTabs();
        setOutput(`已保存 ${tab.name}`);
      } catch (error) {
        setOutput(`保存失败：${String(error)}`);
      }
    })();
  });

  function renderStack(frames: CallFrame[]): void {
    debugPanel.hidden = frames.length === 0;
    debugStack.innerHTML = frames
      .map(
        (frame, index) => `
          <div class="debug-frame${index === 0 ? " current" : ""}">
            <span class="frame-name">${frame.functionName || L("(匿名)", "(anonymous)")}</span>
            <span class="frame-loc">${L(`第 ${frame.line} 行`, `line ${frame.line}`)}</span>
          </div>`,
      )
      .join("");
  }

  // 调试控件随状态启用：未调试时「继续」就是「调试」，其余禁用；
  // 调试中「继续」禁用直到暂停，暂停后才能继续或单步。
  type DebugState = "idle" | "running" | "paused";
  let debugState: DebugState = "idle";
  let debugSession: import("../lib/script-runner").ScriptSession | null = null;
  const continueButton = host.querySelector<HTMLButtonElement>("#dbg-continue")!;
  const hoverTip = host.querySelector<HTMLDivElement>("#dbg-hover")!;
  let hoverTimer: number | null = null;
  let hoverExpr = "";

  const setDebugState = (state: DebugState): void => {
    debugState = state;
    if (state !== "paused") hideHover();
    const enable = (selector: string, on: boolean): void => {
      const element = host.querySelector<HTMLButtonElement>(selector);
      if (element) element.disabled = !on;
    };
    const idle = state === "idle";
    continueButton.disabled = state === "running";
    continueButton.title = idle ? L("调试", "Debug") : L("继续", "Continue");
    continueButton.setAttribute("aria-label", continueButton.title);
    const label = continueButton.querySelector(".dbg-label");
    if (label) label.textContent = continueButton.title;
    enable("#dbg-over", state === "paused");
    enable("#dbg-into", state === "paused");
    enable("#dbg-out", state === "paused");
    enable("#dbg-pause", state === "running");
    enable("#dbg-stop", !idle);
  };
  setDebugState("idle");

  // ── 悬停取值：暂停时把光标下的表达式交给适配器在当前帧求值 ──
  function hideHover(): void {
    if (hoverTimer !== null) {
      clearTimeout(hoverTimer);
      hoverTimer = null;
    }
    hoverTip.hidden = true;
    hoverExpr = "";
  }

  // 取光标下的表达式：支持 a.b.c 这样的成员链，关键字/数字直接放弃。
  const hoverExpressionAt = (content: string, column: number): string | null => {
    if (column < 0 || column >= content.length || !/\w$/.test(content[column]))
      return null;
    const before = content.slice(0, column + 1).match(/[a-zA-Z_$][\w$]*(?:\.[a-zA-Z_$][\w$]*)*$/);
    if (!before)
      return null;
    const after = content.slice(column + 1).match(/^[\w$]*(?:\.[a-zA-Z_$][\w$]*)*/);
    const expression = before[0] + (after?.[0] ?? "");
    const head = expression.split(".")[0];
    if (/^(const|let|var|function|return|await|async|if|else|for|while|try|catch|import|export|new|typeof|true|false|null|undefined|this|class|of|in)$/.test(head))
      return null;
    return expression;
  };

  editor.onMouseMove((event) => {
    if (debugState !== "paused" || !debugSession) {
      hideHover();
      return;
    }
    const target = event.target;
    if (target.type !== monaco.editor.MouseTargetType.CONTENT_TEXT || !target.position) {
      hideHover();
      return;
    }
    const model = editor!.getModel();
    if (!model)
      return;
    const expression = hoverExpressionAt(
      model.getLineContent(target.position.lineNumber),
      target.position.column - 1,
    );
    if (!expression || expression === hoverExpr) {
      if (!expression) hideHover();
      return;
    }
    const browserEvent = event.event.browserEvent as MouseEvent;
    const x = browserEvent.clientX;
    const y = browserEvent.clientY;
    if (hoverTimer !== null) clearTimeout(hoverTimer);
    hoverTip.hidden = true;
    hoverTimer = window.setTimeout(() => {
      hoverTimer = null;
      if (debugState !== "paused" || !debugSession) return;
      void debugSession.adapter.evaluate(expression).then((result) => {
        if (result.error || debugState !== "paused") return;
        hoverExpr = expression;
        hoverTip.innerHTML = `<span class="dbg-hover-name">${expression}</span><span class="dbg-hover-type">${result.type}</span><span class="dbg-hover-value">${result.value}</span>`;
        hoverTip.hidden = false;
        hoverTip.style.left = `${Math.min(x + 12, window.innerWidth - 340)}px`;
        hoverTip.style.top = `${Math.min(y + 16, window.innerHeight - 90)}px`;
      });
    }, 350);
  });

  editor.onMouseLeave(() => hideHover());
  editor.onDidScrollChange(() => hideHover());

  interface CallParam {
    name: string;
    kind: "string" | "number" | "boolean";
  }

  /** 从源码里取导出函数及其参数（只认 export function / export async function）。 */
  function parseExports(source: string): { name: string; params: CallParam[] }[] {
    const found: { name: string; params: CallParam[] }[] = [];
    const pattern = /export\s+(?:async\s+)?function\s+([A-Za-z_$][\w$]*)\s*\(([^)]*)\)/g;
    for (const match of source.matchAll(pattern)) {
      const params = match[2]
        .split(",")
        .map((part) => part.trim())
        .filter(Boolean)
        .map((part) => {
          const [rawName, annotation = ""] = part.split(":").map((piece) => piece.trim());
          const name = rawName.replace(/[?=].*$/, "").trim();
          const kind = annotation.startsWith("number")
            ? "number"
            : annotation.startsWith("boolean")
              ? "boolean"
              : "string";
          return { name, kind } as CallParam;
        });
      found.push({ name: match[1], params });
    }
    return found;
  }

  const callDialog = host.querySelector<HTMLDivElement>("#call-dialog")!;
  const callFn = host.querySelector<HTMLSelectElement>("#call-fn")!;
  const callParams = host.querySelector<HTMLDivElement>("#call-params")!;
  let callResolve: ((value: { entry: string; args: unknown[] } | null) => void) | null = null;
  let currentExports: { name: string; params: CallParam[] }[] = [];

  const renderCallParams = (): void => {
    const picked = currentExports.find((item) => item.name === callFn.value);
    if (!picked || picked.params.length === 0) {
      callParams.innerHTML = "";
      return;
    }
    callParams.innerHTML = picked.params
      .map(
        (param, index) => `<div class="call-row">
          <span class="call-name">${param.name}</span>
          <input class="name-input" data-arg="${index}" data-kind="${param.kind}" placeholder="${param.kind}" spellcheck="false" />
        </div>`,
      )
      .join("");
  };

  function askCall(source: string): Promise<{ entry: string; args: unknown[] } | null> {
    currentExports = parseExports(source);
    if (currentExports.length === 0)
      return Promise.resolve(null);
    callFn.innerHTML = currentExports
      .map((item) => `<option value="${item.name}">${item.name}</option>`)
      .join("");
    renderCallParams();
    callDialog.hidden = false;
    return new Promise((resolve) => {
      callResolve = resolve;
    });
  }

  const closeCall = (value: { entry: string; args: unknown[] } | null): void => {
    callDialog.hidden = true;
    const resolve = callResolve;
    callResolve = null;
    resolve?.(value);
  };

  callFn.addEventListener("change", renderCallParams);
  host.querySelector("#call-cancel")?.addEventListener("click", () => closeCall(null));
  host.querySelector("#call-ok")?.addEventListener("click", () => {
    const entry = callFn.value;
    const picked = currentExports.find((item) => item.name === entry);
    const args = [...callParams.querySelectorAll<HTMLInputElement>("input[data-arg]")].map((input) => {
      const kind = input.dataset.kind;
      const raw = input.value;
      if (kind === "number")
        return Number(raw || 0);
      if (kind === "boolean")
        return raw.trim().toLowerCase() === "true";
      return raw;
    });
    closeCall(picked ? { entry, args } : null);
  });

  const startDebug = (): void => {
    void (async () => {
      if (!editor || active < 0 || running)
        return;
      const tab = tabs[active];
      tab.content = editor.getValue();
      setOutput("");
      renderStack([]);
      const picked = await askCall(tab.content);
      if (!picked) {
        appendOutput(L("脚本里没有导出函数（export function …），没有可调用的入口。", "This script exports no function (export function …), nothing to call."));
        return;
      }
      appendOutput(
        L(
          `正在启动调试：${picked.entry}()（engine262 在页面内解释执行）`,
          `Starting debug: ${picked.entry}() (engine262, interpreted in page)`,
        ),
      );

      try {
        const session = await startScript({
          name: tab.name,
          source: tab.content,
          fn: picked.entry,
          args: picked.args,
          api: {
            sendKeys: (...keys) => void invoke("kd_send_keys", { keys }).catch(() => undefined),
            sendText: (text) => void invoke("kd_send_text", { text }).catch(() => undefined),
            launchApp: (target) => void invoke("kd_launch_app", { target }).catch(() => undefined),
            foregroundTitle: () => "",
          },
          onOutput: appendOutput,
          onEnd: () => {
            debugSession = null;
            running = false;
            setDebugState("idle");
            renderStack([]);
          },
          breakpoints: [...breakpoints],
          onPaused: (line) => {
            if (line === null) {
              setDebugState("running");
              return;
            }
            setDebugState("paused");
            appendOutput(L(`⏸ 暂停：第 ${line} 行`, `⏸ Paused: line ${line}`));
            markPausedLine(line);
          },
        });
        debugSession = session;
        setDebugState("running");
        running = true;
      } catch (error) {
        appendOutput(L(`脚本出错：${String(error)}`, `Script error: ${String(error)}`));
        setDebugState("idle");
      }
      return;
    })();
  };

  // 调试控制：直接驱动 engine262 适配器（页面内解释执行，不需要 CDP）。
  const withSession = (action: (adapter: NonNullable<typeof debugSession>["adapter"]) => void) => {
    if (!debugSession)
      return;
    try {
      action(debugSession.adapter);
    } catch (error) {
      appendOutput(L(`调试指令失败：${String(error)}`, `Debug command failed: ${String(error)}`));
    }
  };

  continueButton.addEventListener("click", () => {
    if (debugState === "idle") {
      startDebug();
      return;
    }
    withSession((adapter) => adapter.continue());
  });
  host.querySelector("#dbg-continue")?.addEventListener("click", () => withSession((a) => a.continue()));
  host.querySelector("#dbg-over")?.addEventListener("click", () => withSession((a) => a.stepOver()));
  host.querySelector("#dbg-into")?.addEventListener("click", () => withSession((a) => a.stepInto()));
  host.querySelector("#dbg-out")?.addEventListener("click", () => withSession((a) => a.stepOut()));
  host.querySelector("#dbg-pause")?.addEventListener("click", () => withSession((a) => a.pause()));
  host.querySelector("#dbg-stop")?.addEventListener("click", () => {
    debugSession?.dispose();
    debugSession = null;
    running = false;
    setDebugState("idle");
    appendOutput(L("已停止", "Stopped"));
  });

  // ── 控件探针：鼠标在某个控件上停留 5 秒，给出获取它的写法 ──
  interface ProbeChild {
    name: string;
    controlType: number;
    helpText: string;
  }
  interface ProbeNode {
    name: string;
    controlType: number;
    automationId: string;
    className: string;
    helpText: string;
    children?: ProbeChild[];
    x?: number;
    y?: number;
  }
  interface ProbePayload {
    windowTitle: string;
    processName: string;
    chain: ProbeNode[];
    path?: string;
  }
  const UIA_TYPES: Record<number, string> = {
    50000: "Button", 50001: "Calendar", 50002: "CheckBox", 50003: "ComboBox", 50004: "Edit",
    50005: "Hyperlink", 50006: "Image", 50007: "ListItem", 50008: "List", 50009: "Menu",
    50010: "MenuBar", 50011: "MenuItem", 50013: "RadioButton", 50014: "ScrollBar",
    50015: "Slider", 50018: "Tab", 50019: "TabItem", 50020: "Text", 50021: "ToolBar",
    50022: "ToolTip", 50023: "Tree", 50024: "TreeItem", 50026: "Group", 50028: "DataGrid",
    50029: "DataItem", 50030: "Document", 50031: "SplitButton", 50032: "Window",
    50033: "Pane", 50036: "Table", 50037: "TitleBar",
  };

  // 放在页头标题行右侧（与「脚本」同一行），提示文字在按钮左边。
  // 结果块紧跟在「脚本」标题右边（20px 间距），宽度撑满中间剩余空间；
  // 探针按钮仍在页头最右侧。
  const probeBlock = document.createElement("div");
  probeBlock.className = "probe-block";
  probeBlock.id = "probe-block";
  probeBlock.hidden = true;
  probeBlock.innerHTML = `
    <pre class="probe-text" id="probe-text"></pre>
    <div class="probe-tools">
      <button class="probe-mini" id="probe-clear" title="关闭" aria-label="关闭">✕</button>
      <button class="probe-mini" id="probe-copy" title="复制" aria-label="复制">⧉</button>
      <button class="probe-mini" id="probe-tree" title="显示 UI 树" aria-label="显示 UI 树">${TREE_ICON}</button>
    </div>`;
  const attachHeaderControls = (): void => {
    const inline = document.querySelector<HTMLElement>("#header-inline");
    if (inline && !probeBlock.isConnected)
      inline.append(probeBlock);
    const actions = document.querySelector<HTMLElement>("#header-actions");
    if (actions && !probeButton.isConnected)
      actions.append(probeButton);
  };

  const probeButton = document.createElement("button");
  probeButton.className = "btn icon";
  probeButton.id = "probe-btn";
  probeButton.title = L("控件探针，点击后在目标控件上悬停5秒", "Control probe: click, then hover a target control for 5s");
  probeButton.setAttribute("aria-label", "控件探针");
  probeButton.setAttribute("aria-pressed", "false");
  probeButton.innerHTML = PROBE_ICON;
  attachHeaderControls();

  const probeText = probeBlock.querySelector<HTMLPreElement>("#probe-text")!;
  const probeClear = probeBlock.querySelector<HTMLButtonElement>("#probe-clear")!;
  const probeCopy = probeBlock.querySelector<HTMLButtonElement>("#probe-copy")!;
  const probeTree = probeBlock.querySelector<HTMLButtonElement>("#probe-tree")!;
  let probeOn = false;
  let unlistenProbe: (() => void) | null = null;
  let lastProbeWindow = "";
  let lastProbePath = "";
  let lastProbeHit: ProbeNode | null = null;
  let lastProbePayload: ProbePayload | null = null;

  const onPageShown = (event: Event): void => {
    if ((event as CustomEvent<string>).detail !== "scripts")
      return;
    attachHeaderControls();
    // 切换语言后提示文本要用新语言重绘。
    if (lastProbePayload)
      showProbeHint(lastProbePayload);
  };
  window.addEventListener("voxline:page-shown", onPageShown);

  /** 复制到剪贴板：优先用异步 API，拿不到权限时退回隐藏 textarea。 */
  async function copyText(text: string): Promise<boolean> {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      try {
        const area = document.createElement("textarea");
        area.value = text;
        area.style.position = "fixed";
        area.style.opacity = "0";
        document.body.append(area);
        area.select();
        const ok = document.execCommand("copy");
        area.remove();
        return ok;
      } catch {
        return false;
      }
    }
  }

  function hideProbeHint(): void {
    probeBlock.hidden = true;
    probeText.textContent = "";
  }

  function showProbeHint(payload: ProbePayload): void {
    const chain = payload.chain ?? [];
    const typeName = (kind: number): string => UIA_TYPES[kind] ?? `Type ${kind}`;
    lastProbePayload = payload;
    const windowLabel = payload.windowTitle || payload.processName || L("（未知窗口）", "(unknown window)");
    lastProbeWindow = windowLabel;
    lastProbePath = payload.path ?? "";
    lastProbeHit = chain[0] ?? null;
    // 容器类节点（文档/窗口/面板/分组）不能当点击目标：它们即使有名字，点的也是
    // 页面正中之类的位置（比如拿 Document 去点，等于点文档中心）。
    const CONTAINERS = new Set([50030, 50032, 50033, 50026]);
    const targets = chain.filter((node) => !CONTAINERS.has(node.controlType));
    const quote = (text: string): string => text.replace(/"/g, "'");
    // 尽量给明确的选择器：HelpText（tooltip）最稳，其次 Name、AutomationId、ClassName。
    const pick = (() => {
      const helped = targets.find((node) => node.helpText.trim().length > 0);
      if (helped) return { node: helped, key: "help", value: helped.helpText };
      const named = targets.find((node) => node.name.trim().length > 0);
      if (named) return { node: named, key: "name", value: named.name };
      const identified = targets.find((node) => node.automationId.trim().length > 0);
      if (identified) return { node: identified, key: "id", value: identified.automationId };
      const classed = targets.find((node) => node.className.trim().length > 0);
      if (classed) return { node: classed, key: "cls", value: classed.className };
      // 控件自身没有任何属性时，看它的子节点文字（按钮文字常放在子 Text 里）。
      for (const node of targets) {
        const child = (node.children ?? []).find((item) => item.name.trim().length > 0);
        if (child) return { node, key: "text", value: child.name };
      }
      return null;
    })();
    const lines: string[] = [];
    if (pick) {
      const selector = `${typeName(pick.node.controlType)}[${pick.key}~="${quote(pick.value)}"]`;
      lines.push(L(`窗口「${windowLabel}」   控件 ${selector}`, `Window "${windowLabel}"   Control ${selector}`));
      lines.push(`await uia.click(${JSON.stringify(windowLabel)}, ${JSON.stringify(selector)});`);
    } else {
      lines.push(L(`窗口「${windowLabel}」`, `Window "${windowLabel}"`));
      const hit = targets[0] ?? chain[0];
      lines.push(`const win = await uia.window(${JSON.stringify(windowLabel)});`);
      lines.push(L("// 目标控件没有 name / help / id / cls，只能按类型找", "// The target has no name / help / id / cls; find it by type"));
      lines.push(`const el = await uia.findType(win, ${hit?.controlType ?? 0});`);
      if (hit?.x !== undefined && hit?.y !== undefined)
        lines.push(L(`// 屏幕坐标 (${hit.x}, ${hit.y})`, `// Screen position (${hit.x}, ${hit.y})`));
    }
    probeText.textContent = lines.join("\n");
    probeBlock.hidden = false;
    // 一次只找一个控件：拿到结果就自动退出探针模式。
    if (probeOn) void setProbe(false);
  }

  probeClear.addEventListener("click", () => hideProbeHint());
  probeCopy.addEventListener("click", () => {
    const text = probeText.textContent ?? "";
    if (!text)
      return;
    void copyText(text).then((ok) => {
      probeCopy.classList.toggle("done", ok);
      probeCopy.textContent = ok ? "✓" : "!";
      window.setTimeout(() => {
        probeCopy.classList.remove("done");
        probeCopy.textContent = "⧉";
      }, 1200);
    });
  });

  // ── UI 树模态框：整窗 UIA 树，默认选中探针命中的控件 ──
  interface TreeNode {
    type: number;
    name: string;
    helpText: string;
    automationId: string;
    className: string;
    path: string;
    children: TreeNode[];
  }
  interface TreePayload {
    root: TreeNode;
    count: number;
    truncated: boolean;
  }
  const uiaTypeName = (kind: number): string => UIA_TYPES[kind] ?? `Type ${kind}`;

  const treeDialog = document.createElement("div");
  treeDialog.className = "tree-dialog";
  treeDialog.hidden = true;
  treeDialog.innerHTML = `
    <div class="tree-panel">
      <div class="tree-head">
        <span class="tree-title" id="tree-title"></span>
        <span class="tree-meta" id="tree-meta"></span>
        <button class="probe-mini" id="tree-close" title="关闭" aria-label="关闭">✕</button>
      </div>
      <div class="tree-body" id="tree-body"></div>
      <div class="tree-detail" id="tree-detail"></div>
    </div>`;
  host.append(treeDialog);
  const treeTitle = treeDialog.querySelector<HTMLSpanElement>("#tree-title")!;
  const treeMeta = treeDialog.querySelector<HTMLSpanElement>("#tree-meta")!;
  const treeBody = treeDialog.querySelector<HTMLDivElement>("#tree-body")!;
  const treeDetail = treeDialog.querySelector<HTMLDivElement>("#tree-detail")!;
  const treeClose = treeDialog.querySelector<HTMLButtonElement>("#tree-close")!;

  function describeTreeNode(node: TreeNode): string {
    const parts = [uiaTypeName(node.type)];
    if (node.name) parts.push(`"${node.name}"`);
    if (node.helpText && node.helpText !== node.name) parts.push(`help="${node.helpText}"`);
    if (node.automationId) parts.push(`#${node.automationId}`);
    if (node.className) parts.push(`.${node.className}`);
    return parts.join(" ");
  }

  function selectorForNode(node: TreeNode): string | null {
    const CONTAINERS = new Set([50030, 50032, 50033, 50026]);
    if (CONTAINERS.has(node.type))
      return null;
    const quote = (text: string): string => text.replace(/"/g, "'");
    const pick = node.helpText.trim()
      ? { key: "help", value: node.helpText }
      : node.name.trim()
        ? { key: "name", value: node.name }
        : node.automationId.trim()
          ? { key: "id", value: node.automationId }
          : node.className.trim()
            ? { key: "cls", value: node.className }
            : null;
    if (!pick)
      return null;
    const selector = `${uiaTypeName(node.type)}[${pick.key}~="${quote(pick.value)}"]`;
    return `await uia.click(${JSON.stringify(lastProbeWindow)}, ${JSON.stringify(selector)});`;
  }

  function showTreeDetail(node: TreeNode): void {
    const syntax = selectorForNode(node);
    const attrs: [string, string][] = [
      ["type", `${uiaTypeName(node.type)} (${node.type})`],
      ["name", node.name],
      ["help", node.helpText],
      ["id", node.automationId],
      ["cls", node.className],
      ["path", node.path],
    ];
    treeDetail.innerHTML = "";
    if (syntax) {
      const code = document.createElement("div");
      code.className = "tree-selector";
      code.textContent = syntax;
      treeDetail.append(code);
    }
    const line = document.createElement("div");
    line.className = "tree-attrs";
    line.textContent = attrs
      .filter(([, value]) => value !== "")
      .map(([key, value]) => `${key}: ${value}`)
      .join("   ");
    treeDetail.append(line);
  }

  function renderTree(root: TreeNode, selectedPath: string): void {
    const ancestors = new Set<string>();
    if (selectedPath) {
      const parts = selectedPath.split("/");
      for (let i = 1; i <= parts.length; i += 1)
        ancestors.add(parts.slice(0, i).join("/"));
    }
    treeBody.innerHTML = "";
    let selectedEl: HTMLElement | null = null;
    let selectedNode: TreeNode | null = null;

    const markSelected = (node: TreeNode, row: HTMLElement): void => {
      treeBody.querySelectorAll(".tree-row.selected").forEach((el) => el.classList.remove("selected"));
      row.classList.add("selected");
      selectedNode = node;
      showTreeDetail(node);
    };

    const build = (node: TreeNode, depth: number): HTMLElement => {
      const wrap = document.createElement("div");
      wrap.className = "tree-node";
      const row = document.createElement("div");
      row.className = "tree-row";
      row.dataset.path = node.path;
      row.style.paddingLeft = `${depth * 14 + 6}px`;
      const hasKids = (node.children?.length ?? 0) > 0;
      const open = ancestors.has(node.path);
      const toggle = document.createElement("span");
      toggle.className = "tree-toggle";
      toggle.textContent = hasKids ? (open ? "▾" : "▸") : "·";
      const label = document.createElement("span");
      label.className = "tree-label";
      label.textContent = describeTreeNode(node);
      row.append(toggle, label);
      wrap.append(row);

      const kids = document.createElement("div");
      kids.className = "tree-children";
      kids.hidden = !open;
      let built = false;
      const ensureKids = (): void => {
        if (built)
          return;
        built = true;
        for (const child of node.children ?? [])
          kids.append(build(child, depth + 1));
      };
      if (open)
        ensureKids();
      wrap.append(kids);

      row.addEventListener("click", () => {
        markSelected(node, row);
        if (hasKids) {
          const nowOpen = kids.hidden;
          kids.hidden = !nowOpen;
          toggle.textContent = nowOpen ? "▾" : "▸";
          if (nowOpen)
            ensureKids();
        }
      });

      if (node.path === selectedPath) {
        row.classList.add("selected");   // 初始选中也要高亮（之前只记了引用没加类）
        selectedEl = row;
        selectedNode = node;
      }
      return wrap;
    };

    treeBody.append(build(root, 0));
    if (selectedNode)
      showTreeDetail(selectedNode);
    if (selectedEl) {
      (selectedEl as HTMLElement).scrollIntoView({ block: "center" });
    } else if (selectedPath) {
      treeMeta.textContent += L(` · 未在树里找到目标（path ${selectedPath}）`,
        ` · target not found in tree (path ${selectedPath})`);
    }
  }

  function nodeMatchesHit(node: TreeNode, hit: ProbeNode): boolean {
    if (node.type !== hit.controlType)
      return false;
    // 先看最稳的 AutomationId；没有再看 Name；最后才全字段相等。
    if (hit.automationId && node.automationId === hit.automationId)
      return true;
    if (hit.name && node.name === hit.name)
      return true;
    return node.name === hit.name
      && node.helpText === hit.helpText
      && node.automationId === hit.automationId
      && node.className === hit.className
      && node.className === "";
  }

  /** 目标节点路径：先信探针给的 path（属性吻合才算数），否则按属性在树里找。 */
  function resolveTreePath(root: TreeNode, hit: ProbeNode | null, preferred: string): string {
    if (!hit)
      return preferred;
    const state: { byPath: TreeNode | null; found: string } = { byPath: null, found: "" };
    const scan = (node: TreeNode): void => {
      if (node.path === preferred)
        state.byPath = node;
      if (!state.found && nodeMatchesHit(node, hit))
        state.found = node.path;
      for (const child of node.children ?? [])
        scan(child);
    };
    scan(root);
    if (state.byPath && nodeMatchesHit(state.byPath, hit))
      return preferred;
    return state.found || preferred;
  }

  async function openTree(): Promise<void> {
    if (!lastProbeWindow)
      return;
    treeTitle.textContent = L(`UI 树 · ${lastProbeWindow}`, `UI tree · ${lastProbeWindow}`);
    treeMeta.textContent = "";
    treeDetail.textContent = "";
    treeBody.innerHTML = `<div class="row-note">${L("正在读取 UI 树…", "Reading UI tree…")}</div>`;
    treeDialog.hidden = false;
    try {
      const payload = await invoke<TreePayload>("kd_uia_tree", { window: lastProbeWindow });
      treeMeta.textContent = payload.truncated
        ? L(`${payload.count} 个节点（已截断）`, `${payload.count} nodes (truncated)`)
        : L(`${payload.count} 个节点`, `${payload.count} nodes`);
      renderTree(payload.root, resolveTreePath(payload.root, lastProbeHit, lastProbePath));
    } catch (error) {
      treeBody.innerHTML = "";
      const note = document.createElement("div");
      note.className = "row-note";
      note.textContent = L(`读取 UI 树失败：${String(error)}`, `Failed to read UI tree: ${String(error)}`);
      treeBody.append(note);
    }
  }

  probeTree.addEventListener("click", () => void openTree());
  treeClose.addEventListener("click", () => { treeDialog.hidden = true; });

  async function setProbe(on: boolean): Promise<void> {
    probeOn = on;
    probeButton.setAttribute("aria-pressed", String(on));
    probeButton.classList.toggle("on", on);
    probeButton.title = on
      ? L("正在探测：把鼠标停在目标控件上 5 秒", "Probing: hover a target control for 5s")
      : L("控件探针，点击后在目标控件上悬停5秒", "Control probe: click, then hover a control for 5s");
    if (!on) {
      // 注意：不隐藏结果块——自动退出探针后，刚给出的结果要留在界面上。
      unlistenProbe?.();
      unlistenProbe = null;
      await invoke("kd_probe_stop").catch(() => undefined);
      return;
    }
    unlistenProbe = await listen<ProbePayload>("uia-probe", (event) => showProbeHint(event.payload));
    await invoke("kd_probe_start").catch((error) =>
      appendOutput(L(`探针启动失败：${String(error)}`, `Probe failed to start: ${String(error)}`)));
  }

  probeButton.addEventListener("click", () => {
    void setProbe(!probeOn);
  });

  // 加载完成前先不绘制：逐个 await 读取脚本会让标签一个一个冒出来，看起来像在闪。
  host.style.visibility = "hidden";
  void (async () => {
    let scripts: ScriptEntry[] = [];
    try {
      scripts = await invoke<ScriptEntry[]>("kd_list_scripts");
    } catch {
      scripts = [{ name: "welcome.ts" }];
    }
    const loaded = await Promise.all(
      scripts.map(async (script) => {
        let source = "";
        try {
          source = await invoke<string>("kd_read_script", { name: script.name });
        } catch {
          source = ['log("a");', "await sleep(150);", 'log("b");', ""].join("\n");
        }
        return { name: script.name, content: source, saved: source };
      }),
    );
    tabs.push(...loaded);
    host.style.visibility = "";
    if (tabs.length === 0) {
      await newTab();
      return;
    }
    const restored = rememberedTab ? tabs.findIndex((tab) => tab.name === rememberedTab) : -1;
    selectTab(restored >= 0 ? restored : tabs.length - 1);
  })();

  const observer = new MutationObserver(() => {
    if (!host.isConnected) {
      observer.disconnect();
      themeObserver.disconnect();
      unlistenProbe?.();
      unlistenProbe = null;
      if (probeOn) void invoke("kd_probe_stop").catch(() => undefined);
      probeBlock.remove();
      probeButton.remove();
      treeDialog.remove();
      window.removeEventListener("voxline:page-shown", onPageShown);
      // 只释放本页面创建的编辑器：语言切换会先卸载旧页面再挂新页面，
      // 旧观察者晚到时 editor 已指向新实例，不能误杀。
      if (editor === createdEditor) {
        editor.dispose();
        editor = null;
      }
    }
  });
  observer.observe(document.body, { childList: true, subtree: true });
}
