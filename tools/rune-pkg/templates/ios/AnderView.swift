// iOS host view: embed Rune's UIView in SwiftUI.
//
// Usage: add this file to your Xcode project (alongside lib{0}.a / {0}.xcframework),
// then call `AnderView()` in ContentView. The app must export `{1}_create_view`,
// returning a UIView* with a +1 retain count, for example:
//
//   #[cfg(target_os = "ios")]
//   #[unsafe(no_mangle)]
//   pub extern "C" fn {1}_create_view() -> *mut std::ffi::c_void {
//       rune::ios::view_app(app::app())
//   }
import SwiftUI

@_silgen_name("{1}_create_view")
private func {1}_create_view() -> UnsafeMutableRawPointer

@_silgen_name("rune_ios_view_destroy")
private func rune_ios_view_destroy(_ view: UnsafeMutableRawPointer)

struct AnderView: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView {
        let ptr = {1}_create_view()
        return Unmanaged<UIView>.fromOpaque(ptr).takeUnretainedValue()
    }

    func updateUIView(_ uiView: UIView, context: Context) {}

    static func dismantleUIView(_ uiView: UIView, coordinator: ()) {
        rune_ios_view_destroy(Unmanaged.passUnretained(uiView).toOpaque())
    }
}
