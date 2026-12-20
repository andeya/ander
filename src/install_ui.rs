//! Windows 双击 `setup.exe` 时的安装向导。
//!
//! 只在「exe 带 `RNWINSETUP_V1` payload 且命令行没有任何参数」时接管——脚本、更新器调用的
//! `--install-windows` / `--uninstall` 仍走 `rune-update` 的静默实现。
//!
//! 界面走 comctl32 的原生 TaskDialog（`winsafe` 的安全封装，没有本仓库手写的 FFI）：
//! 勾选框（创建桌面快捷方式，默认勾选）→ 安装期间的不确定进度条 → 完成/失败对话框。
//! 真正的安装动作仍由本 exe 的子进程 `--install-windows --no-launch` 完成，快捷方式、
//! 注册表与 `install.json` 都留在上游实现里。
//!
//! TaskDialog 需要 comctl32 v6，由 `packaging/windows/ander.manifest` 激活；没有清单时
//! `TaskDialogIndirect` 的导入在进程加载阶段就会失败（0xC0000139），所以清单和资源段
//! 一起由 `build.rs` 编进 exe。
//!
//! 不安全代码只出现在本模块与 `lib.rs` 的 iOS C 入口：TaskDialog 消息常量与窗口消息
//! 投递必须直接调用 Win32；每处都限定在同一次回调内，并保留安全注释。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

use rune_update::win_install::{self, ProductSpec};
use winsafe::co::{self, TDCBF, TDF};
use winsafe::{HWND, TASKDIALOGCONFIG, TaskDialogIndirect, Tdn};

const BTN_INSTALL: u16 = 101;
const BTN_CANCEL: u16 = 102;
const BTN_LAUNCH: u16 = 201;
const BTN_FINISH: u16 = 202;

/// `TDM_CLICK_BUTTON`（commctrl.h：`WM_USER + 102`）：模拟点击按钮，用来关掉进度对话框。
const TDM_CLICK_BUTTON: u32 = 0x0400 + 102;
/// `TDM_SET_PROGRESS_BAR_MARQUEE`（commctrl.h：`WM_USER + 7`）：个别 comctl32 版本不会
/// 因为 `TDF_SHOW_MARQUEE_PROGRESS_BAR` 自动开跑，创建后显式启动一次。
const TDM_SET_PROGRESS_BAR_MARQUEE: u32 = 0x0400 + 7;

/// 双击安装器（带 payload、无参数）时接管整个安装流程并退出进程；其他启动方式直接返回。
pub fn run_double_click_wizard() {
    if std::env::args_os().len() > 1 {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    // 只有 `rune bundle --format win-setup` 产的 setup.exe 带 payload；正常启动时这里为空。
    match win_install::read_overlay_from_path(&exe) {
        Ok(Some(_)) => {}
        _ => return,
    }
    std::process::exit(wizard(&exe, &product()));
}

fn product() -> ProductSpec {
    ProductSpec::new(
        "Ander",
        "dev.ander.app",
        "ander.exe",
        env!("CARGO_PKG_VERSION"),
    )
}

fn wizard(exe: &Path, spec: &ProductSpec) -> i32 {
    let Some(root) = install_root(spec) else {
        dialog_error(
            "无法安装 Ander",
            "找不到 %LOCALAPPDATA%\\Programs，安装程序无法确定安装位置。",
        );
        return 1;
    };
    let Some(create_shortcut) = confirm(&root) else {
        return 0;
    };
    match install(exe, &root, create_shortcut) {
        Ok(()) => finish(&root, spec, create_shortcut),
        Err(why) => {
            dialog_error("安装失败", &why);
            1
        }
    }
}

/// 新安装的默认位置（`%LOCALAPPDATA%\Programs\Ander`）。
fn install_root(spec: &ProductSpec) -> Option<PathBuf> {
    win_install::default_root(spec)
}

/// 确认对话框：勾选框默认勾选；返回 `None` 表示用户取消。
fn confirm(root: &Path) -> Option<bool> {
    let instruction = format!("安装 Ander {}", env!("CARGO_PKG_VERSION"));
    let content = format!(
        "安装位置：\n{}\n\n安装完成后可在「设置 → 应用」中卸载。",
        root.display()
    );
    let buttons = [(BTN_INSTALL, "安装"), (BTN_CANCEL, "取消")];
    let config = TASKDIALOGCONFIG {
        flags: TDF::VERIFICATION_FLAG_CHECKED | TDF::ALLOW_DIALOG_CANCELLATION,
        window_title: Some("Ander 安装程序"),
        main_instruction: Some(&instruction),
        content: Some(&content),
        buttons: &buttons,
        default_button_id: BTN_INSTALL,
        verification_text: Some("创建桌面快捷方式"),
        main_icon: winsafe::IconIdTd::Td(co::TD_ICON::INFORMATION),
        ..Default::default()
    };
    match TaskDialogIndirect(&config) {
        Ok((clicked, _, checked)) if clicked.raw() == BTN_INSTALL => Some(checked),
        Ok(_) => None,
        // 界面起不来时不打断安装：按「创建桌面快捷方式」静默安装，和旧行为一致。
        Err(_) => Some(true),
    }
}

/// 以子进程跑上游安装器，安装期间显示 marquee 进度条；失败时返回要展示的原因。
#[expect(
    unsafe_code,
    reason = "TaskDialog messages are Win32 FFI, confined to this callback"
)]
fn install(exe: &Path, root: &Path, create_shortcut: bool) -> Result<(), String> {
    let done = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let child_exe = exe.to_owned();
    {
        let done = Arc::clone(&done);
        thread::spawn(move || {
            let mut command = Command::new(&child_exe);
            command
                .arg("--install-windows")
                .arg("--no-launch")
                .stdin(Stdio::null());
            if create_shortcut {
                command.arg("--desktop-shortcut");
            }
            let result = command.output();
            let _ = tx.send(result);
            done.store(true, Ordering::SeqCst);
        });
    }

    let instruction = "正在安装…";
    let content = format!("正在安装到：\n{}", root.display());
    let finished = Arc::clone(&done);
    let _ = TaskDialogIndirect(&TASKDIALOGCONFIG {
        flags: TDF::SHOW_MARQUEE_PROGRESS_BAR | TDF::CALLBACK_TIMER,
        window_title: Some("Ander 安装程序"),
        main_instruction: Some(instruction),
        content: Some(&content),
        common_buttons: TDCBF::CANCEL,
        callback: Some(Box::new(move |hwnd: &HWND, note: Tdn| {
            match note {
                Tdn::Created => {
                    let marquee = winsafe::msg::Wm {
                        // SAFETY: TDM_SET_PROGRESS_BAR_MARQUEE 是 commctrl.h 的固定常量；from_raw 只包装它，
                        // 不读取或释放任何资源。
                        msg_id: unsafe { co::WM::from_raw(TDM_SET_PROGRESS_BAR_MARQUEE) },
                        wparam: 1,
                        lparam: 30,
                    };
                    // SAFETY: hwnd 由 winsafe 在仍在栈上的 TaskDialog 回调中给出；消息与参数均来自
                    // 上面的常量，SendMessage 不跨越该回调的生命周期。
                    let _ = unsafe { hwnd.SendMessage(marquee) };
                }
                // 装完就点一下「取消」把对话框关掉；TDN_BUTTON_CLICKED 里再放行。
                // 用 PostMessage 而不是 SendMessage：不在回调里同步重入对话框窗口过程。
                Tdn::Timer(_) if finished.load(Ordering::SeqCst) => {
                    let click = winsafe::msg::Wm {
                        // SAFETY: TDM_CLICK_BUTTON 是 commctrl.h 的固定常量；包装不涉及资源所有权。
                        msg_id: unsafe { co::WM::from_raw(TDM_CLICK_BUTTON) },
                        wparam: co::DLGID::CANCEL.raw() as usize,
                        lparam: 0,
                    };
                    // SAFETY: hwnd 在该 task dialog 消息循环内有效；PostMessage 只入队，不同步重入。
                    let _ = unsafe { hwnd.PostMessage(click) };
                }
                // 文件已经换到一半，取消不了：吞掉点击，等子进程退出后由定时器关闭。
                Tdn::ButtonClicked(_) if !finished.load(Ordering::SeqCst) => {
                    return co::HRESULT::S_FALSE;
                }
                _ => {}
            }
            co::HRESULT::S_OK
        })),
        ..Default::default()
    });

    let output = rx
        .recv()
        .map_err(|_| "安装进程没有返回结果".to_string())?
        .map_err(|err| format!("无法启动安装进程：{err}"))?;
    if output.status.success() {
        return Ok(());
    }
    let mut why = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if why.is_empty() {
        why = format!(
            "安装进程退出码 {}",
            output.status.code().unwrap_or_default()
        );
    }
    Err(why.chars().take(2000).collect())
}

/// 完成对话框；「启动 Ander」是默认按钮，但不自动启动。
fn finish(root: &Path, spec: &ProductSpec, create_shortcut: bool) -> i32 {
    let instruction = "Ander 已安装";
    let content = format!(
        "安装位置：\n{}\n\n桌面快捷方式：{}",
        root.display(),
        if create_shortcut {
            "已创建"
        } else {
            "未创建"
        }
    );
    let buttons = [(BTN_LAUNCH, "启动 Ander"), (BTN_FINISH, "完成")];
    let config = TASKDIALOGCONFIG {
        window_title: Some("Ander 安装程序"),
        main_instruction: Some(instruction),
        content: Some(&content),
        buttons: &buttons,
        default_button_id: BTN_LAUNCH,
        main_icon: winsafe::IconIdTd::Td(co::TD_ICON::INFORMATION),
        ..Default::default()
    };
    let clicked = match TaskDialogIndirect(&config) {
        Ok((clicked, _, _)) => clicked,
        Err(_) => return 0,
    };
    if clicked.raw() != BTN_LAUNCH {
        return 0;
    }
    let app = root.join(&spec.exe);
    match Command::new(&app).current_dir(root).spawn() {
        Ok(_) => 0,
        Err(err) => {
            dialog_error("无法启动 Ander", &format!("{}\n\n{err}", app.display()));
            1
        }
    }
}

fn dialog_error(title: &str, message: &str) {
    let _ = TaskDialogIndirect(&TASKDIALOGCONFIG {
        flags: TDF::ALLOW_DIALOG_CANCELLATION,
        window_title: Some("Ander 安装程序"),
        main_instruction: Some(title),
        content: Some(message),
        common_buttons: TDCBF::OK,
        main_icon: winsafe::IconIdTd::Td(co::TD_ICON::ERROR),
        ..Default::default()
    });
}
