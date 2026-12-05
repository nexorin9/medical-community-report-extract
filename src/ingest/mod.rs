//! 取数适配层（任务 31）——三路取数对外只暴露统一内部结构。
//!
//! 证据：README「只处理机构级运营指标，内部结构里也没有患者维度」与「取数形态」
//! 三路（文件投递 / 只读视图 / 正式接口）。定性：trait 只规定「列出当期报送清单」一件事，
//! 三路差异（文件去重、视图权限、平台分页）全部封在各自适配器里，上游只见
//! [`crate::model::SubmissionRecord`]，不见任何患者明细字段。

use anyhow::Result;

pub mod conformance;
pub mod db_view;
pub mod dir_drop;
pub mod platform_read;

pub use conformance::{compare, conformance_check, ConformanceResult};
pub use db_view::{DbRow, DbViewError, DbViewSource, RetryPolicy, MAX_RETRIES};
pub use dir_drop::{DirDropOutcome, DirDropSource, SkippedFile, MAX_FILE_BYTES};
pub use platform_read::{PlatformReadOutcome, PlatformReadSource, ReadOutcome};

use crate::model::SubmissionRecord;

/// 取数来源：只做一件事——列出当期报送清单。
///
/// 不负责抽取、归并、写回；不暴露任何患者维度。
pub trait SubmissionSource {
    /// 列出当期报送清单（统一内部结构）。
    fn list_submissions(&self, period: &str) -> Result<Vec<SubmissionRecord>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 假的取数源：实现 trait 即证明「列出清单」是三路唯一契约。
    struct FakeSource {
        records: Vec<SubmissionRecord>,
    }

    impl SubmissionSource for FakeSource {
        fn list_submissions(&self, period: &str) -> Result<Vec<SubmissionRecord>> {
            Ok(self
                .records
                .iter()
                .filter(|r| r.period == period)
                .cloned()
                .collect())
        }
    }

    fn sample(member_code: &str) -> SubmissionRecord {
        SubmissionRecord {
            member_code: member_code.to_string(),
            member_name: String::new(),
            period: "2026-01".to_string(),
            template_version: "v1".to_string(),
            file_name: "a.pdf".to_string(),
            sha256: "abc".to_string(),
            source_kind: crate::model::source_kind::DIR_DROP.to_string(),
            submitted_at: "0".to_string(),
            local_path: "/tmp/a.pdf".to_string(),
        }
    }

    #[test]
    fn 统一内部结构假设不含患者明细字段() {
        let source = FakeSource {
            records: vec![sample("MEMBER_A"), sample("MEMBER_B")],
        };
        let listed = source.list_submissions("2026-01").unwrap();
        assert_eq!(listed.len(), 2);

        // 逐个把字段列全：若有人往 SubmissionRecord 加了患者维度字段，
        // 这个解构会编译失败——把「不含患者明细」变成编译期约束。
        for r in &listed {
            let SubmissionRecord {
                member_code: _,
                member_name: _,
                period: _,
                template_version: _,
                file_name: _,
                sha256: _,
                source_kind: _,
                submitted_at: _,
                local_path: _,
            } = r;
        }
        // 统一结构只有九个机构级字段，没有 patient / id_card 等患者维度。
        let names = [
            "member_code", "member_name", "period", "template_version", "file_name", "sha256",
            "source_kind", "submitted_at", "local_path",
        ];
        assert_eq!(names.len(), 9);
    }

    #[test]
    fn 假源按期过滤() {
        let source = FakeSource {
            records: vec![sample("MEMBER_A")],
        };
        assert!(source.list_submissions("2026-02").unwrap().is_empty());
    }
}
