# Getting started with VOXLINE

**English** · [中文](../zh-CN/getting-started.md)

VOXLINE turns a Bluetooth remote into a keyboard, a mouse and a voice input device for Windows. Every button on the remote can be mapped to a shortcut, a piece of text, launching an app, clicking a UI element, voice input or running a script. The voice key can drive your IME's voice input, or transcribe locally with an offline model.

This page gets you installed, paired and pressing keys in about ten minutes. For the page-by-page reference, see [Usage](usage.md).

The screenshots were taken on v0.1.0; the update card is active from v0.2.0 onward and shows the running version.

## 1. Install and launch

- **Requirements**: Windows 10 / 11 (64-bit) and a Bluetooth adapter.
- **Installer**: `VOXLINE_0.2.11_x64-setup.exe` from [GitHub Releases](https://github.com/hxynet/VOXLINE/releases). It installs for the current user. On launch Windows asks for administrator approval: HID key filtering and direct HID collection access need an elevated process for the remote's Back, Volume and Mute keys to reach VOXLINE.
- **Launch**: open VOXLINE from the Start menu. The window is a fixed 880×720 with a custom title bar (drag the empty part of the title bar to move the window).
- **Tray icon**: VOXLINE stays in the tray. While it is loading, the tray icon cycles through `(` → `((` → `((>` → `((>.` and switches back to the normal icon once the UI and the voice link are ready. Left-click opens the window; the right-click menu has **Open settings** and **Quit completely**.
- **Data folder**: `%LOCALAPPDATA%\VOXLINE`. Settings, key bindings, app profiles, remote images and hotspots, scripts and the offline model live here. **The uninstaller does not delete it.**

  | Path | Contents |
  | --- | --- |
  | `settings.json` | App settings (input method, theme, autostart, …) |
  | `devices\<model>\` | Remote definition `device.json`, image, hotspots |
  | `devices\<model>\profiles\` | Key mappings: `default.json` is the global profile, `<process>.json` is an app profile |
  | `scripts\` | Script files |
  | `models\sensevoice\` | Offline recognition model (about 240 MB, not bundled) |

## 2. The window at a glance

The navigation is on the left, the current page on the right. Theme, language and version sit at the bottom left.

![Device page](../images/en/01-device-page.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Navigation | Device / Keys / Voice / Scripts / Devices |
| ② | Theme | 12 colour schemes (6 light, 6 dark); opens the theme menu |
| ③ | Language | Switches between Chinese and English immediately |
| ④ | Version | v0.2.11 |
| ⑤ | Minimize | Minimizes the window |
| ⑥ | Close | With "Hide to tray" on, the window goes to the tray instead of quitting; keys and voice keep running in the background, so closing the window does not stop them |
| ⑦ | Remote image | What the current device looks like |
| ⑧ | Current device + status | The pill shows **Disconnected / Connecting / Connected / Listening off** |
| ⑨ | Device name | The selected remote (here: 谷歌 Chromecast 遥控器) |
| ⑩ | Recheck | Re-runs the connection check right away |
| ⑪ | Bluetooth | Opens the Windows Bluetooth settings |
| ⑫ | View log | Opens the event log with the latest keys and voice events |
| ⑬ | Select device | Opens the device picker |
| ⑭ | Input method card | Shows whether the local model or the IME is in use; **Configure** opens the input method settings |
| ⑮ | Key listening card | Starts / stops receiving keys and voice from the remote. It is the master switch: stopping turns off every service (remote connection, key interception, HidHide hiding), and the state is saved |
| ⑯ | Updates card | Checks GitHub Releases for a newer signed build; **Download & install** downloads it, verifies its signature, installs it and restarts the app. Version 0.1.0 did not include this feature |

Scrolling down the Device page shows general settings, key shielding and assistance:

![Device page, lower half](../images/en/02-device-settings.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | General | Section title |
| ② | Start with Windows | Opens straight into the tray after login (no main window). It registers a logon scheduled task (highest privileges) and falls back to a registry Run key |
| ③ | Auto-start service | Connects to the remote as soon as VOXLINE opens; if listening was stopped last time, it stays stopped after a restart |
| ④ | Hide to tray | Keeps the tray icon instead of quitting |
| ⑤ | System microphone | Which microphone "system pickup" uses; follows the system default by default |
| ⑥ | Key shielding note | Current interception state. Classic Bluetooth remotes (AB Shutter3 and similar) need HidHide because their volume keys never become keyboard messages; BLE remotes (Xiaomi, Chromecast) are caught by a low-level keyboard hook, so no driver is needed |
| ⑦ | Uninstall | Removes HidHide |
| ⑧ | Interception switch | Turns key interception on and off |
| ⑨ | Backup… | Bundles settings, keys, app profiles, remote images and hotspots, and scripts into one zip |
| ⑩ | Restore… | Restores from a backup zip |

## 3. Connect the remote

1. **Pair in Windows first**: Settings → Bluetooth & devices → Add device, put the remote in pairing mode and finish pairing. Both BLE and classic Bluetooth remotes work.
2. **Pick it in VOXLINE**: click **Select device** on the Device page.

   ![Select device](../images/en/03-select-device.png)

   | # | Element | What it does |
   | --- | --- | --- |
   | ① | Title | "Select device" |
   | ② | In use | The device currently in use |
   | ③ | Device list | Paired devices with their state (Paired / HID) |
   | ④ | Refresh | Re-reads the device list |
   | ⑤ | Use this device | Select a row, then click this to switch and connect |
   | ⑥ | Close | Closes the dialog |
   | ⑦ | Note | Switching ends an active recording; each device keeps its own settings |

3. **Check the status**: once the pill says **Connected**, press a key on the remote and click **View log**.

   ![Event log](../images/en/04-event-log.png)

   | # | Element | What it does |
   | --- | --- | --- |
   | ① | Title | "Event log" |
   | ② | Status note | Shows the reason when the log cannot be read |
   | ③ | Log list | Recent key and voice events; when empty it says "No records yet; press the remote and refresh." |
   | ④ | Refresh | Re-reads the log |
   | ⑤ | Clear | Clears the log |
   | ⑥ | Close | Closes the dialog |

> If Windows and VOXLINE both say connected but keys do nothing, press a key to wake the remote; if that does not help, disconnect and reconnect it in Windows. When VOXLINE sees the Bluetooth link up but no HID collection for a while, it restarts the HID node itself (at most once every two minutes).

## 4. Input method and voice input

Click **Configure** on the input method card of the Device page. At startup VOXLINE checks that at least one backend is usable: an input method with a voice shortcut, or an installed local model. If the saved source points to the unavailable one, VOXLINE switches to the ready one automatically. When neither is available, it first shows **Install an input method or the local model first**, explaining how to install or confirm an input method in Windows, how to set its voice shortcut, and how to download the roughly 240 MB local model. Choose **Configure input method** or **Download and install local model** to continue; the model is enabled automatically when ready, and the dialog cannot be dismissed until at least one option is complete.

![Input method settings](../images/en/05-ime-settings.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Title bar | "Input method" |
| ② | Close | Closes the dialog during normal setup; hidden during the required startup setup |
| ③ | Input source | **Use IME**: the voice key drives the IME's own voice input. **Use local model**: text is recognised offline when you release the key and typed straight into the foreground window |
| ④ | Switching method | **No switching** / **System API** (asks Windows to switch to the IME below, without injecting keys) / **Shortcut** (sends a key combination) |
| ⑤ | Input method in use | A dropdown for System API, a shortcut field for Shortcut |
| ⑥ | Voice input shortcut | Pressed after the IME switch so the IME's own voice box appears (WeChat IME usually uses `ctrl+win`). Leave it empty to only switch the IME |
| ⑦ | Voice input mode | **Hold to talk**: recording stops when you release. **Tap to toggle**: one press starts, the next stops |
| ⑧ | OK | Saves and closes; during required setup it stays open until configuration is complete |

Click the keyboard icon next to ⑤ or ⑥ to pick a shortcut:

![Shortcut pad](../images/en/06-ime-hotkey.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Modifiers | Ctrl / Shift / Alt / Win, multiple allowed |
| ② | Letters | A–Z, with a row of digits and symbols below |
| ③ | Special keys | Space / Enter / Esc / Tab / Backspace / Del |
| ④ | Tip | Modifiers can be combined; only the last letter or symbol is kept. Click × next to the field to clear it |
| ⑤ | Shortcut field | The combination currently selected |

## 5. Theme and language

Click the palette icon at the bottom left to change the theme, and the 中 / EN button to change the language.

![Theme menu](../images/en/07-theme-menu.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Title | "Theme" |
| ② | LIGHT group | Light themes: Amberglow, Bamboo, Duskrose, Harvest, Cedar, Seasalt |
| ③ | Theme card | The selected theme has a highlighted border |
| ④ | DARK group | Dark themes: Midnight, Copper, Darkjade, Nightflight, Rosewood, Evergreen |
| ⑤ | Theme card | Any card in the dark group |
| ⑥ | Close | Closes the menu |

Switching the language only changes interface text; device names, script names and text you typed stay as they are. External data — device, key, script, app, input method and audio device names, window and control names from Windows, and text you typed — stays as it is; all other interface text is translated into English.

## 6. Next steps

- [Usage](usage.md): key mapping, voice, script debugging and the device list in full.
- If something does not work, start with [Common issues](usage.md#6-common-issues).
