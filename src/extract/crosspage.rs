//! 跨页续表合并（对应任务 10：跨页续表合并）。
//!
//! 源产品代码证据：成员单位的长表常常跨页，续页只有数据行没有表头；`rows.rs`
//! 已经用「同列数继承」兜底，但列数相近而内容无关的两张表会被误继承。
//!
//! 定性：**改写**。判定先看列边界是否逐根对齐（容差内），再看续页首行是不是
//! 表头或数据延续；合并后同时保留首页 `page` 与末页 `page_end`，供溯源表落
//! 两处页码。

use crate::extract::columns::normalize_number;
use crate::extract::tables::DetectedTable;

/// 列边界对齐容差（pt）：超过这个偏差就不是同一套列。
pub const COLUMN_BOUNDARY_TOLERANCE_PT: f32 = 4.0;

/// 一次跨页续表合并的结果。
#[derive(Debug, Clone)]
pub struct MergedTable {
    /// 首页（带表头的那张表）。
    pub first: DetectedTable,
    /// 后续页的续表（按阅读顺序）。
    pub continuation: Vec<DetectedTable>,
    /// 末页页码（1 起）。
    pub page_end: u32,
}

/// 判断 `next` 是不是 `prev` 的续页表。
///
/// 条件三条：页码递增；列数相同且各列边界逐根对齐；首行非空，且要么是数值
/// 数据行（半张续表），要么有表头文字与上一张表的顶部若干行对得上。
pub fn is_continuation(prev: &DetectedTable, next: &DetectedTable) -> bool {
    if next.page <= prev.page || !columns_aligned(prev, next) {
        return false;
    }
    let Some(first_row) = next.cells.first() else {
        return false;
    };
    if first_row.iter().all(|s| s.trim().is_empty()) {
        return false;
    }
    if first_row.iter().any(|s| normalize_number(s).is_some()) {
        return true; // 半张续表：首行直接是数据
    }
    // 无表头文字的数值列：首行是非空文字也算表头延续，但要求与上一张的顶部
    // 行至少有一处相同文字，防止两张列数相近但内容无关的表被误并。
    prev.cells
        .iter()
        .take(HEADER_SCAN_ROWS)
        .flatten()
        .map(|s| s.trim())
        .any(|h| !h.is_empty() && first_row.iter().any(|c| c.trim() == h))
}

/// 表头参考行数（只取顶部这么多行做文字比对）。
const HEADER_SCAN_ROWS: usize = 3;

/// 列数相同且逐根边界落在容差内。
fn columns_aligned(prev: &DetectedTable, next: &DetectedTable) -> bool {
    if prev.columns.len() != next.columns.len() {
        return false;
    }
    prev.columns
        .iter()
        .zip(next.columns.iter())
        .all(|(a, b)| (a - b).abs() <= COLUMN_BOUNDARY_TOLERANCE_PT)
}

/// 把一列续表归并成若干张逻辑表。
///
/// 输入按阅读顺序；能接到当前组末表的就追加进去（支持 A→B→C 链式续表），
/// 否则另起一组。`page_end` 取组内最大页码。
pub fn merge_continuations(tables: Vec<DetectedTable>) -> Vec<MergedTable> {
    let mut groups: Vec<MergedTable> = Vec::new();
    for table in tables {
        let can_append = groups
            .last()
            .map(|group| {
                let last = group.continuation.last().unwrap_or(&group.first);
                is_continuation(last, &table)
            })
            .unwrap_or(false);
        if can_append {
            let group = groups.last_mut().expect("上面刚判过非空");
            group.page_end = group.page_end.max(table.page);
            group.continuation.push(table);
        } else {
            groups.push(MergedTable {
                page_end: table.page,
                first: table,
                continuation: Vec::new(),
            });
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(page: u32, cols: Vec<f32>, cells: Vec<Vec<String>>) -> DetectedTable {
        DetectedTable {
            page,
            index: 0,
            columns: cols,
            rows: vec![700.0, 680.0, 660.0],
            cells,
        }
    }

    fn row(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn 半张续表只有数据行也能合并() {
        let first = table(
            1,
            vec![100.0, 200.0, 300.0],
            vec![
                row(&["指标", "本期", "单位"]),
                row(&["门诊人次", "12", "人次"]),
            ],
        );
        let second = table(
            2,
            vec![100.0, 200.0, 300.0],
            vec![row(&["住院人次", "8", "人次"])],
        );
        assert!(is_continuation(&first, &second));
        let merged = merge_continuations(vec![first, second]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].first.page, 1);
        assert_eq!(merged[0].page_end, 2);
        assert_eq!(merged[0].continuation.len(), 1);
    }

    #[test]
    fn 列数相近但内容无关的两张表不得误合并() {
        let first = table(
            1,
            vec![100.0, 200.0, 300.0],
            vec![
                row(&["指标", "本期", "单位"]),
                row(&["门诊人次", "12", "人次"]),
            ],
        );
        // 列数相同，但边界整段平移 60pt，且文字毫无交集
        let other = table(
            2,
            vec![160.0, 260.0, 360.0],
            vec![row(&["日期", "气温", "备注"])],
        );
        assert!(!is_continuation(&first, &other));
        let merged = merge_continuations(vec![first, other]);
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn 同列边界但首行是别的表头也不误合并() {
        let first = table(
            1,
            vec![100.0, 200.0, 300.0],
            vec![
                row(&["指标", "本期", "单位"]),
                row(&["门诊人次", "12", "人次"]),
            ],
        );
        let other = table(
            2,
            vec![100.0, 200.0, 300.0],
            vec![row(&["日期", "气温", "天气"])],
        );
        assert!(!is_continuation(&first, &other));
    }

    #[test]
    fn 链式三页续表保留末页页码() {
        let cols = vec![100.0, 200.0, 300.0];
        let a = table(
            1,
            cols.clone(),
            vec![row(&["指标", "本期", "单位"]), row(&["门诊", "12", "人次"])],
        );
        let b = table(2, cols.clone(), vec![row(&["住院", "8", "人次"])]);
        let c = table(3, cols, vec![row(&["急诊", "5", "人次"])]);
        let merged = merge_continuations(vec![a, b, c]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].continuation.len(), 2);
        assert_eq!(merged[0].page_end, 3);
    }
}
