//! 合并单元格还原（对应任务 9：合并单元格还原）。
//!
//! 源产品代码证据：内核 `StructuredCell` 带 `rowspan`/`colspan` 字段，但启发式
//! 检出的 `Table.cells` 只是纯文本矩阵——合并单元格在矩阵里表现为「相邻格
//! 同文」或「伴生空格」。本模块从纯文本矩阵反推出合并元数据。
//!
//! 定性：**改写**。跨 2–3 行的表头按同列同文合并；跨列的合计行按同行同文
//! 合并。**空单元格与多空格单元格严格区分**：后者 trim 后虽为空，但它是报
//! 表里的有效值，绝不参与合并、也绝不被填成 0。

use crate::extract::aggregate::is_aggregate_row;
use crate::extract::cellbind::CellBinding;
use crate::extract::columns::normalize_number;

/// 一行只要有这么多格是数值形态 → 表头到此结束。
const HEADER_ROW_MIN_NUMERIC_CELLS: usize = 1;

/// 从纯文本矩阵还原合并单元格元数据。
///
/// 返回与输入同形的矩阵；合并起点格的 `rowspan`/`colspan` 大于 1，被吸收的
/// 格子以 `rowspan == 0 && colspan == 0` 且空文本标记（仍占位，保持矩阵形状）。
pub fn restore_rowspan_colspan(cells: &[Vec<String>]) -> Vec<Vec<CellBinding>> {
    let rows = cells.len();
    if rows == 0 {
        return Vec::new();
    }
    let cols = cells.iter().map(|row| row.len()).max().unwrap_or(0);
    let header_rows = count_header_rows(cells, rows);
    let mut grid: Vec<Vec<CellBinding>> = (0..rows)
        .map(|r| {
            (0..cols)
                .map(|c| {
                    let text = cells[r].get(c).cloned().unwrap_or_default();
                    CellBinding {
                        row: r,
                        col: c,
                        rowspan: 1,
                        colspan: 1,
                        is_header: r < header_rows,
                        text: text.clone(),
                        page_pt_bbox: (c as f32 * 100.0, 0.0, (c + 1) as f32 * 100.0, 10.0),
                        snippet: text.clone(),
                    }
                })
                .collect()
        })
        .collect();

    // 跨行合并：只在表头区按同列同文归并，最多支持连续 2–3 行。
    for c in 0..cols {
        let mut r = 0usize;
        while r < header_rows {
            let text = raw_at(cells, r, c);
            if !is_mergeable(text) {
                r += 1;
                continue;
            }
            let mut end = r + 1;
            while end < header_rows && raw_at(cells, end, c) == text && end - r < MAX_ROWSPAN {
                end += 1;
            }
            if end - r >= MIN_ROWSPAN {
                grid[r][c].rowspan = end - r;
                for absorbed in r + 1..end {
                    grid[absorbed][c].rowspan = 0;
                    grid[absorbed][c].colspan = 0;
                    grid[absorbed][c].text.clear();
                    grid[absorbed][c].snippet.clear();
                }
            }
            r = end;
        }
    }

    // 跨列合并：表头行与合计行按同行同文归并，最多支持连续 2–3 列。
    for r in 0..rows {
        let aggregate_line = cells[r]
            .first()
            .map(|s| is_aggregate_row(s))
            .unwrap_or(false);
        if r >= header_rows && !aggregate_line {
            continue;
        }
        let mut c = 0usize;
        while c < cols {
            let text = raw_at(cells, r, c);
            if !is_mergeable(text) {
                c += 1;
                continue;
            }
            let mut end = c + 1;
            while end < cols && raw_at(cells, r, end) == text && end - c < MAX_COLSPAN {
                end += 1;
            }
            if end - c >= MIN_COLSPAN {
                grid[r][c].colspan = end - c;
                for absorbed in c + 1..end {
                    if grid[r][absorbed].rowspan == 0 {
                        continue; // 已被跨行合并吸收，不重复接管
                    }
                    grid[r][absorbed].colspan = 0;
                    grid[r][absorbed].rowspan = 0;
                    grid[r][absorbed].text.clear();
                    grid[r][absorbed].snippet.clear();
                }
            }
            c = end;
        }
    }

    grid
}

/// 最少连续几格才算合并。
const MIN_ROWSPAN: usize = 2;
const MIN_COLSPAN: usize = 2;

/// 最多还原到几行 / 几列（覆盖报表的 2–3 行合并表头）。
const MAX_ROWSPAN: usize = 3;
const MAX_COLSPAN: usize = 3;

fn raw_at(cells: &[Vec<String>], row: usize, col: usize) -> &str {
    cells
        .get(row)
        .and_then(|r| r.get(col))
        .map(|s| s.as_str())
        .unwrap_or("")
}

/// 可参与合并的文字：trim 后非空。多空格单元格 trim 后为空，**不可合并**，
/// 但原样保留在输出里（这就是空单元格 vs 多空格的区别）。
fn is_mergeable(text: &str) -> bool {
    !text.trim().is_empty()
}

/// 头部行数：从顶部往下扫，直到非空格里数值过半。
fn count_header_rows(cells: &[Vec<String>], rows: usize) -> usize {
    for (idx, row) in cells.iter().enumerate() {
        let nonempty = row.iter().filter(|s| !s.trim().is_empty()).count();
        if nonempty == 0 {
            continue;
        }
        let numeric = row.iter().filter(|s| normalize_number(s).is_some()).count();
        if numeric >= HEADER_ROW_MIN_NUMERIC_CELLS {
            return idx;
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn 跨两行表头按同列同文合并() {
        let cells = vec![
            row(&["分组", "年度", "年度"]),
            row(&["分组", "Q一", "Q二"]),
            row(&["门诊", "12", "13"]),
        ];
        let grid = restore_rowspan_colspan(&cells);
        assert_eq!(grid[0][0].rowspan, 2);
        assert_eq!(grid[1][0].rowspan, 0, "被吸收的格子留 0 标记");
        assert_eq!(grid[0][1].rowspan, 1);
        assert_eq!(grid[1][1].text, "Q一");
    }

    #[test]
    fn 跨三行表头也还原() {
        let cells = vec![
            row(&["分组", "值"]),
            row(&["分组", "值"]),
            row(&["分组", "值"]),
            row(&["门诊", "12"]),
        ];
        let grid = restore_rowspan_colspan(&cells);
        assert_eq!(grid[0][0].rowspan, 3);
        assert_eq!(grid[1][0].rowspan, 0);
        assert_eq!(grid[2][0].rowspan, 0);
    }

    #[test]
    fn 跨列合计行按同行同文合并() {
        let cells = vec![
            row(&["指标", "本期"]),
            row(&["合计", "合计"]),
            row(&["门诊", "12"]),
        ];
        let grid = restore_rowspan_colspan(&cells);
        assert_eq!(grid[1][0].colspan, 2);
        assert_eq!(grid[1][1].colspan, 0);
        assert_eq!(grid[1][0].text, "合计");
    }

    #[test]
    fn 空单元格与多空格单元格严格区分() {
        let cells = vec![row(&["", "   ", "x"])];
        let grid = restore_rowspan_colspan(&cells);
        assert_eq!(grid[0][0].text, "");
        assert_eq!(grid[0][1].text, "   ");
        assert_eq!(grid[0][1].rowspan, 1, "多空格不是合并格");
        assert_eq!(grid[0][2].text, "x");
    }
}
