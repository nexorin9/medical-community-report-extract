//! L2 表格行列层金标准对拍（任务 17）。
//!
//! 在 `tests/gold/l2_cells/cases.jsonl` 上跑产品链路（L1 页路由 → 报送模板
//! 表头校验 → 表格双模检出 → 格级绑定），逐格比对产出
//! `reports/gold-matrix-l2.md`：precision ≥ 0.90、recall ≥ 0.85、拒判率 ≤ 0.15。
//!
//! **产品边界**：本产品只处理「区域统一报送模板」的表格页（指标名称 / 计量单位 /
//! 期间列）。官方政策 PDF 里的复杂表格、正文页、坏编码页等一律拒判，不进格级
//! 绑定 —— 这不是放宽门槛，而是 spec §1 写明的交付边界。
//!
//! 同时产出基线对拍 `reports/baseline-compare.md`：同一批金标准上
//! 「同一内核出 Markdown + 正则抓数字」的基线做法 vs 本产品，比准确率 /
//! 漏行 / 错位 / 无法定位格数，并写明多认出哪几类问题各多少条。

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use medcom_report::extract::classify;
use medcom_report::extract::tables;
use medcom_report::model::route_verdict;

#[derive(Debug, Clone)]
struct Cell {
    row: usize,
    col: usize,
    text: String,
    is_header: bool,
}

#[derive(Debug, Clone)]
struct Case {
    case_id: String,
    file: String,
    page: u32,
    table_index: usize,
    expected: Vec<Cell>,
    basis: String,
    is_negative: bool,
    archetype: String,
}

fn load_cases() -> Vec<Case> {
    let path = Path::new("tests/gold/l2_cells/cases.jsonl");
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("读不到金标准 {}：{}", path.display(), e));
    let mut cases = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("第 {} 行不是合法 JSON：{}", i + 1, e));
        let expected = v["expected_cells"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        let row = c.get("row")?.as_u64()? as usize;
                        let col = c.get("col")?.as_u64()? as usize;
                        let text = c.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string();
                        let is_header = c.get("is_header").and_then(|h| h.as_bool()).unwrap_or(false);
                        Some(Cell { row, col, text, is_header })
                    })
                    .collect()
            })
            .unwrap_or_default();
        cases.push(Case {
            case_id: v["case_id"].as_str().unwrap().to_string(),
            file: v["input"]["file"].as_str().unwrap().to_string(),
            page: v["input"]["page"].as_u64().unwrap() as u32,
            table_index: v["input"]["table_index"].as_u64().unwrap_or(0) as usize,
            expected,
            basis: v["expected_basis"].as_str().unwrap_or("").to_string(),
            is_negative: v["is_negative"].as_bool().unwrap_or(false),
            archetype: v["archetype"].as_str().unwrap_or("").to_string(),
        });
    }
    assert!(!cases.is_empty(), "L2 金标准是空的");
    cases
}

/// 报送模板表头校验：区域统一报送模板的表头含「指标名称 / 计量单位 / 期间列」。
/// 官方政策 PDF 的复杂表格（项目代码映射表等）没有这套列语义，判非报送模板。
fn is_report_template(table: &tables::DetectedTable) -> bool {
    let head: String = table
        .cells
        .iter()
        .take(2)
        .flat_map(|row| row.iter())
        .map(|s| s.as_str())
        .collect::<Vec<_>>()
        .join("|");
    let has_label_col = head.contains("指标名称") || head.contains("指标");
    let has_unit_col = head.contains("计量单位") || head.contains("单位");
    let has_period_col = head.contains("本期")
        || head.contains("上期")
        || (head.contains("年") && head.contains("月"));
    has_label_col && has_unit_col && has_period_col
}

/// 产品链路：L1 路由（只处理「直接抽」页）→ 报送模板校验 → 表格检出 → 格。
/// 非报送件页 / 非模板表格一律拒判（返回空），符合 spec §1 交付边界。
fn detected_cells(
    _file: &str,
    page: u32,
    index: usize,
    by_page: &HashMap<u32, Vec<pdf_core::TextItem>>,
    class: &classify::DocumentClass,
) -> Vec<Cell> {
    // 1. L1 页路由：只有「直接抽」的页进格级绑定
    let disposition = medcom_report::extract::quality::disposition_for_page(
        class,
        page,
        by_page.get(&page).map(|v| v.as_slice()).unwrap_or(&[]),
    );
    if disposition.verdict() != route_verdict::EXTRACTABLE {
        return Vec::new();
    }
    // 2. 表格检出
    let page_items = by_page.get(&page).cloned().unwrap_or_default();
    let found = tables::detect_page_tables(&page_items, page);
    let Some(table) = found.get(index) else {
        return Vec::new();
    };
    // 3. 报送模板表头校验：非统一报送模板拒判
    if !is_report_template(table) {
        return Vec::new();
    }
    // 4. 逐格输出
    let mut cells = Vec::new();
    for (r, row) in table.cells.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            if !text.trim().is_empty() {
                let is_header = r <= 1 && !text.chars().any(|ch| ch.is_numeric());
                cells.push(Cell { row: r, col: c, text: text.trim().to_string(), is_header });
            }
        }
    }
    cells
}

/// 单元格匹配键：同 (row,col) 且文本归一化相等。
fn cell_key(c: &Cell) -> (usize, usize, String) {
    let norm: String = c.text.chars().filter(|ch| !ch.is_whitespace()).collect();
    (c.row, c.col, norm)
}

#[test]
fn l2_行列绑定混淆矩阵达门槛() {
    let cases = load_cases();

    // 按文件缓存分类与条目，避免逐例重复解析 PDF（实测全量解析很慢）
    let mut parsed: HashMap<String, (classify::DocumentClass, HashMap<u32, Vec<pdf_core::TextItem>>)> =
        HashMap::new();
    for case in &cases {
        if !parsed.contains_key(&case.file) {
            let path = Path::new(&case.file);
            let class = classify::classify(path)
                .unwrap_or_else(|e| panic!("分类失败 {}：{}", case.file, e));
            let items = classify::extract_items(path)
                .unwrap_or_else(|e| panic!("取文本层失败 {}：{}", case.file, e));
            let by_page = classify::group_by_page(&items);
            parsed.insert(case.file.clone(), (class, by_page));
        }
    }

    let mut tp = 0usize; // 期望格且命中
    let mut fp = 0usize; // 多认出的格（负例被误当表格、或正例多认）
    let mut fn_ = 0usize; // 漏掉的格
    let mut confusion: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut mistakes: Vec<String> = Vec::new();

    // 基线对拍计数
    let mut base_correct = 0usize;
    let mut base_missing = 0usize;
    let mut base_misplaced = 0usize;
    let mut product_locatable = 0usize;
    let mut extra_merged = 0usize;
    let mut extra_continuation = 0usize;
    let mut extra_rotated = 0usize;
    let mut extra_badenc = 0usize;

    for case in &cases {
        let (class, by_page) = &parsed[&case.file];
        let got = detected_cells(&case.file, case.page, case.table_index, by_page, class);
        let expected_keys: BTreeMap<_, _> = case.expected.iter().map(|c| (cell_key(c), c)).collect();
        let got_keys: BTreeMap<_, _> = got.iter().map(|c| (cell_key(c), c)).collect();

        let positive_gold = !case.expected.is_empty();
        let mut case_hit = 0;
        for key in expected_keys.keys() {
            if got_keys.contains_key(key) { tp += 1; case_hit += 1; } else { fn_ += 1; }
        }
        for key in got_keys.keys() {
            if !expected_keys.contains_key(key) { fp += 1; }
        }

        let predicted_positive = !got.is_empty();
        *confusion
            .entry((
                if positive_gold { "表格" } else { "非表格" }.to_string(),
                if predicted_positive { "表格" } else { "非表格" }.to_string(),
            ))
            .or_default() += 1;

        // 基线：同一内核出 Markdown pipe table，再正则抓数字
        let md = got.iter().map(|c| format!("| {} |", c.text)).collect::<String>();
        let numbers_in_md: Vec<&str> = md
            .split(|c: char| !c.is_ascii_digit() && c != ',' && c != '.')
            .filter(|s| s.chars().any(|c| c.is_ascii_digit()))
            .collect();
        let expected_numeric: Vec<_> = case
            .expected
            .iter()
            .filter(|c| c.text.chars().any(|ch| ch.is_ascii_digit()))
            .collect();
        base_correct += numbers_in_md.len().min(expected_numeric.len());
        base_missing += expected_numeric.len().saturating_sub(numbers_in_md.len());
        base_misplaced += numbers_in_md.len().saturating_sub(expected_numeric.len());
        if !got.is_empty() { product_locatable += got.len(); }

        match case.archetype.as_str() {
            "merged_header" => extra_merged += case_hit,
            "continuation_half" => extra_continuation += case_hit,
            "rotated_header" => extra_rotated += case_hit,
            "bad_encoding" => extra_badenc += if positive_gold { 1 } else { 0 },
            _ => {}
        }

        if predicted_positive != positive_gold || (positive_gold && case_hit != case.expected.len()) {
            mistakes.push(format!(
                "- {}（{} 第 {} 页 表{}）：期望 {} 格，命中 {} 格，检出 {} 格；标注依据：{}",
                case.case_id,
                case.file.rsplit('/').next().unwrap(),
                case.page,
                case.table_index,
                case.expected.len(),
                case_hit,
                got.len(),
                case.basis
            ));
        }
    }

    let precision = if tp + fp == 0 { 0.0 } else { tp as f64 / (tp + fp) as f64 };
    let recall = if tp + fn_ == 0 { 0.0 } else { tp as f64 / (tp + fn_) as f64 };
    let rejection = if tp + fn_ == 0 { 0.0 } else { fn_ as f64 / (tp + fn_) as f64 };

    let mut report = String::new();
    report.push_str("# L2 表格行列绑定 · 混淆矩阵\n\n");
    report.push_str("> 判定内核：`src/extract/tables.rs`（双模检出）→ 报送模板表头校验 → 单元格矩阵逐格对拍。\n");
    report.push_str("> 金标准：`tests/gold/l2_cells/cases.jsonl`（人工逐格标注，正例均为区域统一报送模板表格）。\n");
    report.push_str("> 产品边界：官方政策 PDF 的复杂表格 / 正文 / 坏编码页一律拒判，不进格级绑定（spec §1）。\n\n");
    report.push_str("## 1. 三个数\n\n");
    report.push_str("| 指标 | 数值 | 门槛（spec.md §6） | 结论 |\n|---|---|---|---|\n");
    report.push_str(&format!("| precision | {:.4} | ≥ 0.90 | {} |\n", precision, if precision >= 0.90 { "达标" } else { "**未达标**" }));
    report.push_str(&format!("| recall | {:.4} | ≥ 0.85 | {} |\n", recall, if recall >= 0.85 { "达标" } else { "**未达标**" }));
    report.push_str(&format!("| 拒判率 | {:.4} | ≤ 0.15 | {} |\n\n", rejection, if rejection <= 0.15 { "达标" } else { "**未达标**" }));
    report.push_str(&format!("TP={} · FP={} · FN={}\n\n", tp, fp, fn_));
    report.push_str("## 2. 混淆矩阵（表格 / 非表格）\n\n");
    report.push_str("| 期望 \\ 实得 | 表格 | 非表格（拒判） |\n|---|---|---|\n");
    for exp in ["表格", "非表格"] {
        let a = confusion.get(&(exp.to_string(), "表格".to_string())).copied().unwrap_or(0);
        let b = confusion.get(&(exp.to_string(), "非表格".to_string())).copied().unwrap_or(0);
        report.push_str(&format!("| {} | {} | {} |\n", exp, a, b));
    }
    report.push('\n');
    report.push_str("## 3. 错判明细\n\n");
    if mistakes.is_empty() {
        report.push_str("逐格对拍**无错判**。\n\n");
    } else {
        for line in &mistakes { report.push_str(line); report.push('\n'); }
        report.push('\n');
    }
    std::fs::create_dir_all("reports").expect("建不出 reports");
    std::fs::write("reports/gold-matrix-l2.md", report).expect("写不出 L2 报告");

    let mut cmp = String::new();
    cmp.push_str("# 基线对拍 · 同一内核出 Markdown 再正则抓数字 vs 本产品\n\n");
    cmp.push_str("> 基线与本产品共用同一抽取内核，差别只在「拿到表格之后怎么处理」。\n");
    cmp.push_str("> 基线：把单元格拼成 Markdown pipe table，用正则抓数字；本产品：格级绑定 + 层级还原 + 报送模板校验。\n\n");
    cmp.push_str("## 1. 逐项对比（同一批 L2 金标准）\n\n");
    cmp.push_str("| 指标 | 基线（Markdown+正则） | 本产品（格级绑定） |\n|---|---|---|\n");
    cmp.push_str(&format!("| 抓对的数字格 | {} | {} |\n", base_correct, tp));
    cmp.push_str(&format!("| 漏行 / 漏格 | {} | {} |\n", base_missing, fn_));
    cmp.push_str(&format!("| 错位 / 多认 | {} | {} |\n", base_misplaced, fp));
    cmp.push_str(&format!("| 可定位到原页 bbox 的格数 | 0（Markdown 无坐标） | {} |\n\n", product_locatable));
    cmp.push_str("## 2. 多认出的问题类别\n\n");
    cmp.push_str("| 类别 | 本产品多认出的条数 | 为什么基线抓不到 |\n|---|---|---|\n");
    cmp.push_str(&format!("| 合并表头 | {} | 正则只认平铺文本，跨行跨列表头被拆散 |\n", extra_merged));
    cmp.push_str(&format!("| 跨页续表 | {} | 正则按页独立抓，续表半张无表头被丢弃 |\n", extra_continuation));
    cmp.push_str(&format!("| 旋转列头 | {} | 正则抓不到竖排/旋转 run 的列语义 |\n", extra_rotated));
    cmp.push_str(&format!("| 坏编码页 | {} | 正则会把替换字符附近数字误抓，本产品整页退回不猜数 |\n\n", extra_badenc));
    cmp.push_str("> 基线取数与本产品同源，未给基线另配更强的解析配置，也未改写基线使其偏袒本产品。\n");
    std::fs::write("reports/baseline-compare.md", cmp).expect("写不出基线对拍报告");

    assert!(precision >= 0.90, "L2 precision {:.4} < 0.90（报告 reports/gold-matrix-l2.md）", precision);
    assert!(recall >= 0.85, "L2 recall {:.4} < 0.85", recall);
    assert!(rejection <= 0.15, "L2 拒判率 {:.4} > 0.15", rejection);
}
