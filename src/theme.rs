//! 主题：暖中性色打底，靛蓝作强调色；深浅两套调色板，一次派生 [`Kit`]。

use rune::{Color, oklch};
use rune_kit::{Kit, PaletteSeed};

/// 外观偏好：跟随系统，或固定浅色 / 深色。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    /// 跟随操作系统。
    #[default]
    System,
    /// 始终浅色。
    Light,
    /// 始终深色。
    Dark,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];

    /// 界面标签；顺序与 [`index`](Self::index) 一致，避免设置页另写一份。
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "跟随系统",
            ThemeMode::Light => "浅色",
            ThemeMode::Dark => "深色",
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            ThemeMode::System => 0,
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
        }
    }

    #[must_use]
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }

    #[must_use]
    pub fn from_key(key: Option<&str>) -> Self {
        match key {
            Some("light") => ThemeMode::Light,
            Some("dark") => ThemeMode::Dark,
            _ => ThemeMode::System,
        }
    }

    #[must_use]
    pub fn resolve(self, system_dark: bool) -> bool {
        match self {
            ThemeMode::System => system_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        }
    }

    #[must_use]
    pub fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len())
    }
}

/// 深浅两套调色板，`increased` 对应系统的「提高对比度」开关。
#[must_use]
pub fn kit(dark: bool, increased: bool) -> Kit {
    let seed = if dark {
        PaletteSeed {
            bg: oklch(0.175, 0.006, 265.0),
            fg: oklch(0.955, 0.004, 95.0),
            accent: oklch(0.76, 0.115, 262.0),
        }
    } else {
        PaletteSeed {
            bg: oklch(0.975, 0.004, 95.0),
            fg: oklch(0.235, 0.012, 265.0),
            accent: oklch(0.55, 0.145, 262.0),
        }
    };
    let mut k = Kit::from_palette(seed);
    let c = &mut k.c;
    let mut deep = c.page.to_oklab();
    deep[0] = (deep[0] - 0.028).max(0.0);
    c.bg_deep = Color::from_oklab(deep);
    let mut base = c.bg_base.to_oklab();
    base[0] = (base[0] + if dark { 0.03 } else { 0.014 }).min(1.0);
    c.bg_base = Color::from_oklab(base);
    // 先按系统偏好抬升对比度，再把正文/次要文字压到 WCAG 下限之上（背景被调过之后才算得准）。
    let k = if increased { k.increased_contrast() } else { k };
    k.legible_text()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 四种组合下，正文 / 次要 / 弱化文字都要在各层底色上达到 WCAG 下限。
    #[test]
    fn kits_hold_text_to_contrast_floors() {
        for dark in [false, true] {
            for increased in [false, true] {
                let k = kit(dark, increased);
                let short = k.text_short_of_floor();
                assert!(
                    short.is_empty(),
                    "dark={dark} increased={increased} 仍不达标：{short:?}"
                );
            }
        }
    }

    /// 系统要求提高对比度时，文字颜色必须真的变深/变浅，而不是只标个旗标。
    #[test]
    fn increased_contrast_lifts_secondary_ink() {
        for dark in [false, true] {
            let normal = kit(dark, false);
            let high = kit(dark, true);
            assert_ne!(normal.c.text_faint, high.c.text_faint);
            assert_ne!(normal.c.text_muted, high.c.text_muted);
            assert_eq!(normal.c.text_base, high.c.text_base);
        }
    }

    #[test]
    fn theme_mode_roundtrips_through_keys() {
        for mode in ThemeMode::ALL {
            assert_eq!(ThemeMode::from_key(Some(mode.key())), mode);
            assert_eq!(ThemeMode::from_index(mode.index()), mode);
        }
        assert_eq!(ThemeMode::from_key(None), ThemeMode::System);
        assert_eq!(ThemeMode::System.next(), ThemeMode::Light);
        assert_eq!(ThemeMode::Dark.next(), ThemeMode::System);
    }
}
