# HID tap（按键过滤）

在设备的 UMDF 宿主进程里拦下 HID copy 报文，把遥控器的按键从报文里抹掉（不让它变成
系统按键），同时把按键边沿送回 VOXLINE。

## 组成

- **控制端** `src-tauri/tap-helper/`（Rust，独立 crate）：找宿主进程、算设备身份、
  frida attach、注入 agent、续租、把事件按 JSON 行写给主进程。
  产物 `voxline-tap-helper.exe`，放应用同目录，或用 `VOXLINE_TAP_HELPER` 指定。
- **agent** `src-tauri/tap-helper/agent/voxline-tap-agent.js`：注入到宿主进程里的脚本，
  两个阶段：
  - 阶段一：钩 `ntdll!NtDeviceIoControlFile` 的 copy IOCTL，按设备档案解析报告、抹掉按键槽位、
    上报 usage 边沿和语音键边沿。安全性靠控制端的**宿主独占性校验**。
  - 阶段二（默认）：来源绑定 —— 从调用点反推设备（返回地址 → 设备栈指针 → vtable 接口校验
    → 设备注册表键 → ContainerID → 设备身份），只动选中设备的报文。
- **主进程侧** `src-tauri/src/tap.rs`：拉起控制端、读 JSON 行协议。

## 运行要求

- 注入 WUDFHost 需要管理员权限（SeDebugPrivilege）。未提权时控制端报 `attach_failed`。
- 构建控制端需要 libclang（frida-sys 用 bindgen）。没有 LLVM 时可用 PyPI 的 `libclang` 包：
  `uv pip install --target C:/Temp/libclang-pkg libclang`，然后
  `LIBCLANG_PATH=C:/Temp/libclang-pkg/clang/native cargo build`。

## 模式

`VOXLINE_TAP_MODE`：`auto`（默认，走阶段二）/ `usage`（阶段一，要求宿主独占）/ `filter`（阶段二）。

## 说明

这里的实现（控制端 + agent）都是 VOXLINE 自己的代码。技术方案（注入 UMDF 宿主过滤 copy 报文、
设备身份公式、来源绑定链）参考了开源的 MoteDeck 项目（GPL-3.0）的思路后独立实现，
仓库里不再包含它的任何代码或产物。
