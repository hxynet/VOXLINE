# Contributing to VOXLINE

Thanks for helping improve VOXLINE. Bug reports, documentation fixes, and
focused pull requests are welcome.

## Before you start

- For a large feature or behavior change, open an issue first so the approach
  can be discussed.
- Report security problems privately as described in [SECURITY.md](SECURITY.md).
- Never post credentials, Bluetooth addresses, exported scripts, VOXLINE data
  backups, or unredacted screenshots/logs from your machine.

## Development setup

VOXLINE currently targets 64-bit Windows. You need Node.js 20 or newer, Rust
1.77 or newer with the MSVC toolchain, and a recent WebView2 runtime.

```powershell
npm ci
npm run sidecars
npm run tauri dev
```

`npm run sidecars` builds the three native helpers and stages them for Tauri.
The HID tap helper additionally needs LLVM/libclang; see
[tools/hidtap/README.md](tools/hidtap/README.md).

Useful checks:

```powershell
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo fmt --manifest-path asr-sidecar/Cargo.toml -- --check
cargo fmt --manifest-path src-tauri/tap-helper/Cargo.toml -- --check
```

The project does not yet have an automated end-to-end test suite. Please
describe the manual checks you ran and the remote/keyboard hardware involved.

## Pull requests

- Keep each change focused and explain the user-visible effect.
- Update the English and Chinese documentation when behavior, setup, or UI
  text changes.
- Do not commit build output, bundled executables, downloaded speech models,
  `%LOCALAPPDATA%\\VOXLINE` data, or generated documentation previews.
- By submitting a contribution, you agree to license it under
  `AGPL-3.0-only`, the same license as the project.
