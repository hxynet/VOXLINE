//! Opt-in local timeline; never records key text, window titles or audio data.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
};

const FOCUS_INTERVAL: Duration = Duration::from_millis(20);
const FOCUS_LOOKBACK: Duration = Duration::from_millis(250);
const FOCUS_WINDOW: Duration = Duration::from_millis(1200);
const MAX_BYTES: usize = 512 * 1024;

static TRACE: OnceLock<Trace> = OnceLock::new();

pub(crate) fn active() -> Option<&'static Trace> {
    TRACE.get()
}

pub(crate) fn start() -> io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("VOXLIN");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!(
        "voice-diagnostics-{}-{}.jsonl",
        std::process::id(),
        wall_ms()
    ));
    let file = File::options().write(true).create_new(true).open(&path)?;
    let _ = TRACE.set(Trace::new(file));
    if let Some(trace) = active() {
        trace.record(
            "trace_started",
            json!({"build": env!("CARGO_PKG_VERSION"), "schema": 1}),
            false,
        );
    }
    Ok(path)
}

macro_rules! voice_trace {
    ($kind:expr, $data:expr) => {
        if let Some(trace) = $crate::voice_diagnostics::active() {
            trace.record($kind, $data, false);
        }
    };
    (watch $kind:expr, $data:expr) => {
        if let Some(trace) = $crate::voice_diagnostics::active() {
            trace.record($kind, $data, true);
        }
    };
}
pub(crate) use voice_trace;

pub(crate) struct Trace {
    tx: SyncSender<Entry>,
    dropped: Arc<AtomicUsize>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
struct Focus {
    foreground_window: usize,
    foreground_thread: u32,
    foreground_pid: u32,
    focus_window: Option<usize>,
    caret_window: Option<usize>,
    keyboard_layout: Option<usize>,
}

impl Focus {
    fn read() -> Self {
        unsafe {
            let foreground = GetForegroundWindow();
            let mut pid = 0;
            let thread = if foreground.is_null() {
                0
            } else {
                GetWindowThreadProcessId(foreground, &mut pid)
            };
            let mut gui: GUITHREADINFO = std::mem::zeroed();
            gui.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
            let has_gui = thread != 0 && GetGUIThreadInfo(thread, &mut gui) != 0;
            let stable = foreground == GetForegroundWindow();
            Self {
                foreground_window: foreground as usize,
                foreground_thread: thread,
                foreground_pid: pid,
                focus_window: (has_gui && stable).then_some(gui.hwndFocus as usize),
                caret_window: (has_gui && stable).then_some(gui.hwndCaret as usize),
                keyboard_layout: (thread != 0 && stable)
                    .then(|| GetKeyboardLayout(thread) as usize),
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Stamp {
    time: Instant,
    wall_ms: u64,
    focus: Focus,
}

impl Stamp {
    fn capture() -> Self {
        Self {
            time: Instant::now(),
            wall_ms: wall_ms(),
            focus: Focus::read(),
        }
    }
}

fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

struct Entry {
    kind: &'static str,
    stamp: Stamp,
    data: Value,
    watch: bool,
}

impl Trace {
    fn new(file: File) -> Self {
        let (tx, rx) = mpsc::sync_channel(128);
        let dropped = Arc::new(AtomicUsize::new(0));
        let dropped_worker = dropped.clone();
        let start = Instant::now();
        std::thread::spawn(move || {
            if let Err(err) = worker(file, rx, start, &dropped_worker) {
                eprintln!("[voxline] voice diagnostics stopped: {err}");
            }
        });
        Self { tx, dropped }
    }

    pub(crate) fn record(&self, kind: &'static str, data: Value, watch: bool) {
        let stamp = Stamp::capture();
        if matches!(
            self.tx.try_send(Entry {
                kind,
                stamp,
                data,
                watch
            }),
            Err(TrySendError::Full(_))
        ) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn worker(
    mut file: File,
    rx: Receiver<Entry>,
    start: Instant,
    dropped: &AtomicUsize,
) -> io::Result<()> {
    let mut bytes = 0;
    let mut connected = false;
    let mut watch_until = start;
    let mut next_poll = start;
    let mut history = VecDeque::<Stamp>::new();
    while bytes < MAX_BYTES {
        let input = if connected {
            match rx.recv_timeout(next_poll.saturating_duration_since(Instant::now())) {
                Ok(entry) => Some(entry),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(entry) => Some(entry),
                Err(_) => break,
            }
        };
        if let Some(entry) = input {
            match entry.kind {
                "voice_link_ready" => connected = true,
                "voice_link_closed" => {
                    connected = false;
                    history.clear();
                    watch_until = start;
                }
                _ => {}
            }
            if entry.watch && connected {
                if entry.stamp.time >= watch_until {
                    let mut previous = None;
                    for &prior in history.iter().filter(|prior| {
                        prior.time <= entry.stamp.time
                            && entry.stamp.time - prior.time <= FOCUS_LOOKBACK
                    }) {
                        if previous != Some(prior.focus) {
                            bytes += write_record(
                                &mut file,
                                start,
                                "focus_before_trigger",
                                prior,
                                Value::Null,
                                0,
                            )?;
                            previous = Some(prior.focus);
                        }
                    }
                }
                watch_until = watch_until.max(entry.stamp.time + FOCUS_WINDOW);
            }
            bytes += write_record(
                &mut file,
                start,
                entry.kind,
                entry.stamp,
                entry.data,
                dropped.swap(0, Ordering::Relaxed),
            )?;
        }
        if connected && Instant::now() >= next_poll {
            let stamp = Stamp::capture();
            if stamp.time < watch_until
                && history
                    .back()
                    .is_some_and(|prior| prior.focus != stamp.focus)
            {
                bytes += write_record(&mut file, start, "focus_change", stamp, Value::Null, 0)?;
            }
            while history
                .front()
                .is_some_and(|entry| stamp.time - entry.time > FOCUS_LOOKBACK)
            {
                history.pop_front();
            }
            history.push_back(stamp);
            next_poll = stamp.time + FOCUS_INTERVAL;
        }
    }
    if bytes >= MAX_BYTES {
        write_record(
            &mut file,
            start,
            "trace_limit_reached",
            Stamp::capture(),
            Value::Null,
            dropped.swap(0, Ordering::Relaxed),
        )?;
    }
    Ok(())
}

fn write_record(
    file: &mut impl Write,
    start: Instant,
    event: &str,
    stamp: Stamp,
    fields: Value,
    dropped: usize,
) -> io::Result<usize> {
    let mut line = serde_json::to_vec(&json!({
        "event": event,
        "wall_unix_ms": stamp.wall_ms,
        "monotonic_us": stamp.time.saturating_duration_since(start).as_micros() as u64,
        "pid": std::process::id(),
        "focus": stamp.focus,
        "fields": fields,
        "dropped_since_last": dropped,
    }))?;
    line.push(b'\n');
    file.write_all(&line)?;
    Ok(line.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_persists_events_for_post_attempt_readback() {
        let path =
            std::env::temp_dir().join(format!("voxline-trace-test-{}.jsonl", uuid::Uuid::new_v4()));
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let (tx, rx) = mpsc::channel();
        let start = Instant::now();
        for kind in [
            "voice_link_ready",
            "hid_mic_edge",
            "voice_shortcut_up",
            "voice_link_closed",
        ] {
            tx.send(Entry {
                kind,
                stamp: Stamp::capture(),
                data: Value::Null,
                watch: true,
            })
            .unwrap();
        }
        drop(tx);
        worker(file, rx, start, &AtomicUsize::new(0)).unwrap();
        let output = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let names: Vec<String> = output
            .lines()
            .map(|line| {
                (serde_json::from_str::<Value>(line).unwrap())["event"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .filter(|name| !name.starts_with("focus_"))
            .collect();
        assert_eq!(
            names,
            [
                "voice_link_ready",
                "hid_mic_edge",
                "voice_shortcut_up",
                "voice_link_closed"
            ]
        );
    }

    #[test]
    fn timeline_records_machine_readable_event_and_focus_identity() {
        let start = Instant::now();
        let stamp = Stamp {
            time: start + Duration::from_micros(20),
            wall_ms: 1234,
            focus: Focus {
                foreground_window: 77,
                foreground_thread: 13,
                foreground_pid: 42,
                focus_window: Some(99),
                caret_window: None,
                keyboard_layout: None,
            },
        };
        let mut out = Vec::new();
        write_record(
            &mut out,
            start,
            "hid_mic_edge",
            stamp,
            json!({"down": true}),
            0,
        )
        .unwrap();
        let row: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(row["monotonic_us"], 20);
        assert_eq!(row["focus"]["focus_window"], 99);
        assert_eq!(row["fields"]["down"], true);
        assert!(row["focus"].get("window_title").is_none());
    }
}
