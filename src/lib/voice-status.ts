import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface VoiceStatus {
  state: string;
  detail: string;
  device: string;
  /** 已连接设备的蓝牙地址（与设备档案的 input.address 对应）。 */
  address?: string;
  sample_rate: number;
  frames: number;
  connected: boolean;
}

export function watchVoiceStatus(update: (status: VoiceStatus) => void): UnlistenFn {
  let disposed = false;
  let changed = false;
  let unsubscribe: UnlistenFn | undefined;
  void (async () => {
    unsubscribe = await listen<VoiceStatus>("kd-voice", ({ payload }) => {
      changed = true;
      if (!disposed)
        update(payload);
    });
    if (disposed) {
      unsubscribe();
      return;
    }
    const status = await invoke<VoiceStatus>("kd_voice_status");
    if (!disposed && !changed)
      update(status);
  })().catch((error) => console.error("读取语音服务状态失败", error));
  return () => {
    disposed = true;
    unsubscribe?.();
  };
}
