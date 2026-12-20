//! 整页截图：把页面渲染成 PNG，交给系统分享面板或剪贴板。
//!
//! 截图由 `app::capture_page` 在离屏运行时里重画 `page-body` 子树后编码成 PNG：不受
//! 窗口高度和滚动位置限制，所以拿到的是整页而不是当前可见的那一屏。PNG 按平台走两条路：
//!
//! - 有系统分享面板（macOS 的 `NSSharingServicePicker`、iOS 的 `UIActivityViewController`）：
//!   落盘成文件交给面板；
//! - 其余平台（Windows、Linux、Android、Web）：本应用不走分享面板，统一把位图放进剪贴板，
//!   到需要的地方粘贴即可发出（Rune 在 Android/Web 上也有面板，这里不用）。

#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, SystemTime};

/// 这个平台有 Rune 能调起的系统分享面板（且接得住文件）。
#[must_use]
pub const fn share_sheet() -> bool {
    cfg!(any(target_os = "macos", target_os = "ios"))
}

/// 整页 PNG 的剪贴板载荷：一个 `image/png` 位图。
///
/// 图片按 PNG 存，粘贴时由接收方解码；超过剪贴板位图上限的截图返回 `None`。
#[must_use]
pub fn clipboard_offer(png: Vec<u8>) -> Option<rune::ClipboardOffer> {
    let image = rune::ClipboardImage::from_png(png)?;
    Some(rune::ClipboardOffer::new().image(&image))
}

/// 把 PNG 字节写进临时文件，返回它的路径。
///
/// `label` 进文件名：分享出去后，接收方先看到的是这个文件名。
///
/// # Errors
///
/// 临时目录不可写，或 100 个候选文件名都被占用时返回错误。
#[cfg(target_arch = "wasm32")]
pub fn save(_label: &str, _png: &[u8]) -> Result<PathBuf, String> {
    Err("浏览器里没有临时目录，请用系统截图".to_owned())
}

/// # Errors
///
/// 临时目录不可写，或 100 个候选文件名都被占用时返回错误。
#[cfg(not(target_arch = "wasm32"))]
pub fn save(label: &str, png: &[u8]) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    // 同一毫秒连点两次也不能因为文件名撞车而失败：换一个后缀继续。
    for offset in 0..100 {
        let path = std::env::temp_dir().join(file_name(label, stamp + offset));
        match write_private(&path, png) {
            Ok(()) => return Ok(path),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(format!("写不进 {}：{err}", path.display())),
        }
    }
    Err("临时文件名一直冲突，没能保存截图".to_owned())
}

/// 成功分享后 PNG 要留给系统服务读，不能立刻删；启动时清掉一天前的残留，避免越积越多。
#[cfg(not(target_arch = "wasm32"))]
pub fn sweep_old() {
    sweep_dir(
        &std::env::temp_dir(),
        SystemTime::now(),
        Duration::from_hours(24),
    );
}

/// 只删本应用生成的、足够旧的普通文件：名字形如 `Ander-<label>-<数字>.png`。
/// 其他 `Ander-*.png`（用户的同名文件）与正在读的文件都不受影响。
#[cfg(not(target_arch = "wasm32"))]
fn sweep_dir(dir: &Path, now: SystemTime, max_age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let png = name
            .get(name.len().saturating_sub(4)..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(".png"));
        if !name.starts_with("Ander-") || !png || !has_stamp(&name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let old = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > max_age);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// 文件名最后一段是否是我们生成的时间戳（`Ander-<label>-<digits>.png`）。
#[cfg(not(target_arch = "wasm32"))]
fn has_stamp(name: &str) -> bool {
    let Some(stem) = name.get(..name.len().saturating_sub(4)) else {
        return false;
    };
    stem.rsplit_once('-')
        .is_some_and(|(_, stamp)| !stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit()))
}

/// 截图里有房租和收入：文件只给当前用户读写，同机的其他账号不该看得到。
#[cfg(not(target_arch = "wasm32"))]
fn write_private(path: &std::path::Path, png: &[u8]) -> std::io::Result<()> {
    use std::io::Write;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    // 不只是 Unix：共享临时目录里已存在的符号链接必须让写入失败，不能把内容重定向到别的文件。
    let mut file = options.open(path)?;
    if let Err(err) = file.write_all(png) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(err);
    }
    Ok(())
}

/// 临时文件名：`Ander-<label>-<stamp>.png`；标签里的路径分隔符与冒号换成 `-`，
/// 不让一个页面标题拼出子目录或 macOS 不接受的字符。
#[cfg(not(target_arch = "wasm32"))]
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
    use super::{clipboard_offer, file_name, save, sweep_dir, write_private};
    use std::time::{Duration, SystemTime};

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

    /// 启动清理只动本应用前缀且超过一天的普通文件，最近分享与用户自己的图片不能误删。
    #[test]
    fn sweeping_removes_only_old_shared_files() {
        let dir = std::env::temp_dir().join(format!("ander-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let now = SystemTime::now();
        let old = dir.join("Ander-old-1.png");
        let old_upper = dir.join("Ander-old-2.PNG");
        let recent = dir.join("Ander-recent-2.png");
        let other = dir.join("photo.png");
        let user = dir.join("Ander-photo.png");
        for path in [&old, &old_upper, &recent, &other, &user] {
            std::fs::write(path, b"png").unwrap();
        }
        for path in [&old, &old_upper] {
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(now - Duration::from_hours(25)))
                .unwrap();
        }

        sweep_dir(&dir, now, Duration::from_hours(24));

        assert!(!old.exists(), "一天前的分享文件要清掉");
        assert!(!old_upper.exists(), "扩展名大小写不敏感，.PNG 也要清掉");
        assert!(recent.exists(), "刚分享的文件还要留给系统服务");
        assert!(other.exists(), "不是本应用生成的文件不能动");
        assert!(user.exists(), "同前缀但没有时间戳的用户文件不能动");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 共享临时目录里如果有人先把目标名做成符号链接，`create_new` 必须失败，
    /// 不能顺着链接改写别的文件。
    #[cfg(unix)]
    #[test]
    fn a_preexisting_symlink_is_not_followed() {
        let dir = std::env::temp_dir().join(format!("ander-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("target.txt");
        let link = dir.join("Ander-page-1.png");
        std::fs::write(&target, b"keep").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let err = write_private(&link, b"png").expect_err("symlink target must not be opened");
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(dir);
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
