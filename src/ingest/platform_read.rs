//! 正式接口读（任务 34）——GET 当期报送清单 + 分页 + 附件按 sha256 验收。
//!
//! 证据：README「正式接口读 / 区域平台报送清单与附件地址」与固定枚举 `platform_api`。
//! 定性：协议语义（状态判定、响应解析、附件校验）抽成纯函数可离线测；
//! 真实 HTTP 用 `reqwest::blocking`，不进单测。401/403 立即失败，404 空批正常返回，
//! 429/5xx/超时最多退避两次；附件 sha256 不符的件判坏件进 needs_reprocess，
//! 绝不静默使用。

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::SubmissionSource;
use crate::model::{reprocess_reason, source_kind, ReprocessRecord, SubmissionRecord};

/// 单次 HTTP 超时（秒）。
pub const HTTP_TIMEOUT_SECS: u64 = 30;
/// 最多退避重试次数。
pub const MAX_RETRIES: u32 = 2;
/// 退避基数（毫秒）。
pub const BASE_BACKOFF_MS: u64 = 200;
/// 外部不可达的报错锚点，供调用方映射退出码 4。
pub const EXTERNAL_UNREACHABLE_HINT: &str = "外部服务不可达";

/// 读清单的状态判定（纯函数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOutcome {
    /// 2xx：正常页。
    Ok,
    /// 404：当期无记录，空批正常返回。
    Empty,
    /// 429 / 5xx：退避后重试。
    Retry,
    /// 401 / 403 及其它：立即失败，不重试。
    Fail,
}

/// 状态判定：401/403 立即失败、404 空、429/5xx 重试。
pub fn classify_status(status: u16) -> ReadOutcome {
    match status {
        200..=299 => ReadOutcome::Ok,
        404 => ReadOutcome::Empty,
        401 | 403 => ReadOutcome::Fail,
        429 | 500..=599 => ReadOutcome::Retry,
        _ => ReadOutcome::Fail,
    }
}

/// 纯函数：网络层错误是否属于可重试（超时/连接失败）。
pub fn classify_transport_error(is_timeout: bool, is_connect: bool) -> ReadOutcome {
    if is_timeout || is_connect {
        ReadOutcome::Retry
    } else {
        ReadOutcome::Fail
    }
}

/// 纯函数：第 attempt 次退避毫秒数（指数退避、封顶）。
pub fn backoff_millis(attempt: u32) -> u64 {
    BASE_BACKOFF_MS.saturating_mul(1u64 << attempt.min(8)).min(2_000)
}

/// 解析一页响应：返回当期清单与本页的下一页游标。
/// `items` 也兼容 `records` / `data` 两种字段名，缺字段即显式报错，不静默当空页。
pub fn parse_page(json: &str) -> Result<(Vec<SubmissionRecord>, Option<String>)> {
    let value: Value = serde_json::from_str(json).context("平台响应不是合法 JSON")?;
    let items = value
        .get("items")
        .or_else(|| value.get("records"))
        .or_else(|| value.get("data"))
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("平台响应缺少 items 数组"))?;
    let next_cursor = value
        .get("next_cursor")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut records = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let get = |name: &str| -> String {
            item.get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let member_code = get("member_code");
        if member_code.is_empty() {
            bail!("平台清单第 {} 条缺 member_code，拒绝猜测归属", i + 1);
        }
        let period = get("period");
        if period.is_empty() {
            bail!("平台清单第 {} 条缺 period", i + 1);
        }
        let sha256 = get("sha256");
        if sha256.is_empty() {
            bail!("平台清单第 {} 条缺 sha256，附件无法验收", i + 1);
        }
        let source = {
            let s = get("source_kind");
            if s.is_empty() {
                source_kind::PLATFORM_API.to_string()
            } else {
                s
            }
        };
        records.push(SubmissionRecord {
            member_code,
            member_name: get("member_name"),
            period,
            template_version: get("template_version"),
            file_name: get("file_name"),
            sha256,
            source_kind: source,
            submitted_at: get("submitted_at"),
            local_path: get("local_path"),
        });
    }
    Ok((records, next_cursor))
}

/// 与 `parse_page` 顺序对齐的附件地址列表（没有附件则为 None）。
pub fn parse_attachment_urls(json: &str) -> Result<Vec<Option<String>>> {
    let value: Value = serde_json::from_str(json).context("平台响应不是合法 JSON")?;
    let items = value
        .get("items")
        .or_else(|| value.get("records"))
        .or_else(|| value.get("data"))
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("平台响应缺少 items 数组"))?;
    Ok(items
        .iter()
        .map(|item| {
            item.get("attachment_url")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .collect())
}

/// 纯函数：附件 sha256 验收；空摘要一律视为坏件。
pub fn verify_attachment(bytes: &[u8], expected_sha256: &str) -> bool {
    if expected_sha256.is_empty() {
        return false;
    }
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = format!("{:x}", hasher.finalize());
    actual.eq_ignore_ascii_case(expected_sha256)
}

/// 平台读取的一次完整结果：好件清单 + 坏件清单 + 告警。
#[derive(Debug, Default)]
pub struct PlatformReadOutcome {
    pub submissions: Vec<SubmissionRecord>,
    pub reprocess: Vec<ReprocessRecord>,
    pub warnings: Vec<String>,
}

/// 正式接口取数源。
#[derive(Clone)]
pub struct PlatformReadSource {
    pub base_url: String,
    pub token: String,
}

impl std::fmt::Debug for PlatformReadSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlatformReadSource")
            .field("base_url", &self.base_url)
            .field("token", &"<已设置>")
            .finish()
    }
}

impl PlatformReadSource {
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            token: token.into(),
        }
    }

    /// 拉全期清单（分页游标直到 `next_cursor` 空）；
    /// `download_dir` 给了就下载附件并验 sha256，坏件进 needs_reprocess。
    pub fn list_with_issues(
        &self,
        period: &str,
        download_dir: Option<&Path>,
    ) -> Result<PlatformReadOutcome> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
            .build()
            .context("构造区域平台 HTTP 客户端失败")?;
        let base = self.base_url.trim_end_matches('/');
        let mut outcome = PlatformReadOutcome::default();
        let mut cursor = String::new();

        loop {
            let mut url = format!(
                "{}/api/v1/member-submissions?period={}",
                base,
                url_encode(period)
            );
            if !cursor.is_empty() {
                url.push_str(&format!("&cursor={}", url_encode(&cursor)));
            }
            let response = send_with_retry(&client, &url, &self.token)?;
            let status = response.status().as_u16();
            if classify_status(status) == ReadOutcome::Empty {
                break; // 当期无记录：空批正常返回
            }
            let text = response
                .text()
                .context("读区域平台响应体失败")?;
            let (records, next) = parse_page(&text)?;
            let urls = parse_attachment_urls(&text)?;

            for (record, url) in records.iter().zip(urls.iter()) {
                match (download_dir, url) {
                    (Some(dir), Some(url)) => {
                        match download_and_verify(&client, &self.token, dir, record, url) {
                            Ok(path) => {
                                let mut good = record.clone();
                                good.local_path = path.to_string_lossy().to_string();
                                outcome.submissions.push(good);
                            }
                            Err(reason) => {
                                outcome.warnings.push(reason.clone());
                                outcome.reprocess.push(ReprocessRecord {
                                    period: record.period.clone(),
                                    member_code: record.member_code.clone(),
                                    file_name: record.file_name.clone(),
                                    sha256: record.sha256.clone(),
                                    page: 0,
                                    reason: reprocess_reason::PARSE_ERROR.to_string(),
                                    detail: reason,
                                    action: "附件验收不通过，退回成员单位重新报送".to_string(),
                                });
                            }
                        }
                    }
                    _ => outcome.submissions.push(record.clone()),
                }
            }

            match next {
                Some(next) if !next.is_empty() => cursor = next,
                _ => break,
            }
        }
        Ok(outcome)
    }
}

impl SubmissionSource for PlatformReadSource {
    fn list_submissions(&self, period: &str) -> Result<Vec<SubmissionRecord>> {
        Ok(self.list_with_issues(period, None)?.submissions)
    }
}

/// 带退避的请求：429/5xx/超时最多重试 MAX_RETRIES 次；401/403 立即失败。
fn send_with_retry(
    client: &reqwest::blocking::Client,
    url: &str,
    token: &str,
) -> Result<reqwest::blocking::Response> {
    let mut attempt = 0u32;
    loop {
        match client.get(url).bearer_auth(token).send() {
            Ok(response) => match classify_status(response.status().as_u16()) {
                ReadOutcome::Ok | ReadOutcome::Empty => return Ok(response),
                ReadOutcome::Fail => {
                    bail!(
                        "区域平台拒绝访问（HTTP {}）：{}",
                        response.status().as_u16(),
                        url
                    )
                }
                ReadOutcome::Retry if attempt < MAX_RETRIES => {
                    std::thread::sleep(Duration::from_millis(backoff_millis(attempt)));
                    attempt += 1;
                }
                ReadOutcome::Retry => {
                    bail!("{}：区域平台持续限流或故障（HTTP {}）", EXTERNAL_UNREACHABLE_HINT, response.status().as_u16())
                }
            },
            Err(err) => {
                let outcome = classify_transport_error(err.is_timeout(), err.is_connect());
                if outcome == ReadOutcome::Retry && attempt < MAX_RETRIES {
                    std::thread::sleep(Duration::from_millis(backoff_millis(attempt)));
                    attempt += 1;
                } else {
                    bail!("{}：区域平台请求失败（{}）", EXTERNAL_UNREACHABLE_HINT, err)
                }
            }
        }
    }
}

/// 下载附件、核对 sha256；不符即判坏件，不返回给上游使用。
fn download_and_verify(
    client: &reqwest::blocking::Client,
    token: &str,
    dir: &Path,
    record: &SubmissionRecord,
    url: &str,
) -> std::result::Result<PathBuf, String> {
    let response = client
        .get(url)
        .bearer_auth(token)
        .send()
        .map_err(|e| format!("附件下载失败：{}", e))?;
    if !(200..=299).contains(&response.status().as_u16()) {
        return Err(format!("附件下载失败：HTTP {}", response.status().as_u16()));
    }
    let bytes = response.bytes().map_err(|e| format!("附件读取失败：{}", e))?;
    if !verify_attachment(&bytes, &record.sha256) {
        return Err(format!(
            "附件 sha256 不符：期望 {}，判为坏件",
            record.sha256
        ));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("建附件目录失败：{}", e))?;
    let path = dir.join(&record.file_name);
    std::fs::write(&path, &bytes).map_err(|e| format!("附件落盘失败：{}", e))?;
    Ok(path)
}

/// 极简 URL 编码：不引额外依赖，游标是平台给的不透明串。
fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(cursor: &str) -> String {
        format!(
            r#"{{"items":[{{"member_code":"MEMBER_A","member_name":"甲院","period":"2026-01","template_version":"v1","file_name":"a.pdf","sha256":"abc123","submitted_at":"0","local_path":"/tmp/a.pdf"}}],"next_cursor":"{}"}}"#,
            cursor
        )
    }

    #[test]
    fn 响应码200正常解析() {
        assert_eq!(classify_status(200), ReadOutcome::Ok);
        let (rows, cursor) = parse_page(&page("next-1")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].member_code, "MEMBER_A");
        assert_eq!(rows[0].source_kind, source_kind::PLATFORM_API);
        assert_eq!(cursor.as_deref(), Some("next-1"));
    }

    #[test]
    fn 响应码404空批正常返回() {
        assert_eq!(classify_status(404), ReadOutcome::Empty);
        let (rows, cursor) = parse_page(r#"{"items":[],"next_cursor":""}"#).unwrap();
        assert!(rows.is_empty());
        assert!(cursor.is_none());
    }

    #[test]
    fn 响应码401立即失败() {
        assert_eq!(classify_status(401), ReadOutcome::Fail);
    }

    #[test]
    fn 响应码403立即失败() {
        assert_eq!(classify_status(403), ReadOutcome::Fail);
    }

    #[test]
    fn 响应码429退避重试两次() {
        assert_eq!(classify_status(429), ReadOutcome::Retry);
        assert!(backoff_millis(0) <= 2_000);
        assert!(backoff_millis(1) <= 2_000);
    }

    #[test]
    fn 响应码5xx退避重试() {
        for code in [500, 502, 503, 599] {
            assert_eq!(classify_status(code), ReadOutcome::Retry);
        }
    }

    #[test]
    fn 超时判为可重试() {
        assert_eq!(classify_transport_error(true, false), ReadOutcome::Retry);
        assert_eq!(classify_transport_error(false, true), ReadOutcome::Retry);
        assert_eq!(classify_transport_error(false, false), ReadOutcome::Fail);
    }

    #[test]
    fn 附件sha256不符判坏件() {
        let bytes = b"attachment";
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let good = format!("{:x}", hasher.finalize());
        assert!(verify_attachment(bytes, &good));
        assert!(!verify_attachment(bytes, "deadbeef"));
        assert!(!verify_attachment(bytes, ""));
    }

    #[test]
    fn 缺关键字段显式报错() {
        assert!(parse_page(r#"{"items":[{"member_code":""}],"next_cursor":""}"#).is_err());
        assert!(parse_page(r#"{"wrong":[]}"#).is_err());
    }
}
