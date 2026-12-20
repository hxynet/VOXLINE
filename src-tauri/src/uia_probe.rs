//! 脚本页的「控件探针」：鼠标在某个控件上停留超过 5 秒，把该控件的获取方式发给界面。
//!
//! 只读：调用 UIA 的 ElementFromPoint 读取控件名/类型/所属窗口，不点击也不聚焦。
//! 用轮询光标位置代替鼠标钩子：探针只需要判断“有没有停住”，不需要知道移动轨迹。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

/// 停留多久算“想看这个控件”。
const DWELL: Duration = Duration::from_secs(5);
/// 抖动不超过这个像素数仍算没动。
const MOVE_TOLERANCE: i32 = 4;
const POLL_INTERVAL: Duration = Duration::from_millis(200);

static RUNNING: AtomicBool = AtomicBool::new(false);

pub(crate) fn start(app: AppHandle) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("voxline-uia-probe".into())
        .spawn(move || {
            let mut anchor: Option<(i32, i32)> = None;
            let mut since = Instant::now();
            let mut reported = false;
            while RUNNING.load(Ordering::SeqCst) {
                std::thread::sleep(POLL_INTERVAL);
                let mut point = POINT::default();
                if unsafe { GetCursorPos(&mut point) }.is_err() {
                    continue;
                }
                let current = (point.x, point.y);
                let moved = match anchor {
                    Some((x, y)) => {
                        (current.0 - x).abs() > MOVE_TOLERANCE || (current.1 - y).abs() > MOVE_TOLERANCE
                    }
                    None => true,
                };
                if moved {
                    anchor = Some(current);
                    since = Instant::now();
                    reported = false;
                    continue;
                }
                if reported || since.elapsed() < DWELL {
                    continue;
                }
                // 同一个位置只报一次，挪开再停才会再次触发。
                reported = true;
                if let Ok(info) = crate::uia::kd_uia_from_point(current.0, current.1) {
                    let _ = app.emit("uia-probe", info);
                }
            }
        });
    if spawned.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn stop() {
    RUNNING.store(false, Ordering::SeqCst);
}

#[tauri::command]
pub(crate) fn kd_probe_start(app: AppHandle) {
    start(app);
}

#[tauri::command]
pub(crate) fn kd_probe_stop() {
    stop();
}
