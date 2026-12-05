//! 三路取数一致性比对（任务 35）——同一份报送在三条路上应逐字段相等。
//!
//! 证据：三路适配器共用 `SubmissionRecord`，`source_kind` 标明来源但不属于报送内容。
//! 定性：比对只覆盖报送内容六字段；`source_kind` / `local_path` 是通路差异，
//! 不能拿来判断一致性。差异逐字段列出，不静默合并、不替人拍板。

use crate::model::SubmissionRecord;

/// 参与一致性比对的六个报送内容字段（固定顺序）。
pub const COMPARED_FIELDS: [&str; 6] = [
    "member_code",
    "period",
    "template_version",
    "file_name",
    "sha256",
    "submitted_at",
];

/// 逐字段比对，返回 `(字段名, a 的值, b 的值)` 的差异列表。
pub fn compare(a: &SubmissionRecord, b: &SubmissionRecord) -> Vec<(&'static str, String, String)> {
    let pairs: [(&'static str, &str, &str); 6] = [
        ("member_code", &a.member_code, &b.member_code),
        ("period", &a.period, &b.period),
        ("template_version", &a.template_version, &b.template_version),
        ("file_name", &a.file_name, &b.file_name),
        ("sha256", &a.sha256, &b.sha256),
        ("submitted_at", &a.submitted_at, &b.submitted_at),
    ];
    pairs
        .into_iter()
        .filter(|(_, x, y)| x != y)
        .map(|(name, x, y)| (name, x.to_string(), y.to_string()))
        .collect()
}

/// 一次一致性判定：比过几个字段、差在哪些字段。
#[derive(Debug, Clone)]
pub struct ConformanceResult {
    pub compared_fields: usize,
    pub diff_fields: Vec<(&'static str, String, String)>,
}

impl ConformanceResult {
    /// 逐字段相等。
    pub fn is_conformant(&self) -> bool {
        self.diff_fields.is_empty()
    }
}

/// 比对两个来源的同一份报送。
pub fn conformance_check(a: &SubmissionRecord, b: &SubmissionRecord) -> ConformanceResult {
    ConformanceResult {
        compared_fields: COMPARED_FIELDS.len(),
        diff_fields: compare(a, b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::{db_view, dir_drop, platform_read};
    use crate::model::source_kind;

    fn sample(kind: &str) -> SubmissionRecord {
        SubmissionRecord {
            member_code: "MEMBER_A".to_string(),
            member_name: String::new(),
            period: "2026-01".to_string(),
            template_version: "v1".to_string(),
            file_name: "a.pdf".to_string(),
            sha256: "abc123".to_string(),
            source_kind: kind.to_string(),
            submitted_at: "1700000000".to_string(),
            local_path: format!("/tmp/{}", kind),
        }
    }

    #[test]
    fn 三路样例逐字段相等() {
        let a = sample(source_kind::DIR_DROP);
        let b = sample(source_kind::DB_VIEW);
        let c = sample(source_kind::PLATFORM_API);
        let ab = conformance_check(&a, &b);
        let bc = conformance_check(&b, &c);
        assert_eq!(ab.compared_fields, 6);
        assert_eq!(ab.diff_fields.len(), 0);
        assert!(bc.is_conformant());
    }

    #[test]
    fn 六个字段任一不同都能抓到() {
        let base = sample(source_kind::DIR_DROP);
        let cases = [
            ("member_code", "MEMBER_B"),
            ("period", "2026-02"),
            ("template_version", "v2"),
            ("file_name", "b.pdf"),
            ("sha256", "deadbeef"),
            ("submitted_at", "1700000001"),
        ];
        for (field, changed) in cases {
            let mut other = base.clone();
            match field {
                "member_code" => other.member_code = changed.to_string(),
                "period" => other.period = changed.to_string(),
                "template_version" => other.template_version = changed.to_string(),
                "file_name" => other.file_name = changed.to_string(),
                "sha256" => other.sha256 = changed.to_string(),
                "submitted_at" => other.submitted_at = changed.to_string(),
                _ => unreachable!(),
            }
            let expected = match field {
                "member_code" => base.member_code.as_str(),
                "period" => base.period.as_str(),
                "template_version" => base.template_version.as_str(),
                "file_name" => base.file_name.as_str(),
                "sha256" => base.sha256.as_str(),
                "submitted_at" => base.submitted_at.as_str(),
                _ => unreachable!(),
            };
            let diffs = compare(&base, &other);
            assert_eq!(diffs.len(), 1, "字段 {} 必须被抓到", field);
            assert_eq!(diffs[0].0, field);
            assert_eq!(diffs[0].1, expected);
            assert_eq!(diffs[0].2, changed);
        }
    }

    #[test]
    fn 目录投递失败路径点名目录() {
        let msg = dir_drop::empty_dir_message(std::path::Path::new("/tmp/inbox/2026-01"));
        assert!(msg.contains("/tmp/inbox/2026-01"));
        assert!(dir_drop::oversize_check(dir_drop::MAX_FILE_BYTES + 1).is_some());
    }

    #[test]
    fn 只读视图失败路径点名列名() {
        let missing = db_view::validate_columns(&["member_code".to_string()]).unwrap_err();
        assert!(matches!(missing, db_view::DbViewError::MissingColumn { .. }));
        assert!(missing.to_string().contains("member_name"));
    }

    #[test]
    fn 平台接口失败路径立即失败不重试() {
        assert_eq!(platform_read::classify_status(403), platform_read::ReadOutcome::Fail);
        assert_eq!(platform_read::classify_status(429), platform_read::ReadOutcome::Retry);
    }
}
