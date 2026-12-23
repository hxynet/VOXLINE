# VOXLINE

**English** | [简体中文](README.zh-CN.md)

Turn a Bluetooth remote into a keyboard, a mouse and a voice input device for Windows.

![Device page](docs/images/en/01-device-page.png)

Every button on the remote can be mapped to a shortcut, a piece of text, launching an app, clicking a UI element, voice input or running a script — globally or per application. The voice key drives your IME's voice input, or transcribes locally with an offline model and types straight into the foreground window. A script page with a debugger and a UI control probe covers the automation side.

VOXLINE is an early-stage project (`v0.2.12`) focused on 64-bit Windows 10/11. This repository contains the source code and the instructions needed to build it.

## Requirements

- Windows 10 / 11 (64-bit) with Bluetooth
- A BLE or classic Bluetooth remote (Xiaomi, Google Chromecast, AB Shutter3 and similar)
- Optional: [VB-CABLE](https://vb-audio.com/Cable/) for routing remote voice into chat apps, HidHide for shielding keys on classic Bluetooth remotes

## Documentation

| | English | 中文 |
| --- | --- | --- |
| Install, pair, first key, input method | [Getting started](docs/en/getting-started.md) | [快速上手](docs/zh-CN/getting-started.md) |
| Key mapping, voice, scripts, devices | [Usage](docs/en/usage.md) | [使用说明](docs/zh-CN/usage.md) |

The screenshots are numbered: each image carries red markers, and the table under it explains every number. Chinese and English screenshots are kept separately under `docs/images/zh` and `docs/images/en`.

## At a glance

- **Five pages**: Device, Keys, Voice, Scripts, Devices.
- **Per-key gestures**: press, release, click, double click, long press; single action or an ordered combo.
- **App profiles**: a separate set of bindings for one program, falling back to global.
- **Voice**: IME voice input or local transcription; hold to talk or tap to toggle.
- **Scripts**: TypeScript with a breakpoint debugger, a control probe and a UI tree viewer.
- **Custom remotes**: import an image, place hotspots, record the signal of each button.
- **Backup**: settings, keys, profiles, remote images and hotspots, and scripts in one zip.
- **Updates**: check GitHub Releases from the Device page, then download and install a signed update after confirmation.
- **Preset configs**: downloadable global configurations for Xiaomi Bluetooth Remote 2 Pro and Google Chromecast Remote.

## Build from source

### Prerequisites

- Windows 10 / 11 (64-bit) with the WebView2 Runtime
- Node.js 20 or newer with npm
- Rust 1.94 or newer with the MSVC toolchain
- Visual Studio Build Tools with the **Desktop development with C++** workload (MSVC and the Windows SDK)
- LLVM/libclang for `voxline-tap-helper` (used by `frida-sys` bindgen). If libclang is not found automatically, set `LIBCLANG_PATH`; see the [HID tap notes](tools/hidtap/README.md) for an example.

### Build steps

```powershell
git clone https://github.com/hxynet/VOXLINE.git
cd VOXLINE
npm ci
npm run sidecars
npm run tauri build
```

`npm run sidecars` compiles the three native helpers (`voxline-asr`, `voxline-overlay` and `voxline-tap-helper`) and stages them under `src-tauri/binaries/` with the `x86_64-pc-windows-msvc` target suffix. Those executables are build outputs and are not committed. The Tauri build then runs the frontend build and creates the NSIS installer under `src-tauri/target/release/bundle/nsis/`.

For development, stage the sidecars once with `npm run sidecars`, then run:

```powershell
npm run tauri dev
```

The offline SenseVoice-Small model (about 240 MB) is not bundled with the source or the installer. It can be downloaded on demand from the Voice page in the app.

## Preset configurations

Ready-to-import basic configurations live in [presets/](presets/README.md):

- [Xiaomi Bluetooth Remote 2 Pro (RC003)](presets/xiaomi-remote-2-pro-global.zip)
- [Google Chromecast Remote](presets/chromecast-remote-global.zip)

Each ZIP contains one remote's layout, picture and **global key mappings only** — no per-app profiles, scripts, settings or speech model. Download the ZIP, open the Device page, click **Restore…** under Config backup and select it. The device then appears on the Devices page and its global mappings can be edited on the Keys page.

The `?` icon next to Config backup (Device page) and next to the device list heading shows these steps and clickable GitHub download links when hovered or focused.

## Updates

The **Updates** card on the Device page checks the latest published GitHub Release using the update manifest at `https://github.com/hxynet/VOXLINE/releases/latest/download/latest.json`. It shows the current version and lets you choose when to **Download & install**. The Tauri updater downloads the NSIS package over HTTPS, verifies its minisign signature against the public key embedded in the app, and installs it for the current user. Progress is shown on the card, and the app restarts into the new version when installation finishes.

VOXLINE `0.1.0` did not include an updater, so users of that build need to install `0.2.0` or a later release once manually. Updates can be installed automatically from `0.2.0` onward.

Release artifacts are built by GitHub Actions. Maintainers should follow [RELEASING.md](RELEASING.md) before publishing a tag.

## Data

Everything lives in `%LOCALAPPDATA%\VOXLINE` and survives an uninstall. Settings, per-device bindings and profiles, remote images and hotspots, scripts, logs, and the optional speech model stay on your machine.

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) for the development setup and pull-request guidelines. Please report security problems privately as described in [SECURITY.md](SECURITY.md).

## License

VOXLINE is released under the [MIT License](LICENSE).
Copyright (c) 2026 hxynet.

Third-party components remain under their own licenses. In particular, the in-page script debugger pins the Apache-2.0 release `@casual-simulation/js-interpreter@3.2.18`. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for the main components and their licenses.
