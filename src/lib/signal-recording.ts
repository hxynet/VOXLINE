/**
 * Helpers for turning the several signals Windows exposes for one remote key
 * into a stable value stored in device.json.
 *
 * Most keys arrive as their real HID usage (via the filter/direct report).
 * System-only keys such as browser Back and the media keys may instead arrive
 * as a translated virtual key. Those VKs need mapping back to the usage the
 * remote actually sends, otherwise recording works once but dispatch later
 * looks for a different key name.
 */
const CANONICAL_USAGE_BY_VK: Readonly<Record<number, number>> = {
  0xa6: 0x00f1, // VK_BROWSER_BACK → RC003 Back usage
  0xad: 0x00e2, // VK_VOLUME_MUTE → Consumer Mute
  0xae: 0x0081, // VK_VOLUME_DOWN → RC003 Volume Down usage
  0xaf: 0x0080, // VK_VOLUME_UP → RC003 Volume Up usage
};

/** Convert a system-translated VK to the key value stored for this remote. */
export function recordedUsageFromVk(vk: number): number {
  if (!Number.isFinite(vk))
    return 0;
  return CANONICAL_USAGE_BY_VK[vk] ?? vk;
}

/**
 * Whether a recording captured the voice key.
 *
 * An ATVV voice indicator (control-channel press or audio/voice event) is
 * already proof that the remote started a voice session. Audio frames are an
 * additional signal, useful for remotes that start streaming without an ATVV
 * event. Requiring frames as well loses the key whenever a voice session was
 * opened after recording began or Windows delivered only the F5 translation.
 */
export function recordingShowsVoice(signal: {
  atvv?: boolean;
  voiceHeard?: boolean;
  frames: number;
  framesAtDown?: number;
}): boolean {
  if (signal.atvv || signal.voiceHeard)
    return true;
  const duringHold = signal.frames - (signal.framesAtDown ?? 0);
  return signal.frames > 0 && duringHold > 0;
}

/**
 * Only a real HID usage is suitable for voice_key_apply's voice_usage field.
 * Windows translates the RC003 microphone usage 0x3E into F5 (VK 0x74), so
 * that one known translation is mapped back. Other translated VKs must not
 * be stored as usages; without one the voice key is handled as pure ATVV.
 */
export function realVoiceUsage(signal: {
  usage?: number;
  source?: "usage" | "vk" | "index" | "atvv";
}): number | null {
  if (!Number.isFinite(signal.usage))
    return null;
  if (signal.source === "usage")
    return Number(signal.usage);
  if (signal.source === "vk" && signal.usage === 0x74)
    return 0x003e;
  return null;
}
