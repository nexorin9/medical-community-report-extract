//! 溯源记录生成（任务 23）。
//!
//! 「每个数字都写着取自哪个文件第几页」是产品的安全底线（规则 R1/R2）：
//! record_id = sha256(file_sha256|page|table_index|row|col|raw_text)。
//! 溯源完整率必须 100%，缺任一项即拒判不入汇总；跨页续表同时写 page 与
//! page_end，两页都留痕，不覆盖任一页；被拒判的记录也留痕，不静默丢弃。
//!
//! 定性：**新建**（在 rows.rs 的最小 record_id 之上补齐完整性与续表留痕）。

use sha2::{Digest, Sha256};

use crate::model::{fallback_reason, ProvenanceRecord};

/// 溯源必填项：缺任一项即拒判。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvenanceIssue {
    /// 缺文件 sha256。
    MissingFileSha,
    /// 缺原文片段。
    MissingSnippet,
    /// 缺定位矩形。
    MissingBbox,
    /// 页码为 0。
    MissingPage,
    /// metric_id 为空。
    MissingMetricId,
}

impl ProvenanceIssue {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProvenanceIssue::MissingFileSha => "missing_file_sha256",
            ProvenanceIssue::MissingSnippet => "missing_snippet",
            ProvenanceIssue::MissingBbox => "missing_page_pt_bbox",
            ProvenanceIssue::MissingPage => "missing_page",
            ProvenanceIssue::MissingMetricId => "missing_metric_id",
        }
    }
}

/// 溯源记录主键：同一份文件同一格永远得到同一个 id。
pub fn record_id(
    file_sha256: &str,
    page: u32,
    table_index: usize,
    row: usize,
    col: usize,
    raw_text: &str,
) -> String {
    let mut hasher = Sha256::new();
    for part in [
        file_sha256,
        "|",
        &page.to_string(),
        "|",
        &table_index.to_string(),
        "|",
        &row.to_string(),
        "|",
        &col.to_string(),
        "|",
        raw_text,
    ] {
        hasher.update(part.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

/// 检查一条溯源记录是否完整，返回所有缺失项（空 = 完整）。
pub fn completeness_issues(rec: &ProvenanceRecord) -> Vec<ProvenanceIssue> {
    let mut issues = Vec::new();
    if rec.file_sha256.trim().is_empty() {
        issues.push(ProvenanceIssue::MissingFileSha);
    }
    if rec.snippet.trim().is_empty() {
        issues.push(ProvenanceIssue::MissingSnippet);
    }
    if rec.page_pt_bbox.trim().is_empty() {
        issues.push(ProvenanceIssue::MissingBbox);
    }
    if rec.page == 0 {
        issues.push(ProvenanceIssue::MissingPage);
    }
    if rec.metric_id.trim().is_empty() {
        issues.push(ProvenanceIssue::MissingMetricId);
    }
    issues
}

/// 一批溯源记录的完整率（0.0–1.0）。
pub fn completeness_rate(records: &[ProvenanceRecord]) -> f64 {
    if records.is_empty() {
        return 1.0;
    }
    let complete = records.iter().filter(|r| completeness_issues(r).is_empty()).count();
    complete as f64 / records.len() as f64
}

/// 跨页续表：把末页写进 page_end，两页都留痕。
pub fn with_continuation(mut rec: ProvenanceRecord, page_end: u32) -> ProvenanceRecord {
    rec.page_end = Some(page_end);
    rec
}

/// 写一条拒判留痕：把缺项写进 detail，供 needs_reprocess.csv 用。
pub fn rejection_detail(rec: &ProvenanceRecord, issues: &[ProvenanceIssue]) -> String {
    let list = issues.iter().map(|i| i.as_str()).collect::<Vec<_>>().join("、");
    format!(
        "记录 {}（{} 第 {} 页）溯源不完整：{}；不进汇总、不猜数",
        rec.record_id, rec.file_name, rec.page, list
    )
}

/// 降级行也要留痕：固定 reason + action。
pub fn fallback_action(reason: &str) -> &'static str {
    match reason {
        fallback_reason::NO_TABLE => "交回成员单位重处理：这一页没检出表格，需重新导出带表格线的 PDF",
        fallback_reason::NO_DATA_COLUMN => "人工确认口径：认不出数值列，需专员指定期间列后重跑",
        fallback_reason::UNREADABLE_PAGE => "交回成员单位重处理：这一页读不出来，需重新导出可复制文字的 PDF",
        fallback_reason::BAD_ENCODING => "交回成员单位重处理：这一页有乱码，需重新导出 PDF 后重报",
        fallback_reason::AMBIGUOUS_MEMBER => "人工确认归属：成员单位编码缺失或有歧义，不猜、确认后重跑",
        _ => "人工确认后再重跑",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec() -> ProvenanceRecord {
        ProvenanceRecord {
            record_id: "x".to_string(),
            period: "2026-01".to_string(),
            member_code: "M001".to_string(),
            template_version: "v1".to_string(),
            metric_id: "M001".to_string(),
            file_name: "a.pdf".to_string(),
            file_sha256: "abc".to_string(),
            page: 1,
            table_index: 0,
            row: 2,
            col: 3,
            page_pt_bbox: "1.0;2.0;3.0;4.0".to_string(),
            snippet: "12,480".to_string(),
            extract_path: "cell_text".to_string(),
            confidence: "1.00".to_string(),
            page_end: None,
        }
    }

    #[test]
    fn record_id稳定且随格变化() {
        let a = record_id("abc", 2, 0, 3, 1, "12,480");
        let b = record_id("abc", 2, 0, 3, 1, "12,480");
        let c = record_id("abc", 2, 0, 4, 1, "12,480");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn 完整记录无缺失项() {
        assert!(completeness_issues(&rec()).is_empty());
        assert_eq!(completeness_rate(&[rec(), rec()]), 1.0);
    }

    #[test]
    fn 缺任一项被拒判() {
        let mut r = rec();
        r.snippet.clear();
        let issues = completeness_issues(&r);
        assert!(issues.contains(&ProvenanceIssue::MissingSnippet));
        assert_eq!(completeness_rate(&[rec(), r]), 0.5);
    }

    #[test]
    fn 跨页续表保留末页() {
        let r = with_continuation(rec(), 3);
        assert_eq!(r.page, 1);
        assert_eq!(r.page_end, Some(3));
    }

    #[test]
    fn 拒判留痕点名缺项() {
        let mut r = rec();
        r.page_pt_bbox.clear();
        let issues = completeness_issues(&r);
        let detail = rejection_detail(&r, &issues);
        assert!(detail.contains("missing_page_pt_bbox"));
        assert!(detail.contains("不进汇总"));
    }

    #[test]
    fn 五类降级都有动作() {
        for reason in [
            fallback_reason::NO_TABLE,
            fallback_reason::NO_DATA_COLUMN,
            fallback_reason::UNREADABLE_PAGE,
            fallback_reason::BAD_ENCODING,
            fallback_reason::AMBIGUOUS_MEMBER,
        ] {
            assert!(!fallback_action(reason).is_empty());
        }
    }
}
