# Security policy

VOXLINE is pre-1.0 software. Security fixes are made on the `main` branch and
are not backported to older versions.

## Reporting a vulnerability

Please do not disclose a vulnerability in a public issue. Use GitHub's private
vulnerability reporting for this repository:

<https://github.com/hxynet/VOXLINE/security/advisories/new>

Include the affected version or commit, Windows version, steps to reproduce,
and the possible impact. Redact Bluetooth addresses, user names, file paths,
and contents of your VOXLINE data directory before attaching logs or
screenshots.

## Sensitive areas

VOXLINE is a local desktop automation tool and handles input in privileged
places. Reports are especially useful for:

- Bluetooth/HID parsing and the `voxline-tap-helper` injection path, which may
  run with administrator privileges;
- global keyboard hooks, synthesized input, and IME control;
- UI Automation, application launching, and script execution;
- backup import/export and path handling;
- local IPC or sidecar process handling.

Please test only on devices and applications you own or are authorized to use.
