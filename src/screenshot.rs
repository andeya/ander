//! 整页截图：把页面渲染成 PNG，交给系统分享面板（微信、QQ、隔空投送）。
//!
//! 截图走 Rune 的 `Tx::capture_subtree_with`：它只渲染 `page-body` 子树，不受窗口高度
//! 和滚动位置限制，所以拿到的是整页而不是当前可见的那一屏；超过 GPU 纹理上限时 Rune
//! 自动分块拼接。像素编码成 PNG 后落进临时目录，再作为文件分享出去。

use std::path::PathBuf;

/// 当前平台能否把整页渲染成图并分享。
pub const fn supported() -> bool {
    cfg!(target_os = "macos")
}

/// 把 PNG 字节写进临时文件，返回它的路径。
///
/// `label` 进文件名：分享到聊天里，接收方先看到的是这个文件名。
pub fn save(label: &str, png: &[u8]) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let path = std::env::temp_dir().join(file_name(label, stamp));
    std::fs::write(&path, png).map_err(|e| format!("写不进 {}：{e}", path.display()))?;
    Ok(path)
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
    use super::{file_name, save};

    #[test]
    fn shared_file_is_named_after_the_page() {
        assert_eq!(file_name("工作台", 7), "Ander-工作台-7.png");
        // 标题里混进分隔符也不能拼出别的目录。
        assert_eq!(file_name("房租/分摊:2026", 7), "Ander-房租-分摊-2026-7.png");
        assert_eq!(file_name("  ", 7), "Ander-7.png");
    }

    #[test]
    fn saving_writes_the_exact_png_bytes() {
        let png = crate::screenshot::tests::one_pixel_png();
        let path = save("工作台", &png).expect("temp dir is writable");
        assert_eq!(std::fs::read(&path).unwrap(), png);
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
