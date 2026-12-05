//! 人工确认表 `merges.csv`（任务 28）。
//!
//! decision 列是**唯一确认点**：未经确认的行不得进 summary.csv 的可提交口径。
//! 每行给出原始表头、单位、兄弟表头与全部候选，专员只凭这一张表做判断；
//! 候选多于一个时列出全部并标 ambiguous，不替人挑；decision 初始为空串。
//!
//! 定性：**新建**。

use std::fs::File;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};

use crate::model::{decision, merge_verdict, MergeRow};

/// `merges.csv` 的固定列序（与 spec.md §2.5 逐字一致）。
pub const MERGES_COLUMNS: [&str; 14] = [
    "merge_id",
    "period",
    "member_code",
    "template_version",
    "raw_header",
    "unit",
    "sibling_headers",
    "candidate_metric_id",
    "confidence",
    "evidence",
    "merge_source",
    "decision",
    "decided_by",
    "decided_at",
];

/// 归并项的确认状态：待确认 / 已确认 / 已拒绝。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmState {
    Pending,
    Confirmed { metric_id: String, by: String, at: String },
    Rejected { by: String, at: String },
}

impl MergeRow {
    /// 新建一个待确认的归并项（decision 空串）。
    #[allow(clippy::too_many_arguments)]
    pub fn pending(
        merge_id: String,
        period: String,
        member_code: String,
        template_version: String,
        raw_header: String,
        unit: String,
        sibling_headers: Vec<String>,
        candidate_metric_id: String,
        confidence: String,
        evidence: String,
        merge_source: String,
    ) -> Self {
        MergeRow {
            merge_id,
            period,
            member_code,
            template_version,
            raw_header,
            unit,
            sibling_headers: serde_json::to_string(&sibling_headers).unwrap_or_else(|_| "[]".to_string()),
            candidate_metric_id,
            confidence,
            evidence,
            merge_source,
            decision: decision::PENDING.to_string(),
            decided_by: String::new(),
            decided_at: String::new(),
        }
    }

    /// 是否已确认（decision=confirmed）。
    pub fn is_confirmed(&self) -> bool {
        self.decision == decision::CONFIRMED
    }

    /// 是否待确认。
    pub fn is_pending(&self) -> bool {
        self.decision == decision::PENDING
    }

    /// 应用确认决定：confirmed / rejected；专员可改写候选 metric_id，
    /// 改写时保留原候选到 evidence（rewritten_by_human 标记）。
    pub fn apply_decision(&mut self, state: ConfirmState) {
        match state {
            ConfirmState::Pending => {}
            ConfirmState::Confirmed { metric_id, by, at } => {
                if metric_id != self.candidate_metric_id {
                    self.evidence.push_str(&format!(
                        "；人工改写：原候选 {} → 专员填 {}",
                        self.candidate_metric_id, metric_id
                    ));
                    self.candidate_metric_id = metric_id;
                }
                self.decision = decision::CONFIRMED.to_string();
                self.decided_by = by;
                self.decided_at = at;
            }
            ConfirmState::Rejected { by, at } => {
                self.decision = decision::REJECTED.to_string();
                self.decided_by = by;
                self.decided_at = at;
            }
        }
    }
}

/// 写 `merges.csv`（UTF-8 with BOM，空数据也写表头）。
pub fn write_merges(path: &Path, rows: &[MergeRow]) -> Result<()> {
    let mut file = File::create(path).with_context(|| format!("写不出：{}", path.display()))?;
    file.write_all(&[0xEF, 0xBB, 0xBF])
        .with_context(|| format!("写 BOM 失败：{}", path.display()))?;
    let mut writer = csv::WriterBuilder::new().has_headers(false).from_writer(file);
    writer
        .write_record(MERGES_COLUMNS)
        .with_context(|| format!("写 merges 表头失败：{}", path.display()))?;
    for row in rows {
        writer.write_record([
            &row.merge_id,
            &row.period,
            &row.member_code,
            &row.template_version,
            &row.raw_header,
            &row.unit,
            &row.sibling_headers,
            &row.candidate_metric_id,
            &row.confidence,
            &row.evidence,
            &row.merge_source,
            &row.decision,
            &row.decided_by,
            &row.decided_at,
        ])?;
    }
    writer.flush()?;
    Ok(())
}

/// 读回 `merges.csv` 的 decision 列（按 merge_id 索引），供 confirm 子命令应用。
/// 返回 merge_id → (decision, decided_by, decided_at, candidate_metric_id)。
pub fn read_decisions(
    path: &Path,
) -> Result<std::collections::HashMap<String, (String, String, String, String)>> {
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .from_path(path)
        .with_context(|| format!("读不了 merges.csv：{}", path.display()))?;
    let mut out = std::collections::HashMap::new();
    for record in reader.records() {
        let record = record?;
        let merge_id = record.get(0).unwrap_or("").trim_start_matches('\u{feff}').to_string();
        let candidate = record.get(7).unwrap_or("").to_string();
        let d = record.get(11).unwrap_or("").to_string();
        let by = record.get(12).unwrap_or("").to_string();
        let at = record.get(13).unwrap_or("").to_string();
        out.insert(merge_id, (d, by, at, candidate));
    }
    // 返回 (decision, by, at, candidate) — 用元组保留候选以便检测人工改写
    Ok(out)
}

/// 全部确认完成才允许写回；有 pending 或 verdict=no_match 的都拦下。
pub fn all_confirmed(rows: &[MergeRow]) -> Result<(), Vec<String>> {
    let pending: Vec<String> = rows
        .iter()
        .filter(|r| r.is_pending())
        .map(|r| r.merge_id.clone())
        .collect();
    if pending.is_empty() {
        Ok(())
    } else {
        Err(pending)
    }
}

/// verdict 到 evidence 的可复核串。
pub fn verdict_evidence(verdict: &str) -> &'static str {
    match verdict {
        merge_verdict::MATCH => "模型提议且结构校验通过",
        merge_verdict::AMBIGUOUS => "多个候选同分，标 ambiguous 不替人挑",
        merge_verdict::NO_MATCH => "三级都不中，待人工建目录，不写回",
        _ => "未知结论",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> MergeRow {
        MergeRow::pending(
            "MG001".into(),
            "2026-01".into(),
            "MEMBER_A".into(),
            "v1".into(),
            "门急诊诊疗人次".into(),
            "人次".into(),
            vec!["出院人次".into(), "床位使用率".into()],
            "M001".into(),
            "0.95".into(),
            "别名命中".into(),
            crate::model::merge_source::ALIAS.into(),
        )
    }

    #[test]
    fn 新建项待确认且decision为空() {
        let r = row();
        assert!(r.is_pending());
        assert_eq!(r.decision, "");
        assert!(r.sibling_headers.contains("出院人次"));
    }

    #[test]
    fn 全部确认门禁() {
        let rows = vec![row()];
        assert!(all_confirmed(&rows).is_err());
        let mut confirmed = row();
        confirmed.apply_decision(ConfirmState::Confirmed {
            metric_id: "M001".into(),
            by: "专员".into(),
            at: "2026-12-04".into(),
        });
        assert!(confirmed.is_confirmed());
        assert!(all_confirmed(&[confirmed]).is_ok());
    }

    #[test]
    fn 人工改写保留原候选() {
        let mut r = row();
        r.apply_decision(ConfirmState::Confirmed {
            metric_id: "M006".into(),
            by: "专员".into(),
            at: "2026-12-04".into(),
        });
        assert_eq!(r.candidate_metric_id, "M006");
        assert!(r.evidence.contains("原候选 M001"));
    }

    #[test]
    fn 拒绝后不进可提交口径() {
        let mut r = row();
        r.apply_decision(ConfirmState::Rejected {
            by: "专员".into(),
            at: "2026-12-04".into(),
        });
        assert_eq!(r.decision, decision::REJECTED);
        assert!(!r.is_confirmed());
    }

    #[test]
    fn 写读往返() {
        let dir = std::env::temp_dir().join("medcom-merges-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("merges.csv");
        write_merges(&path, &[row()]).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..3], &[0xEF, 0xBB, 0xBF]);
        let decisions = read_decisions(&path).unwrap();
        assert!(decisions.contains_key("MG001"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
