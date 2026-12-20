// 一律用 GUI 子系统：调试构建以前是控制台程序，开机自启时会弹出一个黑框。
// 需要看日志时读 %TEMP%\VOXLIN\voice-diagnostics-*.jsonl。
#![windows_subsystem = "windows"]

fn main() {
    voxline_lib::run()
}
