//! 汇总引擎（任务 24）：成员 × 指标矩阵，同成员多版本取最新。
//!
//! - 同一 member_code 多份件按 submitted_at 取最新一份进汇总，其余进
//!   「同成员多版本」清单，不静默丢弃；
//! - 缺 member_code 的件不进矩阵，进歧义清单（不猜）；
//! - 指标在当期目录里没有的，不进矩阵，进「指标未建目录」清单。
//!
//! 定性：**新建**。

use std::collections::{BTreeMap, HashMap};

use crate::model::{MetricRow, ReprocessRecord};

/// 一份候选报送件（携带归属版本信息）。
#[derive(Debug, Clone)]
pub struct SubmissionMeta {
    pub member_code: String,
    pub member_name: String,
    pub submitted_at: String,
    pub file_name: String,
    pub sha256: String,
    pub has_catalog_metric: bool,
}

/// 汇总结果：进矩阵的指标行 + 不含歧义的两类清单。
#[derive(Debug, Default)]
pub struct SummaryResult {
    /// 成员 × 指标矩阵的行（去重取最新后）。
    pub rows: Vec<MetricRow>,
    /// 同成员多版本（被取代的版本）。
    pub superseded: Vec<SubmissionMeta>,
    /// 歧义件（缺 member_code）。
    pub ambiguous: Vec<SubmissionMeta>,
    /// 指标未建目录件。
    pub no_catalog_metric: Vec<SubmissionMeta>,
}

/// 按 member_code 选最新一份（submitted_at 字典序最大即最新，ISO8601）。
///
/// 返回 (保留的文件 sha256 集合, 被取代的 meta)。
pub fn select_latest(submissions: &[SubmissionMeta]) -> (HashMap<String, String>, Vec<SubmissionMeta>) {
    let mut latest: HashMap<String, (String, String)> = HashMap::new(); // code -> (submitted_at, sha)
    let mut superseded = Vec::new();
    for s in submissions {
        if s.member_code.trim().is_empty() {
            continue;
        }
        match latest.get(&s.member_code) {
            Some((best_at, _)) if best_at >= &s.submitted_at => {
                superseded.push(s.clone());
            }
            _ => {
                if let Some((old_at, old_sha)) = latest.insert(
                    s.member_code.clone(),
                    (s.submitted_at.clone(), s.sha256.clone()),
                ) {
                    superseded.push(SubmissionMeta {
                        sha256: old_sha,
                        submitted_at: old_at,
                        ..s.clone()
                    });
                }
            }
        }
    }
    let keep: HashMap<String, String> = latest
        .into_iter()
        .map(|(code, (_, sha))| (code, sha))
        .collect();
    (keep, superseded)
}

/// 从指标行 + 版本元数据构建汇总矩阵。
pub fn summarize(rows: &[MetricRow], submissions: &[SubmissionMeta]) -> SummaryResult {
    let mut result = SummaryResult::default();

    // 1. 歧义件与未建目录件
    for s in submissions {
        if s.member_code.trim().is_empty() {
            result.ambiguous.push(s.clone());
        } else if !s.has_catalog_metric {
            result.no_catalog_metric.push(s.clone());
        }
    }

    // 2. 同成员多版本：按 (member_code, sha256) 取最新
    let (keep, superseded) = select_latest(submissions);
    result.superseded = superseded;

    // 3. 进矩阵：只保留最新版本、有归属的行，成员 × 指标去重。
    //    冗余版本（keep 里没有的 member_code）整组不进；歧义件已在第 1 步单列。
    let mut seen: BTreeMap<(String, String), MetricRow> = BTreeMap::new();
    for row in rows {
        if !keep.contains_key(&row.member_code) {
            continue;
        }
        seen.entry((row.member_code.clone(), row.metric_id.clone()))
            .or_insert_with(|| row.clone());
    }
    result.rows = seen.into_values().collect();
    result.rows.sort_by(|a, b| {
        a.member_code
            .cmp(&b.member_code)
            .then(a.metric_id.cmp(&b.metric_id))
    });
    result
}

/// 把被取代版本与歧义件写进 needs_reprocess.csv。
pub fn reprocess_extras(result: &SummaryResult, period: &str) -> Vec<ReprocessRecord> {
    let mut out = Vec::new();
    for s in &result.superseded {
        out.push(ReprocessRecord {
            period: period.to_string(),
            member_code: s.member_code.clone(),
            file_name: s.file_name.clone(),
            sha256: s.sha256.clone(),
            page: 0,
            reason: "same_member_multiversion".to_string(),
            detail: format!("同一成员 {} 报了多份件，本份提交时间 {} 较早，未进汇总", s.member_code, s.submitted_at),
            action: "保留最新一份，这份请成员单位确认是否作废".to_string(),
        });
    }
    for s in &result.ambiguous {
        out.push(ReprocessRecord {
            period: period.to_string(),
            member_code: String::new(),
            file_name: s.file_name.clone(),
            sha256: s.sha256.clone(),
            page: 0,
            reason: crate::model::fallback_reason::AMBIGUOUS_MEMBER.to_string(),
            detail: "缺成员单位编码，无法归属，不猜".to_string(),
            action: "人工确认这份件属于哪个成员单位后重跑".to_string(),
        });
    }
    for s in &result.no_catalog_metric {
        out.push(ReprocessRecord {
            period: period.to_string(),
            member_code: s.member_code.clone(),
            file_name: s.file_name.clone(),
            sha256: s.sha256.clone(),
            page: 0,
            reason: "metric_not_in_catalog".to_string(),
            detail: "该件指标未建目录，不进汇总矩阵".to_string(),
            action: "信息科在指标目录补建对应指标后重跑".to_string(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(code: &str, at: &str, sha: &str) -> SubmissionMeta {
        SubmissionMeta {
            member_code: code.to_string(),
            member_name: format!("成员{}", code),
            submitted_at: at.to_string(),
            file_name: format!("{}.pdf", sha),
            sha256: sha.to_string(),
            has_catalog_metric: true,
        }
    }

    #[test]
    fn 同成员取最新() {
        let subs = vec![
            meta("A", "2026-01-05", "old"),
            meta("A", "2026-01-10", "new"),
            meta("B", "2026-01-08", "b"),
        ];
        let (keep, superseded) = select_latest(&subs);
        assert_eq!(keep.get("A").unwrap(), "new");
        assert_eq!(keep.get("B").unwrap(), "b");
        assert_eq!(superseded.len(), 1);
        assert_eq!(superseded[0].sha256, "old");
    }

    #[test]
    fn 缺编码进歧义清单() {
        let mut s = meta("", "2026-01-01", "x");
        let subs = vec![s.clone()];
        let result = summarize(&[], &subs);
        assert_eq!(result.ambiguous.len(), 1);
        s.member_code = "A".into();
        let subs2 = vec![s];
        assert!(summarize(&[], &subs2).ambiguous.is_empty());
    }

    #[test]
    fn 未建目录单独列出() {
        let mut s = meta("A", "2026-01-01", "x");
        s.has_catalog_metric = false;
        let result = summarize(&[], &[s]);
        assert_eq!(result.no_catalog_metric.len(), 1);
    }

    #[test]
    fn 歧义件写进退单清单() {
        let result = summarize(&[], &[meta("", "2026-01-01", "x")]);
        let extras = reprocess_extras(&result, "2026-01");
        assert_eq!(extras.len(), 1);
        assert_eq!(extras[0].reason, crate::model::fallback_reason::AMBIGUOUS_MEMBER);
        assert!(!extras[0].action.is_empty());
    }
}
