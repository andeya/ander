//! 主题：暖中性色打底，靛蓝作强调色；深浅两套调色板，一次派生 [`Kit`]。

use rune::{Color, oklch};
use rune_kit::{Kit, PaletteSeed};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];

    pub const fn index(self) -> usize {
        match self {
            ThemeMode::System => 0,
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
        }
    }

    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    pub const fn key(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }

    pub fn from_key(key: Option<&str>) -> Self {
        match key {
            Some("light") => ThemeMode::Light,
            Some("dark") => ThemeMode::Dark,
            _ => ThemeMode::System,
        }
    }

    pub fn resolve(self, system_dark: bool) -> bool {
        match self {
            ThemeMode::System => system_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        }
    }

    pub fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len())
    }
}

pub fn kit(dark: bool) -> Kit {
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
    k
}

#[cfg(test)]
mod tests {
    use super::*;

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
