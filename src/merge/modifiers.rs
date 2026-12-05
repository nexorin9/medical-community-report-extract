//! 任务 19 —— 归并层修饰词剥离（源证据：README「合计」「其中：门诊」这类行不是指标；
//! 定性：修饰词只可能是**表头前缀**，指标名内部出现的同名字样属于口径的一部分，不许改写）。
//!
//! 与 `normalize` 的分工：这里只处理「合计/小计/备注/其中/累计」这类汇总行标记，
//! 全半角与空白交给归一化层，保证修饰词剥离前后都能指回原串。

/// 只剥前缀的汇总行修饰词（固定集，不按语义猜）。
const PREFIX_MODIFIERS: &[&str] = &["合计", "小计", "备注", "其中", "累计"];

/// 修饰词剥离结果：原串、剥后串、剥到的修饰词。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stripped {
    /// 报表里的原串（不改写）。
    pub raw: String,
    /// 剥掉前缀修饰词与紧随其后的冒号后的指标名。
    pub stripped: String,
    /// 命中的前缀修饰词；未命中为 `None`。
    pub modifier: Option<String>,
}

/// 仅当修饰词出现在**开头**时才剥离；「其中」出现在指标名中间一律保留。
pub fn strip_modifier(text: &str) -> Stripped {
    let trimmed = text.trim();
    for modifier in PREFIX_MODIFIERS {
        let Some(rest) = trimmed.strip_prefix(modifier) else {
            continue;
        };
        // 「其中：门诊」这类写法：冒号属于修饰词标记，不属于指标名。
        let rest = rest
            .strip_prefix('：')
            .or_else(|| rest.strip_prefix(':'))
            .unwrap_or(rest)
            .trim();
        if !rest.is_empty() {
            return Stripped {
                raw: text.to_string(),
                stripped: rest.to_string(),
                modifier: Some((*modifier).to_string()),
            };
        }
    }
    Stripped {
        raw: text.to_string(),
        stripped: trimmed.to_string(),
        modifier: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 修饰词组合其中门诊只剥前缀() {
        let s = strip_modifier("其中：门诊诊疗人次");
        assert_eq!(s.raw, "其中：门诊诊疗人次");
        assert_eq!(s.stripped, "门诊诊疗人次");
        assert_eq!(s.modifier.as_deref(), Some("其中"));
    }

    #[test]
    fn 修饰词在中间不剥() {
        let s = strip_modifier("门诊合计人次");
        assert_eq!(s.stripped, "门诊合计人次");
        assert_eq!(s.modifier, None);
    }

    #[test]
    fn 含修饰词的正常指标名不被剥() {
        // 病种名里带「其中」是口径的一部分，不是汇总行标记。
        let s = strip_modifier("重症其中死亡例数");
        assert_eq!(s.stripped, "重症其中死亡例数");
        assert_eq!(s.modifier, None);
        assert_eq!(strip_modifier("累计住院人次").modifier.as_deref(), Some("累计"));
        assert_eq!(strip_modifier("备注：退件").modifier.as_deref(), Some("备注"));
    }
}
