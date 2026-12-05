//! 表格检出。
//!
//! 复用抽取内核的对齐启发式检出（`tables::detect_tables`）：成员单位报的多是
//! Word/WPS 导出的表，有的有框线、有的没有框线只靠对齐，启发式这一路能同时
//! 兜住两种。矩形线框与矢量线两路（`detect_tables_from_rects` /
//! `detect_tables_from_lines`）在任务 6 接进来，三模取并集后按 bbox 重叠去重。
//!
//! 源产品代码证据：内核 `tables/mod.rs` 暴露的三种检出后端；本模块只改调用侧
//! （取并集 + 去重 + 统一成产品的 `DetectedTable`），不改内核。
//! 定性：**复用**（内核三种检出）+ **改写**（并集与去重策略）。

use pdf_core::tables::{
    detect_tables, detect_tables_from_lines, detect_tables_from_rects, Table as KernelTable,
};
use pdf_core::{PdfLine, PdfRect, TextItem};

/// 检出一张表。
#[derive(Debug, Clone)]
pub struct DetectedTable {
    /// 所在页（1 起）。
    pub page: u32,
    /// 该页内的表序号（0 起）。
    pub index: usize,
    /// 列边界（x 坐标，升序）。
    pub columns: Vec<f32>,
    /// 行边界（y 坐标，降序）。
    pub rows: Vec<f32>,
    /// 单元格文本，按 (行, 列) 排布。
    pub cells: Vec<Vec<String>>,
}

impl DetectedTable {
    /// 列数。
    pub fn col_count(&self) -> usize {
        self.columns.len().max(1)
    }
}

/// bbox 重叠去重阈值（IoU）：达到这个值就认定两模检出的是同一张表。
pub const TABLE_OVERLAP_DEDUP_THRESHOLD: f32 = 0.7;

/// bbox 的保底边长（pt）：极窄列 / 空表也算一个有限矩形，避免 IoU 除零。
const BBOX_MIN_EXTENT_PT: f32 = 1.0;

/// 页面正文字号的中位数，作为检出阈值。
///
/// 检出内核需要知道「正文字号多大」，才能把表格行和正文段落分开。
pub fn base_font_size(items: &[TextItem]) -> f32 {
    let sizes: Vec<f32> = items.iter().map(|i| i.font_size).collect();
    median_font_size(&sizes)
}

/// 一组字号的中位数（偶数个取偏大的那个）。
pub fn median_font_size(sizes: &[f32]) -> f32 {
    let mut valid: Vec<f32> = sizes.iter().copied().filter(|s| *s > 0.0).collect();
    if valid.is_empty() {
        return 10.0;
    }
    valid.sort_by(|a, b| a.total_cmp(b));
    valid[valid.len() / 2]
}

/// 检出某页的全部表格（对齐启发式单模，保留原有公开接口）。
pub fn detect_page_tables(items: &[TextItem], page: u32) -> Vec<DetectedTable> {
    let base = base_font_size(items);
    to_detected(detect_tables(items, base, false), page)
}

/// 三模检出：对齐启发式 + 矩形线框 + 矢量线，取并集后按 bbox 重叠去重。
///
/// 可靠性顺序是「启发式 → 矩形 → 矢量线」：重叠时保留先检出的那一份，避免
/// 同一张表在三模里各出一份、把下游指标行重复进汇总。表序号在去重后重排，
/// 保证与 `rows.rs` 的溯源主键口径一致。
pub fn detect_page_tables_dual(
    items: &[TextItem],
    page: u32,
    rects: &[PdfRect],
    lines: &[PdfLine],
) -> Vec<DetectedTable> {
    let base = base_font_size(items);
    let mut candidates: Vec<DetectedTable> = Vec::new();

    candidates.extend(to_detected(detect_tables(items, base, false), page));
    candidates.extend(to_detected(
        detect_tables_from_rects(items, rects, page).0,
        page,
    ));
    candidates.extend(to_detected(
        detect_tables_from_lines(items, lines, page),
        page,
    ));

    dedup_by_bbox(candidates)
}

/// 表的轴对齐包围盒 `(x1, y_bottom, x2, y_top)`，PDF 用户空间（左下原点）。
///
/// 横用列边界的首尾、竖用行边界的首尾；行边界内核约定降序，这里仍取 min/max
/// 归一化，坏数据也不会产出反向矩形。
pub fn table_bbox(table: &DetectedTable) -> (f32, f32, f32, f32) {
    let x1 = table.columns.iter().copied().fold(f32::INFINITY, f32::min);
    let x2 = table
        .columns
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    let y_top = table.rows.first().copied().unwrap_or(0.0);
    let y_bottom = table.rows.last().copied().unwrap_or(y_top);
    if !x1.is_finite() || !x2.is_finite() {
        return (0.0, 0.0, BBOX_MIN_EXTENT_PT, BBOX_MIN_EXTENT_PT);
    }
    (
        x1.min(x2),
        y_top.min(y_bottom),
        x1.max(x2),
        y_top.max(y_bottom),
    )
}

/// 内核表 → 产品表（序号由调用侧统一重排）。
fn to_detected(tables: Vec<KernelTable>, page: u32) -> Vec<DetectedTable> {
    tables
        .into_iter()
        .enumerate()
        .map(|(index, table)| DetectedTable {
            page,
            index,
            columns: table.columns,
            rows: table.rows,
            cells: table.cells,
        })
        .collect()
}

/// 两个 bbox 的交并比（IoU）；有限且有保底边长，不会除零或出 NaN。
fn bbox_iou(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> f32 {
    let ix = (a.2.min(b.2) - a.0.max(b.0)).max(0.0);
    let iy = (a.3.min(b.3) - a.1.max(b.1)).max(0.0);
    let intersection = ix * iy;
    let area_a = ((a.2 - a.0).max(BBOX_MIN_EXTENT_PT)) * ((a.3 - a.1).max(BBOX_MIN_EXTENT_PT));
    let area_b = ((b.2 - b.0).max(BBOX_MIN_EXTENT_PT)) * ((b.3 - b.1).max(BBOX_MIN_EXTENT_PT));
    let union = area_a + area_b - intersection;
    if union <= 0.0 {
        return 0.0;
    }
    (intersection / union).clamp(0.0, 1.0)
}

/// 按 bbox 重叠率去重：保留先检出的那张，丢弃与已留表高度重叠的后续表。
fn dedup_by_bbox(tables: Vec<DetectedTable>) -> Vec<DetectedTable> {
    let mut kept: Vec<DetectedTable> = Vec::new();
    for table in tables {
        let bbox = table_bbox(&table);
        let duplicate = kept
            .iter()
            .any(|k| bbox_iou(bbox, table_bbox(k)) >= TABLE_OVERLAP_DEDUP_THRESHOLD);
        if duplicate {
            continue;
        }
        kept.push(table);
    }
    // 去重后重排序号，保证溯源主键稳定。
    for (index, table) in kept.iter_mut().enumerate() {
        table.index = index;
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一条小字号条目（走对齐启发式的检出路径）。
    fn item(text: &str, x: f32, y: f32) -> TextItem {
        TextItem {
            text: text.to_string(),
            x,
            y,
            width: text.chars().count() as f32 * 6.0,
            height: 10.0,
            rotation: 0.0,
            advance_known: true,
            font: "F1".to_string(),
            font_tag: "F1".to_string(),
            legacy_symbol_rewrite: false,
            font_size: 8.0,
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

    fn grid_items() -> Vec<TextItem> {
        let mut items = Vec::new();
        for (row, y) in [500.0, 480.0, 460.0, 440.0].into_iter().enumerate() {
            for (col, x) in [100.0, 200.0, 280.0, 360.0].into_iter().enumerate() {
                items.push(item(&format!("R{}C{}", row, col), x, y));
            }
        }
        items
    }

    fn table(columns: Vec<f32>, rows: Vec<f32>, cells: Vec<Vec<String>>) -> DetectedTable {
        DetectedTable {
            page: 1,
            index: 0,
            columns,
            rows,
            cells,
        }
    }

    #[test]
    fn 正文字号取中位数() {
        assert_eq!(median_font_size(&[10.0, 12.0, 10.0]), 10.0);
        assert_eq!(median_font_size(&[10.0, 12.0]), 12.0);
        assert_eq!(median_font_size(&[]), 10.0);
        assert_eq!(median_font_size(&[0.0, -1.0]), 10.0);
    }

    #[test]
    fn 无线框对齐表能被启发式检出() {
        let items = grid_items();
        let tables = detect_page_tables(&items, 1);
        assert!(!tables.is_empty(), "纯对齐（无线框）的表应被检出");
        assert!(tables[0].columns.len() >= 2);
    }

    #[test]
    fn 三模并集在无线框无框线时退化为单模() {
        let items = grid_items();
        let single = detect_page_tables(&items, 1);
        let dual = detect_page_tables_dual(&items, 1, &[], &[]);
        assert_eq!(dual.len(), single.len());
        assert_eq!(
            dual.iter().map(|t| t.index).collect::<Vec<_>>(),
            (0..dual.len()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn 明显重叠的两张表被去重成一张() {
        let cols = vec![100.0, 200.0, 300.0];
        let rows = vec![700.0, 680.0];
        let a = table(
            cols.clone(),
            rows.clone(),
            vec![vec!["a".into(), "b".into()]],
        );
        let mut b = table(cols, rows, vec![vec!["x".into(), "y".into()]]);
        b.index = 1;
        let kept = dedup_by_bbox(vec![a, b]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].cells[0][0], "a"); // 保留先检出的那一份
        assert_eq!(kept[0].index, 0);
    }

    #[test]
    fn 嵌套的小表不被大表吞掉() {
        let big = table(
            vec![100.0, 200.0, 300.0, 400.0],
            vec![700.0, 660.0],
            vec![vec!["a".into(), "b".into(), "c".into()]],
        );
        let small = table(
            vec![110.0, 150.0],
            vec![690.0, 675.0],
            vec![vec!["内嵌".into()]],
        );
        let kept = dedup_by_bbox(vec![big, small]);
        assert_eq!(kept.len(), 2, "小表在大表内部，IoU 不足阈值，不应去重");
    }

    #[test]
    fn 极窄列与参差单元格的包围盒稳定且无除零() {
        let t = table(
            vec![100.0, 100.0, 180.0],
            vec![700.0, 680.0],
            vec![vec!["跨列文本".into()], vec![]],
        );
        assert_eq!(table_bbox(&t), (100.0, 680.0, 180.0, 700.0));
        let iou = bbox_iou(table_bbox(&t), table_bbox(&t));
        assert!((iou - 1.0).abs() < f32::EPSILON);
        assert!(!iou.is_nan());
        // 不重叠的两张表 IoU 为 0
        let other = table(vec![300.0, 400.0], vec![500.0, 480.0], vec![]);
        assert_eq!(bbox_iou(table_bbox(&t), table_bbox(&other)), 0.0);
    }
}
