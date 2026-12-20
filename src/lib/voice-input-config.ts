/**
 * A voice key is only useful when at least one input backend is actually
 * ready. Opening the settings dialog writes ime_mode/ime_profile defaults, so
 * those flags alone do not mean that the input method was configured.
 */
export interface VoiceInputSettings {
  input_source?: unknown;
  voice_hotkey?: unknown;
  voice_input_hotkey?: unknown;
  [key: string]: unknown;
}

export interface VoiceInputStatus {
  installed?: boolean;
  input_source?: string;
}

export interface VoiceInputReadiness {
  imeReady: boolean;
  localReady: boolean;
  /** The configured backend to use; null only when neither is ready. */
  preferredSource: "ime" | "local" | null;
}

function nonEmptyHotkey(value: unknown): boolean {
  return typeof value === "string" && value.trim().length > 0;
}

export function voiceInputReadiness(
  settings: VoiceInputSettings,
  status: VoiceInputStatus,
): VoiceInputReadiness {
  // Input-method mode needs a real shortcut: the mode/profile saved merely by
  // opening the dialog are not enough to make the voice key do anything.
  const imeReady = nonEmptyHotkey(settings.voice_hotkey)
    || nonEmptyHotkey(settings.voice_input_hotkey);
  // An installed local model is a complete alternative backend; it does not
  // depend on any input-method shortcut.
  const localReady = status.installed === true;
  const current = status.input_source
    ?? (typeof settings.input_source === "string" ? settings.input_source : "ime");
  let preferredSource: "ime" | "local" | null = null;
  if (current === "local") {
    preferredSource = localReady ? "local" : imeReady ? "ime" : null;
  } else {
    preferredSource = imeReady ? "ime" : localReady ? "local" : null;
  }
  return { imeReady, localReady, preferredSource };
}

/** At least one of the two voice-input backends must be ready. */
export function hasConfiguredVoiceInput(
  settings: VoiceInputSettings,
  status: VoiceInputStatus,
): boolean {
  const ready = voiceInputReadiness(settings, status);
  return ready.imeReady || ready.localReady;
}
