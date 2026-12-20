//! 命令行解析：profile、flag 取值、目标三连与 shell 引号。

use std::path::Path;

/// 打包命令默认 release：产物就是交付物。`--debug` 是显式选择，两个都给就是矛盾。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Profile {
    Release,
    Debug,
}

impl Profile {
    pub(crate) fn dir(self) -> &'static str {
        match self {
            Profile::Release => "release",
            Profile::Debug => "debug",
        }
    }
}

pub(crate) fn profile_of(args: &[String]) -> Result<Profile, String> {
    let release = args.iter().any(|a| a == "--release");
    let debug = args.iter().any(|a| a == "--debug");
    match (release, debug) {
        (true, true) => Err("--release 与 --debug 只能选一个".into()),
        (false, true) => Ok(Profile::Debug),
        _ => Ok(Profile::Release),
    }
}

/// 去掉 `--release`/`--debug`：profile 由 rune-pkg 决定怎么传给下游。
pub(crate) fn without_profile(args: &[String]) -> Vec<String> {
    args.iter()
        .filter(|a| a.as_str() != "--release" && a.as_str() != "--debug")
        .cloned()
        .collect()
}

/// `--flag value` 或 `--flag=value` 的值；只给了 flag 没有值时直接报错，
/// 别让下游把后一条参数当成它的值。
pub(crate) fn required_value<'a>(
    args: &'a [String],
    flag: &str,
) -> Result<Option<&'a str>, String> {
    let inline = args.iter().find_map(|arg| {
        arg.strip_prefix(flag)
            .and_then(|rest| rest.strip_prefix('='))
    });
    if let Some(value) = inline {
        return Ok(Some(value));
    }
    match args.iter().position(|a| a == flag) {
        Some(i) => match args.get(i + 1) {
            Some(value) => Ok(Some(value.as_str())),
            None => Err(format!("{flag} 需要一个值")),
        },
        None => Ok(None),
    }
}

/// 日志里的命令行要能直接复制重跑：带空格/引号的参数加引号，纯标识符保持原样。
pub(crate) fn quote(arg: &str) -> String {
    if !arg.is_empty() && arg.chars().all(is_plain_arg_char) {
        arg.to_string()
    } else {
        format!("{arg:?}")
    }
}

pub(crate) fn is_plain_arg_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '=' | ':' | ',' | '@' | '+')
}

/// 提取工具自己的全局参数；返回剩余 argv 与显式 `--manifest-path`。
pub(crate) fn extract_global_args(
    args: &[String],
    cwd: &Path,
) -> Result<(Vec<String>, Option<std::path::PathBuf>), String> {
    let mut rest = Vec::new();
    let mut manifest = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let value = if let Some(value) = arg.strip_prefix("--manifest-path=") {
            Some(value.to_string())
        } else if arg == "--manifest-path" {
            i += 1;
            let Some(value) = args.get(i) else {
                return Err("--manifest-path 需要一个值".into());
            };
            Some(value.clone())
        } else {
            None
        };
        match value {
            Some(raw) => manifest = Some(normalize_path(&cwd.join(raw))),
            None => rest.push(arg.clone()),
        }
        i += 1;
    }
    Ok((rest, manifest))
}

fn normalize_path(path: &Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
