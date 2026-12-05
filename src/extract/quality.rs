//! 页面质量判定：坏编码、扫描件、目录页、竖排旁注、非数据页。
//!
//! 这一层是**送审闸门**：判错的后果是安全向的 —— 把乱码页当数据抽，会让一个
//! 错数字进《医共体运营数据汇总表》并写回区域平台；把目录页当数据抽，会把页码
//! 当成指标值。
//!
//! 判定只依据页面上看得见的事实（与 `tests/gold/l1_route/README.md` 的判读规则
//! 同一口径）：字符数、列对齐结构、点线引导、旋转 run 的位置、替换字符数；
//! 再与抽取内核给出的逐页 OCR 原因（`scanned` / `suspected_garbled_text`）
//! 交叉印证。判据与阈值全部写成命名常量，不散落在代码里。
//!
//! **规则 R5（spec.md）**：读不出的页，指标值留空 + 标红 + 进需重处理清单，
//! **绝不填 0、不猜数**。

use std::collections::HashMap;

use pdf_core::TextItem;

use crate::extract::classify::DocumentClass;
use crate::model::{reprocess_reason, route_verdict};

/// 坏编码判据：文本层里出现这么多个替换字符（U+FFFD）即判解码损坏。
pub const BAD_ENCODING_MIN_REPLACEMENT_CHARS: usize = 3;

/// 数据表结构判据一：至少这么一行呈**三列以上稳定对齐**（表头 + 数值行）。
pub const DATA_PAGE_MIN_ALIGNED_ROWS: usize = 3;

/// 数据表结构判据二：列聚类时相邻起点间隔不超过这个值（pt）算同一列。
pub const COLUMN_GAP_PT: f32 = 4.0;

/// 目录页判据：点线引导段（连续这么多个点）至少这么段。
pub const TOC_MIN_LEADER_RUNS: usize = 3;

/// 点线引导段的最短长度（点数）。
pub const TOC_LEADER_MIN_LEN: usize = 6;

/// 竖排旁注判据：旋转 run 的中点落在页面横排文字分布之外这个距离（pt）以上。
pub const VERTICAL_OUTSIDE_MARGIN_PT: f32 = 6.0;

/// 行聚类容差（pt）：基线差不超过这个值算同一行。
pub const ROW_BASELINE_TOLERANCE_PT: f32 = 2.5;

/// 旋转角判定容差（度）。
pub const ROTATION_TOLERANCE_DEG: f32 = 1.0;

/// 一页的事实（判定只看这些）。
#[derive(Debug, Clone, Default)]
pub struct PageFacts {
    /// 页内条目数。
    pub item_count: usize,
    /// 图像占位条目数（`[Image: ImN]`）。
    pub image_placeholder_count: usize,
    /// 可复制文本字符数（不含图像占位）。
    pub text_chars: usize,
    /// 中文字符数。
    pub cjk_chars: usize,
    /// 数字字符数（含全角）。
    pub digit_chars: usize,
    /// 替换字符（U+FFFD）数 —— 文本层解码损坏的直接证据。
    pub replacement_chars: usize,
    /// 文本行数。
    pub row_count: usize,
    /// 呈三列以上稳定对齐的行数。
    pub aligned_rows: usize,
    /// 含数值的行数。
    pub rows_with_digits: usize,
    /// 点线引导段数（目录页特征）。
    pub toc_leader_runs: usize,
    /// 旋转 run 数。
    pub vertical_runs: usize,
    /// 落在表格区外的旋转 run 数（页边竖排旁注）。
    pub vertical_margin_runs: usize,
    /// 最右一根横排文字的起点 x（pt）。
    pub max_horizontal_x: Option<f32>,
}

/// 一页的处置结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageDisposition {
    /// 可抽取：进指标抽取。
    Extractable,
    /// 不进汇总，但这页本来就没有指标（封面 / 目录 / 正文 / 空白页）——**不**退单。
    Skipped { reason: String, detail: String },
    /// 需重处理：读不出或读不稳，退回成员单位或转人工复核。
    NeedsReprocess { reason: String, detail: String },
}

impl PageDisposition {
    /// 对外的路由结论（与 L1 金标准的三个标签逐字一致）。
    pub fn verdict(&self) -> &'static str {
        match self {
            PageDisposition::Extractable => route_verdict::EXTRACTABLE,
            PageDisposition::NeedsReprocess { reason, .. }
                if reason == reprocess_reason::BAD_ENCODING =>
            {
                route_verdict::BAD_ENCODING
            }
            PageDisposition::NeedsReprocess { .. } | PageDisposition::Skipped { .. } => {
                route_verdict::NEEDS_REPROCESS
            }
        }
    }

    /// 这一页能不能进指标抽取。
    pub fn is_extractable(&self) -> bool {
        matches!(self, PageDisposition::Extractable)
    }

    /// 这一页要不要进「需重处理」清单（退单清单）。
    pub fn needs_reprocess(&self) -> bool {
        matches!(self, PageDisposition::NeedsReprocess { .. })
    }
}

/// 算出一页的事实。
pub fn page_facts(items: &[TextItem]) -> PageFacts {
    let mut facts = PageFacts {
        item_count: items.len(),
        ..PageFacts::default()
    };

    let mut text = String::new();
    let mut horizontal: Vec<&TextItem> = Vec::new();
    let mut max_horizontal_x: Option<f32> = None;

    for item in items {
        if is_image_placeholder(&item.text) {
            facts.image_placeholder_count += 1;
            continue;
        }
        text.push_str(&item.text);
        facts.text_chars += item.text.trim().chars().count();
        facts.cjk_chars += item.text.chars().filter(|c| is_cjk(*c)).count();
        facts.digit_chars += item.text.chars().filter(|c| c.is_numeric()).count();
        facts.replacement_chars += item.text.chars().filter(|c| *c == '\u{FFFD}').count();

        if is_vertical(item) {
            facts.vertical_runs += 1;
        } else {
            horizontal.push(item);
            max_horizontal_x = Some(max_horizontal_x.map_or(item.x, |m: f32| m.max(item.x)));
        }
    }
    facts.max_horizontal_x = max_horizontal_x;
    facts.toc_leader_runs = count_leader_runs(&text);

    for row in group_rows(&horizontal) {
        facts.row_count += 1;
        if cluster_columns(&row) >= 3 {
            facts.aligned_rows += 1;
        }
        let row_text: String = row.iter().map(|i| i.text.as_str()).collect();
        if row_text.chars().any(|c| c.is_numeric()) {
            facts.rows_with_digits += 1;
        }
    }

    // 竖排旁注：旋转 run 的中点落在页面横排文字起点之外 —— 页边的单位说明、
    // 表注就长这样；整列 90° 的**列头**落在表格列位之内，不算旁注。
    if let Some(max_x) = max_horizontal_x {
        facts.vertical_margin_runs = items
            .iter()
            .filter(|item| {
                is_vertical(item) && item.x + item.width / 2.0 > max_x + VERTICAL_OUTSIDE_MARGIN_PT
            })
            .count();
    }

    facts
}

/// 逐页给出去向结论。
pub fn dispositions(
    class: &DocumentClass,
    items_by_page: &HashMap<u32, Vec<TextItem>>,
) -> HashMap<u32, PageDisposition> {
    let mut map = HashMap::new();
    for page in 1..=class.page_count {
        let items = items_by_page.get(&page).cloned().unwrap_or_default();
        map.insert(page, disposition_for_page(class, page, &items));
    }
    map
}

/// 给一页出去向结论。
///
/// 判读顺序（先重后轻，重的先判）：
/// 1. **坏编码** —— 文本层解码损坏，指标值留空不猜数（R5）；
/// 2. **扫描件** —— 有图无字，退回重处理；
/// 3. **空白页** —— 整页无内容，不进汇总但不退单；
/// 4. **目录页** —— 点线引导 + 页码列，页码不是指标值；
/// 5. **数据页** —— 三列以上对齐 + 至少一行数值；若表格区外还有竖排旁注，
///    本页数字可能错位，退回复核（R4）。
pub fn disposition_for_page(
    class: &DocumentClass,
    page: u32,
    items: &[TextItem],
) -> PageDisposition {
    let facts = page_facts(items);
    let ocr_reason = class.ocr_reason_for(page);

    // 1. 坏编码
    if facts.replacement_chars >= BAD_ENCODING_MIN_REPLACEMENT_CHARS {
        return PageDisposition::NeedsReprocess {
            reason: reprocess_reason::BAD_ENCODING.to_string(),
            detail: format!(
                "文本层解码损坏：{} 个替换字符（U+FFFD），该页指标值留空、不猜数",
                facts.replacement_chars
            ),
        };
    }
    if let Some(reason) = &ocr_reason {
        if reason.contains(pdf_core::OCR_REASON_SUSPECTED_GARBLED_TEXT) {
            return PageDisposition::NeedsReprocess {
                reason: reprocess_reason::BAD_ENCODING.to_string(),
                detail: format!(
                    "抽取内核判定文本层解码损坏（{}），该页指标值留空、不猜数",
                    reason
                ),
            };
        }
    }

    // 2. 扫描件：有图无字
    if let Some(reason) = &ocr_reason {
        if reason.contains(pdf_core::OCR_REASON_SCANNED)
            || reason.contains(pdf_core::OCR_REASON_NO_TEXT)
            || reason.contains(pdf_core::OCR_REASON_INVISIBLE_TEXT_LAYER)
            || reason.contains(pdf_core::OCR_REASON_VECTOR_TEXT)
        {
            return PageDisposition::NeedsReprocess {
                reason: reprocess_reason::SCANNED.to_string(),
                detail: format!("该页无可复制文字（{}），需 OCR 或重新导出", reason),
            };
        }
    }
    if facts.text_chars == 0 && facts.image_placeholder_count > 0 {
        return PageDisposition::NeedsReprocess {
            reason: reprocess_reason::SCANNED.to_string(),
            detail: format!(
                "整页只有 {} 个图像、没有可复制文字（扫描件）",
                facts.image_placeholder_count
            ),
        };
    }

    // 3. 空白页
    if facts.item_count == 0 {
        return PageDisposition::Skipped {
            reason: reprocess_reason::NOT_DATA_PAGE.to_string(),
            detail: "整页无文本内容（空白页），不进汇总".to_string(),
        };
    }

    // 4. 目录页
    if facts.toc_leader_runs >= TOC_MIN_LEADER_RUNS {
        return PageDisposition::Skipped {
            reason: reprocess_reason::NOT_DATA_PAGE.to_string(),
            detail: format!(
                "目录页（点线引导 {} 段），页码不是指标值，不进汇总",
                facts.toc_leader_runs
            ),
        };
    }

    // 5. 数据页结构
    let is_data_page =
        facts.aligned_rows >= DATA_PAGE_MIN_ALIGNED_ROWS && facts.rows_with_digits >= 1;
    if is_data_page {
        if facts.vertical_margin_runs > 0 {
            return PageDisposition::NeedsReprocess {
                reason: reprocess_reason::VERTICAL_NOTE.to_string(),
                detail: format!(
                    "表格区外有 {} 处竖排/旋转旁注，本页数字可能错位，退回复核",
                    facts.vertical_margin_runs
                ),
            };
        }
        return PageDisposition::Extractable;
    }

    PageDisposition::Skipped {
        reason: reprocess_reason::NOT_DATA_PAGE.to_string(),
        detail: format!(
            "本页不是数据表页（三列以上对齐的行 {} 行、含数值行 {} 行），不进汇总",
            facts.aligned_rows, facts.rows_with_digits
        ),
    }
}

/// 图像占位条目（抽取内核给图像生成的占位文本）。
fn is_image_placeholder(text: &str) -> bool {
    text.trim_start().starts_with("[Image:")
}

/// 中文判定（CJK 统一表意文字区）。
fn is_cjk(ch: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&ch)
}

/// 是不是竖排 / 旋转 run（90° 或 270°）。
fn is_vertical(item: &TextItem) -> bool {
    let r = item.rotation.rem_euclid(360.0);
    (r - 90.0).abs() < ROTATION_TOLERANCE_DEG || (r - 270.0).abs() < ROTATION_TOLERANCE_DEG
}

/// 把条目按基线聚成行。
fn group_rows<'a>(items: &[&'a TextItem]) -> Vec<Vec<&'a TextItem>> {
    let mut sorted: Vec<&TextItem> = items.to_vec();
    sorted.sort_by(|a, b| {
        b.y.partial_cmp(&a.y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut rows: Vec<Vec<&TextItem>> = Vec::new();
    for item in sorted {
        let y = item.y;
        let hit = rows.iter_mut().find(|row| {
            let ry = row[0].y;
            (ry - y).abs() <= ROW_BASELINE_TOLERANCE_PT
        });
        match hit {
            Some(row) => row.push(item),
            None => rows.push(vec![item]),
        }
    }
    rows
}

/// 一行占了几列（起点相近的算同一列）。
fn cluster_columns(row: &[&TextItem]) -> usize {
    let mut xs: Vec<f32> = row.iter().map(|i| i.x).collect();
    xs.sort_by(|a, b| a.total_cmp(b));
    let mut columns = 0usize;
    let mut last: Option<f32> = None;
    for x in xs {
        match last {
            Some(prev) if x - prev > COLUMN_GAP_PT => {
                columns += 1;
                last = Some(x);
            }
            Some(_) => {}
            None => {
                columns += 1;
                last = Some(x);
            }
        }
    }
    columns
}

/// 点线引导段数（目录页排版特征）。
fn count_leader_runs(text: &str) -> usize {
    let mut runs = 0usize;
    let mut len = 0usize;
    for ch in text.chars() {
        let weight = match ch {
            '.' => 1usize,
            // 省略号在版面上占三个点的位置
            '\u{2026}' => 3usize,
            _ => 0usize,
        };
        if weight > 0 {
            len += weight;
        } else {
            if len >= TOC_LEADER_MIN_LEN {
                runs += 1;
            }
            len = 0;
        }
    }
    if len >= TOC_LEADER_MIN_LEN {
        runs += 1;
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一条测试条目（抽取内核的 `TextItem` 没有 `Default`，字段逐个填）。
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

    fn data_page_items() -> Vec<TextItem> {
        let mut items = Vec::new();
        // 表头行 + 两行数值行，每行四列
        items.push(item("指标名称", 70.0, 700.0));
        items.push(item("计量单位", 200.0, 700.0));
        items.push(item("本期数", 300.0, 700.0));
        items.push(item("上期数", 400.0, 700.0));
        for (i, (name, val)) in [("门诊诊疗人次", "12,480"), ("床位使用率", "78.4%")]
            .iter()
            .enumerate()
        {
            let y = 670.0 - i as f32 * 20.0;
            items.push(item(name, 70.0, y));
            items.push(item("人次", 200.0, y));
            items.push(item(val, 300.0, y));
            items.push(item("11,200", 400.0, y));
        }
        items
    }

    #[test]
    fn 数据页的事实满足结构判据() {
        let facts = page_facts(&data_page_items());
        assert!(facts.aligned_rows >= DATA_PAGE_MIN_ALIGNED_ROWS);
        assert!(facts.rows_with_digits >= 1);
        assert_eq!(facts.vertical_margin_runs, 0);
    }

    #[test]
    fn 坏编码页数得出替换字符() {
        let mut items = data_page_items();
        items.push(item("\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}", 300.0, 640.0));
        let facts = page_facts(&items);
        assert!(facts.replacement_chars >= BAD_ENCODING_MIN_REPLACEMENT_CHARS);
    }

    #[test]
    fn 目录页的点线被数成引导段() {
        let text = "第一章 总则 ...................... 12\n第二章 附则 ...................... 18\n第三章 附则 ...................... 25\n";
        assert!(count_leader_runs(text) >= TOC_MIN_LEADER_RUNS);
        // 普通正文没有点线
        assert_eq!(count_leader_runs("第一章 总则\n第二章 附则\n"), 0);
    }

    #[test]
    fn 点线不足一段不算目录() {
        let text = "备注：金额单位为万元。详见附表。";
        assert_eq!(count_leader_runs(text), 0);
    }

    #[test]
    fn 列聚类把同一列的相邻文字算一列() {
        // 起点相距 2pt（同一列内的两个 run）与相距 130pt（下一列）
        let a = item("门诊", 70.0, 700.0);
        let b = item("诊疗", 72.0, 700.0);
        let c = item("人次", 200.0, 700.0);
        let row = vec![&a, &b, &c];
        assert_eq!(cluster_columns(&row), 2);
    }

    #[test]
    fn 页边竖排旁注被数成表格区外的旋转run() {
        let mut items = data_page_items();
        let mut note = item("（单位：人次）", 545.0, 470.0);
        note.rotation = 90.0;
        items.push(note);
        let facts = page_facts(&items);
        assert_eq!(facts.vertical_runs, 1);
        assert_eq!(facts.vertical_margin_runs, 1);
    }
}
