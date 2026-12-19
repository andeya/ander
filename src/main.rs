fn main() {
    // macOS：提前在后台线程创建 GPU 设备与渲染管线，首帧更快；其他平台为空操作。
    #[cfg(not(target_arch = "wasm32"))]
    rune::prewarm_gpu();
    ander::start();
}
