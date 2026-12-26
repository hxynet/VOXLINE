//! 自动更新：检查、状态缓存和下载安装都由 Rust 侧驱动。
//!
//! 前端只读取 `kd_update_state` / 接收 `kd-update-state` 事件，并调用
//! `kd_update_check`、`kd_update_install`。每次应用启动后都会在后台自动检查一次。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

const EVENT: &str = "kd-update-state";
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateState {
    phase: &'static str,
    current_version: Option<String>,
    latest_version: Option<String>,
    published_at: Option<String>,
    notes: Option<String>,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    error: Option<String>,
    failed_action: Option<&'static str>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            phase: "idle",
            current_version: None,
            latest_version: None,
            published_at: None,
            notes: None,
            downloaded_bytes: 0,
            total_bytes: None,
            error: None,
            failed_action: None,
        }
    }
}

static STATE: OnceLock<Mutex<UpdateState>> = OnceLock::new();
static BUSY: AtomicBool = AtomicBool::new(false);

fn state() -> MutexGuard<'static, UpdateState> {
    STATE
        .get_or_init(|| Mutex::new(UpdateState::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn snapshot() -> UpdateState {
    state().clone()
}

fn publish(app: &AppHandle, patch: impl FnOnce(&mut UpdateState)) {
    let next = {
        let mut guard = state();
        patch(&mut guard);
        guard.clone()
    };
    let _ = app.emit(EVENT, next);
}

/// 初始化当前版本，并启动一次后台自动检查。这个函数只安排任务，不阻塞窗口创建。
pub(crate) fn initialize(app: AppHandle) {
    let version = app.package_info().version.to_string();
    {
        let mut guard = state();
        guard.current_version = Some(version);
    }
    tauri::async_runtime::spawn(async move {
        // Give the window and local services a moment to settle before using the network.
        tokio::time::sleep(Duration::from_millis(1200)).await;
        if let Err(error) = check_update(app.clone()).await {
            publish(&app, |s| {
                s.phase = "error";
                s.error = Some(error);
                s.failed_action = Some("check");
            });
        }
        BUSY.store(false, Ordering::Release);
    });
}

async fn check_update(app: AppHandle) -> Result<(), String> {
    if BUSY.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    publish(&app, |s| {
        s.phase = "checking";
        s.latest_version = None;
        s.published_at = None;
        s.notes = None;
        s.downloaded_bytes = 0;
        s.total_bytes = None;
        s.error = None;
        s.failed_action = None;
    });

    let result = async {
        let updater = app
            .updater_builder()
            .timeout(CHECK_TIMEOUT)
            .build()
            .map_err(|error| error.to_string())?;
        updater.check().await.map_err(|error| error.to_string())
    }
    .await;

    match result {
        Ok(Some(update)) => publish(&app, |s| {
            s.phase = "available";
            s.current_version = Some(update.current_version.clone());
            s.latest_version = Some(update.version.clone());
            s.published_at = update.date.map(|date| date.to_string());
            s.notes = update.body.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
            s.error = None;
            s.failed_action = None;
        }),
        Ok(None) => publish(&app, |s| {
            s.phase = "up-to-date";
            s.latest_version = s.current_version.clone();
            s.published_at = None;
            s.notes = None;
            s.error = None;
            s.failed_action = None;
        }),
        Err(error) => {
            publish(&app, |s| {
                s.phase = "error";
                s.error = Some(error);
                s.failed_action = Some("check");
            });
        }
    }
    BUSY.store(false, Ordering::Release);
    Ok(())
}

#[tauri::command]
pub(crate) fn kd_update_state() -> UpdateState {
    snapshot()
}

/// 手动检查更新，或由启动任务调用。插件负责读取 latest.json 并比较 SemVer。
#[tauri::command]
pub(crate) async fn kd_update_check(app: AppHandle) -> Result<(), String> {
    check_update(app).await
}

/// 重新确认更新并用插件下载、校验签名和安装。Windows 下成功交接安装器后进程会退出。
#[tauri::command]
pub(crate) async fn kd_update_install(app: AppHandle) -> Result<(), String> {
    if BUSY.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    publish(&app, |s| {
        s.phase = "downloading";
        s.downloaded_bytes = 0;
        s.total_bytes = None;
        s.error = None;
        s.failed_action = None;
    });

    let app_for_chunk = app.clone();
    let app_for_started = app.clone();
    let app_for_finished = app.clone();
    let result: Result<(), String> = async {
        let updater = app
            .updater_builder()
            .timeout(DOWNLOAD_TIMEOUT)
            .build()
            .map_err(|error| error.to_string())?;
        let Some(update) = updater.check().await.map_err(|error| error.to_string())? else {
            publish(&app, |s| {
                s.phase = "up-to-date";
                s.latest_version = s.current_version.clone();
            });
            return Ok(());
        };
        publish(&app, |s| {
            s.phase = "downloading";
            s.current_version = Some(update.current_version.clone());
            s.latest_version = Some(update.version.clone());
            s.published_at = update.date.map(|date| date.to_string());
            s.notes = update.body.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        });
        update
            .download_and_install(
                move |chunk, total| {
                    if let Some(total) = total {
                        let _ = app_for_started.emit(
                            EVENT,
                            publish_for(&app_for_started, |s| s.total_bytes = Some(total)),
                        );
                    }
                    let next = publish_for(&app_for_chunk, |s| {
                        s.downloaded_bytes = s.downloaded_bytes.saturating_add(chunk as u64);
                    });
                    let _ = app_for_chunk.emit(EVENT, next);
                },
                move || {
                    let next = publish_for(&app_for_finished, |s| s.phase = "installing");
                    let _ = app_for_finished.emit(EVENT, next);
                },
            )
            .await
            .map_err(|error| error.to_string())?;
        publish(&app, |s| s.phase = "installing");
        Ok(())
    }
    .await;

    BUSY.store(false, Ordering::Release);
    if let Err(error) = &result {
        publish(&app, |s| {
            s.phase = "error";
            s.error = Some(error.clone());
            s.failed_action = Some("install");
        });
    }
    result
}

fn publish_for(app: &AppHandle, patch: impl FnOnce(&mut UpdateState)) -> UpdateState {
    let _ = app;
    let mut guard = state();
    patch(&mut guard);
    guard.clone()
}
