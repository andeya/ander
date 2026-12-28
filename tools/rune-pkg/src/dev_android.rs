//! `android run`: build, install, and launch on an emulator or device, with optional
//! logcat, watch, and inspect tunnel.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::prelude::*;

/// The project manifest as `rune android build` would read it: `[android] manifest`, else
/// upstream's default `<crate>/AndroidManifest.xml`.
pub(crate) fn manifest_path(root: &Path, cfg: &Config) -> std::path::PathBuf {
    if cfg.android.manifest.is_empty() {
        root.join("AndroidManifest.xml")
    } else {
        root.join(&cfg.android.manifest)
    }
}

/// Insert `android:debuggable="true"` into `<application>`. `RuneActivity` forwards the
/// inspect Intent extra only when the APK has `FLAG_DEBUGGABLE`, and upstream's debug build
/// never sets it, so `--inspect` must patch a copy of the manifest.
pub(crate) fn with_debuggable(xml: &str) -> Result<String, String> {
    if let Some(at) = xml.find("android:debuggable") {
        let rest = &xml[at..];
        let value = rest.split('"').nth(1).unwrap_or("");
        return match value {
            "true" => Ok(xml.to_string()),
            other => Err(format!(
                "the Android manifest sets android:debuggable=\"{other}\"; --inspect needs a \
                 debuggable APK, so remove the attribute or set it to true"
            )),
        };
    }
    let at = xml
        .find("<application")
        .ok_or_else(|| "the Android manifest has no <application> element".to_string())?;
    let mut out = String::with_capacity(xml.len() + 26);
    out.push_str(&xml[..at]);
    out.push_str("<application android:debuggable=\"true\"");
    out.push_str(&xml[at + "<application".len()..]);
    Ok(out)
}

/// Write the debuggable copy under the artifact directory (never into the project source) and
/// return its path; `--dry-run` prints the plan and writes nothing.
pub(crate) fn debug_manifest(
    root: &Path,
    cfg: &Config,
    out_dir: &Path,
    dry_run: bool,
) -> Result<std::path::PathBuf, String> {
    let source = manifest_path(root, cfg);
    let text = fs::read_to_string(&source).map_err(|e| format!("{}: {e}", source.display()))?;
    let patched = with_debuggable(&text)?;
    let path = out_dir.join("AndroidManifest.debug.xml");
    if dry_run {
        println!(
            "+ debug manifest {} -> {}",
            source.display(),
            path.display()
        );
        return Ok(path);
    }
    fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let mut changed = Vec::new();
    write_if_changed(&path, &patched, "android manifest", &mut changed)?;
    Ok(path)
}

/// Whether `/proc/net/unix` lists the app's abstract socket. Android renders abstract
/// names as `@<name>` in the last column.
pub(crate) fn unix_socket_listening(listing: &str, name: &str) -> bool {
    let want = format!("@{name}");
    listing
        .lines()
        .any(|line| line.split_whitespace().last() == Some(want.as_str()))
}

/// The app binds its inspect socket once Rune's startup finishes; `adb forward` succeeds
/// before that and a client that connects early sees a closed tunnel with no reply.
fn wait_for_inspect_socket(adb: &Path, serial: &str, name: &str) -> Result<(), String> {
    for _ in 0..90 {
        let out = Command::new(adb)
            .args(["-s", serial, "shell", "cat", "/proc/net/unix"])
            .output()
            .map_err(|e| format!("failed to run adb: {e}"))?;
        if unix_socket_listening(&String::from_utf8_lossy(&out.stdout), name) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err(format!(
        "the app did not open `localabstract:{name}` within 90 s; --inspect needs a debug \
         build of a debuggable APK (see `rune android run --help`)"
    ))
}

/// `<serial>\tdevice` rows only; `offline`, `unauthorized`, and the header are not devices.
pub(crate) fn parse_adb_devices(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?;
            (parts.next() == Some("device")).then(|| serial.to_string())
        })
        .collect()
}

/// Booting an AVD is only the answer to "nothing is online": a typo'd `--device` or a
/// choice between several online devices must never silently start another emulator.
pub(crate) fn should_boot(serials: &[String], explicit: Option<&str>) -> bool {
    serials.is_empty() && explicit.is_none()
}

pub(crate) fn select_serial(serials: &[String], explicit: Option<&str>) -> Result<String, String> {
    if let Some(want) = explicit {
        // `adb -s` on a serial that is not attached only fails later with a raw error;
        // reject the typo (or the offline device) here instead.
        if serials.iter().any(|serial| serial == want) {
            return Ok(want.to_string());
        }
        return Err(format!(
            "device `{want}` is not online (adb devices: {}); start it or drop --device/--serial",
            if serials.is_empty() {
                "none".to_string()
            } else {
                serials.join(", ")
            }
        ));
    }
    match serials {
        [only] => Ok(only.clone()),
        [] => Err("no Android device or emulator online: start one, or pass --avd <name>".into()),
        many => Err(format!(
            "adb detected multiple devices: pass --device <id> (see `adb devices`): {}",
            many.join(", ")
        )),
    }
}

pub(crate) fn abi_from_getprop(raw: &str) -> Result<String, String> {
    let abi = raw.trim();
    match abi {
        "arm64-v8a" | "armeabi-v7a" | "x86_64" | "x86" => Ok(abi.to_string()),
        other => Err(format!(
            "unsupported ABI `{other}` from the device: expected arm64-v8a, armeabi-v7a, \
             x86_64, or x86"
        )),
    }
}

/// The abstract socket name for `--inspect-socket`: the bundle id plus `.inspect`.
pub(crate) fn inspect_socket_name(bundle_id: &str) -> Result<String, String> {
    if bundle_id.is_empty() {
        return Err(
            "rune.toml has no [bundle] id; `android run --inspect` needs one for the \
             abstract socket name"
                .into(),
        );
    }
    if !bundle_id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(format!(
            "bundle id `{bundle_id}` has characters Android's abstract socket rejects \
             (allowed: A-Za-z0-9._-)"
        ));
    }
    Ok(format!("{bundle_id}.inspect"))
}

fn adb_devices(adb: &Path) -> Result<Vec<String>, String> {
    let out = Command::new(adb)
        .arg("devices")
        .output()
        .map_err(|e| format!("failed to run {}: {e}", adb.display()))?;
    if !out.status.success() {
        return Err(format!("`{} devices` failed", adb.display()));
    }
    Ok(parse_adb_devices(&String::from_utf8_lossy(&out.stdout)))
}

fn device_abi(adb: &Path, serial: &str) -> Result<String, String> {
    let out = Command::new(adb)
        .args(["-s", serial, "shell", "getprop", "ro.product.cpu.abi"])
        .output()
        .map_err(|e| format!("failed to run {}: {e}", adb.display()))?;
    abi_from_getprop(&String::from_utf8_lossy(&out.stdout))
}

fn boot_emulator(avd: &str) -> Result<(), String> {
    let emulator = emulator_path()?;
    Command::new(&emulator)
        .args(["-avd", avd, "-netdelay", "none", "-netspeed", "full"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to start {}: {e}", emulator.display()))
}

/// Poll until exactly one device is online and finished booting (180 s cap).
fn wait_for_boot(adb: &Path) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        for serial in adb_devices(adb)? {
            let out = Command::new(adb)
                .args(["-s", &serial, "shell", "getprop", "sys.boot_completed"])
                .output();
            if out.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "1") {
                return Ok(serial);
            }
        }
        if Instant::now() >= deadline {
            return Err("the emulator did not finish booting within 180s".into());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// The flags `android run` consumes itself; everything else belongs to `rune android run`
/// and is forwarded verbatim.
#[derive(Debug, Default, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is one independent CLI switch; the switches combine freely, so an enum would misrepresent them"
)]
pub(crate) struct RunRequest {
    pub(crate) device: Option<String>,
    pub(crate) serial: Option<String>,
    pub(crate) avd: Option<String>,
    pub(crate) inspect: bool,
    pub(crate) logs: bool,
    pub(crate) watch: bool,
    pub(crate) dry_run: bool,
    pub(crate) forwarded: Vec<String>,
}

/// Parse only this command's flags. An unknown argument — including `--flag=value` — is
/// forwarded as the original token: splitting it to the bare name would leave upstream
/// without its value and make it consume the next argument instead.
pub(crate) fn parse_run_request(args: &[String]) -> Result<RunRequest, String> {
    let mut request = RunRequest::default();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let (name, value) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        match name {
            "--device" | "--serial" | "--avd" => {
                let value = if let Some(value) = value {
                    value
                } else {
                    i += 1;
                    args.get(i)
                        .ok_or_else(|| format!("{name} requires a value"))?
                        .clone()
                };
                match name {
                    "--device" => request.device = Some(value),
                    "--serial" => request.serial = Some(value),
                    _ => request.avd = Some(value),
                }
            }
            "--inspect" => request.inspect = true,
            "--logs" => request.logs = true,
            "--watch" => request.watch = true,
            "--dry-run" => request.dry_run = true,
            "--release" | "--debug" => {}
            _ => request.forwarded.push(arg.clone()),
        }
        i += 1;
    }
    Ok(request)
}

pub(crate) fn android_run(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let profile = profile_or(args, Profile::Debug)?;
    let (args, out) = take_out(args)?;
    let (args, features) = split_features(&args)?;
    // --screenshot/--settle are this command's flags, not rune's.
    let (args, capture) = take_capture(&args, "android run")?;
    let RunRequest {
        device,
        serial: serial_flag,
        avd,
        inspect,
        logs,
        watch,
        dry_run,
        forwarded,
    } = parse_run_request(&args)?;
    if watch && logs {
        return Err(
            "--watch and --logs both need the foreground; run --logs on its own or tail \
             the printed command"
                .into(),
        );
    }
    let explicit = match (device, serial_flag) {
        (Some(device), Some(serial)) if device != serial => {
            return Err(format!(
                "--device {device} and --serial {serial} disagree; pass one of them"
            ));
        }
        (Some(device), _) => Some(device),
        (None, Some(serial)) => Some(serial),
        (None, None) => None,
    };

    let adb = adb_path()?;
    // A serial that is only planned (dry run with --avd) has no ABI to query yet.
    let mut planned = false;
    let serials = adb_devices(&adb)?;
    let serial = match select_serial(&serials, explicit.as_deref()) {
        Ok(serial) => serial,
        Err(why) => {
            if !should_boot(&serials, explicit.as_deref()) {
                return Err(why);
            }
            let avd = avd.or_else(|| (!cfg.dev.avd.is_empty()).then(|| cfg.dev.avd.clone()));
            let Some(avd) = avd else {
                return Err(why);
            };
            if dry_run {
                println!("+ emulator -avd {avd} -netdelay none -netspeed full");
                println!("+ adb devices (poll until sys.boot_completed=1)");
                planned = true;
                "<serial of the booted device>".to_string()
            } else {
                println!("booting emulator {avd} …");
                boot_emulator(&avd)?;
                wait_for_boot(&adb)?
            }
        }
    };

    let has_abi = forwarded
        .iter()
        .any(|arg| arg == "--abi" || arg.starts_with("--abi=") || arg == "--split-per-abi");
    let abi = if has_abi || planned {
        None
    } else {
        Some(device_abi(&adb, &serial)?)
    };
    let endpoint = if inspect {
        let help = help_text(root, &["android", "run"], !dry_run)?;
        if !help_lists(&help, "--inspect-socket") {
            return Err(
                "the pinned Rune CLI does not support `rune android run --inspect-socket`; \
                 upgrade the pin or drop --inspect"
                    .into(),
            );
        }
        if forwarded.iter().any(|arg| arg == "--no-launch") {
            return Err("--inspect needs a launched app (drop --no-launch)".into());
        }
        ensure_port_free(cfg.dev.inspect_port)?;
        let name = inspect_socket_name(&cfg.bundle_id)?;
        Some((name, tcp_endpoint(cfg.dev.inspect_port)))
    } else {
        None
    };

    let out_dir = root
        .join(out.as_deref().unwrap_or("target/dev"))
        .join("android");
    let mut cmd = android_argv("run", &forwarded, &cfg.android.sources, &features, profile);
    if !forwarded
        .iter()
        .any(|arg| arg == "--serial" || arg.starts_with("--serial="))
    {
        cmd.push("--serial".to_string());
        cmd.push(serial.clone());
    }
    if let Some(abi) = &abi {
        cmd.push("--abi".to_string());
        cmd.push(abi.clone());
    }
    if let Some((name, _)) = &endpoint {
        cmd.push("--inspect-socket".to_string());
        cmd.push(format!("localabstract:{name}"));
        cmd.push("--android-manifest".to_string());
        cmd.push(
            debug_manifest(root, &cfg, &out_dir, dry_run)?
                .to_string_lossy()
                .into_owned(),
        );
    }
    cmd.push("--out-dir".to_string());
    cmd.push(out_dir.to_string_lossy().into_owned());

    let adb_str = adb.to_string_lossy().into_owned();
    if dry_run {
        println!("+ {}", shown("rune", &cmd));
        if planned {
            println!(
                "+ adb -s {serial} shell getprop ro.product.cpu.abi (--abi is added once it boots)"
            );
        }
        if let Some((name, endpoint)) = &endpoint {
            println!(
                "+ adb -s {} forward tcp:{} localabstract:{name}",
                quote(&serial),
                cfg.dev.inspect_port
            );
            println!("inspect endpoint: {endpoint}");
        }
        if logs {
            println!("+ adb -s {} logcat -s Rune", quote(&serial));
        }
        if let Some(capture) = &capture {
            crate::capture::android_screenshot(&adb, &serial, &capture.path, true)?;
        }
        return Ok(());
    }

    let custom_target_dir = required_value(&forwarded, "--target-dir")?.is_some();
    let remove: &[&str] = if remove_sccache_wrapper() {
        &["RUSTC_WRAPPER"]
    } else {
        &[]
    };
    // Discover the host toolchain and API level once; the rebuild loop only rebuilds.
    let env = AndroidEnv::discover(root, &cfg, &forwarded, false)?;
    let mut first = true;
    loop {
        if !first {
            let _ = Command::new(&adb)
                .args(["-s", &serial, "shell", "am", "force-stop", &cfg.bundle_id])
                .output();
        }
        first = false;
        let envs = env.for_abi(abi.as_deref());
        if let Some(abi) = abi.as_deref() {
            prepare_bindgen_cache(&envs, root, abi, profile.dir(), false, custom_target_dir)?;
        }
        rune_with_env(root, &cmd, &envs, remove)?;
        if let Some(abi) = abi.as_deref()
            && !custom_target_dir
        {
            record_bindgen_cache(&envs, root, abi, profile.dir())?;
        }
        if let Some(capture) = &capture {
            settle(capture);
            crate::capture::android_screenshot(&adb, &serial, &capture.path, dry_run)?;
        }
        // Stream logs from the launch onward: Rune logs its startup (where the inspect
        // socket binds) before this function would otherwise get to logcat.
        let logcat = if logs {
            println!("+ adb -s {} logcat -s Rune", quote(&serial));
            let mut command = Command::new(&adb);
            command
                .args(["-s", &serial, "logcat", "-s", "Rune"])
                .current_dir(root);
            Some(
                command
                    .spawn()
                    .map_err(|e| format!("failed to run adb logcat: {e}"))?,
            )
        } else {
            None
        };

        if let Some((name, endpoint)) = &endpoint {
            run(
                &adb_str,
                &[
                    "-s",
                    &serial,
                    "forward",
                    &format!("tcp:{}", cfg.dev.inspect_port),
                    &format!("localabstract:{name}"),
                ],
                root,
            )?;
            wait_for_inspect_socket(&adb, &serial, name)?;
            let key = format!("android-{serial}");
            let mut session = Session::new("android", endpoint);
            session.device.clone_from(&serial);
            session.app = out_dir.display().to_string();
            session.bundle_id.clone_from(&cfg.bundle_id);
            session.rev = current_rev(root);
            session.pid = pid_of(&adb, &serial, &cfg.bundle_id).unwrap_or(0);
            write_session(root, &key, &session)?;
            println!("inspect endpoint: {endpoint}");
            println!("query: cargo rune-pkg inspect hello");
        }
        println!("device: {serial}");
        if let Some(abi) = &abi {
            println!("abi: {abi}");
        }
        println!("app: {}", cfg.bundle_id);

        if let Some(mut child) = logcat {
            child
                .wait()
                .map_err(|e| format!("failed to wait for adb logcat: {e}"))?;
        }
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

fn pid_of(adb: &Path, serial: &str, bundle_id: &str) -> Option<u32> {
    let out = Command::new(adb)
        .args(["-s", serial, "shell", "pidof", bundle_id])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}
