import { invoke } from "@tauri-apps/api/core";
import { L } from "../i18n";

interface PresetDownload {
  slug: string;
  labelZh: string;
  labelEn: string;
  file: string;
  detailZh: string;
  detailEn: string;
}

const PRESET_BASE_URL = "https://github.com/hxynet/VOXLINE/raw/main/presets/";

export const PRESET_DOWNLOADS: PresetDownload[] = [
  {
    slug: "xiaomi-remote-2-pro",
    labelZh: "小米蓝牙遥控器 2 Pro",
    labelEn: "Xiaomi Bluetooth Remote 2 Pro",
    file: "xiaomi-remote-2-pro-global.zip",
    detailZh: "13 个按键 · 仅全局配置",
    detailEn: "13 keys · global mappings only",
  },
  {
    slug: "chromecast-remote",
    labelZh: "谷歌 Chromecast 遥控器",
    labelEn: "Google Chromecast Remote",
    file: "chromecast-remote-global.zip",
    detailZh: "布局和基础按键 · 仅全局配置",
    detailEn: "Layout and basic keys · global mappings only",
  },
];

export function presetUrl(preset: PresetDownload): string {
  return `${PRESET_BASE_URL}${preset.file}`;
}

export function presetHelpButtonMarkup(): string {
  const label = L("如何下载和导入基础配置", "How to download and import presets");
  return `<button type="button" class="preset-help-btn" data-preset-help aria-label="${label}" aria-haspopup="dialog">?</button>`;
}

function helpMarkup(): string {
  const links = PRESET_DOWNLOADS.map((preset) => {
    const url = presetUrl(preset);
    return `
      <a class="preset-download" href="${url}" data-preset-url="${url}">
        <span class="preset-download-name">${L(preset.labelZh, preset.labelEn)}</span>
        <span class="preset-download-detail">${L(preset.detailZh, preset.detailEn)}</span>
        <span class="preset-download-icon" aria-hidden="true">↓</span>
      </a>`;
  }).join("");
  return `
    <div class="preset-help-title">${L("下载并导入基础配置", "Download and import presets")}</div>
    <ol class="preset-help-steps">
      <li>${L("点击下面的遥控器名称，从 GitHub 下载对应的 ZIP 文件。", "Click a remote below to download its ZIP file from GitHub.")}</li>
      <li>${L("打开「设备」页，在「配置备份」旁点「恢复…」，选择刚下载的 ZIP。", "Open the Device page, click Restore… next to Config backup, and select the ZIP.")}</li>
      <li>${L("恢复后在「设备列表」选中该遥控器，到「按键」页查看或修改全局映射。", "Select it on the Devices page, then review or edit its global mappings on the Keys page.")}</li>
    </ol>
    <div class="preset-help-note">${L("只包含遥控器布局和全局按键，不含应用专属方案、脚本、设置或语音模型。", "Remote layout and global keys only. No per-app profiles, scripts, settings, or speech models are included.")}</div>
    <div class="preset-help-links">${links}</div>
  `;
}

/**
 * Wire up every `[data-preset-help]` button inside `root` to a floating,
 * hoverable/focusable help card. The card is attached to <body> so the page's
 * overflow and modal stacking do not clip it.
 */
export function mountPresetHelp(root: HTMLElement): () => void {
  const controller = new AbortController();
  const { signal } = controller;
  const tip = document.createElement("div");
  tip.className = "preset-help-popover";
  tip.setAttribute("role", "dialog");
  tip.setAttribute("aria-label", L("基础配置下载说明", "Preset download help"));
  tip.hidden = true;
  document.body.appendChild(tip);
  let activeTrigger: HTMLElement | null = null;
  let hideTimer: number | undefined;

  const hide = (): void => {
    window.clearTimeout(hideTimer);
    hideTimer = undefined;
    tip.hidden = true;
    activeTrigger = null;
  };
  const scheduleHide = (): void => {
    window.clearTimeout(hideTimer);
    hideTimer = window.setTimeout(hide, 180);
  };
  const show = (trigger: HTMLElement): void => {
    window.clearTimeout(hideTimer);
    hideTimer = undefined;
    if (activeTrigger !== trigger) {
      activeTrigger = trigger;
      tip.innerHTML = helpMarkup();
    }
    tip.hidden = false;
    tip.style.left = "0px";
    tip.style.top = "0px";
    const triggerRect = trigger.getBoundingClientRect();
    const tipRect = tip.getBoundingClientRect();
    const margin = 12;
    let left = triggerRect.left;
    if (left + tipRect.width > window.innerWidth - margin)
      left = window.innerWidth - margin - tipRect.width;
    left = Math.max(margin, left);
    let top = triggerRect.bottom + 8;
    if (top + tipRect.height > window.innerHeight - margin)
      top = Math.max(margin, triggerRect.top - tipRect.height - 8);
    tip.style.left = `${Math.round(left)}px`;
    tip.style.top = `${Math.round(top)}px`;
  };

  root.addEventListener("mouseover", (event) => {
    const target = event.target as Element | null;
    const trigger = target?.closest<HTMLElement>("[data-preset-help]");
    if (trigger && root.contains(trigger))
      show(trigger);
  }, { signal });
  root.addEventListener("mouseout", (event) => {
    const target = event.target as Element | null;
    const related = event.relatedTarget as Node | null;
    const trigger = target?.closest<HTMLElement>("[data-preset-help]");
    if (trigger && (!related || !trigger.contains(related)))
      scheduleHide();
  }, { signal });
  root.addEventListener("focusin", (event) => {
    const target = event.target as Element | null;
    const trigger = target?.closest<HTMLElement>("[data-preset-help]");
    if (trigger && root.contains(trigger))
      show(trigger);
  }, { signal });
  root.addEventListener("focusout", (event) => {
    const target = event.target as Element | null;
    if (target?.closest("[data-preset-help]"))
      scheduleHide();
  }, { signal });
  root.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    const trigger = target?.closest<HTMLElement>("[data-preset-help]");
    if (trigger && root.contains(trigger)) {
      event.preventDefault();
      show(trigger);
    }
  }, { signal });

  tip.addEventListener("mouseenter", () => window.clearTimeout(hideTimer), { signal });
  tip.addEventListener("mouseleave", scheduleHide, { signal });
  tip.addEventListener("focusin", () => window.clearTimeout(hideTimer), { signal });
  tip.addEventListener("focusout", scheduleHide, { signal });
  tip.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    const link = target?.closest<HTMLAnchorElement>("[data-preset-url]");
    if (!link)
      return;
    event.preventDefault();
    void invoke("kd_open_preset_url", { url: link.dataset.presetUrl ?? "" }).catch(() => undefined);
    scheduleHide();
  }, { signal });
  window.addEventListener("resize", hide, { signal });
  window.addEventListener("scroll", hide, { capture: true, signal });

  return () => {
    controller.abort();
    window.clearTimeout(hideTimer);
    tip.remove();
  };
}
