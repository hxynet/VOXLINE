import { HOTSPOTS } from "../data";
import { executeKey } from "../lib/executor";

function buildHotspots(
  container: HTMLElement,
  onPress: (keyId: string, keyLabel: string) => void,
): void {
  for (const hotspot of HOTSPOTS) {
    const el = document.createElement("button");
    el.className = "sim-hotspot";
    el.title = hotspot.label;
    el.style.left = `${(hotspot.cx - hotspot.w / 2) * 100}%`;
    el.style.top = `${(hotspot.cy - hotspot.h / 2) * 100}%`;
    el.style.width = `${hotspot.w * 100}%`;
    el.style.height = `${hotspot.h * 100}%`;
    el.addEventListener("click", () => onPress(hotspot.id, hotspot.label));
    container.appendChild(el);
  }
}

/** 页面内模拟器（导航里的“模拟器”页）。 */
export function mountSimulator(host: HTMLElement): void {
  host.innerHTML = `
    <div class="simulator-page">
      <div class="simulator-stage" id="sim-stage">
        <img src="/RC003-remote-body.png" alt="遥控器" />
      </div>
      <div class="simulator-side">
        <div class="sim-title">点按遥控器上的按键</div>
        <div class="sim-note" id="sim-note">点击按键即可执行映射</div>
        <div class="sim-note">动作来自 key_bindings.json，按键/启动应用直接执行；脚本和宏按顺序执行。</div>
      </div>
    </div>`;

  const stage = host.querySelector<HTMLDivElement>("#sim-stage")!;
  const note = host.querySelector<HTMLDivElement>("#sim-note")!;

  buildHotspots(stage, (keyId, keyLabel) => {
    void (async () => {
      note.textContent = `${keyLabel}：执行中…`;
      try {
        const summary = await executeKey(keyId, "single_click", {
          onOutput: (line) => {
            note.textContent = `${keyLabel}：${line}`;
          },
        });
        note.textContent = `${keyLabel}：${summary}`;
      } catch (error) {
        note.textContent = `${keyLabel}：执行失败 ${String(error)}`;
      }
    })();
  });
}

/** 独立异形窗口：整窗只有遥控器图片，点热点执行动作。 */
export function mountSimulatorWindow(root: HTMLElement): void {
  document.documentElement.classList.add("simulator-window");
  document.body.classList.add("simulator-window");
  root.innerHTML = `
    <div class="sim-window" data-tauri-drag-region>
      <img src="/RC003-remote-body.png" alt="遥控器" data-tauri-drag-region />
      <div class="sim-window-stage" id="sim-window-stage"></div>
      <div class="sim-window-hint" id="sim-window-hint"></div>
    </div>`;

  const stage = root.querySelector<HTMLDivElement>("#sim-window-stage")!;
  const hint = root.querySelector<HTMLDivElement>("#sim-window-hint")!;

  buildHotspots(stage, (keyId, keyLabel) => {
    void (async () => {
      hint.textContent = `${keyLabel}：执行中…`;
      hint.classList.add("visible");
      try {
        const summary = await executeKey(keyId, "single_click", {
          onOutput: (line) => {
            hint.textContent = `${keyLabel}：${line}`;
          },
        });
        hint.textContent = `${keyLabel} → ${summary}`;
      } catch (error) {
        hint.textContent = `${keyLabel}：执行失败 ${String(error)}`;
      }
      window.setTimeout(() => hint.classList.remove("visible"), 1600);
    })();
  });
}
