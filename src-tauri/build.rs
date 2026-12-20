fn main() {
    // 前端产物会打进 exe：dist 变了必须重跑构建脚本，否则界面会一直是旧的。
    println!("cargo:rerun-if-changed=../dist");
    println!("cargo:rerun-if-changed=../dist/index.html");
    println!("cargo:rerun-if-changed=../dist/assets");
    tauri_build::build()
}
