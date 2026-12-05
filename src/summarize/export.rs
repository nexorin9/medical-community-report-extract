//! 导出包的三张表。
//!
//! 三张表都是提交物本身：专员直接交上去、区域平台直接消费，所以列序写死、
//! 编码带 BOM（Windows Excel 双击直开不乱码）、缺失值写空串（不写 0）。
//! 下游按列序解析，列序一改就是另一张表了。

use std::fs::File;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};

use crate::model::{MetricRow, ProvenanceRecord, ReprocessRecord};

/// `summary.csv` 的固定列序。
pub const SUMMARY_COLUMNS: [&str; 16] = [
    "period",
    "member_code",
    "member_name",
    "template_version",
    "metric_id",
    "metric_name",
    "value",
    "unit",
    "source_file",
    "source_page",
    "source_table_index",
    "source_row",
    "source_col",
    "merge_source",
    "merge_confidence",
    "confirmed",
];

/// `provenance.csv` 的固定列序。
pub const PROVENANCE_COLUMNS: [&str; 15] = [
    "record_id",
    "period",
    "member_code",
    "template_version",
    "metric_id",
    "file_name",
    "file_sha256",
    "page",
    "table_index",
    "row",
    "col",
    "page_pt_bbox",
    "snippet",
    "extract_path",
    "confidence",
];

/// `needs_reprocess.csv` 的固定列序。
pub const REPROCESS_COLUMNS: [&str; 8] = [
    "period",
    "member_code",
    "file_name",
    "sha256",
    "page",
    "reason",
    "detail",
    "action",
];

/// 写出 `summary.csv`。
pub fn write_summary(path: &Path, rows: &[MetricRow]) -> Result<()> {
    let records: Vec<Vec<String>> = rows.iter().map(summary_record).collect();
    write_csv(path, &SUMMARY_COLUMNS, &records)
}

/// 写出 `provenance.csv`。
pub fn write_provenance(path: &Path, rows: &[ProvenanceRecord]) -> Result<()> {
    let records: Vec<Vec<String>> = rows.iter().map(provenance_record).collect();
    write_csv(path, &PROVENANCE_COLUMNS, &records)
}

/// 写出 `needs_reprocess.csv`。
pub fn write_needs_reprocess(path: &Path, rows: &[ReprocessRecord]) -> Result<()> {
    let records: Vec<Vec<String>> = rows.iter().map(reprocess_record).collect();
    write_csv(path, &REPROCESS_COLUMNS, &records)
}

/// UTF-8 with BOM 的 CSV 写出。空数据也写表头，不留半截文件。
fn write_csv(path: &Path, columns: &[&str], records: &[Vec<String>]) -> Result<()> {
    let mut file = File::create(path).with_context(|| format!("写不出：{}", path.display()))?;
    file.write_all(&[0xEF, 0xBB, 0xBF])
        .with_context(|| format!("写 BOM 失败：{}", path.display()))?;

    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .from_writer(file);

    writer
        .write_record(columns.iter().map(|c| c.to_string()))
        .with_context(|| format!("写表头失败：{}", path.display()))?;
    for record in records {
        writer
            .write_record(record)
            .with_context(|| format!("写数据行失败：{}", path.display()))?;
    }
    writer
        .flush()
        .with_context(|| format!("落盘失败：{}", path.display()))?;
    Ok(())
}

fn summary_record(row: &MetricRow) -> Vec<String> {
    vec![
        row.period.clone(),
        row.member_code.clone(),
        row.member_name.clone(),
        row.template_version.clone(),
        row.metric_id.clone(),
        row.metric_name.clone(),
        row.value.clone(),
        row.unit.clone(),
        row.source_file.clone(),
        row.source_page.to_string(),
        row.source_table_index.to_string(),
        row.source_row.to_string(),
        row.source_col.to_string(),
        row.merge_source.clone(),
        row.merge_confidence.clone(),
        row.confirmed.clone(),
    ]
}

fn provenance_record(row: &ProvenanceRecord) -> Vec<String> {
    vec![
        row.record_id.clone(),
        row.period.clone(),
        row.member_code.clone(),
        row.template_version.clone(),
        row.metric_id.clone(),
        row.file_name.clone(),
        row.file_sha256.clone(),
        row.page.to_string(),
        row.table_index.to_string(),
        row.row.to_string(),
        row.col.to_string(),
        row.page_pt_bbox.clone(),
        row.snippet.clone(),
        row.extract_path.clone(),
        row.confidence.clone(),
    ]
}

fn reprocess_record(row: &ReprocessRecord) -> Vec<String> {
    vec![
        row.period.clone(),
        row.member_code.clone(),
        row.file_name.clone(),
        row.sha256.clone(),
        row.page.to_string(),
        row.reason.clone(),
        row.detail.clone(),
        row.action.clone(),
    ]
}

/// 读回 `summary.csv`（供 writeback / verify / confirm 消费）。
/// 用固定列序按名取值，不依赖列顺序漂移；BOM 由 utf-8-sig 处理。
pub fn read_summary(path: &Path) -> Result<Vec<MetricRow>> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_path(path)
        .with_context(|| format!("读不了 summary.csv：{}", path.display()))?;
    let mut out = Vec::new();
    let num = |r: &csv::StringRecord, name: &str| -> u32 {
        r.get(SUMMARY_COLUMNS.iter().position(|c| *c == name).unwrap_or(0))
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let usz = |r: &csv::StringRecord, name: &str| -> usize { num(r, name) as usize };
    let val = |r: &csv::StringRecord, name: &str| -> String {
        r.get(SUMMARY_COLUMNS.iter().position(|c| *c == name).unwrap_or(0))
            .unwrap_or("")
            .trim_start_matches('\u{feff}')
            .to_string()
    };
    for record in reader.records() {
        let record = record?;
        out.push(MetricRow {
            period: val(&record, "period"),
            member_code: val(&record, "member_code"),
            member_name: val(&record, "member_name"),
            template_version: val(&record, "template_version"),
            metric_id: val(&record, "metric_id"),
            metric_name: val(&record, "metric_name"),
            value: val(&record, "value"),
            unit: val(&record, "unit"),
            source_file: val(&record, "source_file"),
            source_page: num(&record, "source_page"),
            source_table_index: usz(&record, "source_table_index"),
            source_row: usz(&record, "source_row"),
            source_col: usz(&record, "source_col"),
            merge_source: val(&record, "merge_source"),
            merge_confidence: val(&record, "merge_confidence"),
            confirmed: val(&record, "confirmed"),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 写读summary往返() {
        use crate::model::MetricRow;
        let dir = std::env::temp_dir().join("medcom-export-roundtrip");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("summary.csv");
        let row = MetricRow {
            period: "2026-01".into(), member_code: "A".into(), member_name: "成员A".into(),
            template_version: "v1".into(), metric_id: "M001".into(), metric_name: "门诊人次".into(),
            value: "12480".into(), unit: "人次".into(), source_file: "a.pdf".into(),
            source_page: 2, source_table_index: 0, source_row: 2, source_col: 2,
            merge_source: "alias".into(), merge_confidence: "1.00".into(), confirmed: "rule_matched".into(),
        };
        write_summary(&path, &[row]).unwrap();
        let back = read_summary(&path).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].metric_id, "M001");
        assert_eq!(back[0].value, "12480");
        assert_eq!(back[0].source_page, 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 列序固定不变() {
        assert_eq!(SUMMARY_COLUMNS[0], "period");
        assert_eq!(SUMMARY_COLUMNS[4], "metric_id");
        assert_eq!(SUMMARY_COLUMNS[15], "confirmed");
        assert_eq!(PROVENANCE_COLUMNS[0], "record_id");
        assert_eq!(PROVENANCE_COLUMNS[11], "page_pt_bbox");
        assert_eq!(REPROCESS_COLUMNS[5], "reason");
        assert_eq!(REPROCESS_COLUMNS[7], "action");
    }
}
