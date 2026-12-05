//! 只读视图取数（任务 33）——查 `v_member_submission`，只读、固定 SQL。
//!
//! 证据：README「只读 SQL 视图 / 专员用院内只读账号查报送库视图」。
//! 定性：这是**只读**通道——SQL 是代码常量，期号用占位符绑定，绝不拼外部输入；
//! 当前依赖清单没有数据库驱动，连接部分显式标注「需现场驱动」，不偷偷加依赖、
//! 不静默返回假数据。四条失败路径（无权限 / 缺列 / 连接不通 / 非 UTF-8）
//! 各有独立错误变体与纯函数可测的判定逻辑。

use anyhow::{bail, Result};
use thiserror::Error;

use super::SubmissionSource;
use crate::model::{source_kind, SubmissionRecord};

/// 视图名（写死，不接受外部改名）。
pub const VIEW_NAME: &str = "v_member_submission";
/// 固定查询；`?` 是绑定参数，不拼接任何外部输入。
pub const SELECT_SQL: &str = "SELECT member_code, member_name, period, template_version, file_name, sha256, submitted_at, local_path FROM v_member_submission WHERE period = ?";
/// 视图必须提供的列（缺任一列即报错并点名列名的预期顺序）。
pub const REQUIRED_COLUMNS: [&str; 8] = [
    "member_code",
    "member_name",
    "period",
    "template_version",
    "file_name",
    "sha256",
    "submitted_at",
    "local_path",
];

/// 最多退避重试次数（首次调用之外）。
pub const MAX_RETRIES: u32 = 2;

/// 退避策略：指数退避、上限封顶，次数永不超过 `MAX_RETRIES`。
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base_backoff_ms: u64,
    pub max_backoff_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: MAX_RETRIES,
            base_backoff_ms: 100,
            max_backoff_ms: 1_000,
        }
    }
}

/// 只读视图的四类失败（失败不静默，逐类可retry/不可retry）。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DbViewError {
    /// 无 SELECT 权限：立即失败，绝不重试。
    #[error("只读视图无 SELECT 权限：{0}（立即失败，不重试）")]
    PermissionDenied(String),
    /// 视图改名或列变更：报列名。
    #[error("只读视图 {view} 缺少列 {column}（视图改名或列变更，请现场核对）")]
    MissingColumn { view: String, column: String },
    /// 连接不通：最多退避两次后标 read_failed。
    #[error("报送库连接不通：{0}（退避不超过 2 次后标 read_failed）")]
    ConnectionFailed(String),
    /// 结果不是 UTF-8：已显式转码，进告警不进数据。
    #[error("结果集第 {row} 行第 {column} 列不是 UTF-8：已转码并记告警")]
    NonUtf8 { row: usize, column: String },
}

impl DbViewError {
    /// 只有连接不通才允许重试；权限/结构问题重试无用。
    pub fn is_retryable(&self) -> bool {
        matches!(self, DbViewError::ConnectionFailed(_))
    }
}

/// 一行原始结果（按 `REQUIRED_COLUMNS` 顺序的字节串）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbRow {
    pub values: Vec<Vec<u8>>,
}

impl DbRow {
    /// 转成统一内部结构；非 UTF-8 用 lossy 转码（告警由 `parse_rows` 给出）。
    pub fn to_submission(&self) -> Result<SubmissionRecord> {
        let mut cells = Vec::with_capacity(REQUIRED_COLUMNS.len());
        for (i, name) in REQUIRED_COLUMNS.iter().enumerate() {
            let raw = self
                .values
                .get(i)
                .ok_or_else(|| DbViewError::MissingColumn {
                    view: VIEW_NAME.to_string(),
                    column: (*name).to_string(),
                })?;
            cells.push(String::from_utf8_lossy(raw).into_owned());
        }
        Ok(SubmissionRecord {
            member_code: cells[0].clone(),
            member_name: cells[1].clone(),
            period: cells[2].clone(),
            template_version: cells[3].clone(),
            file_name: cells[4].clone(),
            sha256: cells[5].clone(),
            source_kind: source_kind::DB_VIEW.to_string(),
            submitted_at: cells[6].clone(),
            local_path: cells[7].clone(),
        })
    }
}

/// 只读视图取数源。
#[derive(Clone)]
pub struct DbViewSource {
    pub dsn: String,
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for DbViewSource {
    /// DSN / 口令不进日志。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbViewSource")
            .field("dsn", &"<已设置>")
            .field("user", &self.user)
            .field("password", &"<已设置>")
            .finish()
    }
}

impl DbViewSource {
    pub fn new(dsn: impl Into<String>, user: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            dsn: dsn.into(),
            user: user.into(),
            password: password.into(),
        }
    }

    /// 预留给现场数据库驱动：当前依赖清单不含驱动，显式报错，不静默用假数据。
    /// 接入驱动时只在此函数内用 `SELECT_SQL` + 绑定参数执行查询。
    pub fn fetch_rows(&self) -> Result<Vec<DbRow>> {
        bail!(
            "报送库取数需要现场数据库驱动：当前构建未启用数据库驱动，SELECT_SQL 已固定为 {}，不接受外部拼接输入",
            SELECT_SQL
        )
    }

    /// 连接失败后的重试判定（失败不静默，次数不超上限）。
    pub fn retry_after_connect_error(
        &self,
        attempt: u32,
        err: &DbViewError,
        policy: &RetryPolicy,
    ) -> bool {
        err.is_retryable() && should_retry(attempt, policy)
    }

    pub fn list_with_warnings(&self, period: &str) -> Result<(Vec<SubmissionRecord>, Vec<DbViewError>)> {
        // 期号仅作绑定参数：真实驱动接入时用 `SELECT_SQL` + 参数绑定执行。
        if period.trim().is_empty() {
            bail!("报送期号为空，拒绝执行只读视图查询");
        }
        let rows = self.fetch_rows()?;
        let warnings = collect_warnings(&rows);
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(row.to_submission()?);
        }
        Ok((out, warnings))
    }
}

impl SubmissionSource for DbViewSource {
    fn list_submissions(&self, period: &str) -> Result<Vec<SubmissionRecord>> {
        Ok(self.list_with_warnings(period)?.0)
    }
}

/// 纯函数：根据 SQLSTATE / 错误信息判定是否「无 SELECT 权限」。
/// 命中即不可重试，调用方应立即失败。
pub fn classify_sql_error(sqlstate: &str, message: &str) -> Option<DbViewError> {
    let code = sqlstate.trim();
    let lower = message.to_ascii_lowercase();
    if code == "42501"
        || code == "42000"
        || lower.contains("permission denied")
        || lower.contains("select privilege")
    {
        Some(DbViewError::PermissionDenied(message.to_string()))
    } else {
        None
    }
}

/// 纯函数：列名校验，视图改名/缺列时点名缺失列。
pub fn validate_columns(columns: &[String]) -> Result<(), DbViewError> {
    for expected in REQUIRED_COLUMNS {
        if !columns.iter().any(|c| c == expected) {
            return Err(DbViewError::MissingColumn {
                view: VIEW_NAME.to_string(),
                column: (*expected).to_string(),
            });
        }
    }
    Ok(())
}

/// 纯函数：是否还应重试（attempt 为已重试次数）。
pub fn should_retry(attempt: u32, policy: &RetryPolicy) -> bool {
    attempt < policy.max_retries.min(MAX_RETRIES)
}

/// 纯函数：第 attempt 次退避毫秒数，指数退避且封顶。
pub fn backoff_millis(attempt: u32, policy: &RetryPolicy) -> u64 {
    let shift = attempt.min(10);
    policy
        .base_backoff_ms
        .saturating_mul(1u64 << shift)
        .min(policy.max_backoff_ms)
}

/// 从已解析的结构行中收集非 UTF-8 告警（转码已由 `to_submission` 完成）。
pub fn collect_warnings(rows: &[DbRow]) -> Vec<DbViewError> {
    let mut warnings = Vec::new();
    for (row_idx, row) in rows.iter().enumerate() {
        for (col_idx, cell) in row.values.iter().enumerate() {
            if std::str::from_utf8(cell).is_err() {
                warnings.push(DbViewError::NonUtf8 {
                    row: row_idx + 1,
                    column: REQUIRED_COLUMNS
                        .get(col_idx)
                        .unwrap_or(&"unknown")
                        .to_string(),
                });
            }
        }
    }
    warnings
}

/// 纯函数：把驱动返回的原始行转成结构行，同时收集非 UTF-8 告警。
pub fn parse_rows(raw: &[Vec<Vec<u8>>]) -> (Vec<DbRow>, Vec<DbViewError>) {
    let mut rows = Vec::with_capacity(raw.len());
    let mut warnings = Vec::new();
    for (row_idx, cells) in raw.iter().enumerate() {
        for (col_idx, cell) in cells.iter().enumerate() {
            if std::str::from_utf8(cell).is_err() {
                warnings.push(DbViewError::NonUtf8 {
                    row: row_idx + 1,
                    column: REQUIRED_COLUMNS
                        .get(col_idx)
                        .unwrap_or(&"unknown")
                        .to_string(),
                });
            }
        }
        let values = cells
            .iter()
            .map(|cell| String::from_utf8_lossy(cell).into_owned().into_bytes())
            .collect();
        rows.push(DbRow { values });
    }
    (rows, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 无select权限立即失败不重试() {
        let err = classify_sql_error("42501", "permission denied for view v_member_submission")
            .expect("SQLSTATE 42501 必须判成无权限");
        assert!(matches!(err, DbViewError::PermissionDenied(_)));
        assert!(!err.is_retryable());
        let src = DbViewSource::new("dsn", "reader", "secret");
        assert!(!src.retry_after_connect_error(0, &err, &RetryPolicy::default()));
        assert!(err.to_string().contains("不重试"));
    }

    #[test]
    fn 视图缺列时报出列名() {
        let columns = REQUIRED_COLUMNS
            .iter()
            .filter(|c| **c != "sha256")
            .map(|c| c.to_string())
            .collect::<Vec<_>>();
        let err = validate_columns(&columns).unwrap_err();
        assert!(matches!(err, DbViewError::MissingColumn { .. }));
        assert!(err.to_string().contains("sha256"));
        assert!(err.to_string().contains(VIEW_NAME));
        assert!(validate_columns(&REQUIRED_COLUMNS.iter().map(|c| c.to_string()).collect::<Vec<_>>()).is_ok());
    }

    #[test]
    fn 连接不通只退避两次() {
        let policy = RetryPolicy::default();
        assert!(should_retry(0, &policy));
        assert!(should_retry(1, &policy));
        assert!(!should_retry(2, &policy));
        assert!(backoff_millis(0, &policy) <= policy.max_backoff_ms);
        assert!(backoff_millis(5, &policy) <= policy.max_backoff_ms);
        let err = DbViewError::ConnectionFailed("timeout".to_string());
        let src = DbViewSource::new("dsn", "reader", "secret");
        assert!(src.retry_after_connect_error(0, &err, &policy));
        assert!(!src.retry_after_connect_error(2, &err, &policy));
    }

    #[test]
    fn 非utf8结果显式转码并记告警() {
        let gbk_name = vec![0xD6, 0xD0, 0xD2, 0xBB]; // GBK: 中文
        let raw = vec![vec![
            b"MEMBER_A".to_vec(),
            gbk_name,
            b"2026-01".to_vec(),
            b"v1".to_vec(),
            b"a.pdf".to_vec(),
            b"sha".to_vec(),
            b"0".to_vec(),
            b"/tmp/a.pdf".to_vec(),
        ]];
        let (rows, warnings) = parse_rows(&raw);
        assert_eq!(rows.len(), 1);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].to_string().contains("member_name"));
        let submission = rows[0].to_submission().unwrap();
        assert!(submission.member_name.contains('\u{FFFD}'));
        assert_eq!(submission.source_kind, source_kind::DB_VIEW);
    }

    #[test]
    fn 固定sql与必需列稳定且无外拼输入() {
        assert!(SELECT_SQL.starts_with("SELECT "));
        assert!(SELECT_SQL.contains(VIEW_NAME));
        assert!(SELECT_SQL.ends_with("WHERE period = ?"));
        assert_eq!(REQUIRED_COLUMNS.len(), 8);
        assert_eq!(REQUIRED_COLUMNS[5], "sha256");
        let src = DbViewSource::new("dsn", "u", "p");
        assert!(src.fetch_rows().is_err()); // 无驱动时显式失败，不静默返回假数据
    }
}
