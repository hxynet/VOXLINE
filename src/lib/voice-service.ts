import { invoke } from "@tauri-apps/api/core";

/** 选中的设备：界面上的「当前设备」。连接只认它，不回退到别的设备。 */
export type DeviceSelection = { kind: "ble" | "hid"; id: string; name: string };

/** 读设置里选中的设备：接管了 HID 设备就以它为准，否则用 BLE 那只。 */
export async function loadSelection(): Promise<DeviceSelection | null> {
  try {
    const settings = await invoke<Record<string, unknown>>("kd_get_app_settings");
    const hid = settings["hid_device"] as { name?: string; vid?: string; pid?: string } | undefined;
    if (hid?.vid && hid?.pid)
      return { kind: "hid", id: `${hid.vid}:${hid.pid}`, name: hid.name ?? "" };
    const ble = settings["voice_device"] as { id?: string; name?: string } | undefined;
    if (ble?.id)
      return { kind: "ble", id: ble.id, name: ble.name ?? "" };
  } catch {
    // 读不到就当没选。
  }
  return null;
}

/** 记住选中的设备（写设置）；待命在 Rust 侧按设置连它。 */
export async function saveSelection(selection: DeviceSelection | null): Promise<void> {
  try {
    await invoke("kd_save_app_settings", {
      patch: { voice_device: selection?.kind === "ble" ? { id: selection.id, name: selection.name } : null },
    });
  } catch {
    // 存不下不影响当前这次连接。
  }
}

// ── 待命：连接、退避重试、按醒抢连都在 Rust 侧，窗口只是配置界面 ──────
// 这里只做界面状态镜像：标签和按钮读它，动作之后从 Rust 同步一次。

let standby = false;

/** 把 Rust 侧的待命状态同步到界面。 */
export async function refreshStandby(): Promise<boolean> {
  standby = await invoke<boolean>("kd_voice_standby").catch(() => false);
  return standby;
}

/** 启用待命：Rust 侧按设置连选中的遥控器，连不上自己退避重试。 */
export function startVoiceStandby(): void {
  standby = true;
  void invoke("kd_voice_standby_start").catch(() => undefined);
}

/** 停掉待命（调用方随后会调 kd_voice_stop 断链路）。 */
export function stopVoiceStandby(): void {
  standby = false;
}

export function isVoiceStandby(): boolean {
  return standby;
}
