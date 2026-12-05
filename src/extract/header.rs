//! 表头层级还原（对应任务 8：表头层级）。
//!
//! 源产品代码证据：报送表常是两行表头（第一行「2026 年」，第二行「一季度 /
//! 二季度」），且合并单元格在纯文本矩阵里表现为空串——跨列合并只在最左格
//! 留字、跨行合并只在最上行留字。内核 `Table` 只有 `cells: Vec<Vec<String>>`，
//! 不带 colspan/rowspan 元数据，所以这里按「空格继承左邻、再继承上邻」还原。
//!
//! 定性：**改写**（把纯文本矩阵还原成列语义），产出的 `sibling_headers`
//! 直接喂给归并层的 `merges.csv`。

use crate::extract::columns::normalize_number;
use crate::extract::tables::DetectedTable;

/// 表头最多往下扫这么多行（再多就是表体了）。
pub const HEADER_SCAN_MAX_ROWS: usize = 4;

/// 一行只要有这么多格是数值形态 → 判为表体，表头到此结束。
///
/// 报表数据行常是「指标名 | 数值 | 单位」三列，数值只占 1/3，用多数判据会
/// 把数据行误算成表头；只要有数值格就是数据行。
pub const HEADER_ROW_MIN_NUMERIC_CELLS: usize = 1;

/// 多行表头拼列语义时的分隔符。
pub const HEADER_JOIN_SEPARATOR: &str = " / ";

/// 一张表的表头信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderInfo {
    /// 表头占了几行（0 表示一张空表）。
    pub header_rows: usize,
    /// 各列的语义串，供归并取兄弟表头（去重、去空）。
    pub sibling_headers: Vec<String>,
}

impl HeaderInfo {
    /// 从一张检出的表算表头信息。
    pub fn from_table(table: &DetectedTable) -> Self {
        let header_rows = detect_header_rows(table);
        let semantics = restore_column_semantics(table);
        let mut sibling_headers = Vec::new();
        for text in semantics {
            if !text.is_empty() && !sibling_headers.contains(&text) {
                sibling_headers.push(text);
            }
        }
        Self {
            header_rows,
            sibling_headers,
        }
    }
}

/// 页面顶部若干行里，单元格多为非数值的行算表头；遇到数值行为止。
pub fn detect_header_rows(table: &DetectedTable) -> usize {
    let limit = table.cells.len().min(HEADER_SCAN_MAX_ROWS);
    for (row_idx, row) in table.cells.iter().take(limit).enumerate() {
        let nonempty = row.iter().filter(|s| !s.trim().is_empty()).count();
        if nonempty == 0 {
            continue;
        }
        let numeric = row.iter().filter(|s| is_numeric_cell(s)).count();
        if numeric >= HEADER_ROW_MIN_NUMERIC_CELLS {
            return row_idx;
        }
    }
    limit
}

/// 多行表头 → 每列的语义串。
///
/// 先把表头矩阵按列宽补齐，再按「同列向上继承（跨行合并）→ 同行向左继承
/// （跨列合并）」的顺序还原，最后每列把多行文字拼起来，重复文字只留一次。
pub fn restore_column_semantics(table: &DetectedTable) -> Vec<String> {
    let header_rows = detect_header_rows(table);
    if header_rows == 0 {
        return Vec::new();
    }
    let cols = table
        .cells
        .iter()
        .take(header_rows)
        .map(|row| row.len())
        .max()
        .unwrap_or(0);
    if cols == 0 {
        return Vec::new();
    }

    let mut grid: Vec<Vec<String>> = (0..header_rows)
        .map(|r| {
            let mut row: Vec<String> = (0..cols)
                .map(|c| {
                    table
                        .cells
                        .get(r)
                        .and_then(|x| x.get(c))
                        .cloned()
                        .unwrap_or_default()
                })
                .collect();
            for cell in &mut row {
                *cell = cell.trim().to_string();
            }
            row
        })
        .collect();

    // 跨行合并：同列向上继承（表头在上方留字）。
    for r in 1..header_rows {
        for c in 0..cols {
            if grid[r][c].is_empty() {
                grid[r][c] = grid[r - 1][c].clone();
            }
        }
    }

    // 跨列合并：同行向左继承（合并表头只在最左格留字）。
    for row in &mut grid {
        for c in 1..cols {
            if row[c].is_empty() {
                row[c] = row[c - 1].clone();
            }
        }
    }

    (0..cols)
        .map(|c| {
            let mut parts: Vec<String> = Vec::new();
            for r in 0..header_rows {
                let text = &grid[r][c];
                if !text.is_empty() && !parts.contains(text) {
                    parts.push(text.clone());
                }
            }
            parts.join(HEADER_JOIN_SEPARATOR)
        })
        .collect()
}

/// 单元格是不是数值形态（数值归一认得的都算，带 `%` 后缀也认）。
fn is_numeric_cell(cell: &str) -> bool {
    normalize_number(cell).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(cells: Vec<Vec<String>>) -> DetectedTable {
        let cols = cells.iter().map(|r| r.len()).max().unwrap_or(1);
        DetectedTable {
            page: 1,
            index: 0,
            columns: (0..=cols).map(|i| i as f32 * 100.0).collect(),
            rows: (0..cells.len())
                .rev()
                .map(|i| i as f32 * 20.0 + 700.0)
                .collect(),
            cells,
        }
    }

    fn row(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn 单行表头只占一行() {
        let t = table(vec![
            row(&["指标名称", "本期数", "计量单位"]),
            row(&["门诊诊疗人次", "12", "人次"]),
        ]);
        let info = HeaderInfo::from_table(&t);
        assert_eq!(info.header_rows, 1);
        assert_eq!(info.sibling_headers, vec!["指标名称", "本期数", "计量单位"]);
    }

    #[test]
    fn 两行表头按列拼接语义() {
        let t = table(vec![
            row(&["指标", "2026年", "2026年"]),
            row(&["", "一季度", "二季度"]),
            row(&["门诊人次", "12", "13"]),
        ]);
        let info = HeaderInfo::from_table(&t);
        assert_eq!(info.header_rows, 2);
        assert_eq!(
            info.sibling_headers,
            vec!["指标", "2026年 / 一季度", "2026年 / 二季度"]
        );
    }

    #[test]
    fn 合并表头跨列又跨行都向下还原() {
        let t = table(vec![
            row(&["分组", "2026年", ""]),
            row(&["", "上半年", "下半年"]),
            row(&["门诊", "12", "13"]),
        ]);
        let semantics = restore_column_semantics(&t);
        assert_eq!(semantics[0], "分组");
        assert_eq!(semantics[1], "2026年 / 上半年");
        assert_eq!(semantics[2], "2026年 / 下半年");
    }

    #[test]
    fn 表头带单位后缀仍判表头且保留后缀() {
        let t = table(vec![
            row(&["指标", "门诊人次(人次)", "本期数(人)"]),
            row(&["门诊", "12", "13"]),
        ]);
        let info = HeaderInfo::from_table(&t);
        assert_eq!(info.header_rows, 1);
        assert!(info.sibling_headers[1].contains("(人次)"));
        assert!(info.sibling_headers[2].contains("(人)"));
    }
}
