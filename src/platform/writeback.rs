//! 出站写回（任务 36）——区域平台汇总表幂等写回。
//!
//! 证据：README「幂等键 sha256(period|member_code|template_version)」「409 已写回视为成功」
//! 「422 逐条错误不整批失败」「429/5xx 退避重投，幂等键保证安全」「401/403 立即失败」。
//! 定性：写回是出站闸门——缺溯源字段（source_file/source_page）本地就拒绝发送，
//! 协议语义抽成纯函数可离线测，真实 POST 用 `reqwest::blocking` 不进单测。

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::ingest::platform_read::EXTERNAL_UNREACHABLE_HINT;
use crate::model::MetricRow;

/// 写回端点路径。
pub const WRITEBACK_PATH: &str = "/api/v1/regional-summary-reports";
/// 单次 HTTP 超时（秒）。
pub const HTTP_TIMEOUT_SECS: u64 = 30;
/// 最多退避重投次数。
pub const MAX_RETRIES: u32 = 2;
/// 退避基数（毫秒）。
pub const BASE_BACKOFF_MS: u64 = 200;

/// 写回结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOutcome {
    /// 平台接受本批。
    Written { accepted: usize },
    /// 409：已写回（幂等命中），视为成功。
    AlreadyWritten,
    /// 422：逐条错误，整批不算失败。
    PartialRejected { errors: Vec<String> },
    /// 429 / 5xx / 超时：退避后可重投。
    Retry { reason: String },
    /// 401 / 403 等：立即失败，不重试。
    Failed { reason: String },
}

/// 按 (period, member_code, template_version) 分组写回。
///
/// 幂等键是成员级的：sha256(period|member_code|template_version)。一次 POST 只能
/// 承载一家成员的一期一张模板；整批导出包含多家成员时必须拆成多次写回，每家各带
/// 自己的幂等键。键用 BTreeMap 排序保证重放顺序确定。
pub fn partition_by_submission(rows: &[MetricRow]) -> Vec<Vec<MetricRow>> {
    let mut groups: BTreeMap<(String, String, String), Vec<MetricRow>> = BTreeMap::new();
    for row in rows {
        groups
            .entry((
                row.period.clone(),
                row.member_code.clone(),
                row.template_version.clone(),
            ))
            .or_default()
            .push(row.clone());
    }
    groups.into_values().collect()
}

/// 幂等键：sha256(period|member_code|template_version) 的 64 位小写 hex。
pub fn idempotency_key(period: &str, member_code: &str, template_version: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{}|{}|{}", period, member_code, template_version).as_bytes());
    format!("{:x}", hasher.finalize())
}

/// 退避毫秒数（指数退避、封顶）。
pub fn backoff_millis(attempt: u32) -> u64 {
    BASE_BACKOFF_MS.saturating_mul(1u64 << attempt.min(8)).min(2_000)
}

/// 纯函数：HTTP 状态 → 写回结论。
pub fn map_status(status: u16) -> WriteOutcome {
    match status {
        200..=299 => WriteOutcome::Written { accepted: 0 },
        409 => WriteOutcome::AlreadyWritten,
        422 => WriteOutcome::PartialRejected {
            errors: Vec::new(),
        },
        429 | 500..=599 => WriteOutcome::Retry {
            reason: format!("HTTP {}", status),
        },
        401 | 403 => WriteOutcome::Failed {
            reason: format!("HTTP {}", status),
        },
        _ => WriteOutcome::Failed {
            reason: format!("HTTP {}", status),
        },
    }
}

/// 解析 422 的逐条错误报告；没有结构化字段时保留原文，不吞错误。
pub fn parse_rejections(body: &str) -> Vec<String> {
    let value: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return vec![body.to_string()],
    };
    if let Some(errors) = value.get("errors").and_then(Value::as_array) {
        let lines: Vec<String> = errors
            .iter()
            .map(|e| {
                e.get("message")
                    .and_then(Value::as_str)
                    .or_else(|| e.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| e.to_string())
            })
            .collect();
        if !lines.is_empty() {
            return lines;
        }
    }
    vec![body.to_string()]
}

/// 构造写回 body：缺 source_file / source_page 的本地直接拒发。
pub fn build_body(rows: &[MetricRow]) -> Result<Value> {
    if rows.is_empty() {
        bail!("汇总行为空，拒绝写回");
    }
    let period = &rows[0].period;
    let member_code = &rows[0].member_code;
    let template_version = &rows[0].template_version;
    for row in rows {
        if row.period != *period || row.member_code != *member_code || row.template_version != *template_version {
            bail!(
                "同一批汇总行的 period/member_code/template_version 不一致，拒绝写回（指标 {}）",
                row.metric_id
            );
        }
        if row.source_file.trim().is_empty() {
            bail!("指标 {} 缺 source_file，拒绝写回（无可回溯出处）", row.metric_id);
        }
        if row.source_page == 0 {
            bail!("指标 {} 缺 source_page，拒绝写回（无可回溯页码）", row.metric_id);
        }
    }
    let key = idempotency_key(period, member_code, template_version);
    let row_values: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "period": r.period,
                "member_code": r.member_code,
                "member_name": r.member_name,
                "template_version": r.template_version,
                "metric_id": r.metric_id,
                "metric_name": r.metric_name,
                "value": r.value,
                "unit": r.unit,
                "source_file": r.source_file,
                "source_page": r.source_page,
                "source_table_index": r.source_table_index,
                "source_row": r.source_row,
                "source_col": r.source_col,
                "merge_source": r.merge_source,
                "merge_confidence": r.merge_confidence,
                "confirmed": r.confirmed,
            })
        })
        .collect();
    Ok(json!({
        "period": period,
        "member_code": member_code,
        "template_version": template_version,
        "idempotency_key": key,
        "rows": row_values,
    }))
}

/// 区域平台写回客户端。
#[derive(Clone)]
pub struct WritebackClient {
    pub base_url: String,
    pub token: String,
}

impl std::fmt::Debug for WritebackClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WritebackClient")
            .field("base_url", &self.base_url)
            .field("token", &"<已设置>")
            .finish()
    }
}

impl WritebackClient {
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            token: token.into(),
        }
    }

    /// 幂等写回：成功 / 已写回 / 逐条拒绝均返回结论；
    /// 429/5xx/超时退避重投（幂等键保证安全），401/403 立即失败。
    pub fn write(&self, rows: &[MetricRow]) -> Result<WriteOutcome> {
        let body = build_body(rows)?;
        let key = idempotency_key(&rows[0].period, &rows[0].member_code, &rows[0].template_version);
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
            .build()
            .context("构造写回 HTTP 客户端失败")?;
        let url = format!("{}{}", self.base_url.trim_end_matches('/'), WRITEBACK_PATH);
        let mut attempt = 0u32;

        loop {
            match client
                .post(&url)
                .bearer_auth(&self.token)
                .header("Idempotency-Key", &key)
                .json(&body)
                .send()
            {
                Ok(response) => {
                    let status = response.status().as_u16();
                    match map_status(status) {
                        WriteOutcome::Written { .. } => {
                            return Ok(WriteOutcome::Written { accepted: rows.len() })
                        }
                        WriteOutcome::AlreadyWritten => return Ok(WriteOutcome::AlreadyWritten),
                        WriteOutcome::PartialRejected { .. } => {
                            let text = response.text().context("读 422 错误报告失败")?;
                            return Ok(WriteOutcome::PartialRejected {
                                errors: parse_rejections(&text),
                            });
                        }
                        WriteOutcome::Retry { reason } if attempt < MAX_RETRIES => {
                            std::thread::sleep(Duration::from_millis(backoff_millis(attempt)));
                            attempt += 1;
                            let _ = reason;
                        }
                        WriteOutcome::Retry { reason } => {
                            bail!("{}：写回持续失败（{}）", EXTERNAL_UNREACHABLE_HINT, reason)
                        }
                        WriteOutcome::Failed { reason } => {
                            bail!("区域平台拒绝写回（{}）：{}，不重试", status, reason)
                        }
                    }
                }
                Err(err) => {
                    let retryable = err.is_timeout() || err.is_connect();
                    if retryable && attempt < MAX_RETRIES {
                        std::thread::sleep(Duration::from_millis(backoff_millis(attempt)));
                        attempt += 1;
                    } else {
                        bail!("{}：写回请求失败（{}）", EXTERNAL_UNREACHABLE_HINT, err)
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> MetricRow {
        MetricRow {
            period: "2026-01".to_string(),
            member_code: "MEMBER_A".to_string(),
            member_name: String::new(),
            template_version: "v1".to_string(),
            metric_id: "M001".to_string(),
            metric_name: "门诊诊疗人次".to_string(),
            value: "12480".to_string(),
            unit: "人次".to_string(),
            source_file: "a.pdf".to_string(),
            source_page: 2,
            source_table_index: 0,
            source_row: 2,
            source_col: 2,
            merge_source: "alias".to_string(),
            merge_confidence: "1.00".to_string(),
            confirmed: "rule_matched".to_string(),
        }
    }

    #[test]
    fn 幂等键形状确定且64位hex() {
        let key = idempotency_key("2026-01", "MEMBER_A", "v1");
        assert_eq!(key.len(), 64);
        assert!(key.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(key, idempotency_key("2026-01", "MEMBER_A", "v1"));
        assert_ne!(key, idempotency_key("2026-02", "MEMBER_A", "v1"));
        assert_ne!(key, idempotency_key("2026-01", "MEMBER_A", "v2"));
    }

    #[test]
    fn 多家成员拆成多次写回各自幂等() {
        let mut b = row();
        b.member_code = "MEMBER_B".to_string();
        b.metric_id = "M002".to_string();
        let groups = partition_by_submission(&[row(), b]);
        assert_eq!(groups.len(), 2, "两家成员必须拆成两组");
        assert_eq!(groups[0][0].member_code, "MEMBER_A");
        assert_eq!(groups[1][0].member_code, "MEMBER_B");
        // 每组内部同 period/member/template，build_body 不再报"不一致"
        for g in &groups {
            let body = build_body(g).unwrap();
            assert_eq!(body["rows"].as_array().unwrap().len(), 1);
            assert!(build_body(g).is_ok());
        }
        assert_ne!(
            idempotency_key("2026-01", "MEMBER_A", "v1"),
            idempotency_key("2026-01", "MEMBER_B", "v1")
        );
    }

    #[test]
    fn body缺source字段本地拒发() {
        let mut r = row();
        r.source_file = String::new();
        let err = build_body(&[r]).unwrap_err().to_string();
        assert!(err.contains("source_file"));
        assert!(err.contains("拒绝写回"));

        let mut r = row();
        r.source_page = 0;
        let err = build_body(&[r]).unwrap_err().to_string();
        assert!(err.contains("source_page"));
        assert!(build_body(&[]).is_err());
    }

    #[test]
    fn body带齐source字段并携带幂等键() {
        let body = build_body(&[row()]).unwrap();
        assert_eq!(body["rows"][0]["source_file"], "a.pdf");
        assert_eq!(body["rows"][0]["source_page"], 2);
        assert_eq!(
            body["idempotency_key"],
            idempotency_key("2026-01", "MEMBER_A", "v1")
        );
    }

    #[test]
    fn 错误码映射各归各位() {
        assert_eq!(map_status(200), WriteOutcome::Written { accepted: 0 });
        assert_eq!(map_status(409), WriteOutcome::AlreadyWritten);
        assert!(matches!(map_status(422), WriteOutcome::PartialRejected { .. }));
        assert!(matches!(map_status(429), WriteOutcome::Retry { .. }));
        assert!(matches!(map_status(503), WriteOutcome::Retry { .. }));
        assert_eq!(
            map_status(403),
            WriteOutcome::Failed {
                reason: "HTTP 403".to_string()
            }
        );
        assert!(matches!(map_status(401), WriteOutcome::Failed { .. }));
    }

    #[test]
    fn 状态码422逐条错误可解析() {
        let text = r#"{"errors":[{"metric_id":"M001","message":"值超阈值"},{"metric_id":"M002","message":"单位不符"}]}"#;
        assert_eq!(parse_rejections(text), vec!["值超阈值", "单位不符"]);
        assert_eq!(parse_rejections("not json"), vec!["not json"]);
    }
}
