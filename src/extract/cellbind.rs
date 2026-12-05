//! 格级绑定（对应任务 7：格级绑定）。
//!
//! 源产品代码证据：内核 `StructuredCell` 的字段契约是
//! `(row, col, rowspan, colspan, is_header, text, page_pt_bbox:[x1,y1,x2,y2])`，
//! bbox 为归一化轴向盒；`TextItem` 则只带文本与轴对齐盒。
//!
//! 定性：**改写**。归属规则有两条：一格多文本按各 item 的 bbox **中心点**
//! 归属；一个文本跨多格时按与格子的**重叠宽度**切分，不做静默丢弃。输出
//! 可直接转成内核 `StructuredCell`，供下游合并单元格还原与溯源使用。

use pdf_core::tables::StructuredCell;
use pdf_core::TextItem;

use crate::extract::header::detect_header_rows;
use crate::extract::tables::DetectedTable;

/// audit 里片段字段的最大长度（超出截断并加省略号）。
pub const SNIPPET_MAX_CHARS: usize = 40;

/// 一个单元格的绑定结果。
#[derive(Debug, Clone, PartialEq)]
pub struct CellBinding {
    pub row: usize,
    pub col: usize,
    pub rowspan: usize,
    pub colspan: usize,
    pub is_header: bool,
    /// 单元格归拢后的文本。
    pub text: String,
    /// 归一化轴向盒 `(x_left, y_min, x_right, y_max)`。
    ///
    /// y 按「小值在前」存放，与内核 `StructuredCell.page_pt_bbox` 的四元组
    /// 顺序逐字段一致；调用方若要渲染坐标，自行按页面高度翻转。
    pub page_pt_bbox: (f32, f32, f32, f32),
    /// 原文片段（非空，供 audit.csv 与溯源）。
    pub snippet: String,
}

impl CellBinding {
    /// 转成内核结构化单元格：字段逐项照搬，bbox 顺序不变。
    pub fn to_structured(&self) -> StructuredCell {
        StructuredCell {
            row: self.row,
            col: self.col,
            rowspan: self.rowspan,
            colspan: self.colspan,
            is_header: self.is_header,
            text: self.text.clone(),
            page_pt_bbox: [
                self.page_pt_bbox.0,
                self.page_pt_bbox.1,
                self.page_pt_bbox.2,
                self.page_pt_bbox.3,
            ],
        }
    }
}

/// 把检出的表与页面原文条目绑成逐格结果。
///
/// 先按条目中心点定行、按盒子水平重叠定列；若一条文本横跨多个列，按与各列
/// 的重叠宽度把字符切成若干份分别归入，绝不整段塞进其中一格或静默丢弃。
pub fn from_detected(table: &DetectedTable, items: &[TextItem]) -> Vec<CellBinding> {
    let rows = table.cells.len();
    let cols = table.col_count();
    if rows == 0 {
        return Vec::new();
    }
    let header_rows = detect_header_rows(table);

    // 每格收集 (到达顺序, 文本片段)；顺序即原文顺序，拼接时可还原阅读顺序。
    let mut pieces: Vec<Vec<String>> = vec![Vec::new(); rows * cols];

    for item in items {
        let text = item.text.trim();
        if text.is_empty() {
            continue;
        }
        let Some(row) = locate_row(table, item.y + item.height / 2.0, rows) else {
            continue;
        };
        let ix1 = item.x;
        let ix2 = item.x + item.width;
        let mut overlaps: Vec<(usize, f32)> = (0..cols)
            .map(|col| {
                let (x1, x2) = column_bounds(table, col);
                (col, (ix2.min(x2) - ix1.max(x1)).max(0.0))
            })
            .filter(|(_, width)| *width > 0.0)
            .collect();

        if overlaps.is_empty() {
            // 完全落在列外：按中心 x 归到最近一列，仍留痕。
            let center_x = (ix1 + ix2) / 2.0;
            let nearest = (0..cols)
                .min_by(|a, b| {
                    let (ax1, ax2) = column_bounds(table, *a);
                    let (bx1, bx2) = column_bounds(table, *b);
                    let da = (center_x - (ax1 + ax2) / 2.0).abs();
                    let db = (center_x - (bx1 + bx2) / 2.0).abs();
                    da.total_cmp(&db)
                })
                .unwrap_or(0);
            overlaps.push((nearest, 1.0));
        }

        let fragments = if overlaps.len() == 1 {
            vec![text.to_string()]
        } else {
            split_by_overlap(text, &overlaps.iter().map(|(_, w)| *w).collect::<Vec<_>>())
        };
        for ((col, _), fragment) in overlaps.into_iter().zip(fragments) {
            if !fragment.is_empty() {
                pieces[row * cols + col].push(fragment);
            }
        }
    }

    let mut out = Vec::with_capacity(rows * cols);
    for row in 0..rows {
        for col in 0..cols {
            let text = pieces[row * cols + col].join(" ").trim().to_string();
            out.push(CellBinding {
                row,
                col,
                rowspan: 1,
                colspan: 1,
                is_header: row < header_rows,
                text: text.clone(),
                page_pt_bbox: cell_bbox(table, row, col),
                snippet: make_snippet(&text),
            });
        }
    }
    out
}

/// 行的归属：中心点落在哪条行带里；带外归到最近的一条。
fn locate_row(table: &DetectedTable, center_y: f32, rows: usize) -> Option<usize> {
    let mut best = None;
    for row in 0..rows {
        let top = table.rows.get(row).copied().unwrap_or(0.0);
        let bottom = table.rows.get(row + 1).copied().unwrap_or(top - 1.0);
        let hi = top.max(bottom);
        let lo = top.min(bottom);
        if center_y >= lo && center_y <= hi {
            return Some(row);
        }
        let distance = (center_y - (hi + lo) / 2.0).abs();
        if best.map(|(_, d)| distance < d).unwrap_or(true) {
            best = Some((row, distance));
        }
    }
    best.map(|(row, _)| row)
}

/// 列左右边界（末列缺右边界时给一个保底宽度）。
fn column_bounds(table: &DetectedTable, col: usize) -> (f32, f32) {
    let x1 = table.columns.get(col).copied().unwrap_or(0.0);
    let x2 = table.columns.get(col + 1).copied().unwrap_or(x1 + 1.0);
    (x1.min(x2), x1.max(x2))
}

/// 单元格轴向盒 `(x_left, y_min, x_right, y_max)`。
fn cell_bbox(table: &DetectedTable, row: usize, col: usize) -> (f32, f32, f32, f32) {
    let (x1, x2) = column_bounds(table, col);
    let top = table.rows.get(row).copied().unwrap_or(0.0);
    let bottom = table.rows.get(row + 1).copied().unwrap_or(top - 1.0);
    (x1, top.min(bottom), x2, top.max(bottom))
}

/// 按重叠宽度把文本的字符切成尽量成比例的若干份。
fn split_by_overlap(text: &str, weights: &[f32]) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || weights.is_empty() {
        return vec![String::new(); weights.len()];
    }
    let total: f32 = weights.iter().sum();
    if total <= 0.0 {
        let mut out = vec![String::new(); weights.len()];
        out[0] = text.to_string();
        return out;
    }
    // 按权重分配，至少 1 字；余数补给权重最大的那几格，保证总字数守恒。
    let mut counts: Vec<usize> = weights
        .iter()
        .map(|w| ((*w / total) * chars.len() as f32).floor() as usize)
        .collect();
    for count in &mut counts {
        *count = (*count).min(chars.len());
    }
    let mut remaining = chars.len().saturating_sub(counts.iter().sum());
    let mut order: Vec<usize> = (0..weights.len()).collect();
    order.sort_by(|a, b| weights[*b].total_cmp(&weights[*a]));
    let mut cursor = 0usize;
    while remaining > 0 && !order.is_empty() {
        counts[order[cursor % order.len()]] += 1;
        remaining -= 1;
        cursor += 1;
    }
    let mut out = Vec::with_capacity(weights.len());
    let mut pos = 0usize;
    for count in counts {
        let end = (pos + count).min(chars.len());
        out.push(chars[pos..end].iter().collect());
        pos = end;
    }
    out
}

/// 原文片段：非空文本必有非空片段，过长截断留痕。
fn make_snippet(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= SNIPPET_MAX_CHARS {
        return text.to_string();
    }
    let mut out: String = chars[..SNIPPET_MAX_CHARS].iter().collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str, x: f32, y: f32, width: f32) -> TextItem {
        TextItem {
            text: text.to_string(),
            x,
            y,
            width,
            height: 10.0,
            rotation: 0.0,
            advance_known: true,
            font: "F1".to_string(),
            font_tag: "F1".to_string(),
            legacy_symbol_rewrite: false,
            font_size: 10.0,
            page: 1,
            is_bold: false,
            is_italic: false,
            font_weight: None,
            bold_source: None,
            fixed_pitch: None,
            fill_color: None,
            stroke_color: None,
            render_mode: None,
            is_underline: false,
            is_strikeout: false,
            layout_strikeout: false,
            item_type: pdf_core::types::ItemType::Text,
            mcid: None,
            baseline_shift: 0.0,
        }
    }

    fn table() -> DetectedTable {
        DetectedTable {
            page: 1,
            index: 0,
            columns: vec![0.0, 100.0, 200.0],
            rows: vec![700.0, 680.0],
            cells: vec![vec!["指标".into(), "本期".into(), "单位".into()]],
        }
    }

    #[test]
    fn 一格多文本按中心点归到同一格() {
        let bindings = from_detected(
            &table(),
            &[item("门", 10.0, 690.0, 12.0), item("诊", 30.0, 690.0, 12.0)],
        );
        assert_eq!(bindings.len(), 3);
        assert_eq!(bindings[0].text, "门 诊");
        assert!(bindings[1].text.is_empty());
        assert!(bindings[2].text.is_empty());
    }

    #[test]
    fn 一条文本跨两格按重叠宽度切分() {
        let bindings = from_detected(&table(), &[item("ABCDEFGH", 50.0, 690.0, 100.0)]);
        assert_eq!(bindings[0].text, "ABCD");
        assert_eq!(bindings[1].text, "EFGH");
    }

    #[test]
    fn 转成结构化单元格逐字段相等() {
        let binding = CellBinding {
            row: 2,
            col: 3,
            rowspan: 2,
            colspan: 3,
            is_header: true,
            text: "合计".into(),
            page_pt_bbox: (10.0, 20.0, 30.0, 40.0),
            snippet: "合计".into(),
        };
        let cell = binding.to_structured();
        assert_eq!(cell.row, binding.row);
        assert_eq!(cell.col, binding.col);
        assert_eq!(cell.rowspan, binding.rowspan);
        assert_eq!(cell.colspan, binding.colspan);
        assert_eq!(cell.is_header, binding.is_header);
        assert_eq!(cell.text, binding.text);
        assert_eq!(cell.page_pt_bbox, [10.0, 20.0, 30.0, 40.0]);
    }

    #[test]
    fn 绑定后单元格的包围盒与片段非空() {
        let bindings = from_detected(&table(), &[item("12,480", 110.0, 690.0, 40.0)]);
        let bound = bindings
            .iter()
            .find(|b| !b.text.is_empty())
            .expect("有绑定");
        assert_eq!(bound.page_pt_bbox, (100.0, 680.0, 200.0, 700.0));
        assert!(!bound.snippet.is_empty());
        assert_eq!(bound.snippet, "12,480");
    }
}
