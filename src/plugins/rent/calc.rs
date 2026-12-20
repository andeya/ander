//! 珠海房租分摊的纯计算部分（无 UI、无分配）。
//!
//! 来源：`ksool/src/pages/66.life/01.zhuhai-rent.vue`，公式与取整保持一致：
//!
//! ```text
//! T = 月总费用, R = 基础房租, U = 水电等费用 = T - R
//! A = round2(T / 2 + 75)
//! B = round2(T / 2 - 75)
//! U 每人 = round2(U / 2)
//! ```
//!
//! 先取整再加减 75，保证 `A - B` 恒为 150；奇分币时 `A + B` 可能比 `T` 多 0.01。

/// A 间比 B 间每月多付的固定差价。
pub const DIFF: f64 = 150.0;

/// 允许输入的金额上限（十亿）。再大的输入没有现实意义，
/// 而且 `ui::decimal` 的「分」会饱和到 `u64` 上限，显示成错误数字。
pub const MAX_AMOUNT: f64 = 1e9;

/// 四舍五入到分；非负数上与 JS `Math.round(v * 100) / 100` 一致
/// （负数中点 Rust 远离零取整，JS 向 +∞ 取整，调用方只传非负金额）。
pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// 解析用户输入：允许千分位逗号、全角空格、货币符号，其余字符视为非法。
/// 空串、孤立小数点、负数、非有限值都返回 `None`。
pub fn parse_amount(raw: &str) -> Option<f64> {
    if raw.len() > 32 {
        return None;
    }
    let mut buf = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '0'..='9' | '.' => buf.push(ch),
            ',' | ' ' | '\u{3000}' | '¥' | '￥' => {}
            _ => return None,
        }
    }
    if buf.is_empty() || buf == "." || buf.matches('.').count() > 1 {
        return None;
    }
    let v: f64 = buf.parse().ok()?;
    (v.is_finite() && (0.0..=MAX_AMOUNT).contains(&v)).then_some(v)
}

/// 一次计算的全部结果；`valid == false` 时其余金额为 0（总费用低于基础房租）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Split {
    pub base: f64,
    pub total: f64,
    pub other: f64,
    pub other_share: f64,
    pub room_a: f64,
    pub room_b: f64,
    pub valid: bool,
}

impl Split {
    /// A + B：正常情况下等于总费用，奇分币时可能多 0.01。
    pub fn combined(&self) -> f64 {
        round2(self.room_a + self.room_b)
    }
}

pub fn compute(base: f64, total: f64) -> Split {
    if !base.is_finite() || !total.is_finite() || base < 0.0 {
        return Split::default();
    }
    let base = round2(base);
    let total = round2(total);
    if total < base {
        return Split {
            base,
            total,
            ..Split::default()
        };
    }
    let other = round2(total - base);
    Split {
        base,
        total,
        other,
        other_share: round2(other / 2.0),
        room_a: round2(total / 2.0 + DIFF / 2.0),
        room_b: round2(total / 2.0 - DIFF / 2.0),
        valid: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_default_case() {
        let s = compute(2500.0, 3000.0);
        assert!(s.valid);
        assert_eq!(s.other, 500.0);
        assert_eq!(s.other_share, 250.0);
        assert_eq!(s.room_a, 1575.0);
        assert_eq!(s.room_b, 1425.0);
        assert_eq!(s.combined(), 3000.0);
    }

    #[test]
    fn total_below_base_is_invalid_and_zeroed() {
        let s = compute(3000.0, 2500.0);
        assert!(!s.valid);
        assert_eq!(s.room_a, 0.0);
        assert_eq!(s.room_b, 0.0);
        assert_eq!(s.other, 0.0);
        assert_eq!(s.other_share, 0.0);
    }

    #[test]
    fn gap_stays_within_a_cent_of_150() {
        // 网页版同样先各自四舍五入再相减，奇数分总额下差额会差 0.01。
        for total in [3000.01, 3001.03, 2999.99, 1.07, 12345.67, 3000.0] {
            let s = compute(0.0, total);
            assert!(s.valid, "total {total}");
            let gap = round2(s.room_a - s.room_b);
            assert!((gap - DIFF).abs() <= 0.01, "total {total}: gap {gap}");
        }
    }

    #[test]
    fn odd_cents_respect_the_original_rounding() {
        // T = 3000.01：A、B 各自四舍五入，合计比 T 多 0.01。
        let s = compute(0.0, 3000.01);
        assert_eq!(s.room_a, 1575.01);
        assert_eq!(s.room_b, 1425.01);
        assert_eq!(s.combined(), 3000.02);
    }

    #[test]
    fn base_is_irrelevant_to_room_split() {
        assert_eq!(
            compute(2500.0, 4000.0).room_a,
            compute(1200.0, 4000.0).room_a
        );
        assert_eq!(compute(2500.0, 4000.0).other, 1500.0);
        assert_eq!(compute(1200.0, 4000.0).other, 2800.0);
    }

    #[test]
    fn round_and_parse_match_the_web_app() {
        assert_eq!(round2(1500.005), 1500.01);
        assert_eq!(round2(1425.005), 1425.01);
        assert_eq!(parse_amount("2,500.5"), Some(2500.5));
        assert_eq!(parse_amount(" ¥ 3000 "), Some(3000.0));
        assert_eq!(parse_amount(""), None);
        assert_eq!(parse_amount("."), None);
        assert_eq!(parse_amount("1.2.3"), None);
        assert_eq!(parse_amount("-5"), None);
        assert_eq!(parse_amount("abc"), None);
        // 超过上限：输入框里不会有大于十亿的房租，且大数会撑破金额格式的整数部分。
        assert_eq!(parse_amount("1000000000"), Some(1e9));
        assert_eq!(parse_amount("99999999999"), None);
    }
}
