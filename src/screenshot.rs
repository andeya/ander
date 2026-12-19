//! 整窗截图：把当前窗口截成 PNG，交给系统分享面板（微信、隔空投送等）。
//!
//! 只有 macOS 有实现：先向窗口服务器要本进程面积最大的普通窗口的窗口号，
//! 再交给系统自带的 `screencapture -l <id>`（保留 Retina 分辨率、去掉阴影）。
//! 其它平台没有可用的截图出口，[`supported`] 返回 `false`，界面上不挂这个按钮。

use std::path::PathBuf;

/// 当前平台能否整窗截图。
pub const fn supported() -> bool {
    cfg!(target_os = "macos")
}

/// 截取本进程的主窗口，返回 PNG 的临时文件路径。
///
/// `label` 进文件名：分享到聊天里，接收方先看到的是这个文件名。
#[cfg(target_os = "macos")]
pub fn capture(label: &str) -> Result<PathBuf, String> {
    let id = mac::main_window_id()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let path = std::env::temp_dir().join(file_name(label, stamp));
    let out = std::process::Command::new("/usr/sbin/screencapture")
        .arg("-x") // 不播放快门声
        .arg("-o") // 不带窗口阴影
        .arg(format!("-l{id}"))
        .arg(&path)
        .output()
        .map_err(|e| format!("无法运行 screencapture：{e}"))?;
    if !out.status.success() {
        return Err(capture_failure(&String::from_utf8_lossy(&out.stderr)));
    }
    // `screencapture` 对失效的窗口号也返回 0，只是不会写出文件。
    if !path.is_file() {
        return Err("截图没有产出文件".to_owned());
    }
    Ok(path)
}

#[cfg(not(target_os = "macos"))]
pub fn capture(_label: &str) -> Result<PathBuf, String> {
    Err("此平台暂不支持整窗截图".to_owned())
}

/// 临时文件名：`Ander-<label>-<stamp>.png`；标签里的路径分隔符与冒号换成 `-`，
/// 不让一个页面标题拼出子目录或 macOS 不接受的字符。
#[cfg(any(target_os = "macos", test))]
fn file_name(label: &str, stamp: u128) -> String {
    let clean: String = label
        .chars()
        .map(|c| {
            if matches!(c, '/' | ':' | '\\') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        return format!("Ander-{stamp}.png");
    }
    format!("Ander-{clean}-{stamp}.png")
}

/// 把 `screencapture` 的 stderr 翻成用户能照做的话。
///
/// 最常见的是屏幕录制权限：未授权时它只报 `could not create image from window`，
/// 从这句话看不出该去哪个开关上打勾。
#[cfg(target_os = "macos")]
fn capture_failure(stderr: &str) -> String {
    let why = stderr.trim();
    if why.contains("could not create image") {
        return "没有屏幕录制权限：打开 系统设置 → 隐私与安全性 → 屏幕录制，\
                勾选 Ander 再试（macOS 12 上叫「系统偏好设置 → 安全性与隐私」；改完要重开应用）"
            .to_owned();
    }
    if why.is_empty() {
        return "截图失败：screencapture 没有说明原因".to_owned();
    }
    format!("截图失败：{why}")
}

/// 只读调用 CoreGraphics 的窗口列表；窗口号只在调用瞬间有效，不缓存。
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac {
    use std::ffi::{c_char, c_int, c_void};

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFNumberRef = *const c_void;
    type CFArrayRef = *const c_void;

    /// `kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements`。
    const ON_SCREEN_ONLY: u32 = 1 | 16;
    /// `kCFNumberFloat64Type`：整数键也按 double 读，不必猜每个键的位宽。
    const FLOAT64: c_int = 6;
    /// `kCFStringEncodingUTF8`。
    const UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        static kCGWindowOwnerPID: CFStringRef;
        static kCGWindowNumber: CFStringRef;
        static kCGWindowLayer: CFStringRef;
        static kCGWindowBounds: CFStringRef;

        fn CGWindowListCopyWindowInfo(option: u32, relative: u32) -> CFArrayRef;
        fn CFArrayGetCount(array: CFArrayRef) -> isize;
        fn CFArrayGetValueAtIndex(array: CFArrayRef, index: isize) -> CFTypeRef;
        fn CFDictionaryGetValue(dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
        fn CFNumberGetValue(num: CFNumberRef, kind: c_int, out: *mut c_void) -> bool;
        fn CFStringCreateWithCString(
            alloc: CFTypeRef,
            bytes: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFRelease(value: CFTypeRef);
    }

    /// 本进程面积最大的普通窗口（`layer == 0`）的窗口号。
    ///
    /// 面积取最大是为了跳过弹层、工具提示这类同进程的小窗口。
    pub fn main_window_id() -> Result<u32, String> {
        // SAFETY: 全是 CoreFoundation/CoreGraphics 的只读查询；句柄都由它们自己返回，
        // 数组在本函数末尾 CFRelease，不跨线程、不逃逸出这个作用域。
        unsafe {
            let list = CGWindowListCopyWindowInfo(ON_SCREEN_ONLY, 0);
            if list.is_null() {
                return Err("读不到窗口列表".to_owned());
            }
            let pid = f64::from(std::process::id());
            let mut best: Option<(f64, u32)> = None;
            for i in 0..CFArrayGetCount(list) {
                let win = CFArrayGetValueAtIndex(list, i) as CFDictionaryRef;
                if win.is_null() || number(win, kCGWindowOwnerPID) != Some(pid) {
                    continue;
                }
                if number(win, kCGWindowLayer) != Some(0.0) {
                    continue;
                }
                let Some(id) = number(win, kCGWindowNumber) else {
                    continue;
                };
                let area = area_of(win).unwrap_or(0.0);
                if best.is_none_or(|(seen, _)| area > seen) {
                    best = Some((area, id as u32));
                }
            }
            CFRelease(list as CFTypeRef);
            best.map(|(_, id)| id)
                .ok_or_else(|| "找不到应用窗口（窗口还没显示？）".to_owned())
        }
    }

    /// 只读 `dict[key]` 的数值。
    unsafe fn number(dict: CFDictionaryRef, key: CFStringRef) -> Option<f64> {
        // SAFETY: `dict` 是窗口服务器给的活字典，`key` 是同一进程里的常量字符串。
        unsafe {
            let value = CFDictionaryGetValue(dict, key);
            if value.is_null() {
                return None;
            }
            let mut out = 0f64;
            CFNumberGetValue(
                value as CFNumberRef,
                FLOAT64,
                &mut out as *mut f64 as *mut c_void,
            )
            .then_some(out)
        }
    }

    /// 造一个只在本模块临时用、用完 `CFRelease` 的键字符串。
    unsafe fn cf_key(name: &'static [u8]) -> CFStringRef {
        // SAFETY: `name` 是 `'static` 的 NUL 结尾 UTF-8 字面量。
        unsafe { CFStringCreateWithCString(std::ptr::null(), name.as_ptr() as *const c_char, UTF8) }
    }

    unsafe fn area_of(win: CFDictionaryRef) -> Option<f64> {
        // SAFETY: `win` 是活窗口字典；两个键由 `cf_key` 新建、只在这里用、末尾释放。
        unsafe {
            let bounds = CFDictionaryGetValue(win, kCGWindowBounds) as CFDictionaryRef;
            if bounds.is_null() {
                return None;
            }
            let (w, h) = (cf_key(b"Width\0"), cf_key(b"Height\0"));
            let area = match (number(bounds, w), number(bounds, h)) {
                (Some(w), Some(h)) => Some(w * h),
                _ => None,
            };
            CFRelease(w as CFTypeRef);
            CFRelease(h as CFTypeRef);
            area
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::{capture_failure, file_name};

    #[test]
    fn shared_file_is_named_after_the_page() {
        assert_eq!(file_name("工作台", 7), "Ander-工作台-7.png");
        // 标题里混进分隔符也不能拼出别的目录。
        assert_eq!(file_name("房租/分摊:2026", 7), "Ander-房租-分摊-2026-7.png");
        assert_eq!(file_name("  ", 7), "Ander-7.png");
    }

    #[test]
    fn denied_screen_recording_points_at_the_setting() {
        let msg = capture_failure("could not create image from window\n");
        assert!(msg.contains("屏幕录制"), "{msg}");
        assert!(msg.contains("隐私与安全性"), "{msg}");
    }

    #[test]
    fn other_failures_keep_the_tool_text() {
        assert_eq!(
            capture_failure("invalid window id"),
            "截图失败：invalid window id"
        );
        assert_eq!(
            capture_failure("  \n"),
            "截图失败：screencapture 没有说明原因"
        );
    }
}
