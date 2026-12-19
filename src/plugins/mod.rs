//! 工具插件注册表。
//!
//! 新增一个工具只需三步，外壳代码零改动：
//! 1. 新建自包含模块，导出 `pub static TOOL: Tool`、`State` 与 `render`；
//! 2. 把 `&模块::TOOL` 加进 [`TOOLS`]；
//! 3. 在 [`Tools`] 里加一个状态字段（持久化走 `State::load/save`）。
//!
//! 外壳只依赖 [`Tool`] 的元数据与 `render`，不关心工具内部。

pub mod rent;

use rune::{El, Icon};
use rune_kit::Kit;

use crate::state::AppState;

/// 侧边栏分组。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Life,
    Money,
    Dev,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::Life, Group::Money, Group::Dev];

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
    pub id: &'static str,
    pub title: &'static str,
    pub blurb: &'static str,
    pub group: Group,
    pub icon: &'static Icon,
    pub keywords: &'static [&'static str],
    pub render: fn(&AppState, &Kit, bool) -> El,
}

impl Tool {
    /// 搜索命中：标题、说明或关键词包含查询串（查询串由 [`visible`] 预先转小写）。
    /// 中文无需分词，子串匹配即可。
    pub fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || self.title.to_lowercase().contains(query)
            || self.blurb.to_lowercase().contains(query)
            || self
                .keywords
                .iter()
                .any(|k| k.to_lowercase().contains(query))
    }
}

/// 全部已注册工具。顺序决定侧边栏与首页的顺序。
pub static TOOLS: &[&Tool] = &[&rent::TOOL];

pub fn find(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().copied().find(|t| t.id == id)
}

pub fn visible(query: &str) -> Vec<&'static Tool> {
    let q = query.trim().to_lowercase();
    TOOLS.iter().copied().filter(|t| t.matches(&q)).collect()
}

/// 各工具自己的可变状态。
pub struct Tools {
    pub rent: rent::State,
}

impl Tools {
    pub fn load(prefs: &rune::prefs::Prefs) -> Self {
        Tools {
            rent: rent::State::load(prefs),
        }
    }

    pub fn save(&self, prefs: &mut rune::prefs::Prefs) {
        self.rent.save(prefs);
    }
}
