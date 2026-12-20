fn main() {
    // 前端产物会打进 exe：dist 变了必须重跑构建脚本，否则界面会一直是旧的。
    println!("cargo:rerun-if-changed=../dist");
    println!("cargo:rerun-if-changed=../dist/index.html");
    println!("cargo:rerun-if-changed=../dist/assets");
    println!("cargo:rerun-if-changed=windows-app.manifest");

    // HID 按键过滤（Tap 控制端 / HID 直读）需要打开 LOCAL SERVICE 的 WUDFHost，
    // 普通权限会拿到 ERROR_ACCESS_DENIED，返回、音量、静音等键就收不到。
    // 清单要求管理员权限，使子进程继承提升后的令牌；不能只依赖用户碰巧从
    // 管理员终端启动，否则正式版的自动更新或快捷方式启动仍会丢失这些按键。
    #[cfg(windows)]
    {
        let windows = tauri_build::WindowsAttributes::new()
            .app_manifest(include_str!("windows-app.manifest"));
        let attributes = tauri_build::Attributes::new().windows_attributes(windows);
        tauri_build::try_build(attributes).expect("failed to run tauri-build");
    }
    #[cfg(not(windows))]
    tauri_build::build();
}
