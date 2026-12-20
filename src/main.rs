// Windows 是 GUI 程序：不带这个属性会在应用窗口后面多开一个控制台窗口。
#![cfg_attr(windows, windows_subsystem = "windows")]
#![deny(unsafe_code)]

// 双击 setup.exe 时的原生安装向导；只有 windows 目标编译。
#[cfg(windows)]
mod install_ui;

fn main() {
    // Windows：自解压安装器会把 --install-windows 交给 exe 自己，必须在任何 UI/存储初始化之前。
    #[cfg(windows)]
    install_bootstrap();

    // macOS：提前在后台线程创建 GPU 设备与渲染管线，首帧更快；其他平台为空操作。
    #[cfg(not(target_arch = "wasm32"))]
    rune::prewarm_gpu();
    ander::start();
}

#[cfg(windows)]
fn install_bootstrap() {
    // 双击 setup.exe（带 payload、无参数）：先走带 UI 的向导，它自己决定何时退出进程。
    install_ui::run_double_click_wizard();
    rune_update::win_install::run_if_asked_with_product(
        || {
            Some(rune_update::win_install::ProductSpec::new(
                "Ander",
                "dev.ander.app",
                "ander.exe",
                env!("CARGO_PKG_VERSION"),
            ))
        },
        // 卸载时不清数据目录：偏好文件由 Rune 的存储层管理，删除它不在安装器的职责内。
        || None,
    );
}
