//! 按键过滤控制端（tap）的宿主侧：拉起 helper、读它的 JSON 行协议。

use std::io::{self, BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;

use serde::Deserialize;

use crate::voice_gatt::GattEvent;

const MAX_LINE: u64 = 256;

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FilterEvent {
    Waiting,
    Usage { usage: u16, down: bool },
    Probe { ioctl: u32, input_length: u32, output_length: u32 },
    Ready,
    Edge { down: bool },
    Failed { detail: String },
}

pub struct Controller(Child);

impl Controller {
    pub fn configured_path() -> Option<PathBuf> {
        // 先看环境变量，再找应用同目录下的控制端。
        if let Some(path) = std::env::var_os("VOXLINE_TAP_HELPER").map(PathBuf::from) {
            if path.is_file() {
                return Some(path);
            }
        }
        let exe = std::env::current_exe().ok()?;
        let candidate = exe.parent()?.join("voxline-tap-helper.exe");
        candidate.is_file().then_some(candidate)
    }

    pub fn start(
        path: PathBuf,
        address: u64,
        profile: &crate::device_input::Input,
        tx: Sender<GattEvent>,
    ) -> io::Result<Self> {
        if !path.is_absolute() || address == 0 || address > 0xffff_ffff_ffff {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "无效的控制端路径或设备地址",
            ));
        }
        let mut controller = Self(
            Command::new(path)
                .args([
                    "--controller",
                    &format!("{address:012x}"),
                    &std::process::id().to_string(),
                ])
                .env("VOXLINE_DEVICE_INPUT", profile.to_json().to_string())
                .creation_flags(crate::platform::NO_CONSOLE)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::from(
                    std::fs::File::create(std::env::temp_dir().join("voxline-helper-stderr.log"))
                        .map_err(|error| io::Error::new(io::ErrorKind::Other, error))?,
                ))
                .spawn()?,
        );
        let stdout = controller.0.stdout.take().expect("piped controller output");
        std::thread::Builder::new()
            .name("voxline-tap-helper".into())
            .spawn(move || forward(BufReader::new(stdout), tx))?;
        Ok(controller)
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        // Closing the controller closes its private pipe; the worker stops
        // renewing the bounded lease even when an elevated attach is stuck.
        // 等待必须有限：子进程不退出时不能把会话线程一起拖住。
        let _ = self.0.kill();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            match self.0.try_wait() {
                Ok(Some(_)) | Err(_) => return,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            }
        }
    }
}

fn next_event(input: &mut impl BufRead) -> Result<Option<FilterEvent>, &'static str> {
    let mut line = Vec::new();
    let len = input
        .take(MAX_LINE + 1)
        .read_until(b'\n', &mut line)
        .map_err(|_| "controller_read_failed")?;
    if len == 0 {
        return Ok(None);
    }
    if len as u64 > MAX_LINE || line.last() != Some(&b'\n') {
        return Err("controller_frame_invalid");
    }
    let event = serde_json::from_slice(&line).map_err(|_| "controller_frame_invalid")?;
    if let FilterEvent::Usage { usage, .. } = &event {
        if *usage == 0 {
            return Err("controller_frame_invalid");
        }
    }
    if let FilterEvent::Failed { detail } = &event {
        if detail.is_empty()
            || detail.len() > 80
            || !detail
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("controller_frame_invalid");
        }
    }
    Ok(Some(event))
}

fn forward(mut input: impl BufRead, tx: Sender<GattEvent>) {
    loop {
        let event = match next_event(&mut input) {
            Ok(Some(event)) => event,
            other => FilterEvent::Failed {
                detail: other.err().unwrap_or("controller_closed").into(),
            },
        };
        let failed = matches!(event, FilterEvent::Failed { .. });
        if tx.send(GattEvent::TapFilter(event)).is_err() || failed {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_complete_bounded_typed_events() {
        let mut input = &b"{\"kind\":\"ready\"}\r\n{\"kind\":\"edge\",\"down\":true}\n"[..];
        assert_eq!(next_event(&mut input), Ok(Some(FilterEvent::Ready)));
        assert_eq!(
            next_event(&mut input),
            Ok(Some(FilterEvent::Edge { down: true }))
        );
        assert_eq!(next_event(&mut input), Ok(None));
        for mut frame in [
            &b"{\"kind\":\"edge\",\"down\":1}\n"[..],
            &b"{\"kind\":\"edge\",\"down\":true,\"pid\":1}\n"[..],
            &b"{\"kind\":\"edge\",\"down\":true}"[..],
            &b"{\"kind\":\"failed\",\"detail\":\"untrusted path\"}\n"[..],
            &vec![b' '; MAX_LINE as usize + 1][..],
        ] {
            assert!(next_event(&mut frame).is_err());
        }
    }

    #[test]
    fn disconnect_delivers_failure_after_last_edge() {
        let (tx, rx) = std::sync::mpsc::channel();
        forward(&b"{\"kind\":\"edge\",\"down\":true}\n"[..], tx);
        assert!(matches!(
            rx.recv().unwrap(),
            GattEvent::TapFilter(FilterEvent::Edge { down: true })
        ));
        assert!(matches!(
            rx.recv().unwrap(),
            GattEvent::TapFilter(FilterEvent::Failed { .. })
        ));
        assert!(rx.recv().is_err());
    }
}
