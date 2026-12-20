//! 平台枚举：命令行名字、产物目录名与执行入口只有这一份映射。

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
            .expect("每个 Platform 都在 SPECS 里")
    }

    /// 命令行/配置里的规范名（与 `[rune-pkg] all` 一致）。
    pub(crate) fn id(self) -> &'static str {
        self.spec().id
    }

    /// 产物子目录；Web 用 web，其余与 id 一致。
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

/// 配置里的平台名 → 枚举；拼错立即报错，不静默少打一个平台。
pub(crate) fn parse_platforms(names: &[String]) -> Result<Vec<Platform>, String> {
    names
        .iter()
        .map(|name| {
            Platform::from_name(name).ok_or_else(|| {
                format!(
                    "rune.toml 的 [rune-pkg] all 里有未知平台 `{name}`\
                     （可选 mac/windows/android/ios/linux/wasm）"
                )
            })
        })
        .collect()
}
