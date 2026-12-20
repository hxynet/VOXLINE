# VOXLINE usage

**English** · [中文](../zh-CN/usage.md)

This page walks through every page of VOXLINE. Installation, pairing and input method setup are covered in [Getting started](getting-started.md).

- [1. Key mapping](#1-key-mapping)
- [2. Voice](#2-voice)
- [3. Scripts](#3-scripts)
- [4. Devices](#4-devices)
- [5. Data and backup](#5-data-and-backup)
- [6. Common issues](#6-common-issues)
- [7. Uninstall](#7-uninstall)

## 1. Key mapping

### 1.1 The page

![Key mapping page](../images/en/10-keys-page.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | App profiles | The globe is **global**; each icon after it is an app profile |
| ② | + App | Creates an app profile (a separate set of bindings for one program) |
| ③ | Select remote | Switches which remote you are editing |
| ④ | Left column | Key cards for the left half of the remote, each showing its current action |
| ⑤ | Remote image | The circles on the image are hotspots; clicking one is the same as clicking its card |
| ⑥ | Right column | Key cards for the right half of the remote |
| ⑦ | Key card | "主页键" (Home) is selected here; the card shows the action already set |
| ⑧ | Hotspot | The Up button is selected here |
| ⑨ | Page title | "Key mapping" |

A card that reads `上键 → Up` means that button is **bound to a keyboard key**.

### 1.2 App profiles

- **Global**: the bindings used everywhere.
- **App profile**: a separate set for one program. When that program is in the foreground, VOXLINE uses its profile; keys you did not configure fall back to global.
- To create one, click **+ App** and pick a running program or fill the form by hand (see [1.8](#18-add-an-app)).

### 1.3 The key editor

Click a key card or a hotspot and the editor slides in from the right. **Changes take effect immediately; there is no save button.**

![Key editor: single action](../images/en/11-key-editor-single.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Title | The key being edited |
| ② | Mode | Normal keys: **Custom events / Bind key**. Voice keys: **Default behavior / Custom events** |
| ③ | Close | Closes the editor |
| ④ | Gesture tabs | Press / Release / Click / Double / Hold, each showing what it does today |
| ⑤ | Action mode | **Single action**: one gesture does one thing. **Action combo**: one gesture does several things in order |
| ⑥ | Action card | The action for the current gesture; × removes the binding |
| ⑦ | Action types | Six type buttons: they replace the action in single mode and append a step in combo mode |
| ⑧ | Gesture | "Click" is selected here |

### 1.4 Action combos

![Key editor: action combo](../images/en/12-key-editor-combo.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Gesture tabs | "Click" now reads "Combo (3 steps)" |
| ② | Action mode | Switched to "Action combo" |
| ③ | Step list | The steps, in execution order |
| ④ | Step card | Step 1: Keys `ctrl+C` |
| ⑤ | Drag handle | Hold ⋮⋮ to reorder steps |
| ⑥ | Delete | Removes this step |
| ⑦ | Step card | Step 2: Send text "Copied" |
| ⑧ | Action types | In combo mode a click appends a step |

Switching from single to combo carries the current action over as the first step; switching back keeps only the first step.

### 1.5 Action types

| Type | What you fill in | What it does |
| --- | --- | --- |
| Keys | A combination (use the keyboard icon, or type `ctrl+enter`) | Sends a keyboard shortcut |
| Send text | The text to type | Types the text into the foreground window |
| Launch app | Click **Choose…** and pick a running program, or type a path | Launches or focuses that program; then focuses its first text box (left untouched if a text box already has focus) |
| Click | A selector (for example `Button[help~="开始"]`) and an optional timeout | Finds the control in the foreground window and clicks it |
| Voice input | Pick one from the dropdown | Start/stop system mic, remote voice, IME voice input or local model recognition |
| Run script | Pick an exported function | Runs that function from a script |

The selector syntax for **Click** is the same as in scripts, see [3.6](#36-selector-syntax).

### 1.6 The shortcut pad

The **Keys** action and the input method shortcuts share the same pad:

![Shortcut pad](../images/en/14-shortcut-pad.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Modifiers | Ctrl / Shift / Alt / Win, multiple allowed |
| ② | Keys | Letters, digits, symbols, F1–F24, Ins/Tab/Space/Enter/Esc/Backspace/Del, arrows, Home/End, PgUp/PgDn |
| ③ | Custom character | Characters the pad does not have (`~`, `§`, …) |
| ④ | Add | Adds the custom character to the combination |
| ⑤ | Preview | The combination selected so far |
| ⑥ | Clear | Clears the selection |
| ⑦ | OK | Applies it and closes the pad |

### 1.7 Bind key and voice keys

- **Bind key** turns the remote button into a keyboard key. After binding, Click = press once, Double = press twice, Hold = hold down (the system repeats it), so you do not configure those gestures separately.
- **Voice keys** have no key value (they use the audio channel), so their modes are **Default behavior / Custom events**.

![Voice key editor](../images/en/13-key-editor-voice.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Title | The key name |
| ② | Mode | Voice keys show **Default behavior / Custom events** |
| ③ | Close | Closes the editor |
| ④ | Gesture tabs | Voice keys only have Press and Release |
| ⑤ | Action mode | Single action / Action combo |
| ⑥ | Body | With the default behavior it explains that holding talks and releasing stops, handled by the system voice input chain |

### 1.8 Add an app

![Add app](../images/en/15-app-dialog.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Title | "Add app" |
| ② | Running apps | Programs currently running (window title + process name); click one to select it |
| ③ | Enter manually | Expand this when the program is not listed |
| ④ | Name | The label shown on the card, for example 微信 |
| ⑤ | Process | For example `wechat.exe`; used to detect when that program is in the foreground |
| ⑥ | App path | Optional; used for the icon and for launching |
| ⑦ | Browse… | Pick the program from disk |
| ⑧ | Add | Creates the app profile |
| ⑨ | Cancel | Closes the dialog |

## 2. Voice

![Voice page](../images/en/20-voice-page.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Page title | "Audio path and voice key" |
| ② | Audio chain | Section title |
| ③ | Virtual audio | Whether VB-CABLE is installed; the line below shows the current audio path |
| ④ | Status pill | Installed / not installed |
| ⑤ | Test | Plays a test tone to confirm the virtual cable works; **Uninstall** next to it removes VB-CABLE |
| ⑥ | Output routing | Explains that audio is written to CABLE Input, so picking CABLE Output as the microphone in WeChat / QQ / Discord receives the remote's voice |
| ⑦ | Default recording device | The system default |
| ⑧ | Use virtual mic | Switches the system default recording device to the virtual cable |
| ⑨ | Back to real mic | Restores the previous device |
| ⑩ | Microphone privacy ↗ | Opens the system microphone permission settings |
| ⑪ | Offline recognition | Section title |
| ⑫ | Recognition model | SenseVoice-Small (offline, about 240 MB, not bundled); **Install** appears when it is missing |
| ⑬ | Local transcription | Text is recognised locally when you release the voice key and typed straight into the foreground window, bypassing the IME |
| ⑭ | Switch | When on, the voice key uses the local model instead of the IME |

The input method, the voice input shortcut and hold-versus-tap all live under **Configure** on the Device page, see [Getting started, section 4](getting-started.md#4-input-method-and-voice-input).

## 3. Scripts

Scripts are written in TypeScript and stored in `%LOCALAPPDATA%\VOXLINE\scripts\`. The Scripts page edits and debugs them, and the control probe helps you find UI elements.

### 3.1 The page

![Scripts page](../images/en/30-scripts-page.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Tab bar | One tab per script; × closes a tab |
| ② | New | Creates a script (asks for a file name first) |
| ③ | Scroll left | When there are too many tabs |
| ④ | Scroll right | Same, the other way |
| ⑤ | Script name | The current file |
| ⑥ | Debug toolbar | Debug / Continue, Step over, Step into, Step out, Pause, Stop |
| ⑦ | Save | Saves the script (and writes a compiled `.js` next to it for the background engine) |
| ⑧ | Editor | Code editor with line numbers; click a line number to set a breakpoint |
| ⑨ | Output | Save results, debug logs and status |
| ⑩ | Control probe | Captures UI elements |

### 3.2 Conventions and API

- Every script exports **one or more functions without parameters**. Saving is rejected when there is no exported function, when an exported function takes parameters, or when a function name is already used by another script.
- Scripts are called by function name, so **function names must be unique across all scripts**.
- Top-level `await` works.

The example in the screenshot:

```ts
// 文档示例脚本：只打日志，不发送任何按键
export async function run(): Promise<void> {
  log("开始");
  const total = 3;
  await sleep(300);
  log("共 " + total + " 步");
  log("结束");
}
```

Globals available to scripts:

| Function | What it does |
| --- | --- |
| `log(...values)` | Prints one line to the output panel |
| `sleep(ms)` | Waits |
| `sendKeys(...keys)` | Sends a combination, for example `sendKeys("ctrl", "c")` |
| `sendText(text)` | Types text |
| `launchApp(target)` | Launches a program (path or name) |
| `foregroundTitle()` | Title of the foreground window |

UI automation uses the `uia` object:

| Method | What it does |
| --- | --- |
| `uia.window(title)` | Finds a window by title, returns a handle |
| `uia.windows()` | Lists top-level windows |
| `uia.find(parent, name, type?)` | Finds a control by name under a parent |
| `uia.findAll(parent, name, type?)` | Same, returns all matches |
| `uia.findType(parent, type)` | Finds a control by type |
| `uia.children(handle)` / `uia.parent(handle)` | Walk the tree |
| `uia.rect(handle)` | Position and size |
| `uia.value(handle)` | Control value |
| `uia.invoke(handle)` / `uia.focus(handle)` | Invoke / focus |
| `uia.expandState(handle)` / `uia.setExpanded(handle, expanded)` | Expansion state |
| `uia.click(handle)` | A real mouse click on that control |
| `uia.click(selector)` / `uia.click(windowTitle, selector)` | Click by selector (the first form uses the foreground window) |
| `uia.dump(depth = 3, parent = 0)` | Prints the control tree |

### 3.3 Debugging

Clicking **Debug** opens the call dialog first:

![Debug call](../images/en/31-debug-dialog.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Title | "Debug call" |
| ② | Hint | Pick the function to call; fill in arguments if it has any |
| ③ | Function dropdown | The functions this script exports |
| ④ | Cancel | Closes the dialog |
| ⑤ | Start debugging | Runs the script |

The script is interpreted inside the page. Click a **line number** in the editor to set a breakpoint; the output panel then says which lines have breakpoints. When the run reaches one:

![Paused at a breakpoint](../images/en/32-debug-paused.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Paused line | Execution stopped here; the red dot in the gutter is the breakpoint |
| ② | Continue | Runs to the next breakpoint or to the end |
| ③ | Step over | Runs the current line without entering functions |
| ④ | Step into | Enters the function called on this line |
| ⑤ | Step out | Finishes the current function |
| ⑥ | Pause | Pauses by hand |
| ⑦ | Stop | Ends the debug session |
| ⑧ | Output | Logs and status (here: paused on line 5) |
| ⑨ | Hover tooltip | Hover a variable to see its current value |

### 3.4 Control probe

Click the probe button at the top right of the Scripts page, then hover a control for 5 seconds. VOXLINE gives you a selector for that control and a line of code you can paste.

![Probe result](../images/en/33-probe-result.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Probe button | Starts probing; click again to stop |
| ② | Result | The window and control selector on the first line, ready-to-paste code on the second |
| ③ | Clear | Clears the result |
| ④ | Copy | Copies the code |
| ⑤ | Show UI tree | Opens the full control tree of that window |

### 3.5 UI tree

![UI tree](../images/en/34-ui-tree.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Title | "UI tree · window name" |
| ② | Node count | How many nodes the window has (truncated when very large) |
| ③ | Close | Closes the dialog |
| ④ | Tree | Click a row to select it and expand or collapse it |
| ⑤ | Selected row | The control the probe hit is highlighted |
| ⑥ | Details | Code snippet on top, `type / name / id / cls / path` below |

> Use the probe and the tree on other programs. Clicking "Show UI tree" for VOXLINE's own window is refused with a message ("这是 VOXLINE 自己的窗口，不能读取它的控件，请换一个程序") instead of hanging.

### 3.6 Selector syntax

Selectors are Playwright-style:

```
Button[name~="开始语音输入"]
Document > Button[help~="停止"][i=0]
```

- **Control types**: `Button`, `Edit`, `Hyperlink`, `Image`, `List`, `ListItem`, `TabItem`, `Text`, `Document`, `Group`, `Pane`, `Window`, `Tree`, `TreeItem`.
- **Attributes**: `name`, `help` (help text), `id` (AutomationId), `cls` (class name).
- **Matching**: `=` is exact, `~=` contains.
- **Index**: `[i=N]` picks the N-th match.
- **Depth**: `>` looks at direct children only, `>>` (and the first step) searches descendants at any depth.

## 4. Devices

The Devices page manages remote images, hotspots and key signals. Built-in models and remotes you added yourself look the same in the list and can both be edited.

### 4.1 List and canvas

![Devices page](../images/en/40-devices-page.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | List title | "Device" |
| ② | Device row | Model name with its hotspot count; hovering shows rename (pencil) and delete (×) |
| ③ | + Add remote | Adds a new remote |
| ④ | Canvas | The remote image and its hotspots; click to select, drag to move |
| ⑤ | Shape buttons | + Rect / + Circle / + Sector add a hotspot; **Change photo** replaces the image |
| ⑥ | Property panel | Edits the selected hotspot; shows a hint when nothing is selected |

### 4.2 Hotspot properties

![Hotspot properties](../images/en/41-hotspot-props.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Tabs | **Hotspot** / **Record** |
| ② | Icon | Opens the icon picker; also shows the current icon |
| ③ | Name | The hotspot name, shown on the key card |
| ④ | Geometry | Center X, Center Y and Radius in pixels. The origin is the top-left of the image; out-of-range values are clamped |
| ⑤ | Copy | Duplicates the hotspot |
| ⑥ | Delete hotspot | Removes it |

![Icon picker](../images/en/45-icon-picker.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Title | "Choose icon" |
| ② | Search | Filters by English keyword |
| ③ | Close | Closes the panel |
| ④ | Categories | Power & devices / Volume & sound / Playback / Navigation / App & UI / Other / Digits |
| ⑤ | Icon grid | Click an icon to select it |

### 4.3 Recording signals

![Record tab](../images/en/42-signal-record.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Record signal | Starts recording; click again to stop |
| ② | Hint | Shows the result after a successful recording; empty until then |
| ③ | Role | Normal key / Voice key, detected automatically from the signal |
| ④ | Current signal | What this hotspot already has, for example "HID usage 0x41 (raw report usage)" |

While recording:

![Recording](../images/en/43-signal-recording.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Recording | The button shows a red dot; click again to stop |
| ② | Hint | "Waiting for signal…" |
| ③ | Role | Decided once a signal arrives |

Press the matching button on the remote while recording and the signal is stored on that hotspot. If one press produces several signals, the panel asks which one to use. Voice keys also get a **voice usage** setting: hold to talk, tap to start and stop, or both.

### 4.4 Add a remote

![Add remote](../images/en/44-add-remote.png)

| # | Element | What it does |
| --- | --- | --- |
| ① | Title | "Add remote" |
| ② | Preview | The image you just picked; click it to choose another |
| ③ | Hint | "Connect the device and press any key on it" |
| ④ | Cancel | Gives up |
| ⑤ | Detect again | Waits for another signal |
| ⑥ | OK | Enabled once a signal arrives; creates the remote using the detected device name |

Steps: click **+ Add remote**, pick a remote image in the system file dialog, press any key on the remote, then click **OK** once the device name appears. The new remote shows up in the list and is filed under the matching model folder.

## 5. Data and backup

- **Data folder**: `%LOCALAPPDATA%\VOXLINE`.
- **Backup**: Device page → Assistance → **Backup…** bundles settings, keys, app profiles, remote images and hotspots, and scripts into one zip.
- **Restore**: Device page → **Restore…**.
- **Basic presets**: ready-to-import ZIPs for Xiaomi Bluetooth Remote 2 Pro and Google Chromecast Remote live in [presets/](../../presets/README.md). They include only that remote's layout and global key mappings. Hover the `?` next to Config backup or the Devices heading for steps and download links.
- Back up before moving to another PC or reinstalling Windows; the uninstaller leaves the data folder alone.

## 6. Common issues

| Symptom | What to do |
| --- | --- |
| Status stays "Disconnected" | Make sure the remote is paired in Windows, click **Recheck**, and disconnect/reconnect it in the Bluetooth settings if needed |
| Connected everywhere, but keys do nothing | Press a key to wake the remote; if that fails, disconnect and reconnect it. When VOXLINE sees the Bluetooth link up but no HID collection for a while, it restarts the HID node itself (at most once every two minutes) |
| Keys leak into the system (volume keys and so on) | Turn on **Key shielding** on the Device page. BLE remotes are caught by a low-level keyboard hook; classic Bluetooth remotes such as AB Shutter3 need HidHide, which the page can install |
| After launching an app, its input box is not focused | Some apps (for example Feishu) do not expose text boxes to UI Automation, so only the window is brought to the front and you have to click the box yourself; if a text box already has focus after launching, VOXLINE leaves focus alone |
| No voice audio | Check that Virtual audio says Installed and click **Test**; pick CABLE Output as the microphone in WeChat / QQ / Discord |
| Voice is not recognised | Click **Use virtual mic** on the Voice page and make sure the system microphone permission is granted |
| The local model does not work | Click **Install** next to Recognition model (about 240 MB, needs a download) |
| Saving a script says a function must not take parameters | Exported functions must be parameterless; move the arguments into the body |
| Saving a script says a function name is already used | Function names must be unique across all scripts |
| Clicking "Show UI tree" on VOXLINE's own window | It is refused with a message and does not hang; pick another program |
| Some text is still Chinese in English mode | Only external data stays as it is: device, key, script, app, input method and audio device names, Windows window and control names, and text you typed. Everything else in the interface is in English |

## 7. Uninstall

- Uninstall VOXLINE from Settings → Apps. The data folder stays; delete `%LOCALAPPDATA%\VOXLINE` by hand if you want it gone.
- If you installed HidHide, remove it first with **Uninstall** under Key shielding on the Device page.
