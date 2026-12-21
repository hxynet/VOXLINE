# Third-party notices

VOXLINE is licensed under the [MIT License](LICENSE). It builds on third-party
software whose licenses remain in effect. The lockfiles (`package-lock.json`
and the `Cargo.lock` files) are the authoritative list of exact versions; the
notes below call out the main components and license considerations.

## Script debugger components

- **@casual-simulation/js-interpreter 3.2.18** — Apache License 2.0.
  Copyright (c) Casual Simulation, Inc.
  Project: <https://github.com/casual-simulation/casualos>.
  It provides the sandboxed `Interpreter` wrapper used by the in-page script
  debugger.

  VOXLINE pins this dependency to exactly `3.2.18`. Later releases starting
  with `3.4.0` are published under `AGPL-3.0-only`, so upgrades must not cross
  that licensing boundary without replacing the component or obtaining
  compatible terms. A copy of the Apache 2.0 license text is included at
  [licenses/Apache-2.0.txt](licenses/Apache-2.0.txt).

- **@casual-simulation/engine262** — MIT License.
  Project: <https://github.com/engine262/engine262>.
  It is the ECMAScript runtime beneath the interpreter and supplies execution
  contexts and generator yields used by breakpoints and stepping.

## Other frontend components

The frontend also bundles or depends on `@casual-simulation/error-stack-parser`
(MIT), `monaco-editor` (MIT), `sucrase` (MIT), `@jridgewell/trace-mapping`
(MIT), `@tauri-apps/api` and `@tauri-apps/cli` (Apache-2.0 OR MIT),
`@tauri-apps/plugin-dialog` and `@tauri-apps/plugin-updater`
(MIT OR Apache-2.0), TypeScript (Apache-2.0), and Vite (MIT).

## Native sidecars and Rust crates

- **sherpa-onnx** — Apache License 2.0.
  Project: <https://github.com/k2-fsa/sherpa-onnx>.
  Used by the offline speech-recognition sidecar `voxline-asr`.
- **Frida / frida-core** — wxWindows Library Licence 3.1.
  Project: <https://github.com/frida/frida-core>.
  Used by `voxline-tap-helper` for HID filtering. The Frida Gadget runtime
  bundled as `voxline-tap-gadget.dll` is part of the Frida project and remains
  under its upstream license terms.

Rust dependencies include Tauri, `tauri-plugin-updater`, `reqwest`, `rustls`,
`btleplug`, `cpal`, `image`, `zip`, `rquickjs`, `windows`, `windows-sys`,
Tokio, and others. Their copyright and license texts are available from the
respective crates and from the SPDX identifiers in their package metadata.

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
