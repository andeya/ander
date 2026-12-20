//! 整页截图：把页面渲染成 PNG，交给系统分享面板（微信、QQ、隔空投送）。
//!
//! 截图由 `app::capture_page` 在离屏运行时里重画 `page-body` 子树后编码成 PNG：不受
//! 窗口高度和滚动位置限制，所以拿到的是整页而不是当前可见的那一屏。PNG 按平台走两条路：
//!
//! - 有系统分享面板（macOS 的 `NSSharingServicePicker`、iOS 的 `UIActivityViewController`）：
//!   落盘成文件交给面板，面板负责微信/QQ/隔空投送；
//! - 其余平台（Windows、Linux、Android、Web）：Rune 没有分享面板，改把位图放进剪贴板，
//!   在聊天窗口里粘贴即可发出。

use std::path::PathBuf;

/// 这个平台有 Rune 能调起的系统分享面板（且接得住文件）。
pub const fn share_sheet() -> bool {
    cfg!(any(target_os = "macos", target_os = "ios"))
}

/// 整页 PNG 的剪贴板载荷：一个 `image/png` 位图。
///
/// 图片按 PNG 存，粘贴时由接收方解码；超过剪贴板位图上限的截图返回 `None`。
pub fn clipboard_offer(png: Vec<u8>) -> Option<rune::ClipboardOffer> {
    let image = rune::ClipboardImage::from_png(png)?;
    Some(rune::ClipboardOffer::new().image(&image))
}

/// 把 PNG 字节写进临时文件，返回它的路径。
///
/// `label` 进文件名：分享到聊天里，接收方先看到的是这个文件名。
pub fn save(label: &str, png: &[u8]) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let path = std::env::temp_dir().join(file_name(label, stamp));
    write_private(&path, png).map_err(|e| format!("写不进 {}：{e}", path.display()))?;
    Ok(path)
}

/// 截图里有房租和收入：文件只给当前用户读写，同机的其他账号不该看得到。
fn write_private(path: &std::path::Path, png: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        if let Err(err) = file.write_all(png) {
            drop(file);
            let _ = std::fs::remove_file(path);
            return Err(err);
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        if let Err(err) = std::fs::write(path, png) {
            let _ = std::fs::remove_file(path);
            return Err(err);
        }
        Ok(())
    }
}

/// 临时文件名：`Ander-<label>-<stamp>.png`；标签里的路径分隔符与冒号换成 `-`，
/// 不让一个页面标题拼出子目录或 macOS 不接受的字符。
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

#[cfg(test)]
mod tests {
    use super::{clipboard_offer, file_name, save};

    #[test]
    fn shared_file_is_named_after_the_page() {
        assert_eq!(file_name("工作台", 7), "Ander-工作台-7.png");
        // 标题里混进分隔符也不能拼出别的目录。
        assert_eq!(file_name("房租/分摊:2026", 7), "Ander-房租-分摊-2026-7.png");
        assert_eq!(file_name("  ", 7), "Ander-7.png");
    }

    /// 剪贴板载荷必须是那张 PNG 本身，格式名是 `image/png`：粘贴时接收方按它解码。
    #[test]
    fn the_clipboard_offer_carries_the_png() {
        let png = one_pixel_png();
        let offer = clipboard_offer(png.clone()).expect("1×1 PNG is a valid clipboard image");
        assert!(offer.formats().contains(&"image/png"));
        assert_eq!(offer.resolve("image/png").as_deref(), Some(png.as_slice()));
    }

    #[test]
    fn saving_writes_the_exact_png_bytes() {
        let png = crate::screenshot::tests::one_pixel_png();
        let path = save("工作台", &png).expect("temp dir is writable");
        assert_eq!(std::fs::read(&path).unwrap(), png);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "临时截图不能让同机其他账号读到");
        }
        let _ = std::fs::remove_file(path);
    }

    /// 最小的合法 PNG（1×1 黑点），给落盘测试当字节。
    pub(super) fn one_pixel_png() -> Vec<u8> {
        // 用真实编码器而不是手搓字节，避免测试自己坏掉。
        rune::Pixels::from_rgba(1, 1, vec![0, 0, 0, 255])
            .to_png()
            .expect("rune encodes a 1x1 PNG")
    }
}
