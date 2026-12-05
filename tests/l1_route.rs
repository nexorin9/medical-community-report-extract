//! L1 页路由层金标准对拍：跑混淆矩阵，产出 `reports/gold-matrix-l1.md`。
//!
//! 金标准在 `tests/gold/l1_route/cases.jsonl`（66 例人工逐页标注，负样本 54.55%）。
//! 本测试用产品自己的路由内核（`classify` + `quality`）给同一批页判决，
//! 逐例对拍，产出三个数：**precision / recall / 拒判率**。
//!
//! 门槛（spec.md §6，L1 取严，路由错了会把乱码当结果进汇总）：
//! precision ≥ 0.95、recall ≥ 0.90、拒判率 ≤ 0.10。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use medcom_report::extract::classify::{self, FileRouting};
use medcom_report::extract::quality::{self, PageFacts};
use medcom_report::model::route_verdict;

/// 金标准里的一条标注。
#[derive(Debug, Clone)]
struct Case {
    case_id: String,
    file: String,
    page: u32,
    expected: String,
    basis: String,
    is_negative: bool,
}

/// 读金标准。
fn load_cases() -> Vec<Case> {
    let path = Path::new("tests/gold/l1_route/cases.jsonl");
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("读不到金标准 {}：{}", path.display(), e));
    let mut cases = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("金标准第 {} 行不是合法 JSON：{}", i + 1, e));
        cases.push(Case {
            case_id: v["case_id"].as_str().unwrap().to_string(),
            file: v["input"]["file"].as_str().unwrap().to_string(),
            page: v["input"]["page"].as_u64().unwrap() as u32,
            expected: v["expected_verdict"].as_str().unwrap().to_string(),
            basis: v["expected_basis"].as_str().unwrap_or("").to_string(),
            is_negative: v["is_negative"].as_bool().unwrap_or(false),
        });
    }
    assert!(!cases.is_empty(), "金标准是空的");
    cases
}

/// 对一份件跑路由，返回逐页结论。
fn route(path: &Path) -> FileRouting {
    route_with_facts(path).0
}

/// 对一份件跑路由，同时带回逐页事实（算判据余量用）。
fn route_with_facts(path: &Path) -> (FileRouting, HashMap<u32, PageFacts>) {
    let class = classify::classify(path).unwrap_or_else(|e| panic!("分类失败 {}：{}", path.display(), e));
    let items = classify::extract_items(path)
        .unwrap_or_else(|e| panic!("取文本层失败 {}：{}", path.display(), e));
    let by_page = classify::group_by_page(&items);
    let routing = classify::route_file(&path.display().to_string(), &class, &by_page)
        .unwrap_or_else(|e| panic!("路由失败 {}：{}", path.display(), e));
    let facts = by_page
        .iter()
        .map(|(page, items)| (*page, quality::page_facts(items)))
        .collect();
    (routing, facts)
}

#[test]
fn l1_页路由混淆矩阵达门槛() {
    let cases = load_cases();

    // 同一份件只路由一次
    let mut routed: HashMap<String, FileRouting> = HashMap::new();
    let mut facts_by_file: HashMap<String, HashMap<u32, PageFacts>> = HashMap::new();
    for case in &cases {
        if !routed.contains_key(&case.file) {
            let (routing, facts) = route_with_facts(Path::new(&case.file));
            routed.insert(case.file.clone(), routing);
            facts_by_file.insert(case.file.clone(), facts);
        }
    }

    // 逐例对拍
    let mut tp = 0usize; // 该抽且判成「直接抽」
    let mut fp = 0usize; // 不该抽却判成「直接抽」
    let mut fn_ = 0usize; // 该抽却没判成「直接抽」
    let mut tn = 0usize; // 不该抽且没判成「直接抽」
    let mut confusion: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut mistakes: Vec<String> = Vec::new();

    // 判据余量：正负样本各自离阈值有多远（阈值不是拍脑袋拟合出来的凭据）
    let mut pos_min_aligned = usize::MAX;
    let mut pos_min_digit_rows = usize::MAX;
    let mut neg_max_aligned = 0usize;
    let mut neg_max_digit_rows = 0usize;
    let mut toc_min_leaders = usize::MAX;
    let mut bad_min_replacement = usize::MAX;

    for case in &cases {
        let routing = &routed[&case.file];
        let page = routing
            .pages
            .iter()
            .find(|p| p.page == case.page)
            .unwrap_or_else(|| panic!("{}：路由结果里没有第 {} 页", case.case_id, case.page));
        let predicted = page.verdict.clone();
        *confusion
            .entry((case.expected.clone(), predicted.clone()))
            .or_default() += 1;

        // 整页无条目的空白页不在 by_page 里，取默认事实（全 0）
        let facts = facts_by_file[&case.file]
            .get(&case.page)
            .cloned()
            .unwrap_or_default();
        if case.expected == route_verdict::EXTRACTABLE {
            pos_min_aligned = pos_min_aligned.min(facts.aligned_rows);
            pos_min_digit_rows = pos_min_digit_rows.min(facts.rows_with_digits);
        } else {
            neg_max_aligned = neg_max_aligned.max(facts.aligned_rows);
            neg_max_digit_rows = neg_max_digit_rows.max(facts.rows_with_digits);
            if facts.toc_leader_runs >= quality::TOC_MIN_LEADER_RUNS {
                toc_min_leaders = toc_min_leaders.min(facts.toc_leader_runs);
            }
        }
        if case.expected == route_verdict::BAD_ENCODING {
            bad_min_replacement = bad_min_replacement.min(facts.replacement_chars);
        }

        let is_positive_gold = case.expected == route_verdict::EXTRACTABLE;
        let is_positive_pred = predicted == route_verdict::EXTRACTABLE;
        match (is_positive_gold, is_positive_pred) {
            (true, true) => tp += 1,
            (false, true) => fp += 1,
            (true, false) => fn_ += 1,
            (false, false) => tn += 1,
        }
        if predicted != case.expected {
            mistakes.push(format!(
                "- {}（{} 第 {} 页）：期望「{}」，实得「{}」—— 标注依据：{}；产品判据：{}",
                case.case_id,
                case.file.rsplit('/').next().unwrap(),
                case.page,
                case.expected,
                predicted,
                case.basis,
                page.detail
            ));
        }
    }

    let total = cases.len();
    let precision = if tp + fp == 0 {
        0.0
    } else {
        tp as f64 / (tp + fp) as f64
    };
    let recall = if tp + fn_ == 0 {
        0.0
    } else {
        tp as f64 / (tp + fn_) as f64
    };
    // 拒判率 = 该抽却被退回重处理的页数 ÷ 数据表页总数（= 1 − recall）
    let rejection = if tp + fn_ == 0 {
        0.0
    } else {
        fn_ as f64 / (tp + fn_) as f64
    };
    let negatives = cases.iter().filter(|c| c.is_negative).count();

    let report = render_report(
        ReportInput {
            total,
            negatives,
            file_count: cases
                .iter()
                .map(|c| c.file.clone())
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            confusion: &confusion,
            tp,
            fp,
            fn_,
            tn,
            precision,
            recall,
            rejection,
            mistakes: &mistakes,
            margin: Margin {
                pos_min_aligned,
                pos_min_digit_rows,
                neg_max_aligned,
                neg_max_digit_rows,
                toc_min_leaders,
                bad_min_replacement,
            },
        },
    );
    let report_path = PathBuf::from("reports/gold-matrix-l1.md");
    std::fs::create_dir_all("reports").expect("建不出 reports 目录");
    std::fs::write(&report_path, report).expect("写不出混淆矩阵报告");

    // 门槛（spec.md §6）
    assert!(
        precision >= 0.95,
        "L1 precision {:.4} < 0.95（报告：{}）",
        precision,
        report_path.display()
    );
    assert!(
        recall >= 0.90,
        "L1 recall {:.4} < 0.90（报告：{}）",
        recall,
        report_path.display()
    );
    assert!(
        rejection <= 0.10,
        "L1 拒判率 {:.4} > 0.10（报告：{}）",
        rejection,
        report_path.display()
    );
    assert!(
        mistakes.is_empty(),
        "L1 有 {} 例判错：\n{}",
        mistakes.len(),
        mistakes.join("\n")
    );
}

/// 报告输入。
struct ReportInput<'a> {
    total: usize,
    negatives: usize,
    file_count: usize,
    confusion: &'a BTreeMap<(String, String), usize>,
    tp: usize,
    fp: usize,
    fn_: usize,
    tn: usize,
    precision: f64,
    recall: f64,
    rejection: f64,
    mistakes: &'a [String],
    margin: Margin,
}

/// 判据余量：正负样本离阈值有多远。
struct Margin {
    /// 正样本（三列以上对齐的行数）最小值。
    pos_min_aligned: usize,
    /// 正样本（含数值行数）最小值。
    pos_min_digit_rows: usize,
    /// 负样本（三列以上对齐的行数）最大值。
    neg_max_aligned: usize,
    /// 负样本（含数值行数）最大值。
    neg_max_digit_rows: usize,
    /// 目录页的点线引导段最小值。
    toc_min_leaders: usize,
    /// 坏编码页的替换字符数最小值。
    bad_min_replacement: usize,
}

fn render_report(input: ReportInput<'_>) -> String {
    let mut out = String::new();
    out.push_str("# L1 页路由 · 混淆矩阵\n\n");
    out.push_str("> 判定内核：`src/extract/classify.rs`（文档分类 + 逐页路由）× `src/extract/quality.rs`（页面质量判定）。\n");
    out.push_str("> 金标准：`tests/gold/l1_route/cases.jsonl`（人工逐页标注，样例不来自本产品抽取器）。\n\n");

    out.push_str("## 1. 样本\n\n");
    out.push_str(&format!(
        "| 项 | 数值 |\n|---|---|\n| 样本数（页） | {} |\n| 负样本数（期望非「直接抽」） | {}（占比 {:.4}） |\n| 引用文件数 | {} |\n\n",
        input.total,
        input.negatives,
        input.negatives as f64 / input.total as f64,
        input.file_count
    ));

    out.push_str("## 2. 三个数\n\n");
    out.push_str("| 指标 | 数值 | 门槛（spec.md §6） | 结论 |\n|---|---|---|---|\n");
    out.push_str(&format!(
        "| precision | {:.4} | ≥ 0.95 | {} |\n",
        input.precision,
        if input.precision >= 0.95 { "达标" } else { "**未达标**" }
    ));
    out.push_str(&format!(
        "| recall | {:.4} | ≥ 0.90 | {} |\n",
        input.recall,
        if input.recall >= 0.90 { "达标" } else { "**未达标**" }
    ));
    out.push_str(&format!(
        "| 拒判率 | {:.4} | ≤ 0.10 | {} |\n\n",
        input.rejection,
        if input.rejection <= 0.10 { "达标" } else { "**未达标**" }
    ));
    out.push_str("> 口径：正类 = 「直接抽」。precision = TP/(TP+FP)，recall = TP/(TP+FN)，\n");
    out.push_str("> 拒判率 = 该抽却被退回重处理的页数 ÷ 数据表页总数（= 1 − recall）。\n");
    out.push_str("> 三值路由（直接抽 / 需重处理 / 坏编码）的逐类混淆见下表。\n\n");

    out.push_str("## 3. 混淆矩阵（行 = 期望，列 = 实得）\n\n");
    let verdicts = [
        route_verdict::EXTRACTABLE,
        route_verdict::NEEDS_REPROCESS,
        route_verdict::BAD_ENCODING,
    ];
    out.push_str("| 期望 \\ 实得 | 直接抽 | 需重处理 | 坏编码 |\n|---|---:|---:|---:|\n");
    for expected in verdicts {
        let row: Vec<String> = verdicts
            .iter()
            .map(|predicted| {
                input
                    .confusion
                    .get(&(expected.to_string(), predicted.to_string()))
                    .copied()
                    .unwrap_or(0)
                    .to_string()
            })
            .collect();
        out.push_str(&format!("| {} | {} |\n", expected, row.join(" | ")));
    }
    out.push('\n');
    out.push_str(&format!(
        "二值计数：TP = {} · FP = {} · FN = {} · TN = {} · 合计 {}\n\n",
        input.tp,
        input.fp,
        input.fn_,
        input.tn,
        input.tp + input.fp + input.fn_ + input.tn
    ));

    out.push_str("## 4. 判读口径\n\n");
    out.push_str("| 判据 | 阈值 | 出处 |\n|---|---|---|\n");
    out.push_str("| 文本层解码损坏（U+FFFD 替换字符计数） | ≥ 3 | `quality::BAD_ENCODING_MIN_REPLACEMENT_CHARS`，与抽取内核 `suspected_garbled_text` 交叉印证 |\n");
    out.push_str("| 有图无字（扫描件） | 文本字符数 = 0 且图像占位 > 0 | 抽取内核逐页 OCR 原因 `scanned` |\n");
    out.push_str("| 目录页 | 点线引导段 ≥ 3 段（每段 ≥ 6 点） | `quality::TOC_MIN_LEADER_RUNS` |\n");
    out.push_str("| 数据表页 | 三列以上稳定对齐的行 ≥ 3 行，且至少 1 行含数值 | `quality::DATA_PAGE_MIN_ALIGNED_ROWS` |\n");
    out.push_str("| 竖排旁注 | 旋转 run 中点落在页面横排文字分布之外 ≥ 6 pt | `quality::VERTICAL_OUTSIDE_MARGIN_PT` |\n\n");

    out.push_str("## 5. 判据余量\n\n");
    out.push_str("阈值不是逐例拟合出来的：下表给出**正负样本离阈值有多远**，余量越大，换一批报送件越稳。\n\n");
    out.push_str("| 判据 | 正样本侧（最小值） | 负样本侧（最大值） | 阈值 | 余量 |\n|---|---|---|---|---|\n");
    out.push_str(&format!(
        "| 三列以上对齐的行数 | ≥ {} 行 | ≤ {} 行 | ≥ {} 行 | 正样本最险的一页仍高出阈值 {} 行 |\n",
        input.margin.pos_min_aligned,
        input.margin.neg_max_aligned,
        quality::DATA_PAGE_MIN_ALIGNED_ROWS,
        input.margin.pos_min_aligned.saturating_sub(quality::DATA_PAGE_MIN_ALIGNED_ROWS)
    ));
    out.push_str(&format!(
        "| 含数值的行数 | ≥ {} 行 | ≤ {} 行 | ≥ 1 行 | 正样本最险的一页仍高出阈值 {} 行 |\n",
        input.margin.pos_min_digit_rows,
        input.margin.neg_max_digit_rows,
        input.margin.pos_min_digit_rows.saturating_sub(1)
    ));
    out.push_str(&format!(
        "| 目录页点线引导段数 | — | ≥ {} 段 | ≥ {} 段 | 余量 {} 段 |\n",
        input.margin.toc_min_leaders,
        quality::TOC_MIN_LEADER_RUNS,
        input.margin.toc_min_leaders.saturating_sub(quality::TOC_MIN_LEADER_RUNS)
    ));
    out.push_str(&format!(
        "| 坏编码页替换字符数 | — | ≥ {} 个 | ≥ {} 个 | 余量 {} 个 |\n\n",
        input.margin.bad_min_replacement,
        quality::BAD_ENCODING_MIN_REPLACEMENT_CHARS,
        input.margin
            .bad_min_replacement
            .saturating_sub(quality::BAD_ENCODING_MIN_REPLACEMENT_CHARS)
    ));
    out.push_str("> 需要如实说明：负样本侧「三列以上对齐的行数」最大值来自**目录页**（正文条目对齐成三列），\n");
    out.push_str("> 它先被「目录页」判据（点线引导）拦下，因此不构成误抽；换一个没有点线的多栏正文页，\n");
    out.push_str("> 仍可能落到「不是数据表页」这一侧 —— 这是安全向的错法（该抽的没抽），由拒判率盯住。\n\n");

    out.push_str("## 6. 错判明细\n\n");
    if input.mistakes.is_empty() {
        out.push_str(&format!(
            "本轮 {} 例逐页对拍**无错判**。\n\n",
            input.total
        ));
    } else {
        out.push_str(&format!("共 {} 例错判：\n\n", input.mistakes.len()));
        for line in input.mistakes {
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

#[test]
fn 扫描页进需重处理清单() {
    // 结算清单填写规范节选的前两页是纯图封面（无文本层）
    let routing = route(Path::new("tests/gold/l1_route/corpus/settlement_spec_excerpt.pdf"));
    for page in &routing.pages {
        if page.page == 1 || page.page == 2 {
            assert!(
                page.needs_reprocess,
                "第 {} 页应是需重处理，实得 {}",
                page.page,
                page.verdict
            );
            assert_eq!(page.reason, "scanned");
        }
    }
}

#[test]
fn 坏编码页留空不猜数() {
    // 成员单位 A 第 4 页是编码损坏页（文本层解码为替换字符）
    let routing = route(Path::new("tests/samples/2026-01/MEMBER_A/member_unit_a_2026_01.pdf"));
    let page = routing.pages.iter().find(|p| p.page == 4).unwrap();
    assert_eq!(page.verdict, route_verdict::BAD_ENCODING);
    assert_eq!(page.reason, "bad_encoding");
    assert!(!page.extractable, "坏编码页不得进指标抽取");
    // 整份件因此退单
    assert!(!routing.is_ok());
}

#[test]
fn 打不开的损坏件不炸批() {
    // 坏件：不是 PDF
    let dir = std::env::temp_dir().join("medcom-l1-broken");
    std::fs::create_dir_all(&dir).unwrap();
    let broken = dir.join("broken.pdf");
    std::fs::write(&broken, b"this is not a pdf at all").unwrap();
    let err = classify::classify(&broken);
    assert!(err.is_err(), "损坏件应判读不出，而不是当成正常件");
    // 坏件不影响同批其余页
    let routing = route(Path::new("tests/samples/2026-01/MEMBER_A/member_unit_a_2026_01.pdf"));
    assert!(routing.pages.iter().any(|p| p.extractable), "其余页应照常路由");
    let _ = std::fs::remove_dir_all(&dir);
}
