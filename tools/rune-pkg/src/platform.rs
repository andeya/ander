//! Platform enum: the single source of truth mapping command-line names, artifact
//! directory names, and execution entry points.

use std::path::Path;

use crate::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Mac,
    Windows,
    Android,
    Ios,
    Linux,
    Wasm,
}

struct Spec {
    platform: Platform,
    id: &'static str,
    dir: &'static str,
    label: &'static str,
}

const SPECS: [Spec; 6] = [
    Spec {
        platform: Platform::Mac,
        id: "mac",
        dir: "mac",
        label: "macOS",
    },
    Spec {
        platform: Platform::Windows,
        id: "windows",
        dir: "windows",
        label: "Windows",
    },
    Spec {
        platform: Platform::Android,
        id: "android",
        dir: "android",
        label: "Android",
    },
    Spec {
        platform: Platform::Ios,
        id: "ios",
        dir: "ios",
        label: "iOS",
    },
    Spec {
        platform: Platform::Linux,
        id: "linux",
        dir: "linux",
        label: "Linux",
    },
    Spec {
        platform: Platform::Wasm,
        id: "wasm",
        dir: "web",
        label: "Web",
    },
];

impl Platform {
    fn spec(self) -> &'static Spec {
        SPECS
            .iter()
            .find(|spec| spec.platform == self)
            .expect("every Platform is in SPECS")
    }

    /// The canonical name in the CLI/config (matches `[rune-pkg] all`).
    pub(crate) fn id(self) -> &'static str {
        self.spec().id
    }

    /// Artifact subdirectory; Web uses `web`, the rest match the id.
    pub(crate) fn dir(self) -> &'static str {
        self.spec().dir
    }

    pub(crate) fn label(self) -> &'static str {
        self.spec().label
    }

    pub(crate) fn is_known(name: &str) -> bool {
        Self::from_name(name).is_some()
    }

    fn from_name(name: &str) -> Option<Self> {
        if name == "web" {
            return Some(Platform::Wasm);
        }
        SPECS
            .iter()
            .find(|spec| spec.id == name)
            .map(|spec| spec.platform)
    }

    pub(crate) fn run(self, root: &Path, args: &[String]) -> Result<(), String> {
        match self {
            Platform::Mac => mac(root, args),
            Platform::Windows => windows(root, args),
            Platform::Android => android(root, args),
            Platform::Ios => ios(root, args),
            Platform::Linux => linux(root, args),
            Platform::Wasm => wasm(root, args),
        }
    }
}

/// Config platform names -> enums; a misspelling fails immediately instead of
/// silently dropping a platform.
pub(crate) fn parse_platforms(names: &[String]) -> Result<Vec<Platform>, String> {
    names
        .iter()
        .map(|name| {
            Platform::from_name(name).ok_or_else(|| {
                format!(
                    "rune.toml: unknown platform `{name}` in [rune-pkg] all \
                     (allowed: mac/windows/android/ios/linux/wasm)"
                )
            })
        })
        .collect()
}
