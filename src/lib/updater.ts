import { getVersion } from "@tauri-apps/api/app";
import { check, type Update } from "@tauri-apps/plugin-updater";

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

let state: UpdateState = {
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

let pendingUpdate: Update | null = null;
let busy = false;
let versionRequest: Promise<void> | null = null;
const listeners = new Set<() => void>();

function publish(patch: Partial<UpdateState>): void {
  state = { ...state, ...patch };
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

async function releasePendingUpdate(): Promise<void> {
  const old = pendingUpdate;
  pendingUpdate = null;
  if (!old)
    return;
  try {
    await old.close();
  } catch {
    // Already consumed or closed by an installer hand-off.
  }
}

/** Read the running version once for the card's initial "current version" label. */
export function ensureUpdaterVersion(): Promise<void> {
  if (state.currentVersion || versionRequest)
    return versionRequest ?? Promise.resolve();
  versionRequest = getVersion()
    .then((version) => publish({ currentVersion: version }))
    .catch(() => undefined)
    .finally(() => {
      versionRequest = null;
    });
  return versionRequest;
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
 * Ask the configured GitHub Releases endpoint for a newer signed build.
 * The Tauri updater plugin compares SemVer versions and verifies the
 * signature before an installer is allowed to run.
 */
export async function checkForUpdates(): Promise<void> {
  if (busy)
    return;
  busy = true;
  await releasePendingUpdate();
  publish({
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
    const [currentVersion, update] = await Promise.all([
      state.currentVersion ? Promise.resolve(state.currentVersion) : getVersion().catch(() => null),
      check({ timeout: 30_000 }),
    ]);
    if (currentVersion)
      publish({ currentVersion });
    if (update) {
      pendingUpdate = update;
      publish({
        phase: "available",
        currentVersion: update.currentVersion,
        latestVersion: update.version,
        publishedAt: update.date ?? null,
        notes: update.body?.trim() || null,
      });
    } else {
      publish({ phase: "up-to-date", latestVersion: currentVersion });
    }
  } catch (error) {
    publish({ phase: "error", error: errorText(error), failedAction: "check" });
  } finally {
    busy = false;
  }
}

/**
 * Download and install the pending update. On Windows the updater exits the
 * app, runs the NSIS installer, and the installer starts the new version.
 */
export async function installUpdate(): Promise<void> {
  if (busy)
    return;
  const update = pendingUpdate;
  if (!update) {
    await checkForUpdates();
    return;
  }
  busy = true;
  publish({
    phase: "downloading",
    downloadedBytes: 0,
    totalBytes: null,
    error: null,
    failedAction: null,
  });
  try {
    await update.downloadAndInstall(
      (event) => {
        if (event.event === "Started") {
          publish({ totalBytes: event.data.contentLength ?? null });
        } else if (event.event === "Progress") {
          publish({ downloadedBytes: state.downloadedBytes + event.data.chunkLength });
        } else if (event.event === "Finished") {
          publish({ phase: "installing" });
        }
      },
      { timeout: 30 * 60 * 1000 },
    );
    // The app normally exits during install on Windows. If execution reaches
    // this point, the installer has been handed off and the UI stays busy.
    publish({ phase: "installing" });
  } catch (error) {
    publish({ phase: "error", error: errorText(error), failedAction: "install" });
  } finally {
    busy = false;
  }
}

/** The single button on the update card changes meaning with the state. */
export async function activateUpdateAction(): Promise<void> {
  if (state.phase === "available")
    return installUpdate();
  if (state.phase === "error" && state.failedAction === "install" && pendingUpdate)
    return installUpdate();
  return checkForUpdates();
}
