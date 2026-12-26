//! VOXLINE Tauri 入口。

// 平台无关的模块
mod platform;
#[cfg(target_os = "macos")]
mod macos;

// Windows 专属：语音链路、HID、UIA、输入法等，macOS 版会逐个提供替代实现。
#[cfg(windows)]
mod app_icons;
#[cfg(windows)]
mod audio_bus;
#[cfg(windows)]
mod audio_defaults;
#[cfg(windows)]
mod app_profiles;
#[cfg(windows)]
mod app_update;
#[cfg(windows)]
mod asr;
#[cfg(windows)]
mod asr_mic;
#[cfg(windows)]
mod commands;
#[cfg(windows)]
mod device_input;
#[cfg(windows)]
mod ime;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod hid_collection;
#[cfg(windows)]
mod key_bindings;
mod profiles;
#[cfg(windows)]
mod script_engine;
#[cfg(windows)]
mod key_dispatch;
#[cfg(windows)]
mod key_shield;
#[cfg(windows)]
mod system_mic;
#[cfg(windows)]
mod voice;
#[cfg(windows)]
mod voice_audio;
#[cfg(windows)]
mod voice_detect;
#[cfg(windows)]
mod voice_detect_cmds;
#[cfg(windows)]
mod voice_diagnostics;
#[cfg(windows)]
mod voice_gatt;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod uia_probe;
#[cfg(windows)]
mod voice_hid;
#[cfg(windows)]
mod voice_mute;
#[cfg(windows)]
mod tap;
#[cfg(target_os = "macos")]
#[path = "ime_macos.rs"]
mod ime;

#[cfg(windows)]
mod windows_app;

#[cfg(windows)]
pub use windows_app::{run, run_voice_diagnostics};
#[cfg(target_os = "macos")]
pub use macos::{run, run_voice_diagnostics};
