// Ander 的 iOS 宿主视图：把 Rune 的 UIView 嵌进 SwiftUI。
//
// 用法：把本文件加入 Xcode 工程（与 libander.a / Ander.xcframework 一起），
// 然后在 ContentView 里 `AnderView()`。`ander_create_view` 见 src/lib.rs。
import SwiftUI

@_silgen_name("ander_create_view")
private func ander_create_view() -> UnsafeMutableRawPointer

@_silgen_name("rune_ios_view_destroy")
private func rune_ios_view_destroy(_ view: UnsafeMutableRawPointer)

struct AnderView: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView {
        let ptr = ander_create_view()
        return Unmanaged<UIView>.fromOpaque(ptr).takeUnretainedValue()
    }

    func updateUIView(_ uiView: UIView, context: Context) {}

    static func dismantleUIView(_ uiView: UIView, coordinator: ()) {
        rune_ios_view_destroy(Unmanaged.passUnretained(uiView).toOpaque())
    }
}
