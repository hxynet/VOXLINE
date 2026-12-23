# VOXLINE

[English](README.md) | **简体中文**

把蓝牙遥控器变成 Windows 上的键盘、鼠标和语音输入工具。

![设备页](docs/images/zh/01-device-page.png)

遥控器上的每个按键都可以设置成快捷键、文本、启动应用、点击界面元素、语音输入或运行脚本，可以全局生效，也可以按应用单独配置。语音键可以驱动输入法自带的语音输入，也可以用离线模型本地转文字并直接打到前台窗口。脚本页带断点调试、控件探针和 UI 树查看器，用来做界面自动化。

VOXLINE 是一个早期项目（`v0.2.13`），当前面向 64 位 Windows 10/11。本仓库提供源码及从源码构建所需的说明。

## 系统要求

- Windows 10 / 11（64 位），电脑带蓝牙
- BLE 或经典蓝牙遥控器（小米、Google Chromecast、AB Shutter3 等）
- 可选：[VB-CABLE](https://vb-audio.com/Cable/)（把遥控器语音送进聊天软件）、HidHide（经典蓝牙遥控器的按键屏蔽）

## 文档

| | 中文 | English |
| --- | --- | --- |
| 安装、配对、第一次按键、输入法 | [快速上手](docs/zh-CN/getting-started.md) | [Getting started](docs/en/getting-started.md) |
| 按键映射、语音、脚本、设备列表 | [使用说明](docs/zh-CN/usage.md) | [Usage](docs/en/usage.md) |

截图都带编号：图上是红色编号标记，图下面的表格逐条解释每个编号的含义。中文和英文截图分开放在 `docs/images/zh` 和 `docs/images/en`。

## 功能一览

- **五个页面**：设备、按键、语音、脚本、设备列表。
- **每个按键五种手势**：按下、弹起、单击、双击、长按；可以是单个动作，也可以是有顺序的动作组合。
- **应用方案**：给某个程序单独配一套按键，没配的键继承全局。
- **语音**：输入法语音或本地转文字；长按说话或点按开关。
- **脚本**：TypeScript，带断点调试、控件探针和 UI 树。
- **自定义遥控器**：导入图片、摆热点、录制每个按键的信号。
- **备份**：设置、按键、应用方案、遥控器图片与热点、脚本打成一个压缩包。
- **更新**：在设备页检查 GitHub Releases，确认后下载并安装经过签名的更新。
- **基础配置预设**：提供可下载的小米蓝牙遥控器 2 Pro 和 Google Chromecast 遥控器全局配置。

## 从源码构建

### 环境准备

- Windows 10 / 11（64 位），已安装 WebView2 Runtime
- Node.js 20 或更高版本及 npm
- Rust 1.94 或更高版本，使用 MSVC 工具链
- Visual Studio Build Tools，安装 **使用 C++ 的桌面开发** 工作负载（MSVC 和 Windows SDK）
- 构建 `voxline-tap-helper` 需要 LLVM/libclang（`frida-sys` 的 bindgen 依赖）。如果程序没有自动找到 libclang，请设置 `LIBCLANG_PATH`；示例见 [HID tap 说明](tools/hidtap/README.md)。

### 构建步骤

```powershell
git clone https://github.com/hxynet/VOXLINE.git
cd VOXLINE
npm ci
npm run sidecars
npm run tauri build
```

`npm run sidecars` 会编译三个原生辅助程序（`voxline-asr`、`voxline-overlay`、`voxline-tap-helper`），并以 `x86_64-pc-windows-msvc` 目标后缀暂存到 `src-tauri/binaries/`。这些可执行文件属于构建产物，不会提交到 Git。随后 Tauri 会执行前端构建，并在 `src-tauri/target/release/bundle/nsis/` 下生成 NSIS 安装包。

开发时，先用 `npm run sidecars` 暂存辅助程序，再运行：

```powershell
npm run tauri dev
```

离线识别模型 SenseVoice-Small（约 240 MB）不会随源码或安装包分发，可在应用的语音页按需下载。

## 基础配置预设

可以直接导入的基础配置放在 [presets/](presets/README.md)：

- [小米蓝牙遥控器 2 Pro（RC003）](presets/xiaomi-remote-2-pro-global.zip)
- [Google Chromecast 遥控器](presets/chromecast-remote-global.zip)

每个 ZIP 只包含一台遥控器的布局、图片和 **全局按键映射**，不含应用专属方案、脚本、设置或语音模型。下载 ZIP 后，在「设备」页的「配置备份」旁点 **恢复…** 并选择它即可导入。导入后可在「设备列表」看到这台遥控器，在「按键」页编辑全局映射。

「设备」页的「配置备份」旁和「设备列表」的「设备」标题旁各有一个 `?` 图标；鼠标移上去或用键盘聚焦后，会显示导入步骤和可点击的 GitHub 下载地址。

## 更新

设备页的 **更新** 卡片通过更新清单 `https://github.com/hxynet/VOXLINE/releases/latest/download/latest.json` 检查最新发布的 GitHub Release。卡片会显示当前版本，由你决定何时点击 **下载并安装**。Tauri 更新器通过 HTTPS 下载 NSIS 安装包，用内嵌在应用中的公钥校验 minisign 签名，再按当前用户安装。卡片会显示下载进度，安装完成后面向新版本重启。

VOXLINE `0.1.0` 没有内置更新器，因此使用该版本的用户需要手动安装一次 `0.2.0` 或更高版本；从 `0.2.0` 起即可使用应用内自动更新。

发布文件由 GitHub Actions 构建。维护者在推送版本标签前请先阅读 [RELEASING.md](RELEASING.md)。

## 数据

所有数据都在 `%LOCALAPPDATA%\VOXLINE`，卸载程序不会删除。设置、各设备的按键与方案、遥控器图片与热点、脚本、日志和可选的语音模型都保存在本机。

## 参与贡献

欢迎提交贡献。开发环境、检查命令和 Pull Request 约定见 [CONTRIBUTING.md](CONTRIBUTING.md)。安全问题请按 [SECURITY.md](SECURITY.md) 私下报告，不要先公开细节。

## 许可证

VOXLINE 依据 [MIT 许可证](LICENSE)发布。
Copyright (c) 2026 hxynet。

第三方组件仍遵循各自许可证。其中，页面内脚本调试器固定使用 Apache-2.0 许可的 `@casual-simulation/js-interpreter@3.2.18`。主要组件及其许可证见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
