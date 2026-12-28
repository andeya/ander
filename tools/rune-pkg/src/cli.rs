//! Command-line parsing: profile, flag values, target triples, and shell quoting.

use std::path::Path;

/// Packaging commands default to release: the artifacts are the deliverable. `--debug`
/// is an explicit choice, so passing both is a contradiction.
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

#[must_use]
pub(crate) fn has_exact_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|arg| arg == flag)
}

/// A flag is present in either `--flag value` or `--flag=value` form.
#[must_use]
pub(crate) fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|arg| {
        arg == flag
            || arg
                .strip_prefix(flag)
                .is_some_and(|rest| rest.starts_with('='))
    })
}

pub(crate) fn profile_of(args: &[String]) -> Result<Profile, String> {
    profile_or(args, Profile::Release)
}

/// Packaging commands default to release (the artifacts are the deliverable); run
/// commands default to debug (a debugger wants symbols). An explicit flag always wins,
/// and asking for both is a contradiction rather than a silent preference.
pub(crate) fn profile_or(args: &[String], default: Profile) -> Result<Profile, String> {
    let release = has_exact_flag(args, "--release");
    let debug = has_exact_flag(args, "--debug");
    match (release, debug) {
        (true, true) => Err("--release and --debug are mutually exclusive".into()),
        (false, false) => Ok(default),
        (true, false) => Ok(Profile::Release),
        (false, true) => Ok(Profile::Debug),
    }
}

/// One rejection template for every command: name the command, the argument, and the
/// help page that documents it.
pub(crate) fn unknown_arg(command: &str, arg: &str) -> String {
    format!("`{command}`: unknown argument `{arg}`; run `cargo rune-pkg {command} --help`")
}

/// Drop `--release`/`--debug`: rune-pkg decides how to pass the profile downstream.
pub(crate) fn without_profile(args: &[String]) -> Vec<String> {
    args.iter()
        .filter(|a| a.as_str() != "--release" && a.as_str() != "--debug")
        .cloned()
        .collect()
}

/// The value of `--flag value` or `--flag=value`; report an error when the flag
/// has no value, rather than letting downstream treat the next argument as its value.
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
            Some(value) if value.starts_with("--") => Err(format!(
                "{flag} requires a value, found another flag `{value}`"
            )),
            Some(value) => Ok(Some(value.as_str())),
            None => Err(format!("{flag} requires a value")),
        },
        None => Ok(None),
    }
}

/// The command line in logs must be copy-pasteable: quote arguments with spaces or
/// quotes, and leave plain identifiers untouched.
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

/// `program args…` as one plan/log line. Every dry-run line and every executed command
/// goes through here, so a path with spaces reads the same in both.
#[must_use]
pub(crate) fn shown(program: &str, args: &[String]) -> String {
    let mut out = quote(program);
    for arg in args {
        out.push(' ');
        out.push_str(&quote(arg));
    }
    out
}

/// `argv[0] args…` for plan vectors that already carry their program (headless scenes).
#[must_use]
pub(crate) fn shown_argv(cmd: &[String]) -> String {
    match cmd.split_first() {
        Some((program, rest)) => shown(program, rest),
        None => String::new(),
    }
}

/// The first `max` characters of a rev. A byte slice like `&rev[..12]` panics when the
/// cut lands inside a multi-byte character, and `rev` comes from `Cargo.toml` or a
/// session file, both user-editable.
pub(crate) fn short_rev(rev: &str, max: usize) -> &str {
    match rev.char_indices().nth(max) {
        Some((at, _)) => &rev[..at],
        None => rev,
    }
}

/// Extract the tool's own global flags; return the remaining argv and an explicit
/// `--manifest-path`.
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
            if value.is_empty() {
                return Err("--manifest-path requires a value".into());
            }
            Some(value.to_string())
        } else if arg == "--manifest-path" {
            i += 1;
            let Some(value) = args.get(i) else {
                return Err("--manifest-path requires a value".into());
            };
            if value.starts_with("--") {
                return Err(format!(
                    "--manifest-path requires a value, found another flag `{value}`"
                ));
            }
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

/// Split `-F/--features` and `--no-default-features` from the arguments each
/// platform command validates itself. Cargo accepts repetitions and comma lists,
/// so every spelling is forwarded verbatim and in order.
pub(crate) fn split_features(args: &[String]) -> Result<(Vec<String>, Vec<String>), String> {
    let mut rest = Vec::new();
    let mut features = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "-F" || arg == "--features" {
            let Some(value) = args.get(i + 1) else {
                return Err(format!("{arg} requires a value"));
            };
            if value.starts_with("--") {
                return Err(format!(
                    "{arg} requires a value, found another flag `{value}`"
                ));
            }
            features.push(arg.clone());
            features.push(value.clone());
            i += 2;
            continue;
        }
        if arg.starts_with("--features=") || arg == "--no-default-features" {
            features.push(arg.clone());
        } else {
            rest.push(arg.clone());
        }
        i += 1;
    }
    Ok((rest, features))
}
