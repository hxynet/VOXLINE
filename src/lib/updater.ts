import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type UpdatePhase =
  | "idle"
  | "checking"
  | "up-to-date"
  | "available"
  | "downloading"
  | "installing"
  | "error";

export interface UpdateState {
  phase: UpdatePhase;
  currentVersion: string | null;
  latestVersion: string | null;
  publishedAt: string | null;
  notes: string | null;
  downloadedBytes: number;
  totalBytes: number | null;
  error: string | null;
  /** Which action failed, so the UI can offer a meaningful retry button. */
  failedAction: "check" | "install" | null;
}

const EMPTY: UpdateState = {
  phase: "idle",
  currentVersion: null,
  latestVersion: null,
  publishedAt: null,
  notes: null,
  downloadedBytes: 0,
  totalBytes: null,
  error: null,
  failedAction: null,
};

let state: UpdateState = { ...EMPTY };
let busy = false;
let eventBridge: Promise<UnlistenFn> | null = null;
const listeners = new Set<() => void>();

function replace(next: UpdateState): void {
  // Rust is the single source of truth for phase, version, progress and errors.
  state = { ...EMPTY, ...next };
  for (const listener of listeners)
    listener();
}

function errorText(error: unknown): string {
  if (typeof error === "string")
    return error;
  if (error instanceof Error)
    return error.message;
  try {
    return JSON.stringify(error);
  } catch {
    return String(error);
  }
}

/**
 * Rust checks updates on every startup and emits this event. Keep one event
 * bridge for the module lifetime; the cached Rust state covers any event that
 * was emitted before the webview registered its listener.
 */
function ensureEventBridge(): void {
  if (eventBridge)
    return;
  eventBridge = listen<UpdateState>("kd-update-state", (event) => {
    replace(event.payload);
  });
  void eventBridge.catch(() => {
    eventBridge = null;
  });
}

async function refreshState(): Promise<void> {
  try {
    const next = await invoke<UpdateState>("kd_update_state");
    replace(next);
  } catch {
    // Browser preview or a closing webview: leave the last known state intact.
  }
}

ensureEventBridge();

/** Read the Rust-side state; the current version is supplied by the backend. */
export async function ensureUpdaterVersion(): Promise<void> {
  await refreshState();
}

export function getUpdateState(): Readonly<UpdateState> {
  return state;
}

export function subscribeUpdates(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/**
 * Manual check. The actual version check lives in Rust (`app_update.rs`).
 * Startup automatically calls the same Rust routine in the background.
 */
export async function checkForUpdates(): Promise<void> {
  if (busy)
    return;
  busy = true;
  ensureEventBridge();
  replace({
    ...state,
    phase: "checking",
    latestVersion: null,
    publishedAt: null,
    notes: null,
    downloadedBytes: 0,
    totalBytes: null,
    error: null,
    failedAction: null,
  });
  try {
    await invoke("kd_update_check");
    await refreshState();
  } catch (error) {
    replace({ ...state, phase: "error", error: errorText(error), failedAction: "check" });
  } finally {
    busy = false;
  }
}

/**
 * Download, verify and install through the Rust updater. On Windows the
 * backend exits after handing the signed installer to the new version.
 */
export async function installUpdate(): Promise<void> {
  if (busy)
    return;
  busy = true;
  ensureEventBridge();
  replace({
    ...state,
    phase: "downloading",
    downloadedBytes: 0,
    totalBytes: null,
    error: null,
    failedAction: null,
  });
  try {
    await invoke("kd_update_install");
    await refreshState();
    // A successful Windows hand-off normally exits the process in Rust. If the
    // command returned because there was nothing to install, keep that state.
    if (state.phase === "downloading")
      replace({ ...state, phase: "installing" });
  } catch (error) {
    replace({ ...state, phase: "error", error: errorText(error), failedAction: "install" });
  } finally {
    busy = false;
  }
}

/** The single button on the update card changes meaning with the state. */
export async function activateUpdateAction(): Promise<void> {
  if (state.phase === "available")
    return installUpdate();
  if (state.phase === "error" && state.failedAction === "install")
    return installUpdate();
  return checkForUpdates();
}
