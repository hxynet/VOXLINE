# Third-party notices

VOXLINE is licensed under `AGPL-3.0-only`. It builds on third-party software
whose licenses remain in effect. The lockfiles (`package-lock.json` and the
`Cargo.lock` files) are the authoritative list of exact versions; the notes
below call out the main components and special obligations.

## Notably licensed components

- **@casual-simulation/js-interpreter 4.0.0** — `AGPL-3.0-only`.
  Copyright (c) 2019–2025 Casual Simulation, Inc.
  Project: <https://github.com/casual-simulation/casualos>.
  It powers the in-page script debugger and is the reason VOXLINE uses
  `AGPL-3.0-only`.
- **sherpa-onnx** — Apache License 2.0.
  Project: <https://github.com/k2-fsa/sherpa-onnx>.
  Used by the offline speech-recognition sidecar `voxline-asr`.
- **Frida / frida-core** — wxWindows Library Licence 3.1.
  Project: <https://github.com/frida/frida-core>.
  Used by `voxline-tap-helper` for HID filtering.

## Other components

The frontend also bundles or depends on
`@casual-simulation/engine262` (MIT), `monaco-editor` (MIT),
`sucrase` (MIT), `@tauri-apps/api` and `@tauri-apps/cli`
(Apache-2.0 OR MIT), `@tauri-apps/plugin-dialog` (MIT OR Apache-2.0),
TypeScript (Apache-2.0), and Vite (MIT).

Rust dependencies include Tauri, `btleplug`, `cpal`, `image`, `zip`,
`rquickjs`, `windows`, `windows-sys`, Tokio, and others. Their copyright and
license texts are available from the respective crates and from the SPDX
identifiers in their package metadata.

## Model data and external tools

The optional SenseVoice-Small speech model is not included in this repository.
The app downloads it from its upstream distribution and its upstream terms
apply. VB-CABLE and HidHide are optional third-party tools; neither is
bundled here.

## Design acknowledgement

The HID tap approach was informed by the open-source MoteDeck project
(GPL-3.0). As noted in `tools/hidtap/README.md`, the VOXLINE control helper
and agent are independent implementations; no MoteDeck code or build artifact
is included.
