//! `ios run`: build a simulator `.app` and launch it with `simctl`, or forward to
//! `rune ios run` when the pinned CLI provides it.
//!
//! The local path mirrors upstream `scripts/ios-app`: the plist must carry
//! `UISceneDelegateClassName = RuneIosSceneDelegate`, because Rune's host calls
//! `UIApplicationMain` and attaches its delegate only through that key. The xcodebuild
//! packaging template does not write it, so assembling from the template yields a blank
//! window.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::prelude::*;

const PRIVACY_XCPRIVACY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>NSPrivacyTracking</key>
    <false/>
    <key>NSPrivacyTrackingDomains</key>
    <array/>
    <key>NSPrivacyCollectedDataTypes</key>
    <array/>
    <key>NSPrivacyAccessedAPITypes</key>
    <array/>
</dict>
</plist>
"#;

/// A simulator build for the host arch: the simulator runs natively on the host CPU.
pub(crate) fn sim_target(host_arch: &str) -> Result<&'static str, String> {
    match host_arch {
        "x86_64" => Ok("x86_64-apple-ios-sim"),
        "aarch64" => Ok("aarch64-apple-ios-sim"),
        other => Err(format!(
            "no iOS simulator Rust target for host arch `{other}` (need x86_64 or aarch64)"
        )),
    }
}

/// The simulator target the installed toolchain actually has. rustc 1.100 dropped
/// `x86_64-apple-ios-sim`; `x86_64-apple-ios` is the same Intel simulator platform and
/// still builds against the simulator SDK, so Intel hosts fall back to it instead of
/// failing on a triple that only older toolchains ship.
pub(crate) fn simulator_target(
    host_arch: &str,
    toolchain: &[String],
) -> Result<&'static str, String> {
    let target = sim_target(host_arch)?;
    if toolchain.iter().any(|known| known == target) {
        return Ok(target);
    }
    if target == "x86_64-apple-ios-sim" && toolchain.iter().any(|known| known == "x86_64-apple-ios")
    {
        return Ok("x86_64-apple-ios");
    }
    Err(format!(
        "the installed toolchain has no {target}; run `rustup target add {target}`"
    ))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SimDevice {
    pub(crate) name: String,
    pub(crate) udid: String,
    pub(crate) booted: bool,
}

/// `simctl list devices` output: `    iPhone 14 (UDID) (Booted)`. Device lines are
/// indented, headers and `--` placeholders are skipped.
pub(crate) fn parse_simctl_devices(text: &str) -> Vec<SimDevice> {
    let mut devices = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("--") || line.starts_with("==") {
            continue;
        }
        let Some(open) = line.find('(') else {
            continue;
        };
        let name = line[..open].trim();
        if name.is_empty() {
            continue;
        }
        let groups = parenthesized(line);
        let Some(udid) = groups.first() else {
            continue;
        };
        if !udid.contains('-') {
            // `Unavailable: ...` and similar notes are not device rows.
            continue;
        }
        let booted = groups.get(1).is_some_and(|state| *state == "Booted");
        devices.push(SimDevice {
            name: name.to_string(),
            udid: udid.to_string(),
            booted,
        });
    }
    devices
}

fn parenthesized(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        out.push(rest[open + 1..open + close].trim());
        rest = &rest[open + close + 1..];
    }
    out
}

/// `""` → the booted simulator, else the first iPhone; `"booted"` → the booted one;
/// otherwise an exact name or a udid prefix.
pub(crate) fn select_sim(devices: &[SimDevice], want: &str) -> Result<SimDevice, String> {
    let want = want.trim();
    if want.is_empty() || want == "booted" {
        if let Some(device) = devices.iter().find(|device| device.booted).cloned() {
            return Ok(device);
        }
        if want == "booted" {
            return Err(
                "no simulator is booted: boot one in Xcode or pass --device <name>".to_string(),
            );
        }
        if let Some(device) = devices
            .iter()
            .find(|device| device.name.starts_with("iPhone"))
            .cloned()
        {
            return Ok(device);
        }
        return Err("no iOS simulator found: install one in Xcode → Settings → Platforms".into());
    }
    if let Some(device) = devices.iter().find(|device| device.name == want).cloned() {
        return Ok(device);
    }
    let matches: Vec<&SimDevice> = devices
        .iter()
        .filter(|device| device.udid.starts_with(want))
        .collect();
    match matches.len() {
        1 => Ok((*matches[0]).clone()),
        n if n > 1 => Err(format!(
            "`{want}` matches {n} simulators; pass a longer udid"
        )),
        _ => {
            let names: Vec<&str> = devices.iter().map(|device| device.name.as_str()).collect();
            Err(format!(
                "no simulator matches `{want}` (available: {}); physical devices need Xcode \
                 signing — use `cargo rune-pkg ios` for a device build",
                names.join(", ")
            ))
        }
    }
}

fn dev_bundle_id(cfg: &Config) -> String {
    if !cfg.bundle_id.is_empty() {
        return cfg.bundle_id.clone();
    }
    let base: String = cfg
        .package
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let base = base.trim_matches('-');
    format!("dev.rune.{}", if base.is_empty() { "app" } else { base })
}

/// The plist Rune's iOS host needs. `icons` adds the `CFBundleIcons` keys only when the
/// icon files were actually written.
pub(crate) fn info_plist(
    cfg: &Config,
    version: &str,
    code: u32,
    arm64: bool,
    icons: bool,
) -> String {
    let name = xml_escape(&cfg.name);
    let exec = xml_escape(&cfg.bin);
    let id = xml_escape(&dev_bundle_id(cfg));
    let version = xml_escape(version);
    let min = xml_escape(&cfg.ios.min);
    let capabilities = if arm64 {
        "        <string>arm64</string>\n        <string>metal</string>\n"
    } else {
        "        <string>metal</string>\n"
    };
    let icon_keys = if icons {
        r"    <key>CFBundleIcons</key>
    <dict>
        <key>CFBundlePrimaryIcon</key>
        <dict>
            <key>CFBundleIconFiles</key>
            <array>
                <string>AppIcon60x60</string>
            </array>
        </dict>
    </dict>
    <key>CFBundleIcons~ipad</key>
    <dict>
        <key>CFBundlePrimaryIcon</key>
        <dict>
            <key>CFBundleIconFiles</key>
            <array>
                <string>AppIcon60x60</string>
                <string>AppIcon76x76</string>
                <string>AppIcon83.5x83.5</string>
            </array>
        </dict>
    </dict>
"
    } else {
        ""
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>{name}</string>
    <key>CFBundleExecutable</key>
    <string>{exec}</string>
    <key>CFBundleIdentifier</key>
    <string>{id}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>{name}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{version}</string>
    <key>CFBundleVersion</key>
    <string>{code}</string>
    <key>LSRequiresIPhoneOS</key>
    <true/>
    <key>MinimumOSVersion</key>
    <string>{min}</string>
    <key>CADisableMinimumFrameDurationOnPhone</key>
    <true/>
    <key>UIApplicationSupportsIndirectInputEvents</key>
    <true/>
    <key>UIApplicationSceneManifest</key>
    <dict>
        <key>UIApplicationSupportsMultipleScenes</key>
        <false/>
        <key>UISceneConfigurations</key>
        <dict>
            <key>UIWindowSceneSessionRoleApplication</key>
            <array>
                <dict>
                    <key>UISceneConfigurationName</key>
                    <string>Default Configuration</string>
                    <key>UISceneDelegateClassName</key>
                    <string>RuneIosSceneDelegate</string>
                </dict>
            </array>
        </dict>
    </dict>
    <key>UIDeviceFamily</key>
    <array>
        <integer>1</integer>
        <integer>2</integer>
    </array>
    <key>UILaunchScreen</key>
    <dict/>
    <key>UIRequiredDeviceCapabilities</key>
    <array>
{capabilities}    </array>
    <key>UISupportedInterfaceOrientations</key>
    <array>
        <string>UIInterfaceOrientationPortrait</string>
        <string>UIInterfaceOrientationLandscapeLeft</string>
        <string>UIInterfaceOrientationLandscapeRight</string>
    </array>
    <key>UISupportedInterfaceOrientations~ipad</key>
    <array>
        <string>UIInterfaceOrientationPortrait</string>
        <string>UIInterfaceOrientationPortraitUpsideDown</string>
        <string>UIInterfaceOrientationLandscapeLeft</string>
        <string>UIInterfaceOrientationLandscapeRight</string>
    </array>
{icon_keys}</dict>
</plist>
"#
    )
}

/// Assemble `<Name>.app`: binary, plist, `PkgInfo`, privacy manifest, icons, ad-hoc
/// signature. Wipes a previous bundle so a removed resource cannot linger.
pub(crate) fn assemble_app(
    root: &Path,
    cfg: &Config,
    exec: &Path,
    app: &Path,
    version: &str,
    code: u32,
    arm64: bool,
) -> Result<(), String> {
    if app.is_dir() {
        fs::remove_dir_all(app).map_err(|e| format!("{}: {e}", app.display()))?;
    }
    fs::create_dir_all(app).map_err(|e| format!("{}: {e}", app.display()))?;
    let binary = app.join(&cfg.bin);
    fs::copy(exec, &binary).map_err(|e| format!("{}: {e}", exec.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("{}: {e}", binary.display()))?;
    }

    let source = root.join(&cfg.icons.ios).join("icon-1024.png");
    let icons = source.is_file();
    if icons {
        for (pixels, file) in [
            (120u32, "AppIcon60x60@2x.png"),
            (180, "AppIcon60x60@3x.png"),
            (152, "AppIcon76x76@2x.png"),
            (167, "AppIcon83.5x83.5@2x.png"),
        ] {
            let out = app.join(file);
            run(
                "sips",
                &[
                    "-z",
                    &pixels.to_string(),
                    &pixels.to_string(),
                    &source.to_string_lossy(),
                    "--out",
                    &out.to_string_lossy(),
                ],
                root,
            )?;
        }
    } else {
        eprintln!(
            "!! no {}: the simulator shows a blank icon",
            source.display()
        );
    }

    fs::write(
        app.join("Info.plist"),
        info_plist(cfg, version, code, arm64, icons),
    )
    .map_err(|e| e.to_string())?;
    fs::write(app.join("PkgInfo"), "APPL????").map_err(|e| e.to_string())?;
    fs::write(app.join("PrivacyInfo.xcprivacy"), PRIVACY_XCPRIVACY).map_err(|e| e.to_string())?;
    run(
        "codesign",
        &[
            "--force",
            "--sign",
            "-",
            "--timestamp=none",
            &app.to_string_lossy(),
        ],
        root,
    )?;
    Ok(())
}

fn simulators() -> Result<Vec<SimDevice>, String> {
    let out = Command::new("xcrun")
        .args(["simctl", "list", "devices", "available"])
        .output()
        .map_err(|e| format!("failed to run xcrun simctl: {e}"))?;
    if !out.status.success() {
        return Err("`xcrun simctl list devices available` failed; is Xcode installed?".into());
    }
    Ok(parse_simctl_devices(&String::from_utf8_lossy(&out.stdout)))
}

/// The pid from `simctl launch`'s `dev.demo.app: 12345` line.
pub(crate) fn launch_pid(text: &str) -> Option<u32> {
    text.lines()
        .filter_map(|line| line.rsplit_once(':').map(|(_, pid)| pid))
        .find_map(|pid| pid.trim().parse().ok())
}

/// The session record for this simulator; `pid` is 0 until `simctl launch` reports one.
fn ios_session(
    root: &Path,
    endpoint: &str,
    udid: &str,
    app: &Path,
    bundle_id: &str,
    pid: u32,
) -> Session {
    let mut session = Session::new("ios", endpoint);
    session.device = udid.to_string();
    session.app = app.display().to_string();
    session.bundle_id = bundle_id.to_string();
    session.rev = current_rev(root);
    session.pid = pid;
    session
}

/// `SIMCTL_CHILD_RUNE_INSPECT_SOCKET=… ` in front of a plan line; empty without --inspect.
fn simctl_env(endpoint: Option<&str>) -> String {
    endpoint
        .map(|endpoint| format!("SIMCTL_CHILD_RUNE_INSPECT_SOCKET={endpoint} "))
        .unwrap_or_default()
}

pub(crate) fn ios_run(root: &Path, args: &[String]) -> Result<(), String> {
    // A dry run must not install the CLI just to probe it.
    let dry_run = has_exact_flag(args, "--dry-run");
    // Upstream owns the command when it exists; its flags and behavior win.
    if let Ok(help) = help_text(root, &["ios", "run"], !dry_run) {
        return ios_upstream(root, args, dry_run, &help);
    }

    let cfg = load_config(root)?;
    let profile = profile_or(args, Profile::Debug)?;
    let (args, out_base) = take_out(args)?;
    let (args, features) = split_features(&args)?;
    // --screenshot/--settle are this command's flags, not the app's.
    let (args, capture) = take_capture(&args, "ios run")?;
    let mut want_device: Option<String> = None;
    let mut inspect = false;
    let mut logs = false;
    let mut watch = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if let Some(value) = arg.strip_prefix("--device=") {
            want_device = Some(value.to_string());
        } else if arg == "--device" {
            i += 1;
            want_device = Some(
                args.get(i)
                    .ok_or_else(|| {
                        "--device requires a simulator name, udid, or `booted`".to_string()
                    })?
                    .clone(),
            );
        } else if arg == "--inspect" {
            inspect = true;
        } else if arg == "--logs" {
            logs = true;
        } else if arg == "--watch" {
            watch = true;
        } else if arg == "--dry-run" {
            // Already parsed above, from the same arguments.
        } else if matches!(arg.as_str(), "--release" | "--debug") {
            // Consumed by profile_or above.
        } else {
            return Err(unknown_arg("ios run", arg));
        }
        i += 1;
    }
    if watch && logs {
        return Err(
            "--watch and --logs both need the foreground; run --logs on its own or tail \
             the printed command"
                .into(),
        );
    }
    if !cfg!(target_os = "macos") {
        return Err("ios run needs macOS with Xcode: the simulator is a macOS app".into());
    }
    let target = simulator_target(std::env::consts::ARCH, &rustc_targets()?)?;
    if !installed_rustup_targets()?.iter().any(|t| t == target) {
        return Err(format!(
            "Missing Rust target {target}: run `rustup target add {target}`"
        ));
    }
    if !in_path("xcrun") {
        return Err("ios run needs Xcode command-line tools: `xcrun` not found".into());
    }

    let devices = simulators()?;
    let want = want_device.unwrap_or_else(|| cfg.dev.sim.clone());
    let sim = select_sim(&devices, &want)?;
    let bundle_id = dev_bundle_id(&cfg);
    let out_dir = root
        .join(out_base.as_deref().unwrap_or("target/dev"))
        .join("ios");
    let app = out_dir.join(format!("{}.app", cfg.name));
    let target_dir = root.join("target/ios");
    let exec = target_dir.join(target).join(profile.dir()).join(&cfg.bin);

    let mut build = vec![
        "build".to_string(),
        "--bin".to_string(),
        cfg.bin.clone(),
        "--target".to_string(),
        target.to_string(),
        "--target-dir".to_string(),
        target_dir.to_string_lossy().into_owned(),
    ];
    if profile == Profile::Release {
        build.push("--release".to_string());
    }
    build.extend(features.iter().cloned());
    let sdk_env = format!(
        "CARGO_TARGET_{}_SDKROOT",
        target.replace('-', "_").to_uppercase()
    );
    let mut envs = vec![
        ("IPHONEOS_DEPLOYMENT_TARGET", cfg.ios.min.clone()),
        (sdk_env.as_str(), "iphonesimulator".to_string()),
    ];
    envs.extend(ios_env(root, target, "iphonesimulator"));
    let endpoint = inspect.then(|| tcp_endpoint(cfg.dev.inspect_port));
    if inspect {
        ensure_port_free(cfg.dev.inspect_port)?;
    }
    let version = cargo_version(root)?;
    let code = version_code(&version)?;
    let arm64 = target.starts_with("aarch64");

    if dry_run {
        println!("+ {}", shown("cargo", &build));
        println!(
            "would write: {} (Info.plist, PkgInfo, PrivacyInfo.xcprivacy, icons, codesign -)",
            app.display()
        );
        println!("+ xcrun simctl bootstatus {} -b", sim.udid);
        println!("+ open -a Simulator");
        println!(
            "+ xcrun simctl install {} {}",
            sim.udid,
            quote(&app.to_string_lossy())
        );
        let mut launch = vec![
            "simctl".to_string(),
            "launch".to_string(),
            "--terminate-running-process".to_string(),
        ];
        if logs {
            launch.push("--console-pty".to_string());
        }
        launch.push(sim.udid.clone());
        launch.push(bundle_id.clone());
        println!(
            "+ {}{}",
            simctl_env(endpoint.as_deref()),
            shown("xcrun", &launch)
        );
        if let Some(capture) = &capture {
            crate::capture::ios_screenshot(&sim.udid, &capture.path, root, true)?;
        }
        return Ok(());
    }

    let mut first = true;
    loop {
        if !first {
            let _ = Command::new("xcrun")
                .args(["simctl", "terminate", &sim.udid, &bundle_id])
                .output();
        }
        first = false;
        run("xcrun", &["simctl", "bootstatus", &sim.udid, "-b"], root)?;
        let _ = Command::new("open").args(["-a", "Simulator"]).status();
        run_env("cargo", &build, root, &envs)?;
        if !exec.is_file() {
            return Err(format!("{} was not generated", exec.display()));
        }
        assemble_app(root, &cfg, &exec, &app, &version, code, arm64)?;
        run(
            "xcrun",
            &["simctl", "install", &sim.udid, &app.to_string_lossy()],
            root,
        )?;

        let key = format!("ios-{}", sim.udid);
        // The console stream prints its launch line only when it ends, so that path
        // records the session up front with no pid; capturing stdout records it with one.
        if let Some(endpoint) = endpoint.as_deref()
            && logs
        {
            write_session(
                root,
                &key,
                &ios_session(root, endpoint, &sim.udid, &app, &bundle_id, 0),
            )?;
            println!("inspect endpoint: {endpoint}");
            println!("query: cargo rune-pkg inspect hello");
        }

        let mut launch: Vec<String> = vec![
            "simctl".into(),
            "launch".into(),
            "--terminate-running-process".into(),
        ];
        if logs {
            launch.push("--console-pty".into());
        }
        launch.push(sim.udid.clone());
        launch.push(bundle_id.clone());
        let launch_envs: Vec<(&str, String)> = endpoint
            .as_ref()
            .map(|endpoint| vec![("SIMCTL_CHILD_RUNE_INSPECT_SOCKET", endpoint.clone())])
            .unwrap_or_default();
        if logs {
            // The console stream owns the foreground; spawn it so the screenshot can
            // still grab the rendered app before the stream ends.
            println!("+ {}", shown("xcrun", &launch));
            let mut command = Command::new("xcrun");
            command.args(&launch).current_dir(root).stdin(Stdio::null());
            for (key, value) in &launch_envs {
                command.env(key, value);
            }
            let mut child = command
                .spawn()
                .map_err(|e| format!("failed to run xcrun: {e}"))?;
            if let Some(capture) = &capture {
                settle(capture);
                if let Err(why) =
                    crate::capture::ios_screenshot(&sim.udid, &capture.path, root, false)
                {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(why);
                }
            }
            let status = child
                .wait()
                .map_err(|e| format!("failed to wait for xcrun: {e}"))?;
            if !status.success() {
                return Err(format!("xcrun simctl launch exited with {status}"));
            }
        } else {
            // Capture stdout only to read the pid `simctl launch` prints; the console
            // variant streams Rune's output and has no pid line to parse.
            println!("+ {}", shown("xcrun", &launch));
            let mut command = Command::new("xcrun");
            command.args(&launch).current_dir(root);
            for (key, value) in &launch_envs {
                command.env(key, value);
            }
            let out = command
                .output()
                .map_err(|e| format!("failed to run xcrun: {e}"))?;
            let stdout = String::from_utf8_lossy(&out.stdout);
            print!("{stdout}");
            if !out.status.success() {
                return Err(format!("xcrun simctl launch exited with {}", out.status));
            }
            if let Some(endpoint) = endpoint.as_deref() {
                let pid = launch_pid(&stdout).unwrap_or(0);
                write_session(
                    root,
                    &key,
                    &ios_session(root, endpoint, &sim.udid, &app, &bundle_id, pid),
                )?;
                println!("inspect endpoint: {endpoint}");
                println!("query: cargo rune-pkg inspect hello");
            }
        }
        println!("simulator: {} ({})", sim.name, sim.udid);
        if let Some(capture) = &capture {
            settle(capture);
            crate::capture::ios_screenshot(&sim.udid, &capture.path, root, false)?;
        }
        println!("app: {}", app.display());
        println!("bundle id: {bundle_id}");

        if !watch {
            break;
        }
        println!("watching src/, assets/, packaging/ … (Ctrl-C stops)");
        let before = watch_stamps(root)?;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let after = watch_stamps(root)?;
            let changed = changed_files(&before, &after);
            if let Some(path) = changed.first() {
                println!("change: {}; rebuilding", path.display());
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Ok(())
}

/// Forward to `rune ios run` when the pinned CLI grows one. Dead at the current pin
/// (the CLI has no `ios` command) and kept small on purpose: upstream's own flags win.
fn ios_upstream(root: &Path, args: &[String], dry_run: bool, help: &str) -> Result<(), String> {
    let cfg = load_config(root)?;
    let inspect = args.iter().any(|arg| arg == "--inspect");
    let mut forwarded: Vec<String> = args
        .iter()
        .filter(|arg| arg.as_str() != "--inspect")
        .cloned()
        .collect();
    let mut session = None;
    if inspect {
        if !help_lists(help, "--inspect-socket") {
            return Err(
                "the pinned Rune CLI has `rune ios run` but no --inspect-socket; \
                 upgrade the pin or drop --inspect"
                    .into(),
            );
        }
        ensure_port_free(cfg.dev.inspect_port)?;
        let endpoint = tcp_endpoint(cfg.dev.inspect_port);
        forwarded.push("--inspect-socket".to_string());
        forwarded.push(endpoint.clone());
        let mut recorded = Session::new("ios", &endpoint);
        recorded.device = "upstream".to_string();
        recorded.bundle_id.clone_from(&cfg.bundle_id);
        recorded.rev = current_rev(root);
        if !dry_run {
            write_session(root, "ios", &recorded)?;
        }
        session = Some(endpoint);
    }
    let mut cmd = vec!["ios".to_string(), "run".to_string()];
    cmd.extend(forwarded);
    if dry_run {
        println!("+ {}", shown("rune", &cmd));
        return Ok(());
    }
    if let Some(endpoint) = session {
        println!("inspect endpoint: {endpoint}");
        println!("query: cargo rune-pkg inspect hello");
    }
    rune(root, &cmd, &[])
}
