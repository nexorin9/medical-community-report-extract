//! 抽取层：把一份报送 PDF 变成「带原文锚点的指标行」。
//!
//! 分三段，与抽取内核的主路径一致：
//! 1. `classify` / `quality` —— 判定文档类型与哪些页读不出（读不出就退单，留空不猜数）；
//! 2. `positions` / `tables` / `cellbind` / `header` / `rowspan` / `crosspage` /
//!    `vertical` / `columns` / `aggregate` —— 位置感知、三模表格检出、格级绑定、
//!    表头层级、合并单元格还原、跨页续表、竖排剔除、数值归一与合计行剔除；
//! 3. `rows` —— 把表格行绑成带坐标锚点的指标行，并留 `fallback` 降级证据。
//!
//! 源产品代码证据与定性见各子模块顶部 `//!`；本层整体为**改写**
//! （只改调用侧策略，内核的检出与文本质量判定原样复用）。

pub mod aggregate;
pub mod cellbind;
pub mod classify;
pub mod columns;
pub mod crosspage;
pub mod header;
pub mod positions;
pub mod quality;
pub mod rows;
pub mod rowspan;
pub mod tables;
pub mod vertical;

use crate::model::fallback_reason;

/// 抽取降级留痕（对应任务 16：降级路径）。
///
/// 一张表抽不动时**不静默**：记下页、表序号、固定原因、细节与给专员的动作，
/// 由调用方收进 `Vec` 统一写审计。原因只取 `model::fallback_reason` 的五个
/// 固定值，不新增临时原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackRecord {
    /// 页码（1 起）。
    pub page: u32,
    /// 该页内的表序号（0 起）。
    pub table_index: usize,
    /// 固定原因（`fallback_reason`）。
    pub reason: String,
    /// 机器可读细节（为什么降级）。
    pub detail: String,
    /// 给专员的人话动作（退给谁、做什么）。
    pub action: String,
}

/// 五个固定降级原因，顺序稳定，供校验与导出表头使用。
pub fn fallback_reasons() -> [&'static str; 5] {
    [
        fallback_reason::NO_TABLE,
        fallback_reason::NO_DATA_COLUMN,
        fallback_reason::UNREADABLE_PAGE,
        fallback_reason::BAD_ENCODING,
        fallback_reason::AMBIGUOUS_MEMBER,
    ]
}

/// 原因串是不是五个固定值之一。
pub fn is_known_fallback_reason(reason: &str) -> bool {
    fallback_reasons().contains(&reason)
}

/// 记一条降级记录；未知原因也照实保留，不改写、不静默吞掉。
pub fn record_fallback(
    page: u32,
    table_index: usize,
    reason: &str,
    detail: impl Into<String>,
    action: impl Into<String>,
) -> FallbackRecord {
    FallbackRecord {
        page,
        table_index,
        reason: reason.to_string(),
        detail: detail.into(),
        action: action.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 降级原因固定为五个值() {
        assert_eq!(
            fallback_reasons(),
            [
                "no_table",
                "no_data_column",
                "unreadable_page",
                "bad_encoding",
                "ambiguous_member"
            ]
        );
        assert_eq!(fallback_reason::NO_TABLE, "no_table");
        assert!(is_known_fallback_reason(fallback_reason::BAD_ENCODING));
        assert!(!is_known_fallback_reason("临时原因"));
    }

    #[test]
    fn 单条失败不中断用向量收集全部记录() {
        let failures = [
            (1u32, 0usize, fallback_reason::NO_TABLE),
            (2, 1, fallback_reason::BAD_ENCODING),
            (3, 0, fallback_reason::UNREADABLE_PAGE),
        ];
        let records: Vec<FallbackRecord> = failures
            .iter()
            .map(|(page, index, reason)| {
                record_fallback(*page, *index, reason, "该页没有可抽的指标表", "退回复核")
            })
            .collect();
        assert_eq!(records.len(), 3);
        assert_eq!(records[0].page, 1);
        assert_eq!(records[1].table_index, 1);
        assert_eq!(records[2].reason, fallback_reason::UNREADABLE_PAGE);
        assert!(records.iter().all(|r| is_known_fallback_reason(&r.reason)));
    }
}
