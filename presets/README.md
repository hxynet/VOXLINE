# VOXLINE 基础配置预设

这里是可以直接导入 VOXLINE 的遥控器基础配置。每个 ZIP 只包含一台遥控器的设备布局、图片和 `profiles/default.json`（全局按键映射），**不包含**应用专属方案、脚本、设置、语音模型或任何个人数据。

## 下载

- **小米蓝牙遥控器 2 Pro（RC003）**：[xiaomi-remote-2-pro-global.zip](xiaomi-remote-2-pro-global.zip)
- **Google Chromecast 遥控器**：[chromecast-remote-global.zip](chromecast-remote-global.zip)

也可以在应用里把鼠标停在「设备 → 配置备份」或「设备列表 → 设备」旁的 `?` 图标上，直接点击机型名称从 GitHub 下载。

## 导入

1. 下载上面的 ZIP，不需要解压。
2. 打开 VOXLINE 的「设备」页，在「配置备份」旁点「恢复…」。
3. 选择刚下载的 ZIP。
4. 恢复完成后打开「设备列表」选中该遥控器，再进「按键」页查看或修改全局映射。

导入的预设使用独立设备 ID（`preset-…`），可以和应用里已有的遥控器配置并存；重复导入同一份预设会覆盖该预设自身的配置。

## 小米蓝牙遥控器 2 Pro 基础映射

| 按键 | 全局配置 |
| --- | --- |
| 电源 | Esc |
| 麦克风 / 语音 | 默认语音行为（输入法语音或本地模型） |
| 上 / 下 / 左 / 右 | 绑定键值：方向键（按住连续） |
| 确定 | 绑定键值：Enter |
| 返回 | 绑定键值：Backspace |
| 主页 | 显示桌面 |
| 菜单 | 右键菜单 |
| 音量 + / 音量 − | 系统音量 + / 系统音量 − |
| TV | 应用切换 |

布局来自项目内置的 RC003 圆盘形热点定义，共 13 个按键。

## Google Chromecast 遥控器基础映射

| 按键 | 全局配置 |
| --- | --- |
| 上 / 下 / 左 / 右 | 绑定键值：方向键（按住连续） |
| 确定 | 绑定键值：Enter |
| 返回 | 绑定键值：Backspace |
| 主页 | 显示桌面 |
| 语音 | 默认语音行为（输入法语音或本地模型） |
| 音量 + / 音量 − | 系统音量 + / 系统音量 − |
| 静音 | 系统静音 |
| 电源 | Esc |
| 信源 | 应用切换 |
| YT / NF | 留空，由用户按需绑定 |

布局来自项目原先的 Chromecast 内置热点定义，共 15 个按键。开发环境里的 YT 键曾指向本机专用程序 `Xiaobang.exe`，该路径不可移植，因此公开预设不包含它；YT 和 NF 两个键预留给用户自行设置。

## 文件结构

ZIP 内是 VOXLINE「恢复…」使用的标准路径，例如：

```text
devices/preset-xiaomi-remote-2-pro/device.json
devices/preset-xiaomi-remote-2-pro/preset-xiaomi-remote-2-pro.png
devices/preset-xiaomi-remote-2-pro/profiles/default.json
```

`source/` 是未压缩的同一份源文件，便于审阅和制作新的预设包。
