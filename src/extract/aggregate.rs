//! 合计行剔除（对应任务 15：合计行剔除）。
//!
//! 源产品代码证据：报送表末尾常跟「合计」「小计」「备注」「其中：门诊」
//! 这类行，它们不是指标目录里的指标，若混进指标行就会把汇总数重复计一遍；
//! `rows.rs` 现有的「目录即白名单」能挡住大部分，但挡不住恰好与目录同名的
//! 行，且挡住后没有留痕。
//!
//! 定性：**改写**。命中前缀的行从表体剔除并**返回依据词**写进 `audit.csv`，
//! 不静默丢弃；判断只看首格文字，避免把正文里的数字行误剔。

/// 合计行的固定前缀（不新增临时前缀）。
pub const AGGREGATE_PREFIXES: [&str; 4] = ["合计", "小计", "备注", "其中"];

/// 首格是不是合计 / 小计 / 备注 / 其中行。
///
/// 兼容「合计 一百二十」这类文字数字写法：只看其起始的依据词，不解析后面的数。
pub fn is_aggregate_row(first_cell: &str) -> bool {
    let text = first_cell.trim();
    if text.is_empty() {
        return false;
    }
    AGGREGATE_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

/// 从表体里剔除合计行，返回每条被剔除行的依据词（供 audit 留痕）。
///
/// 保留行的相对顺序不变；依据词取命中到的那个前缀，追加在原文前方便定位。
pub fn strip_aggregate(rows: &mut Vec<Vec<String>>) -> Vec<String> {
    let mut reasons = Vec::new();
    rows.retain(|row| {
        let first = row.first().map(|s| s.trim()).unwrap_or("");
        let Some(prefix) = AGGREGATE_PREFIXES
            .iter()
            .find(|prefix| first.starts_with(**prefix))
        else {
            return true;
        };
        reasons.push(format!("剔除「{}」行：{}", prefix, first));
        false
    });
    reasons
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn 合计行含空列也被剔除并留依据() {
        let mut rows = vec![row(&["合计", "", "120"]), row(&["门诊人次", "人次", "12"])];
        let reasons = strip_aggregate(&mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "门诊人次");
        assert!(reasons.len() == 1 && reasons[0].contains("合计"));
    }

    #[test]
    fn 备注行带单位说明按前缀剔除() {
        assert!(is_aggregate_row("备注（单位：人次）"));
        assert!(is_aggregate_row("合计 一百二十"));
        assert!(!is_aggregate_row("门诊诊疗人次"));
    }

    #[test]
    fn 其中行在表体中间剔除且其余顺序不变() {
        let mut rows = vec![
            row(&["门诊人次", "12"]),
            row(&["其中：门诊手术", "3"]),
            row(&["住院人次", "8"]),
        ];
        let reasons = strip_aggregate(&mut rows);
        assert_eq!(reasons.len(), 1);
        assert_eq!(
            rows.iter().map(|r| r[0].as_str()).collect::<Vec<_>>(),
            vec!["门诊人次", "住院人次"]
        );
    }

    #[test]
    fn 正常数据行不误剔() {
        let mut rows = vec![row(&["门诊人次", "12"]), row(&[""]), row(&["小计", "1"])];
        let reasons = strip_aggregate(&mut rows);
        assert_eq!(rows.len(), 2);
        assert_eq!(reasons.len(), 1);
        assert_eq!(rows[0][0], "门诊人次");
    }
}
