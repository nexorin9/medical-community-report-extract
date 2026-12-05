//! 任务 18 —— 归并层归一化匹配（源证据：README「区域口径归并：别名精确 → 归一化 → 模型提议 → 人工」；
//! 定性：全半角/空白/书名号/括号纯单位后缀属于**书写差异**，不是口径差异，归一后仍要能指回原串）。
//!
//! 本模块是 merge 层自己的归一化实现，不复用 `extract::rows::normalize_label`：
//! 抽取层只做全半角与去空白，归并层还要剥括号单位后缀、去书名号，且必须保留原串作为命中证据。

/// 可剥离的括号纯单位后缀。
///
/// 只认「纯单位」：括号里写别的说明（如「含急诊」）时，那是有口径含义的限定语，
/// 必须原样保留，不能当书写噪声扔掉。
const PURE_UNITS: &[&str] = &[
    "人次", "人日", "人天", "床日", "人", "例", "例次", "次", "日", "床", "张", "台", "件",
    "份", "户", "家", "家次", "小时", "分钟", "平方米", "公里", "吨", "元", "万元", "亿元", "%",
];

/// 归一化后的表头：同时保留原串，命中依据能指回报表里的原始写法。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Normalized {
    /// 报表里的原串（不改写）。
    pub raw: String,
    /// 归一化串（全半角统一、去空白与书名号、剥括号纯单位后缀）。
    pub normalized: String,
}

impl Normalized {
    /// 从原串构造归一化结果。
    pub fn new(raw: &str) -> Self {
        Self {
            raw: raw.to_string(),
            normalized: normalize(raw),
        }
    }
}

/// 全半角统一 → 去空白/书名号 → 剥尾部括号纯单位后缀。
pub fn normalize(text: &str) -> String {
    let half_width: String = text
        .chars()
        .filter_map(|ch| {
            let code = ch as u32;
            if (0xFF01..=0xFF5E).contains(&code) {
                char::from_u32(code - 0xFEE0)
            } else if code == 0x3000 {
                Some(' ')
            } else {
                Some(ch)
            }
        })
        // U+00A0（不间断空格）等所有 Unicode 空白都算书写噪声；书名号也不参与口径。
        .filter(|ch| !ch.is_whitespace() && *ch != '《' && *ch != '》')
        .collect();

    strip_trailing_units(half_width)
}

/// 反复剥掉末尾的「(纯单位)」；括号内是非单位说明时立即停手。
fn strip_trailing_units(mut text: String) -> String {
    loop {
        let Some(close) = text.rfind(')') else {
            break;
        };
        if close + ')'.len_utf8() != text.len() {
            break;
        }
        let Some(open) = text[..close].rfind('(') else {
            break;
        };
        let inner = &text[open + '('.len_utf8()..close];
        if !PURE_UNITS.contains(&inner.trim()) {
            break;
        }
        text.truncate(open);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 全半角混排归一化且保留原串() {
        let n = Normalized::new("２０２６年１月 ＡＢＣ－１２３");
        assert_eq!(n.raw, "２０２６年１月 ＡＢＣ－１２３");
        assert_eq!(n.normalized, "2026年1月ABC-123");
    }

    #[test]
    fn 括号纯单位后缀可剥离() {
        let n = Normalized::new("门诊人次（人次）");
        assert_eq!(n.raw, "门诊人次（人次）");
        assert_eq!(n.normalized, "门诊人次");
        assert_eq!(normalize("住院收入（元）"), "住院收入");
        assert_eq!(normalize("床位使用率（％）"), "床位使用率");
    }

    #[test]
    fn 空格与不间断空格全部移除() {
        let n = Normalized::new("门 诊\u{00A0}人 次");
        assert_eq!(n.raw, "门 诊\u{00A0}人 次");
        assert_eq!(n.normalized, "门诊人次");
    }

    #[test]
    fn 括号内非单位说明不得剥离() {
        let n = Normalized::new("门诊人次（含急诊）");
        assert_eq!(n.raw, "门诊人次（含急诊）");
        assert_eq!(n.normalized, "门诊人次(含急诊)");
        assert_eq!(normalize("门诊人次（不含急诊）"), "门诊人次(不含急诊)");
    }
}
