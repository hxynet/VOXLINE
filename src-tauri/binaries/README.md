# Native sidecars

The Tauri bundle expects three compiled helpers in this directory, named with
the Rust target triple:

- `voxline-asr-<triple>.exe` — built from `asr-sidecar/`
- `voxline-overlay-<triple>.exe` — built from the `voxline-overlay` binary in `src-tauri/`
- `voxline-tap-helper-<triple>.exe` — built from `src-tauri/tap-helper/`

For the standard 64-bit Windows toolchain the triple is
`x86_64-pc-windows-msvc`. Run `npm run sidecars` from the repository root to
build and stage all three; the executables are intentionally ignored by Git.
Building the tap helper requires LLVM/libclang (set `LIBCLANG_PATH` if needed).
