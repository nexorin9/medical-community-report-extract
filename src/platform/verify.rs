//! 回读校验（任务 37）——回读区域平台并逐字段比对。
//!
//! 证据：README「回读区域平台并逐字段比对」与「每个数字都带出处」。
//! 定性：只比对八个报送字段（含 source_file / source_page），逐条差异写 BOM CSV；
//! 回读不到该期要明确报错「尚未写回」，不把空远端当「全部一致」糊弄过去。

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::model::MetricRow;

/// 回读端点路径。
pub const VERIFY_PATH: &str = "/api/v1/regional-summary-reports";
/// 单次 HTTP 超时（秒）。
pub const HTTP_TIMEOUT_SECS: u64 = 30;
/// 差异 CSV 的固定列序。
pub const VERIFY_COLUMNS: [&str; 4] = ["key", "field", "local", "remote"];
/// 逐字段比对的报送字段（固定）。
pub const VERIFY_FIELDS: [&str; 8] = [
    "member_code",
    "metric_id",
    "value",
    "unit",
    "source_file",
    "source_page",
    "period",
    "template_version",
];

/// 一条逐字段差异。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyDiff {
    pub key: String,
    pub field: String,
    pub local: String,
    pub remote: String,
}

/// 行键：期间 × 成员 × 模板 × 指标，唯一指向一条汇总。
pub fn row_key(row: &MetricRow) -> String {
    format!(
        "{}|{}|{}|{}",
        row.period, row.member_code, row.template_version, row.metric_id
    )
}

fn field_value(row: &MetricRow, field: &str) -> String {
    match field {
        "member_code" => row.member_code.clone(),
        "metric_id" => row.metric_id.clone(),
        "value" => row.value.clone(),
        "unit" => row.unit.clone(),
        "source_file" => row.source_file.clone(),
        "source_page" => row.source_page.to_string(),
        "period" => row.period.clone(),
        "template_version" => row.template_version.clone(),
        _ => String::new(),
    }
}

/// 纯函数：本地与远端逐条逐字段比对，缺行也记差异。
pub fn diff(local: &[MetricRow], remote: &[MetricRow]) -> Vec<VerifyDiff> {
    let mut remote_map: BTreeMap<String, &MetricRow> = BTreeMap::new();
    for row in remote {
        remote_map.insert(row_key(row), row);
    }
    let mut out = Vec::new();
    let mut seen = BTreeMap::new();
    for row in local {
        let key = row_key(row);
        seen.insert(key.clone(), true);
        match remote_map.get(&key) {
            None => out.push(VerifyDiff {
                key,
                field: "<row>".to_string(),
                local: "存在".to_string(),
                remote: "缺失".to_string(),
            }),
            Some(other) => {
                for field in VERIFY_FIELDS {
                    let a = field_value(row, field);
                    let b = field_value(other, field);
                    if a != b {
                        out.push(VerifyDiff {
                            key: key.clone(),
                            field: field.to_string(),
                            local: a,
                            remote: b,
                        });
                    }
                }
            }
        }
    }
    for (key, _) in remote_map {
        if !seen.contains_key(&key) {
            out.push(VerifyDiff {
                key,
                field: "<row>".to_string(),
                local: "缺失".to_string(),
                remote: "存在".to_string(),
            });
        }
    }
    out
}

/// 写出差异 CSV：UTF-8 BOM，列序 key,field,local,remote。
pub fn write_diff_csv(path: &Path, diffs: &[VerifyDiff]) -> Result<()> {
    let mut file = File::create(path).with_context(|| format!("写不出：{}", path.display()))?;
    file.write_all(&[0xEF, 0xBB, 0xBF])
        .with_context(|| format!("写 BOM 失败：{}", path.display()))?;
    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .from_writer(file);
    writer
        .write_record(VERIFY_COLUMNS)
        .with_context(|| format!("写差异表头失败：{}", path.display()))?;
    for d in diffs {
        writer
            .write_record([&d.key, &d.field, &d.local, &d.remote])
            .with_context(|| format!("写差异行失败：{}", path.display()))?;
    }
    writer
        .flush()
        .with_context(|| format!("落盘失败：{}", path.display()))?;
    Ok(())
}

/// 纯函数：解析平台回读响应；`rows` / `items` 均可，缺关键字段即报错。
pub fn parse_remote(json: &str) -> Result<Vec<MetricRow>> {
    let value: Value = serde_json::from_str(json).context("回读响应不是合法 JSON")?;
    let rows = value
        .get("rows")
        .or_else(|| value.get("items"))
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("回读响应缺少 rows 数组"))?;
    let mut out = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let get = |name: &str| -> String {
            row.get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let num = |name: &str| -> u64 { row.get(name).and_then(Value::as_u64).unwrap_or(0) };
        let metric_id = get("metric_id");
        if metric_id.is_empty() {
            bail!("回读响应第 {} 条缺 metric_id，拒绝当作一致", i + 1);
        }
        out.push(MetricRow {
            period: get("period"),
            member_code: get("member_code"),
            member_name: get("member_name"),
            template_version: get("template_version"),
            metric_id,
            metric_name: get("metric_name"),
            value: get("value"),
            unit: get("unit"),
            source_file: get("source_file"),
            source_page: num("source_page") as u32,
            source_table_index: num("source_table_index") as usize,
            source_row: num("source_row") as usize,
            source_col: num("source_col") as usize,
            merge_source: get("merge_source"),
            merge_confidence: get("merge_confidence"),
            confirmed: get("confirmed"),
        });
    }
    Ok(out)
}

/// 区域平台回读客户端。
#[derive(Clone)]
pub struct VerifyClient {
    pub base_url: String,
    pub token: String,
}

impl std::fmt::Debug for VerifyClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VerifyClient")
            .field("base_url", &self.base_url)
            .field("token", &"<已设置>")
            .finish()
    }
}

impl VerifyClient {
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            token: token.into(),
        }
    }

    /// 回读当期汇总；本期尚未写回（404）要明确报错。
    pub fn read_remote(&self, period: &str) -> Result<Vec<MetricRow>> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
            .build()
            .context("构造回读 HTTP 客户端失败")?;
        let url = format!(
            "{}{}?period={}",
            self.base_url.trim_end_matches('/'),
            VERIFY_PATH,
            period
        );
        let response = client.get(&url).bearer_auth(&self.token).send()
            .context("回读区域平台失败")?;
        let status = response.status().as_u16();
        if status == 404 {
            bail!("尚未写回：区域平台没有 {} 的汇总", period);
        }
        if status == 401 || status == 403 {
            bail!("区域平台拒绝回读（HTTP {}），不重试", status);
        }
        if !(200..=299).contains(&status) {
            bail!("回读区域平台失败（HTTP {}）", status);
        }
        let text = response.text().context("读回读响应体失败")?;
        parse_remote(&text)
    }

    /// 回读 + 逐字段比对 + 差异落盘。
    pub fn verify(&self, local: &[MetricRow], period: &str, diff_csv: &Path) -> Result<Vec<VerifyDiff>> {
        let remote = self.read_remote(period)?;
        let diffs = diff(local, &remote);
        write_diff_csv(diff_csv, &diffs)?;
        Ok(diffs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    fn row(value: &str) -> MetricRow {
        MetricRow {
            period: "2026-01".to_string(),
            member_code: "MEMBER_A".to_string(),
            member_name: String::new(),
            template_version: "v1".to_string(),
            metric_id: "M001".to_string(),
            metric_name: "门诊诊疗人次".to_string(),
            value: value.to_string(),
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
    fn 逐字段相等无差异() {
        assert!(diff(&[row("12480")], &[row("12480")]).is_empty());
        assert_eq!(
            VERIFY_FIELDS,
            [
                "member_code", "metric_id", "value", "unit", "source_file", "source_page",
                "period", "template_version"
            ]
        );
    }

    #[test]
    fn 篡改一个value能抓到差异() {
        let diffs = diff(&[row("12480")], &[row("99999")]);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].field, "value");
        assert_eq!(diffs[0].local, "12480");
        assert_eq!(diffs[0].remote, "99999");
        assert!(diffs[0].key.contains("M001"));
    }

    #[test]
    fn 远端缺行也记差异() {
        let diffs = diff(&[row("1")], &[]);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].field, "<row>");
    }

    #[test]
    fn 差异csv带bom且可解析() {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("medcom-verify-{}-{}.csv", std::process::id(), n));
        let diffs = diff(&[row("12480")], &[row("99999")]);
        write_diff_csv(&path, &diffs).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
        let text = String::from_utf8(bytes[3..].to_vec()).unwrap();
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(true)
            .from_reader(text.as_bytes());
        let headers = reader.headers().unwrap();
        assert_eq!(&headers[0], "key");
        assert_eq!(&headers[1], "field");
        assert_eq!(&headers[2], "local");
        assert_eq!(&headers[3], "remote");
        let records: Vec<_> = reader.records().collect();
        assert_eq!(records.len(), 1);
        let record = records[0].as_ref().unwrap();
        assert_eq!(&record[1], "value");
        assert_eq!(&record[2], "12480");
        assert_eq!(&record[3], "99999");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn 回读解析保留出处字段() {
        let text = r#"{"rows":[{"member_code":"MEMBER_A","metric_id":"M001","value":"1","unit":"人次","source_file":"a.pdf","source_page":2,"period":"2026-01","template_version":"v1"}]}"#;
        let rows = parse_remote(text).unwrap();
        assert_eq!(rows[0].source_file, "a.pdf");
        assert_eq!(rows[0].source_page, 2);
        assert!(parse_remote(r#"{"rows":[{}]}"#).is_err());
    }
}
