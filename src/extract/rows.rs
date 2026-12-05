//! 表格行 → 带原文锚点的指标行。
//!
//! 「每个数字都写着取自哪个文件第几页」是从这里开始的：一条指标行落盘时，
//! 同时落一条溯源记录（文件 / sha256 / 页 / 表 / 行 / 列 / 坐标 / 原文片段）。
//!
//! 竖切阶段的三条规矩：
//! - **目录即白名单**：行名对不上区域指标目录，就不是一条指标行（合计行、
//!   「其中」行自然被挡在外面）；
//! - **值列按表头认**：值在哪一列由表头期间标签决定，不由列序猜；
//! - **读不出就留空**：破折号、空格、缺列一律留空，绝不填 0。

use std::collections::HashMap;

use pdf_core::TextItem;
use sha2::{Digest, Sha256};

use crate::catalog::Catalog;
use crate::extract::tables::DetectedTable;
use crate::model::{merge_source, MetricRow, ProvenanceRecord};

/// 一次抽取所需的上下文。
pub struct ExtractionContext<'a> {
    pub period: &'a str,
    pub member_code: &'a str,
    pub member_name: &'a str,
    pub template_version: &'a str,
    pub file_name: &'a str,
    pub file_sha256: &'a str,
    pub catalog: &'a Catalog,
}

/// 抽取结果。
#[derive(Debug, Default)]
pub struct RowExtraction {
    /// 指标行。
    pub rows: Vec<MetricRow>,
    /// 与指标行一一对应的溯源记录。
    pub provenance: Vec<ProvenanceRecord>,
    /// 未进指标目录的行数（合计行、「其中」行、未知指标都在此计数）。
    pub rows_not_in_catalog: usize,
    /// 认不出值列的表数。
    pub tables_without_value_column: usize,
}

/// 从检出的表格里抽出指标行与溯源记录。
pub fn extract_rows(
    tables: &[DetectedTable],
    items_by_page: &HashMap<u32, Vec<TextItem>>,
    ctx: &ExtractionContext<'_>,
) -> RowExtraction {
    let mut out = RowExtraction::default();
    // 跨页续表没有表头，列含义从上一张同列数的表继承
    let mut inherited: HashMap<usize, (usize, Option<usize>)> = HashMap::new();

    for table in tables {
        let cols = table.col_count();
        let (value_col, unit_col) = match resolve_columns(table, ctx.period) {
            Some(resolved) => resolved,
            None => match inherited.get(&cols) {
                Some(resolved) => *resolved,
                None => {
                    out.tables_without_value_column += 1;
                    continue;
                }
            },
        };
        inherited.insert(cols, (value_col, unit_col));

        let page_items = items_by_page.get(&table.page).cloned().unwrap_or_default();

        for (row_idx, row) in table.cells.iter().enumerate() {
            let label = row.first().map(|s| s.trim()).unwrap_or("");
            if label.is_empty() {
                continue;
            }
            let Some((entry, _hit_alias)) = ctx.catalog.lookup_with_alias(label) else {
                out.rows_not_in_catalog += 1;
                continue;
            };

            let raw_value = row.get(value_col).map(|s| s.trim()).unwrap_or("");
            let raw_unit = unit_col
                .filter(|c| *c != value_col)
                .and_then(|c| row.get(c))
                .map(|s| s.trim())
                .unwrap_or("");
            let unit = if raw_unit.is_empty() {
                entry.unit.clone()
            } else {
                raw_unit.to_string()
            };

            let missing = is_missing_marker(raw_value);
            let value = if missing {
                String::new()
            } else {
                raw_value.to_string()
            };

            let rect = cell_rect(table, row_idx, value_col);
            let bound = bind_item(&page_items, raw_value, rect);
            // 值缺失优先：原文里写的是「—」这类占位，值留空，溯源仍留原文
            let (bbox, extract_path, confidence) = match (missing, bound) {
                (true, bbox) => (
                    format_bbox(bbox.unwrap_or(rect)),
                    "missing_value".to_string(),
                    "0.00".to_string(),
                ),
                (false, Some(bbox)) => (
                    format_bbox(bbox),
                    "cell_text".to_string(),
                    "1.00".to_string(),
                ),
                (false, None) => (
                    format_bbox(rect),
                    "cell_rect".to_string(),
                    "0.50".to_string(),
                ),
            };

            let snippet = raw_value.to_string();
            let record_id = record_id(
                ctx.file_sha256,
                table.page,
                table.index,
                row_idx,
                value_col,
                &snippet,
            );

            out.provenance.push(ProvenanceRecord {
                record_id: record_id.clone(),
                period: ctx.period.to_string(),
                member_code: ctx.member_code.to_string(),
                template_version: ctx.template_version.to_string(),
                metric_id: entry.metric_id.clone(),
                file_name: ctx.file_name.to_string(),
                file_sha256: ctx.file_sha256.to_string(),
                page: table.page,
                table_index: table.index,
                row: row_idx,
                col: value_col,
                page_pt_bbox: bbox,
                snippet: snippet.clone(),
                extract_path,
                confidence,
                page_end: None,
            });

            out.rows.push(MetricRow {
                period: ctx.period.to_string(),
                member_code: ctx.member_code.to_string(),
                member_name: ctx.member_name.to_string(),
                template_version: ctx.template_version.to_string(),
                metric_id: entry.metric_id.clone(),
                metric_name: entry.name.clone(),
                value,
                unit,
                source_file: ctx.file_name.to_string(),
                source_page: table.page,
                source_table_index: table.index,
                source_row: row_idx,
                source_col: value_col,
                merge_source: merge_source::ALIAS.to_string(),
                merge_confidence: "1.00".to_string(),
                confirmed: "rule_matched".to_string(),
            });
        }
    }

    out
}

/// 溯源记录主键：同一份文件同一格永远得到同一个 id。
pub fn record_id(
    file_sha256: &str,
    page: u32,
    table_index: usize,
    row: usize,
    col: usize,
    raw_text: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(file_sha256.as_bytes());
    hasher.update(b"|");
    hasher.update(page.to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(table_index.to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(row.to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(col.to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(raw_text.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// 认出「值列」与「单位列」。
///
/// 先找表头里与报送期间一致的标签（表一表头写「2026 年 1 月」，报送期间是
/// `2026-01`），再找写着「本期」的表头，最后才由上一张同列数的表继承 ——
/// 跨页续表没有表头，靠继承拿到列含义。
fn resolve_columns(table: &DetectedTable, period: &str) -> Option<(usize, Option<usize>)> {
    let forms = period_forms(period);
    let mut value_col = None;
    let mut unit_col = None;

    for row in &table.cells {
        for (col, cell) in row.iter().enumerate() {
            let text = cell.trim();
            if text.is_empty() {
                continue;
            }
            let normalized = normalize_label(text);
            if value_col.is_none() && forms.iter().any(|f| f == &normalized) {
                value_col = Some(col);
            }
            if unit_col.is_none() && (normalized == "计量单位" || normalized == "单位") {
                unit_col = Some(col);
            }
        }
        if value_col.is_some() && unit_col.is_some() {
            break;
        }
    }

    if value_col.is_none() {
        for row in &table.cells {
            for (col, cell) in row.iter().enumerate() {
                if cell.contains("本期") {
                    value_col = Some(col);
                    break;
                }
            }
            if value_col.is_some() {
                break;
            }
        }
    }

    let value_col = value_col?;
    let unit_col = unit_col.or(if value_col >= 1 {
        Some(value_col - 1)
    } else {
        None
    });
    Some((value_col, unit_col))
}

/// 单元格矩形：`(x1, y_bottom, x2, y_top)`，PDF 用户空间（左下原点）。
fn cell_rect(table: &DetectedTable, row: usize, col: usize) -> (f32, f32, f32, f32) {
    let x1 = table.columns.get(col).copied().unwrap_or(0.0);
    let x2 = table.columns.get(col + 1).copied().unwrap_or(x1 + 1.0);
    // 行边界是降序的：rows[0] 在最上
    let top = table.rows.get(row).copied().unwrap_or(0.0);
    let bottom = table.rows.get(row + 1).copied().unwrap_or(top - 1.0);
    (x1, bottom, x2, top)
}

/// 把单元格文本绑回原文条目，取它的坐标框。
///
/// 归属判据是「条目框与单元格框相交」：行边界取的是文字基线，条目的中心
/// 常常落在基线之上，用中心点判会漏掉同一行里紧挨着的条目。
fn bind_item(
    items: &[TextItem],
    cell_text: &str,
    rect: (f32, f32, f32, f32),
) -> Option<(f32, f32, f32, f32)> {
    let target = cell_text.trim();
    if target.is_empty() {
        return None;
    }
    let (x1, y1, x2, y2) = rect;
    let cx_rect = (x1 + x2) / 2.0;
    let cy_rect = (y1 + y2) / 2.0;

    let mut best: Option<(f32, (f32, f32, f32, f32))> = None;
    for item in items {
        if item.text.trim() != target {
            continue;
        }
        let ix1 = item.x;
        let ix2 = item.x + item.width;
        let iy1 = item.y;
        let iy2 = item.y + item.height;
        let overlaps = ix1 < x2 + 2.0 && ix2 > x1 - 2.0 && iy1 < y2 + 2.0 && iy2 > y1 - 2.0;
        if !overlaps {
            continue;
        }
        let cx = (ix1 + ix2) / 2.0;
        let cy = (iy1 + iy2) / 2.0;
        let dist = ((cx - cx_rect).powi(2) + (cy - cy_rect).powi(2)).sqrt();
        let bbox = (ix1, iy1, ix2, iy2);
        if best.map(|(d, _)| dist < d).unwrap_or(true) {
            best = Some((dist, bbox));
        }
    }
    best.map(|(_, bbox)| bbox)
}

/// 坐标四元组写成固定串。
pub fn format_bbox(bbox: (f32, f32, f32, f32)) -> String {
    format!("{:.1};{:.1};{:.1};{:.1}", bbox.0, bbox.1, bbox.2, bbox.3)
}

/// 「没报」的各种写法。命中即留空，不填 0。
pub fn is_missing_marker(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    matches!(
        trimmed,
        "—" | "–" | "-" | "－" | "/" | "／" | "N/A" | "n/a" | "无" | "未报"
    )
}

/// 全半角归一 + 去空白。
pub fn normalize_label(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let code = ch as u32;
        let mapped = if (0xFF01..=0xFF5E).contains(&code) {
            char::from_u32(code - 0xFEE0)
        } else if code == 0x3000 {
            Some(' ')
        } else {
            Some(ch)
        };
        if let Some(c) = mapped {
            if !c.is_whitespace() {
                out.push(c);
            }
        }
    }
    out
}

/// 一个期间的各种写法，用来和表头标签比对。
pub fn period_forms(period: &str) -> Vec<String> {
    let mut forms = vec![normalize_label(period)];
    if let Some((year, month)) = period.split_once('-') {
        if let Ok(mm) = month.trim().parse::<u32>() {
            forms.push(normalize_label(&format!("{}年{}月", year, mm)));
            forms.push(normalize_label(&format!("{}{:02}", year, mm)));
        }
    }
    forms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 期间写法能对上表头() {
        let forms = period_forms("2026-01");
        assert!(forms.contains(&"2026-01".to_string()));
        assert!(forms.contains(&"2026年1月".to_string()));
        assert!(forms.contains(&"202601".to_string()));
        assert!(normalize_label("2026 年 1 月") == "2026年1月");
    }

    #[test]
    fn 没报的写法一律判为空() {
        assert!(is_missing_marker(""));
        assert!(is_missing_marker("   "));
        assert!(is_missing_marker("—"));
        assert!(is_missing_marker("／"));
        assert!(!is_missing_marker("0"));
        assert!(!is_missing_marker("12,480"));
    }

    #[test]
    fn 溯源主键稳定且随格变化() {
        let a = record_id("abc", 2, 0, 3, 1, "12,480");
        let b = record_id("abc", 2, 0, 3, 1, "12,480");
        let c = record_id("abc", 2, 0, 4, 1, "12,480");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 64);
    }
}
