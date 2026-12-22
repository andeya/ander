//! Dev session records: where `inspect` finds a running app's endpoint.
//!
//! Line-based `key=value` files under `target/dev/sessions/` with a `schema=1` line.
//! Unknown keys are ignored so the record can grow without breaking older readers; the
//! file is diagnostic state, never an input to a build.

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The one message every command gives when there is nothing to inspect.
pub(crate) const NO_SESSION: &str = "no dev session recorded: start one with \
     `cargo rune-pkg dev --inspect` (or `ios run`/`android run` with --inspect), or pass \
     --socket <path>";

#[derive(Debug)]
pub(crate) struct Session {
    /// `host`, `ios`, or `android`.
    pub(crate) target: String,
    pub(crate) endpoint: String,
    /// Simulator udid or adb serial; empty on the host.
    pub(crate) device: String,
    pub(crate) app: String,
    pub(crate) bundle_id: String,
    /// Rune rev the session was built against; empty when the project is unpinned.
    pub(crate) rev: String,
    pub(crate) pid: u32,
}

impl Session {
    pub(crate) fn new(target: &str, endpoint: &str) -> Self {
        Self {
            target: target.to_string(),
            endpoint: endpoint.to_string(),
            device: String::new(),
            app: String::new(),
            bundle_id: String::new(),
            rev: String::new(),
            pid: 0,
        }
    }
}

/// Session keys double as file names: anything outside `[A-Za-z0-9._-]` becomes `-`.
pub(crate) fn session_key_sanitized(raw: &str) -> String {
    raw.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

pub(crate) fn sessions_dir(root: &Path) -> std::path::PathBuf {
    root.join("target/dev/sessions")
}

pub(crate) fn parse_session(text: &str) -> Result<Session, String> {
    let mut schema: Option<String> = None;
    let mut session = Session::new("", "");
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "schema" => schema = Some(value.to_string()),
            "target" => session.target = value.to_string(),
            "device" => session.device = value.to_string(),
            "endpoint" => session.endpoint = value.to_string(),
            "app" => session.app = value.to_string(),
            "bundle_id" => session.bundle_id = value.to_string(),
            "rev" => session.rev = value.to_string(),
            "pid" => session.pid = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    match schema.as_deref() {
        Some("1") => {}
        Some(other) => {
            return Err(format!(
                "dev session schema {other} is not supported (this rune-pkg writes schema 1)"
            ));
        }
        None => return Err("dev session has no schema line".to_string()),
    }
    if session.endpoint.is_empty() {
        return Err("dev session has no endpoint".to_string());
    }
    Ok(session)
}

pub(crate) fn write_session(root: &Path, key: &str, session: &Session) -> Result<(), String> {
    let dir = sessions_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let key = session_key_sanitized(key);
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let text = format!(
        "schema=1\ntarget={}\ndevice={}\nendpoint={}\napp={}\nbundle_id={}\nrev={}\npid={}\nstarted={started}\n",
        session.target,
        session.device,
        session.endpoint,
        session.app,
        session.bundle_id,
        session.rev,
        session.pid
    );
    fs::write(dir.join(format!("{key}.env")), text).map_err(|e| e.to_string())?;
    let latest = root.join("target/dev/latest");
    fs::write(&latest, format!("{key}\n")).map_err(|e| format!("{}: {e}", latest.display()))
}

/// Recorded session keys, sorted; used to explain an unknown `--session`.
pub(crate) fn session_keys(root: &Path) -> Vec<String> {
    let mut keys: Vec<String> = fs::read_dir(sessions_dir(root))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    name.strip_suffix(".env").map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default();
    keys.sort();
    keys
}

/// Resolve `key` (or the latest session) and read it. Errors name the alternatives.
pub(crate) fn read_session(root: &Path, key: Option<&str>) -> Result<(String, Session), String> {
    let key = if let Some(raw) = key {
        session_key_sanitized(raw)
    } else {
        let latest = root.join("target/dev/latest");
        let text = fs::read_to_string(&latest).map_err(|_| NO_SESSION.to_string())?;
        let key = text.trim();
        if key.is_empty() {
            return Err(NO_SESSION.to_string());
        }
        key.to_string()
    };
    let path = sessions_dir(root).join(format!("{key}.env"));
    let Ok(text) = fs::read_to_string(&path) else {
        let keys = session_keys(root);
        let recorded = if keys.is_empty() {
            "none recorded yet".to_string()
        } else {
            keys.join(", ")
        };
        return Err(format!(
            "no dev session `{key}` ({recorded}); run `cargo rune-pkg inspect --session <key>` \
             with one of them, or pass --socket <path>"
        ));
    };
    Ok((key, parse_session(&text)?))
}
