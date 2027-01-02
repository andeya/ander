//! Prebuilt dex injection for Android APKs.
//!
//! `rune android build` compiles Kotlin/Java but has no way to take a prebuilt
//! `.dex`. Projects that ship one (a host API the app's JAR plugins extend, or
//! libraries only available as dex) declare it under `[rune-pkg.android] dex`,
//! and after upstream writes each APK this module appends the files as
//! `classes2.dex`, `classes3.dex`, … and re-signs with the same key.
//!
//! The archive is edited in place with `jar uf`, which leaves every existing
//! entry byte-identical; a full repack can change how `resources.arsc` is
//! stored, which Android's package parser rejects.

use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

/// Everything decided before the build starts: which files go in, under what
/// entry names, and how the result is signed. Built once, applied per APK.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DexPlan {
    entries: Vec<DexEntry>,
    signing: Signing,
}

/// One prebuilt dex file: its source under the project root and the entry it
/// takes in the APK.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DexEntry {
    pub(crate) source: PathBuf,
    pub(crate) entry: String,
}

/// How the re-signed APK is keyed: exactly what `rune android build` used.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Signing {
    /// A caller-provided keystore (`RUNE_ANDROID_KEYSTORE` and friends).
    Release {
        keystore: String,
        store_pass: String,
        alias: String,
        key_pass: Option<String>,
    },
    /// The debug keystore Rune generated (`target/android/debug.keystore`).
    Debug,
}

impl DexPlan {
    /// Resolve `[rune-pkg.android] dex` against the project root. Runs before
    /// the native build so a missing file fails in milliseconds, not minutes.
    /// An empty `dex` list yields a plan that does nothing.
    pub(crate) fn stage(root: &Path, dex: &[String]) -> Result<Self, String> {
        let entries = dex
            .iter()
            .enumerate()
            .map(|(index, file)| DexEntry::resolve(root, index, file))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            entries,
            signing: Signing::from_env()?,
        })
    }

    /// Append the dex files to the APK upstream wrote for `abi`, re-align and
    /// re-sign it in place. A plan without entries leaves the APK untouched.
    pub(crate) fn inject_apk(
        &self,
        root: &Path,
        layout: &Layout,
        package: &str,
        abi: &str,
        env: &AndroidEnv,
    ) -> Result<(), String> {
        if self.entries.is_empty() {
            return Ok(());
        }
        let apk = apk_path(layout, package, abi);
        if !apk.is_file() {
            return Err(format!(
                "dex injection: expected {} after `rune android build`",
                apk.display()
            ));
        }
        let tools = Tools::discover(env)?;
        let stage = Stage::new(&apk)?;
        let outcome = stage.run(
            root,
            &apk,
            &self.entries,
            &tools,
            &self.signing,
            env.min_sdk(),
        );
        stage.dispose();
        outcome
    }
}

impl DexEntry {
    /// Rune's d8/R8 step owns `classes.dex`, so injected files are numbered
    /// from 2 in configuration order. A file literally named `classes*.dex`
    /// would shadow one of those slots and is rejected.
    pub(crate) fn resolve(root: &Path, index: usize, file: &str) -> Result<Self, String> {
        let path = Path::new(file);
        let shadows_slot = path
            .file_stem()
            .is_some_and(|stem| stem.to_string_lossy().starts_with("classes"))
            && path.extension().is_some_and(|ext| ext == "dex");
        if shadows_slot {
            return Err(format!(
                "rune.toml: [rune-pkg.android] dex entry `{file}` must not be named like `classes*.dex`; Rune writes those slots itself"
            ));
        }
        let source = root.join(path);
        if !source.is_file() {
            return Err(format!(
                "rune.toml: [rune-pkg.android] dex entry `{file}` does not exist"
            ));
        }
        Ok(Self {
            source,
            entry: format!("classes{}.dex", index + 2),
        })
    }
}

impl Signing {
    /// Read Rune's signing variables so the injection re-signs with the key
    /// upstream signed with. A keystore without its password or alias is an
    /// error upstream would have reported too.
    fn from_env() -> Result<Self, String> {
        let Ok(keystore) = std::env::var("RUNE_ANDROID_KEYSTORE") else {
            return Ok(Self::Debug);
        };
        let store_pass = std::env::var("RUNE_ANDROID_STORE_PASS").map_err(|_| {
            "dex injection: RUNE_ANDROID_KEYSTORE is set but RUNE_ANDROID_STORE_PASS is not"
                .to_owned()
        })?;
        let alias = std::env::var("RUNE_ANDROID_KEY_ALIAS").map_err(|_| {
            "dex injection: RUNE_ANDROID_KEYSTORE is set but RUNE_ANDROID_KEY_ALIAS is not"
                .to_owned()
        })?;
        Ok(Self::Release {
            keystore,
            store_pass,
            alias,
            key_pass: std::env::var("RUNE_ANDROID_KEY_PASS").ok(),
        })
    }

    /// `apksigner sign` arguments selecting this key, after the common ones.
    pub(crate) fn args(&self) -> Vec<String> {
        let (keystore, alias, store_pass, key_pass): (String, String, String, Option<String>) =
            match self {
                Self::Release {
                    keystore,
                    store_pass,
                    alias,
                    key_pass,
                } => (
                    keystore.clone(),
                    alias.clone(),
                    store_pass.clone(),
                    key_pass.clone(),
                ),
                Self::Debug => (
                    "target/android/debug.keystore".to_owned(),
                    "androiddebugkey".to_owned(),
                    "android".to_owned(),
                    Some("android".to_owned()),
                ),
            };
        let mut args = vec![
            "--ks".to_owned(),
            keystore,
            "--ks-key-alias".to_owned(),
            alias,
            "--ks-pass".to_owned(),
            format!("pass:{store_pass}"),
        ];
        if let Some(key_pass) = key_pass {
            args.push("--key-pass".to_owned());
            args.push(format!("pass:{key_pass}"));
        }
        args
    }
}

/// Where upstream writes one ABI's APK: `<out>/<platform>/<cargo package>-<abi>.apk`.
fn apk_path(layout: &Layout, package: &str, abi: &str) -> PathBuf {
    layout.dir().join(format!("{package}-{abi}.apk"))
}

/// The SDK/JDK programs the pipeline shells out to, discovered once per build.
struct Tools {
    build_tools: PathBuf,
    jar: PathBuf,
}

impl Tools {
    fn discover(env: &AndroidEnv) -> Result<Self, String> {
        Ok(Self {
            build_tools: env.build_tools().ok_or_else(|| {
                "dex injection needs Android SDK build-tools (`zipalign`, `apksigner`): set ANDROID_HOME"
                    .to_owned()
            })?,
            jar: env.jar().ok_or_else(|| {
                "dex injection needs a JDK (`jar`): set JAVA_HOME".to_owned()
            })?,
        })
    }

    fn zipalign(&self) -> String {
        self.build_tools
            .join("zipalign")
            .to_string_lossy()
            .into_owned()
    }

    fn apksigner(&self) -> String {
        self.build_tools
            .join("apksigner")
            .to_string_lossy()
            .into_owned()
    }
}

/// A private scratch directory next to nothing else, removed on every path.
struct Stage(PathBuf);

impl Stage {
    fn new(apk: &Path) -> Result<Self, String> {
        let dir = std::env::temp_dir().join(format!(
            "rune-pkg-dex-{}-{}",
            std::process::id(),
            apk.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("apk")
        ));
        fs::create_dir_all(dir.join("add")).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self(dir))
    }

    /// `jar uf` → `zipalign` → `apksigner sign` → copy back → drop the stale
    /// `.idsig` (the v4 signature describes the pre-injection bytes).
    fn run(
        &self,
        root: &Path,
        apk: &Path,
        entries: &[DexEntry],
        tools: &Tools,
        signing: &Signing,
        min_sdk: u32,
    ) -> Result<(), String> {
        let add = self.0.join("add");
        for entry in entries {
            fs::copy(&entry.source, add.join(&entry.entry))
                .map_err(|e| format!("{}: {e}", entry.source.display()))?;
        }
        run_env_with(
            &tools.jar.to_string_lossy(),
            &jar_update(apk, &add, entries),
            root,
            &[],
            &[],
        )?;

        let aligned = self.0.join("aligned.apk");
        let align = [
            "-f".to_owned(),
            "-p".to_owned(),
            "4".to_owned(),
            apk.to_string_lossy().into_owned(),
            aligned.to_string_lossy().into_owned(),
        ];
        run_env_with(&tools.zipalign(), &align, root, &[], &[])?;

        let signed = self.0.join("signed.apk");
        let mut sign = vec![
            "sign".to_owned(),
            "--min-sdk-version".to_owned(),
            min_sdk.to_string(),
            "--v1-signing-enabled".to_owned(),
            "false".to_owned(),
        ];
        sign.extend(signing.args());
        sign.push("--out".to_owned());
        sign.push(signed.to_string_lossy().into_owned());
        sign.push(aligned.to_string_lossy().into_owned());
        run_env_with(&tools.apksigner(), &sign, root, &[], &[])?;

        fs::copy(&signed, apk).map_err(|e| format!("{}: {e}", apk.display()))?;
        let _ = fs::remove_file(apk.with_extension("apk.idsig"));
        Ok(())
    }

    fn dispose(&self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `jar uf` arguments adding every staged entry. `jar` binds `-C <dir>` to
/// exactly the one name after it, so each entry needs its own `-C`.
fn jar_update(apk: &Path, dir: &Path, entries: &[DexEntry]) -> Vec<String> {
    let mut args = vec!["uf".to_owned(), apk.to_string_lossy().into_owned()];
    for entry in entries {
        args.push("-C".to_owned());
        args.push(dir.to_string_lossy().into_owned());
        args.push(entry.entry.clone());
    }
    args
}
