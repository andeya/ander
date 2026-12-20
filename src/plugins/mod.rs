//! 工具插件注册表。
//!
//! 新增一个工具只需三步，外壳代码零改动：
//! 1. 新建自包含模块，导出 `pub static TOOL: Tool`、`State` 与 `render`；
//! 2. 把 `&模块::TOOL` 加进 [`TOOLS`]；
//! 3. 在 [`Tools`] 里加一个状态字段（状态要 `Clone`，持久化走 `State::load/save`）。
//!
//! 外壳只依赖 [`Tool`] 的元数据与 `render`，不关心工具内部。

pub mod rent;

use rune::{El, Icon};
use rune_kit::Kit;

use crate::state::AppState;

/// 侧边栏分组。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// 生活。
    Life,
    /// 财务。
    Money,
    /// 开发。
    Dev,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::Life, Group::Money, Group::Dev];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Group::Life => "生活",
            Group::Money => "财务",
            Group::Dev => "开发",
        }
    }
}

/// 一个工具：元数据 + 一个纯渲染函数。
///
/// `render` 接收只读状态，工具自身的数据放在 [`Tools`] 里（每个工具一个字段）。
pub struct Tool {
    /// 稳定 id，用于路由与偏好键。
    pub id: &'static str,
    /// 界面标题。
    pub title: &'static str,
    /// 一句话说明。
    pub blurb: &'static str,
    /// 侧边栏分组。
    pub group: Group,
    /// 卡片与侧边栏图标。
    pub icon: &'static Icon,
    /// 搜索关键词（中文与拼音）。
    pub keywords: &'static [&'static str],
    /// 纯渲染函数；`bool` 表示宽屏。
    pub render: fn(&AppState, &Kit, bool) -> El,
}

impl Tool {
    /// 搜索命中：标题、说明或关键词包含查询串（查询串由 [`visible`] 预先转小写）。
    /// 中文无需分词，子串匹配即可；比较按 ASCII 忽略大小写，不分配临时字符串。
    #[must_use]
    pub fn matches(&self, query: &str) -> bool {
        contains_ci(self.title, query)
            || contains_ci(self.blurb, query)
            || self.keywords.iter().any(|k| contains_ci(k, query))
    }
}

/// `hay` 是否包含 `needle`，只对 ASCII 做大小写折叠。
///
/// `needle` 已由 [`visible`] 转成小写；非 ASCII 字节（UTF-8 续字节）都 ≥ 0x80，
/// 不会与 ASCII 折叠结果相等，所以按字节比较对中文是精确子串匹配。
fn contains_ci(hay: &str, needle: &str) -> bool {
    let (hay, needle) = (hay.as_bytes(), needle.as_bytes());
    if needle.is_empty() {
        return true;
    }
    hay.windows(needle.len()).any(|w| {
        w.iter()
            .zip(needle)
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
    })
}

/// 全部已注册工具。顺序决定侧边栏与首页的顺序。
pub static TOOLS: &[&Tool] = &[&rent::TOOL];

#[must_use]
pub fn find(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().copied().find(|t| t.id == id)
}

#[must_use]
pub fn visible(query: &str) -> Vec<&'static Tool> {
    let q = query.trim().to_lowercase();
    TOOLS.iter().copied().filter(|t| t.matches(&q)).collect()
}

/// 各工具自己的可变状态。截图要在离屏运行时里重画同一页，所以状态必须可克隆。
#[derive(Clone)]
pub struct Tools {
    pub rent: rent::State,
}

impl Tools {
    #[must_use]
    pub fn load(prefs: &rune::prefs::Prefs) -> Self {
        Tools {
            rent: rent::State::load(prefs),
        }
    }

    pub fn save(&self, prefs: &mut rune::prefs::Prefs) {
        self.rent.save(prefs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(query: &str) -> Vec<&'static str> {
        visible(query).into_iter().map(|t| t.id).collect()
    }

    #[test]
    fn search_ignores_ascii_case_and_keeps_cjk_substrings() {
        assert_eq!(ids("RENT"), ids("rent"));
        assert_eq!(ids("  Rent "), ids("rent"));
        assert_eq!(ids("房租"), vec!["rent"]);
        assert_eq!(ids("珠海"), vec!["rent"]);
        assert_eq!(ids("zzz"), Vec::<&'static str>::new());
        assert_eq!(ids(""), TOOLS.iter().map(|t| t.id).collect::<Vec<_>>());
    }

    #[test]
    fn contains_ci_never_mixes_up_multibyte_text() {
        assert!(contains_ci("房租分摊", "房租"));
        assert!(!contains_ci("房租分摊", "房水"));
        assert!(contains_ci("Rent", "rent"));
        assert!(!contains_ci("rent", "rental"));
    }
}
