// Windows 目标的 exe 图标：把 packaging/windows/ander.rc 编进二进制。
// 其他平台（含 macOS 上交叉编译到 Windows 的宿主编译器）不做任何事。
fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/ander.rc");
    println!("cargo:rerun-if-changed=packaging/windows/ander.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // 返回的 CompilationResult 只在编译失败时有意义，失败会让构建本身报错。
        let _ = embed_resource::compile("packaging/windows/ander.rc", embed_resource::NONE);
    }
}
