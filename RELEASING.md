# Releasing VOXLINE

VOXLINE releases are built on GitHub's `windows-latest` runner by
[.github/workflows/release.yml](.github/workflows/release.yml). The workflow runs
when a `v*` tag is pushed (or when started manually) and creates a **draft**
GitHub Release. A draft is not visible to the in-app updater; publish it only
after checking the build.

## Update channel

Installed apps read the static Tauri manifest from:

<https://github.com/hxynet/VOXLINE/releases/latest/download/latest.json>

The workflow builds the x64 NSIS installer, signs it, uploads the installer,
its `.sig` file and `latest.json`, and prefers the NSIS package for the
`windows-x86_64` platform. `/releases/latest/` ignores drafts and prereleases,
so publish the release as a normal, non-prerelease release.

Users of `0.1.0` have no updater and need to install `0.2.0` manually once.

## Signing key

Tauri Updater requires a minisign signature. The public key is embedded in
`src-tauri/tauri.conf.json` under `plugins.updater.pubkey`.

The matching private key must **never** be committed. It is stored as the
encrypted GitHub Actions repository secret `TAURI_SIGNING_PRIVATE_KEY` and as a
local backup at `%USERPROFILE%\.voxline-updater\voxline.key` on the maintainer
machine. Back up both securely. If the private key is lost or replaced, apps
that already have the old public key cannot verify updates signed with the new
key; users would need a manually installed bootstrap release.

To restore the GitHub secret on a new maintainer machine:

```powershell
Get-Content -Raw "$env:USERPROFILE\.voxline-updater\voxline.key" |
  gh secret set TAURI_SIGNING_PRIVATE_KEY --repo hxynet/VOXLINE
```

## Publishing a release

1. Bump the version in `package.json` (and `package-lock.json`), in
   `src-tauri/Cargo.toml` (and its `Cargo.lock` entry), and in
   `src-tauri/tauri.conf.json`. Keep all three equal.
2. Update the version in the README and getting-started docs, then run
   `npm ci`, `npm run build`, and `cargo check --manifest-path src-tauri/Cargo.toml`.
3. Commit and push the version bump to `main`.
4. Create and push the matching tag, for example:

   ```powershell
   git tag v0.2.0
   git push origin v0.2.0
   ```

5. Wait for the **Release** workflow to finish. Open the draft release and
   check that it contains the NSIS installer, the installer `.sig`, and
   `latest.json`. Verify `latest.json` points to the installer URL and that the
   signature matches the `.sig` file.
6. Install the draft artifact on a test machine if possible, then publish the
   release. The in-app **Check updates** button will now see it as the latest
   version.

Do not move the version backwards. The updater compares SemVer and only offers
releases newer than the running app.

## Building signed artifacts locally

Use the same release-only config as the workflow:

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = "$env:USERPROFILE\.voxline-updater\voxline.key"
npm run tauri build -- --config src-tauri/tauri.release.conf.json
```

The normal build config leaves `createUpdaterArtifacts` off, so contributors
without the signing key can still build and run VOXLINE locally.
