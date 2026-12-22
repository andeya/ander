//! `inspect`: point `rune inspect` at a recorded dev session (or an explicit endpoint).

use std::path::Path;

use crate::prelude::*;

const SUBCOMMANDS: &str = "hello, windows, tree, tree-diff, a11y-audit, action, input, snap, \
     capture-save, wait, clock, call, mcp";

pub(crate) fn inspect(root: &Path, args: &[String]) -> Result<(), String> {
    let endpoint = required_value(args, "--socket")?.map(str::to_owned);
    let key = required_value(args, "--session")?.map(str::to_owned);
    // Everything that is not one of our own options belongs to `rune inspect`.
    let mut tail = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--socket" || arg == "--session" {
            i += 2;
            continue;
        }
        if arg.starts_with("--socket=") || arg.starts_with("--session=") {
            i += 1;
            continue;
        }
        tail.push(arg.clone());
        i += 1;
    }

    if let Some(value) = endpoint.as_deref()
        && value.is_empty()
    {
        return Err("--socket needs a path or tcp://127.0.0.1:PORT".to_string());
    }
    let endpoint = if let Some(value) = endpoint {
        value
    } else {
        let (session_key, session) = read_session(root, key.as_deref())?;
        let current = current_rev(root);
        if !session.rev.is_empty() && !current.is_empty() && session.rev != current {
            eprintln!(
                "!! session {session_key} was built at Rune rev {}, this project pins {current}; \
                 JSON-RPC may differ",
                short_rev(&session.rev, 12)
            );
        }
        session.endpoint
    };

    if tail.is_empty() {
        return Err(format!(
            "inspect needs a subcommand ({SUBCOMMANDS}); example: cargo rune-pkg inspect hello"
        ));
    }
    let mut cmd = vec!["inspect".to_string(), "--socket".to_string(), endpoint];
    cmd.extend(tail);
    rune(root, &cmd, &[])
}
