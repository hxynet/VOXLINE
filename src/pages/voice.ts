import { invoke } from "@tauri-apps/api/core";
import { ask } from "@tauri-apps/plugin-dialog";
import { L } from "../i18n";

/** 语音页：音频通路与语音键（布局对齐 VOXLINE 的语音页）。 */
export function mountVoice(host: HTMLElement): () => void {
  const state = {
    /** 模式切换气泡：dark / light / off */
  };

  host.innerHTML = `
    <div class="voice-page">
      <div class="voice-hero">
        <span class="voice-sub">音频通路与语音键</span>
      </div>

      <div class="voice-columns">
        <div class="voice-column">
          <div class="voice-group">音频前置</div>
          <section class="voice-card">
            <div class="voice-line">
              <div class="voice-line-main">
                <div class="voice-title">虚拟音频</div>
                <div class="voice-note" id="vad-note">正在检测 VB-CABLE…</div>
              </div>
              <div class="voice-actions">
                <span class="voice-pill" id="vad-pill">检测中</span>
                <button class="voice-link" id="vad-install" hidden>下载安装</button>
                <button class="voice-link" id="vad-remove">卸载</button>
                <button class="voice-link" id="vad-test">测试</button>
              </div>
            </div>

            <div class="voice-line">
              <div class="voice-line-main">
                <div class="voice-title">输出路由</div>
                <div class="voice-note" id="out-note">正在检测播放设备…</div>
              </div>
            </div>

            <div class="voice-line">
              <div class="voice-line-main">
                <div class="voice-title">默认录音设备</div>
                <div class="voice-note" id="mic-default">读取中…</div>
              </div>
              <div class="voice-actions">
                <button class="voice-link" id="mic-to-cable">设为虚拟麦克风</button>
                <button class="voice-link" id="mic-restore">切回真实麦克风</button>
              </div>
            </div>

            <div class="voice-line">
              <div class="voice-line-main">
                <div class="voice-title">麦克风权限</div>
                <div class="voice-note">允许语音程序访问麦克风</div>
              </div>
              <button class="voice-link" id="mic-privacy">麦克风隐私 ↗</button>
            </div>
          </section>

          <div class="voice-group">离线识别</div>
          <section class="voice-card">
            <div class="voice-line">
              <div class="voice-line-main">
                <div class="voice-title">识别模型</div>
                <div class="voice-note">SenseVoice-Small（离线，约 240MB，不随程序打包）</div>
              </div>
              <div class="voice-actions">
                <span class="voice-pill" id="asr-model-state">检查中…</span>
                <button class="voice-link" id="asr-install" hidden>安装</button>
                <button class="voice-link" id="asr-remove" hidden>卸载</button>
              </div>
            </div>
            <div class="voice-line">
              <div class="voice-line-main">
                <div class="voice-title">本地转文字</div>
                <div class="voice-note">松开语音键后本地识别，直接输入到前台窗口，不经过输入法</div>
              </div>
              <button class="switch" data-toggle="asrEnabled" role="switch" aria-checked="false">
                <span class="knob"></span>
              </button>
            </div>
          </section>
        </div>
      </div>
    </div>`;

  // ── 虚拟音频 / 输出端点 ───────────────────────────────
  const vadNote = host.querySelector<HTMLDivElement>("#vad-note")!;
  const vadPill = host.querySelector<HTMLSpanElement>("#vad-pill")!;
  const vadRemove = host.querySelector<HTMLButtonElement>("#vad-remove")!;
  const vadInstall = host.querySelector<HTMLButtonElement>("#vad-install")!;
  const outNote = host.querySelector<HTMLDivElement>("#out-note")!;

  const saveSettings = (patch: Record<string, unknown>): void => {
    void invoke("kd_save_app_settings", { patch }).catch(() => undefined);
  };

  void (async () => {
    const [endpoints, devices] = await Promise.all([
      invoke<{ installed: boolean; active?: boolean; render: string | null; capture: string | null }>(
        "kd_audio_endpoints",
      ).catch(() => ({ installed: false, active: false, render: null, capture: null })),
      invoke<string[]>("kd_output_devices").catch(() => [] as string[]),
    ]);

    const active = endpoints.active !== false;
    const visibleCable = devices.some((name) => name.toLowerCase().includes("cable input"));

    vadPill.textContent = endpoints.installed
      ? active
        ? L("已安装", "Installed")
        : L("已安装 · 当前不可用", "Installed · unavailable")
      : L("未安装", "Missing");
    vadPill.classList.toggle("ok", endpoints.installed && active);
    vadPill.classList.toggle("warn", endpoints.installed && !active);
    vadNote.textContent = endpoints.installed
      ? L(
          `CABLE Input → CABLE Output${endpoints.render ? `（${endpoints.render}）` : "（本会话不可见）"}`,
          `CABLE Input → CABLE Output${endpoints.render ? ` (${endpoints.render})` : " (hidden in this session)"}`,
        )
      : L("没有检测到 VB-CABLE，语音送不进目标应用。", "VB-CABLE not found; voice audio cannot reach the target app.");
    vadRemove.hidden = !endpoints.installed;

    // 路由说明：能用虚拟声卡就写虚拟声卡；否则如实说明是未安装还是驱动不可用。
    outNote.classList.toggle("warn", !visibleCable);
    if (visibleCable) {
      outNote.textContent = L(
        "写进虚拟声卡 CABLE Input：在微信/QQ/Discord 里把麦克风选成 CABLE Output 就能收到遥控器语音。",
        "Goes into CABLE Input: pick CABLE Output as the mic in your app to receive voice.",
      );
    } else {
      const fallbackName = devices[0] ?? L("系统默认设备", "default output device");
      outNote.textContent = endpoints.installed
        ? L(
            `VB-CABLE 已安装，但当前没有可用的 CABLE Input（可能被禁用或驱动未就绪）。已临时改播到「${fallbackName}」：只有本机听得到，应用收不到语音。请检查设备管理器里的 CABLE Input / CABLE Output，或点「重新安装」。`,
            `VB-CABLE is installed, but CABLE Input is not available right now (it may be disabled or the driver is not ready). Playback temporarily uses “${fallbackName}”: only you hear it, apps get no microphone input. Check CABLE Input / CABLE Output in Device Manager, or click Reinstall.`,
          )
        : L(
            `未安装 VB-CABLE，遥控器语音送不进微信等应用。请点「下载安装」获取并运行官方驱动，安装完成后重启电脑。当前临时改播到「${fallbackName}」：只有本机听得到。`,
            `VB-CABLE is not installed, so remote voice cannot reach apps such as WeChat. Click Download & install, run the official driver installer, then restart Windows. Playback temporarily uses “${fallbackName}”: only you hear it.`,
          );
    }
    vadInstall.hidden = endpoints.installed && visibleCable;
    vadInstall.textContent = endpoints.installed
      ? L("重新安装", "Reinstall")
      : L("下载安装", "Download & install");
  })();

  vadInstall.addEventListener("click", () => {
    void (async () => {
      const previousLabel = vadInstall.textContent;
      vadInstall.disabled = true;
      vadInstall.textContent = L("正在下载…", "Downloading…");
      vadNote.textContent = L(
        "正在从 VB-Audio 官网下载 VB-CABLE 安装包（约 1.3 MB）…",
        "Downloading the official VB-CABLE package from VB-Audio (about 1.3 MB)…",
      );
      try {
        await invoke("kd_audio_install_cable");
        vadNote.textContent = L(
          "已启动 VB-CABLE 安装程序，请在安装窗口完成安装（需要管理员确认），完成后重启电脑。",
          "The VB-CABLE installer has started. Finish it (administrator approval is required), then restart Windows.",
        );
      } catch (error) {
        vadNote.textContent = L(
          `下载或启动 VB-CABLE 安装程序失败：${String(error)}`,
          `Failed to download or start the VB-CABLE installer: ${String(error)}`,
        );
      } finally {
        vadInstall.disabled = false;
        vadInstall.textContent = previousLabel;
      }
    })();
  });

  host.querySelector("#vad-test")?.addEventListener("click", () => {
    void (async () => {
      try {
        const result = await invoke<{ device: string; seconds: number }>("kd_voice_selftest");
        vadNote.textContent = L(`已向「${result.device}」播放 ${result.seconds} 秒测试音。`, `Played a ${result.seconds}-second test tone to "${result.device}".`);
      } catch (error) {
        vadNote.textContent = L(`自测失败：${String(error)}`, `Self-test failed: ${String(error)}`);
      }
    })();
  });

  // 「应用和功能」没有带参数的搜索接口，没法预填名字；
  // 先直接在卸载表里找 VB-CABLE，找到就启动它自己的卸载程序，找不到再打开应用列表。
  vadRemove.addEventListener("click", () => {
    void (async () => {
      const found = await invoke<{ name: string | null; command: string | null }>("kd_find_uninstaller", {
        keyword: "cable",
      }).catch(() => ({ name: null, command: null }));
      if (found?.command) {
        try {
          await invoke("kd_run_uninstaller", { command: found.command });
          vadNote.textContent = L(
            `已启动「${found.name}」的卸载程序（会弹 UAC）。`,
            `Started the uninstaller for “${found.name}” (UAC prompt).`,
          );
          return;
        } catch (error) {
          vadNote.textContent = L(
            `卸载程序启动失败：${String(error)}`,
            `Could not start the uninstaller: ${String(error)}`,
          );
          return;
        }
      }
      await invoke("kd_open_uninstall_settings").catch(() => undefined);
      vadNote.textContent = L(
        "没找到卸载项，已打开「应用和功能」，在里面搜索 VB-CABLE 即可。",
        "No uninstall entry found; opened Apps & features — search for VB-CABLE there.",
      );
    })();
  });

  const micDefault = host.querySelector<HTMLDivElement>("#mic-default")!;
  const micToCable = host.querySelector<HTMLButtonElement>("#mic-to-cable")!;
  const micRestore = host.querySelector<HTMLButtonElement>("#mic-restore")!;

  const refreshDefaultMic = async (): Promise<void> => {
    const info = await invoke<{ default: string | null }>("kd_mic_inputs")
      .catch(() => ({ default: null }));
    micDefault.classList.toggle("warn", !info.default);
    micDefault.textContent = info.default
      ? L(`当前：${info.default}`, `Current: ${info.default}`)
      : L("读不到当前默认录音设备", "Could not read the default recording device");
  };
  void refreshDefaultMic();

  micToCable.addEventListener("click", () => {
    void (async () => {
      const info = await invoke<{ items: Array<{ name: string; id: string }> }>("kd_mic_inputs")
        .catch(() => ({ items: [] as Array<{ name: string; id: string }> }));
      const cable = info.items.find((item) => item.name.toLowerCase().includes("cable output"));
      if (!cable) {
        micDefault.textContent = L(
          "本机没有 CABLE Output（VB-CABLE 未安装），无法设为虚拟麦克风。",
          "No CABLE Output on this machine (VB-CABLE missing).",
        );
        micDefault.classList.add("warn");
        return;
      }
      try {
        const name = await invoke<string>("kd_set_default_mic", { target: cable.name });
        micDefault.classList.remove("warn");
        micDefault.textContent = L(`当前：${name}`, `Current: ${name}`);
      } catch (error) {
        micDefault.textContent = L(`切换失败：${String(error)}`, `Switch failed: ${String(error)}`);
        micDefault.classList.add("warn");
      }
    })();
  });

  micRestore.addEventListener("click", () => {
    void (async () => {
      try {
        const name = await invoke<string>("kd_set_default_mic", { target: "" });
        micDefault.classList.remove("warn");
        micDefault.textContent = L(`当前：${name}`, `Current: ${name}`);
      } catch (error) {
        micDefault.textContent = L(`切换失败：${String(error)}`, `Switch failed: ${String(error)}`);
        micDefault.classList.add("warn");
      }
    })();
  });

  host.querySelector("#mic-privacy")?.addEventListener("click", () => {
    void invoke("kd_open_mic_privacy").catch(() => undefined);
  });

  // ── 语音键 ────────────────────────────────────────────
  const settingKeys: Record<string, string> = {
  };

  for (const toggle of host.querySelectorAll<HTMLButtonElement>("[data-toggle]")) {
    toggle.addEventListener("click", () => {
      const key = toggle.dataset.toggle as keyof typeof state;
      const next = !state[key];
      state[key] = next as never;
      toggle.classList.toggle("on", next);
      toggle.setAttribute("aria-checked", String(next));
      saveSettings({ [settingKeys[key] ?? String(key)]: next });
    });
  }

  const asrState = host.querySelector<HTMLElement>("#asr-model-state");
  const asrInstall = host.querySelector<HTMLButtonElement>("#asr-install");
  const asrRemove = host.querySelector<HTMLButtonElement>("#asr-remove");
  let asrPoll: number | undefined;

  const refreshAsr = async (): Promise<void> => {
    try {
      const status = await invoke<{
        installed: boolean;
        installing: boolean;
        progress: number;
        error: string;
        input_source: string;
      }>("kd_asr_install_status");
      if (asrState) {
        asrState.classList.toggle(
          "ok",
          !status.installing && !status.error && status.installed,
        );
        if (status.installing) {
          asrState.textContent = L(`安装中 ${status.progress}%`, `Installing ${status.progress}%`);
          asrState.classList.remove("warn");
        } else if (status.error) {
          asrState.textContent = L(`安装失败：${status.error}`, `Install failed: ${status.error}`);
          asrState.classList.add("warn");
        } else if (status.installed) {
          asrState.textContent = "已安装";
          asrState.classList.remove("warn");
        } else {
          asrState.textContent = "未安装";
          asrState.classList.add("warn");
        }
      }
      if (asrInstall) {
        asrInstall.hidden = status.installed || status.installing;
      }
      if (asrRemove) {
        asrRemove.hidden = !status.installed || status.installing;
      }
      if (asrToggle) {
        const local = status.input_source === "local" && status.installed;
        asrToggle.classList.toggle("on", local);
        asrToggle.setAttribute("aria-checked", String(local));
        asrToggle.disabled = !status.installed;
        asrToggle.classList.toggle("disabled", !status.installed);
      }
      window.clearTimeout(asrPoll);
      if (status.installing)
        asrPoll = window.setTimeout(() => void refreshAsr(), 1000);
    } catch {
      // 读不到状态就不显示按钮
    }
  };

  const asrToggle = host.querySelector<HTMLButtonElement>('[data-toggle="asrEnabled"]');
  if (asrToggle) {
    asrToggle.addEventListener("click", (event) => {
      event.stopImmediatePropagation();
      if (asrToggle.disabled)
        return;
      const next = !asrToggle.classList.contains("on");
      asrToggle.classList.toggle("on", next);
      asrToggle.setAttribute("aria-checked", String(next));
      void invoke("kd_save_app_settings", { patch: { input_source: next ? "local" : "ime" } })
        .then(() => refreshAsr())
        .catch(() => undefined);
    }, true);
  }

  asrInstall?.addEventListener("click", () => {
    void invoke("kd_asr_install")
      .then(() => refreshAsr())
      .catch((error) => {
        if (asrState) {
          asrState.textContent = L(`安装失败：${String(error)}`, `Install failed: ${String(error)}`);
          asrState.classList.add("warn");
        }
      });
  });

  asrRemove?.addEventListener("click", async () => {
    const confirmed = await ask(
      L("删除已下载的识别模型？需要时会重新下载（约 240MB）。", "Delete the downloaded recognition model? It will be downloaded again (~240 MB) when needed."),
      {
        title: L("删除识别模型", "Delete recognition model"),
        kind: "warning",
        okLabel: L("删除", "Delete"),
        cancelLabel: L("取消", "Cancel"),
      },
    );
    if (!confirmed)
      return;
    void invoke("kd_asr_uninstall")
      .then(() => refreshAsr())
      .catch((error) => {
        if (asrState) {
          asrState.textContent = L(`卸载失败：${String(error)}`, `Uninstall failed: ${String(error)}`);
          asrState.classList.add("warn");
        }
      });
  });

  void refreshAsr();

  void invoke<Record<string, unknown>>("kd_get_app_settings")
    .then(async (loaded) => {
      for (const toggle of host.querySelectorAll<HTMLButtonElement>("[data-toggle]")) {
        const key = toggle.dataset.toggle ?? "";
        const saved = loaded[settingKeys[key] ?? ""];
        if (typeof saved === "boolean") {
          toggle.classList.toggle("on", saved);
          toggle.setAttribute("aria-checked", String(saved));
        }
      }
    })
    .catch(() => undefined);

  return () => undefined;
}
