//! 三层状态机与幂等（任务 30）。
//!
//! 证据：README「人工确认是闸门：归并项未经确认不得进可提交口径，更不得写回」、
//! 「幂等键 sha256(period|member_code|template_version)；同批复跑直接返回既有结果」。
//! 定性：三条状态链彼此独立又互相卡位——文件级管单件能否进汇总，
//! 汇总级管整批能否写回，归并项级管单条口径能否被确认；
//! 任何越级跃迁都报错而不是静默放行，重放由输入指纹闸门拦在写回之前。

use anyhow::{bail, Result};
use sha2::{Digest, Sha256};

/// 文件级状态：`pending → routed → extracted → ok | needs_reprocess`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    Pending,
    Routed,
    Extracted,
    Ok,
    NeedsReprocess,
}

impl FileState {
    pub fn as_str(&self) -> &'static str {
        match self {
            FileState::Pending => "pending",
            FileState::Routed => "routed",
            FileState::Extracted => "extracted",
            FileState::Ok => "ok",
            FileState::NeedsReprocess => "needs_reprocess",
        }
    }

    /// 合法跃迁：只能沿链前进；终态不再改。
    pub fn can_transition(&self, to: FileState) -> bool {
        matches!(
            (self, to),
            (FileState::Pending, FileState::Routed)
                | (FileState::Routed, FileState::Extracted)
                | (FileState::Extracted, FileState::Ok)
                | (FileState::Extracted, FileState::NeedsReprocess)
        )
    }

    /// 非法跃迁直接报错，不静默跳过中间态。
    pub fn transition(&mut self, to: FileState) -> Result<()> {
        if !self.can_transition(to) {
            bail!(
                "非法状态跃迁（文件级）：{} → {}",
                self.as_str(),
                to.as_str()
            );
        }
        *self = to;
        Ok(())
    }
}

/// 汇总级状态：`pending → extracted → merged → needs_review → confirmed → written_back`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryState {
    Pending,
    Extracted,
    Merged,
    NeedsReview,
    Confirmed,
    WrittenBack,
}

impl SummaryState {
    pub fn as_str(&self) -> &'static str {
        match self {
            SummaryState::Pending => "pending",
            SummaryState::Extracted => "extracted",
            SummaryState::Merged => "merged",
            SummaryState::NeedsReview => "needs_review",
            SummaryState::Confirmed => "confirmed",
            SummaryState::WrittenBack => "written_back",
        }
    }

    /// `merged` 可去人工复核或直接确认（无需复核的批）；确认是写回的唯一闸门。
    pub fn can_transition(&self, to: SummaryState) -> bool {
        matches!(
            (self, to),
            (SummaryState::Pending, SummaryState::Extracted)
                | (SummaryState::Extracted, SummaryState::Merged)
                | (SummaryState::Merged, SummaryState::NeedsReview)
                | (SummaryState::Merged, SummaryState::Confirmed)
                | (SummaryState::NeedsReview, SummaryState::Confirmed)
                | (SummaryState::Confirmed, SummaryState::WrittenBack)
        )
    }

    pub fn transition(&mut self, to: SummaryState) -> Result<()> {
        if !self.can_transition(to) {
            bail!(
                "非法状态跃迁（汇总级）：{} → {}",
                self.as_str(),
                to.as_str()
            );
        }
        *self = to;
        Ok(())
    }
}

/// 归并项级状态：`pending → rule_matched | model_proposed | unmatched → confirmed | rejected`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeItemState {
    Pending,
    RuleMatched,
    ModelProposed,
    Unmatched,
    Confirmed,
    Rejected,
}

impl MergeItemState {
    pub fn as_str(&self) -> &'static str {
        match self {
            MergeItemState::Pending => "pending",
            MergeItemState::RuleMatched => "rule_matched",
            MergeItemState::ModelProposed => "model_proposed",
            MergeItemState::Unmatched => "unmatched",
            MergeItemState::Confirmed => "confirmed",
            MergeItemState::Rejected => "rejected",
        }
    }

    /// 任何命中/提议/未匹配的项都必须经人工确认或驳回，不能越过判定直接确认。
    pub fn can_transition(&self, to: MergeItemState) -> bool {
        matches!(
            (self, to),
            (MergeItemState::Pending, MergeItemState::RuleMatched)
                | (MergeItemState::Pending, MergeItemState::ModelProposed)
                | (MergeItemState::Pending, MergeItemState::Unmatched)
                | (MergeItemState::RuleMatched, MergeItemState::Confirmed)
                | (MergeItemState::RuleMatched, MergeItemState::Rejected)
                | (MergeItemState::ModelProposed, MergeItemState::Confirmed)
                | (MergeItemState::ModelProposed, MergeItemState::Rejected)
                | (MergeItemState::Unmatched, MergeItemState::Confirmed)
                | (MergeItemState::Unmatched, MergeItemState::Rejected)
        )
    }

    pub fn transition(&mut self, to: MergeItemState) -> Result<()> {
        if !self.can_transition(to) {
            bail!(
                "非法状态跃迁（归并项级）：{} → {}",
                self.as_str(),
                to.as_str()
            );
        }
        *self = to;
        Ok(())
    }
}

/// 写回幂等键：`sha256(period|member_code|template_version)` 的 64 位小写 hex。
pub fn writeback_key(period: &str, member_code: &str, template_version: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{}|{}|{}", period, member_code, template_version).as_bytes());
    format!("{:x}", hasher.finalize())
}

/// 重放闸门：输入指纹与清单指纹相同即判定「同批重放」，直接返回既有结果，
/// 不重复写回；指纹不同则是新批，照常走完整状态链。
#[derive(Debug, Clone)]
pub struct ReplayGuard {
    pub input_fingerprint: String,
}

impl ReplayGuard {
    pub fn new(input_fingerprint: impl Into<String>) -> Self {
        Self {
            input_fingerprint: input_fingerprint.into(),
        }
    }

    /// 同批重放判定：两侧指纹非空且相等才返回 true。
    pub fn should_replay(&self, manifest_fingerprint: &str) -> bool {
        !self.input_fingerprint.is_empty()
            && !manifest_fingerprint.is_empty()
            && self.input_fingerprint == manifest_fingerprint
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 文件级合法链通过() {
        let mut state = FileState::Pending;
        state.transition(FileState::Routed).unwrap();
        state.transition(FileState::Extracted).unwrap();
        state.transition(FileState::Ok).unwrap();
        assert_eq!(state, FileState::Ok);
        let mut bad = FileState::Pending;
        bad.transition(FileState::Extracted).unwrap_err();
        assert_eq!(bad, FileState::Pending, "非法跃迁不得改变现状");
    }

    #[test]
    fn 汇总级合法链通过() {
        let mut state = SummaryState::Pending;
        for next in [
            SummaryState::Extracted,
            SummaryState::Merged,
            SummaryState::NeedsReview,
            SummaryState::Confirmed,
            SummaryState::WrittenBack,
        ] {
            state.transition(next).unwrap();
        }
        assert_eq!(state, SummaryState::WrittenBack);
    }

    #[test]
    fn 归并项级合法链通过() {
        let mut state = MergeItemState::Pending;
        state.transition(MergeItemState::ModelProposed).unwrap();
        state.transition(MergeItemState::Confirmed).unwrap();
        assert_eq!(state, MergeItemState::Confirmed);
        let mut state = MergeItemState::Pending;
        state.transition(MergeItemState::Unmatched).unwrap();
        state.transition(MergeItemState::Rejected).unwrap();
    }

    #[test]
    fn 文件级越权写入被拦() {
        let mut state = FileState::Routed;
        let err = state.transition(FileState::Ok).unwrap_err().to_string();
        assert!(err.contains("非法状态跃迁"));
        assert!(err.contains("routed"));
        assert!(err.contains("ok"));
    }

    #[test]
    fn 汇总级绕过确认直接写回被拦() {
        let mut state = SummaryState::Merged;
        let err = state.transition(SummaryState::WrittenBack).unwrap_err().to_string();
        assert!(err.contains("merged"));
        assert!(err.contains("written_back"));
        assert_eq!(state, SummaryState::Merged);
    }

    #[test]
    fn 归并项越权确认被拦() {
        let mut state = MergeItemState::Pending;
        assert!(state.transition(MergeItemState::Confirmed).is_err());
        assert_eq!(state, MergeItemState::Pending);
    }

    #[test]
    fn 已写回再改归并被拦() {
        let mut state = SummaryState::WrittenBack;
        assert!(state.transition(SummaryState::Merged).is_err());
        assert_eq!(state, SummaryState::WrittenBack);
    }

    #[test]
    fn 同批重放判定一致且跨模块幂等键相同() {
        let guard = ReplayGuard::new("fingerprint-A");
        assert!(guard.should_replay("fingerprint-A"));
        assert!(!guard.should_replay("fingerprint-B"));
        assert!(!ReplayGuard::new("").should_replay(""));

        let key = writeback_key("2026-01", "MEMBER_A", "v1");
        assert_eq!(key.len(), 64);
        assert_eq!(key, writeback_key("2026-01", "MEMBER_A", "v1"));
        assert_eq!(
            key,
            crate::platform::writeback::idempotency_key("2026-01", "MEMBER_A", "v1")
        );
    }
}
