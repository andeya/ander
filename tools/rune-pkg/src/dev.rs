//! `dev`: wrap `rune dev` for the host and, with `--inspect`, expose one endpoint for
//! the whole dev session.

use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

pub(crate) fn dev_dir(root: &Path) -> PathBuf {
    root.join("target/dev")
}

/// The host inspect endpoint. A unix socket is per-project and leaves TCP alone; Windows
/// uses a named pipe because unix sockets there are not addressable by Rune.
pub(crate) fn host_endpoint(root: &Path, cfg: &Config) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\{}-dev-inspect", cfg.package))
    } else {
        dev_dir(root).join("inspect.sock")
    }
}

pub(crate) fn tcp_endpoint(port: u16) -> String {
    format!("tcp://127.0.0.1:{port}")
}

/// Bind and drop: the port must be ours to hand to the app, but rune-pkg must not keep
/// it (the inspector binds it later).
pub(crate) fn ensure_port_free(port: u16) -> Result<(), String> {
    std::net::TcpListener::bind(("127.0.0.1", port))
        .map(drop)
        .map_err(|e| format!("port {port} is already in use (another dev session?): {e}"))
}

/// A unix socket path is limited to ~104 bytes; a project nested deep enough to exceed
/// it would fail inside the app with an opaque bind error.
pub(crate) fn unix_socket_fits(path: &Path) -> Result<(), String> {
    if cfg!(windows) {
        return Ok(());
    }
    let len = path.to_string_lossy().len();
    if len > 100 {
        return Err(format!(
            "inspect socket path is {len} bytes, over the 100-byte unix-socket limit: {} \
             (move the project to a shorter path)",
            path.display()
        ));
    }
    Ok(())
}

/// The Rune rev the project pins; empty for an unpinned dependency.
pub(crate) fn current_rev(root: &Path) -> String {
    fs::read_to_string(root.join("Cargo.toml"))
        .ok()
        .and_then(|text| rev_in(&text))
        .unwrap_or_default()
}

pub(crate) fn dev(root: &Path, args: &[String]) -> Result<(), String> {
    let mut inspect = false;
    let mut dry_run = false;
    let mut forwarded = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--inspect" => inspect = true,
            "--dry-run" => dry_run = true,
            "--release" | "--debug" => {
                return Err(
                    "rune dev builds the debug profile; use --mode/--patch instead".to_string(),
                );
            }
            "--inspect-port" => {
                return Err(
                    "--inspect-port applies to ios/android; the host inspect endpoint \
                     is a unix socket or named pipe"
                        .into(),
                );
            }
            other if other.starts_with("--inspect-port=") => {
                return Err(
                    "--inspect-port applies to ios/android; the host inspect endpoint \
                     is a unix socket or named pipe"
                        .into(),
                );
            }
            other => forwarded.push(other.to_string()),
        }
    }
    // dx owns the hot-patch child, so an endpoint in this process would never be opened.
    if inspect {
        for (at, arg) in forwarded.iter().enumerate() {
            let hot = arg == "--mode=hot"
                || (arg == "--mode" && forwarded.get(at + 1).map(String::as_str) == Some("hot"));
            if hot {
                return Err(
                    "--inspect needs --mode auto|restart|cdylib; dx owns the hot-mode child".into(),
                );
            }
        }
    }

    let cfg = load_config(root)?;
    let mut envs: Vec<(&str, String)> = Vec::new();
    if inspect {
        let endpoint = host_endpoint(root, &cfg);
        unix_socket_fits(&endpoint)?;
        let endpoint_text = endpoint.to_string_lossy().into_owned();
        let mut session = Session::new("host", &endpoint_text);
        session.bundle_id.clone_from(&cfg.bundle_id);
        session.rev = current_rev(root);
        if !dry_run {
            fs::create_dir_all(dev_dir(root))
                .map_err(|e| format!("{}: {e}", dev_dir(root).display()))?;
            write_session(root, "host", &session)?;
        }
        envs.push(("RUNE_INSPECT_SOCKET", endpoint_text.clone()));
        println!("inspect endpoint: {endpoint_text}");
        println!("query: cargo rune-pkg inspect hello");
    }

    let mut cmd = vec!["dev".to_string()];
    cmd.extend(forwarded);
    if dry_run {
        let env = envs
            .first()
            .map(|(key, value)| format!("{key}={value} "))
            .unwrap_or_default();
        println!("+ {env}{}", shown("rune", &cmd));
        return Ok(());
    }
    rune(root, &cmd, &envs)
}
