//! Ander — 一个用 [Rune](https://github.com/anomalyco/rune) 写的个人工具集。
//!
//! 结构：
//! - [`app`]：窗口外壳、分栏布局与导航；
//! - [`state`]：唯一可变状态与偏好持久化；
//! - [`theme`]：深浅调色板；
//! - [`plugins`]：工具插件注册表，每个工具是一个自包含模块；
//! - [`icons`]：界面与工具卡片使用的图标；
//! - [`settings`]：设置页（外观跟随系统 / 浅色 / 深色）；
//! - [`toast`]：右下角轻提示（成功 / 告警 / 失败 / 信息），默认三秒，可配置停留时间；
//! - [`ui`]：与业务无关的排版、金额格式化等小工具；
//! - [`screenshot`]：整页截图、临时文件与分享 / 剪贴板出口。

#![deny(unsafe_code)]

pub mod app;
pub mod icons;
pub mod plugins;
pub mod screenshot;
pub mod settings;
pub mod state;
pub mod theme;
pub mod toast;
pub mod ui;

/// 启动应用（桌面、Android、iOS、Web 共用）。
pub fn start() {
    app::run();
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn wasm_start() {
    // 桌面上的 `run()` 在 wasm 出错时直接 panic（页面只会看到 `unreachable`）；
    // 先把 panic 原因打到 console，再用 `try_run` 把启动错误抛给 JS。
    console_error_panic_hook::set_once();
    if let Err(err) = app::app().try_run() {
        wasm_bindgen::throw_str(&err);
    }
}

#[cfg(target_os = "android")]
rune::android_main!(start);

/// iOS 宿主（SwiftUI / UIKit）调用的 C 入口：返回 +1 retain 的 `UIView *`。
///
/// 链接 `libander.a` 后由 `RuneHostView(factory:)` / `RuneViewController` 调用；
/// 用 `rune_ios_view_destroy` 或交给 Swift 的 `Unmanaged<UIView>` 释放。
#[cfg(target_os = "ios")]
#[expect(unsafe_code, reason = "C ABI entry called by the iOS host")]
#[unsafe(no_mangle)]
pub extern "C" fn ander_create_view() -> *mut std::ffi::c_void {
    rune::ios::view_app(app::app())
}
