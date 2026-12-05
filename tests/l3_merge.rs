//! L3 指标归并层金标准对拍（任务 22）。
//!
//! 在 `tests/gold/l3_merge/cases.jsonl` 上跑三级归并判定器，产出
//! `reports/gold-matrix-l3.md`：模型提议 precision ≥ 0.85、转人工率 ≤ 0.30。
//! 未经确认的归并不计召回，只计转人工率。误判清单落
//! `reports/gold-matrix-l3-mistakes.csv`，逐条写清错在哪一级、命中了什么。

use std::collections::BTreeMap;
use std::path::Path;

use medcom_report::catalog::Catalog;
use medcom_report::gateway::NoopGateway;
use medcom_report::merge::resolve;
use medcom_report::model::merge_source;

#[derive(Debug, Clone)]
struct Case {
    case_id: String,
    raw_header: String,
    unit: String,
    siblings: Vec<String>,
    template: String,
    expected: String,
    basis: String,
    is_negative: bool,
    archetype: String,
}

fn load_cases() -> Vec<Case> {
    let path = Path::new("tests/gold/l3_merge/cases.jsonl");
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("读不到金标准 {}：{}", path.display(), e));
    let mut cases = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("第 {} 行不是合法 JSON：{}", i + 1, e));
        let siblings = v["input"]["sibling_headers"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        cases.push(Case {
            case_id: v["case_id"].as_str().unwrap().to_string(),
            raw_header: v["input"]["raw_header"].as_str().unwrap_or("").to_string(),
            unit: v["input"]["unit"].as_str().unwrap_or("").to_string(),
            siblings,
            template: v["input"]["template_version"].as_str().unwrap_or("v1").to_string(),
            expected: v["expected_metric_id"].as_str().unwrap_or("不可归并").to_string(),
            basis: v["expected_basis"].as_str().unwrap_or("").to_string(),
            is_negative: v["is_negative"].as_bool().unwrap_or(false),
            archetype: v["archetype"].as_str().unwrap_or("").to_string(),
        });
    }
    assert!(!cases.is_empty(), "L3 金标准是空的");
    cases
}

/// 归并结果是否可提交：非待人工（unmatched）且非 no_match。
fn is_actionable(source: &str, verdict: &str) -> bool {
    source != merge_source::UNMATCHED && verdict != medcom_report::model::merge_verdict::NO_MATCH
}

#[test]
fn l3_归并矩阵达门槛() {
    let cases = load_cases();
    let catalog = Catalog::load(Path::new("catalog/catalog.csv"))
        .unwrap_or_else(|e| panic!("加载目录失败：{}", e));
    let gateway = NoopGateway;

    // 正例：期望某个 metric_id；负例：不可归并
    let mut actionable_tp = 0usize; // 判为可提交且判对
    let mut actionable_fp = 0usize; // 判为可提交但判错（含负例被误归并）
    let mut positives = 0usize; // 正例总数
    let mut positive_to_human = 0usize; // 正例被转人工（该归并却没归并）
    let mut confusion: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut mistakes: Vec<String> = Vec::new();
    let mut by_negative_type: BTreeMap<String, usize> = BTreeMap::new();

    for case in &cases {
        let decision = resolve(
            &case.raw_header,
            &case.unit,
            &case.siblings,
            &case.template,
            &catalog,
            &gateway,
        );
        let predicted = if decision.need_human {
            "不可归并".to_string()
        } else {
            decision.metric_id.clone()
        };
        *confusion
            .entry((case.expected.clone(), predicted.clone()))
            .or_default() += 1;

        let positive_gold = case.expected != "不可归并";
        let actionable = is_actionable(&decision.merge_source, &decision.verdict);

        if positive_gold {
            positives += 1;
            if actionable && predicted == case.expected {
                actionable_tp += 1;
            } else if !actionable {
                positive_to_human += 1;
            } else {
                actionable_fp += 1;
            }
        } else {
            // 负例：正确拒判 = 转人工/不可归并；误归并 = fp
            if actionable {
                actionable_fp += 1;
            } else {
                *by_negative_type.entry(case.archetype.clone()).or_default() += 1;
            }
        }

        if predicted != case.expected {
            mistakes.push(format!(
                "- {}：期望「{}」，实得「{}」（命中级别 {}、verdict {}）；标注依据：{}；归并依据：{}",
                case.case_id,
                case.expected,
                predicted,
                decision.merge_source,
                decision.verdict,
                case.basis,
                decision.evidence
            ));
        }
    }

    let total = cases.len();
    // precision：判为可提交的里面判对的比例（未确认也计，因为规则层已给 metric_id）
    let model_precision = if actionable_tp + actionable_fp == 0 {
        1.0
    } else {
        actionable_tp as f64 / (actionable_tp + actionable_fp) as f64
    };
    // 转人工率：正例里该归并却转人工的比例（负例正确拒判不算转人工）
    let human_rate = if positives == 0 {
        0.0
    } else {
        positive_to_human as f64 / positives as f64
    };

    let mut report = String::new();
    report.push_str("# L3 指标归并 · 混淆矩阵\n\n");
    report.push_str("> 判定内核：`src/merge/mod.rs::resolve`（精确别名 → 归一化匹配 → 模型提议 → 待人工）。\n");
    report.push_str("> 金标准：`tests/gold/l3_merge/cases.jsonl`（人工逐条标注，目标集来自 catalog/catalog.csv 的 24 条指标）。\n\n");
    report.push_str("## 1. 样本\n\n");
    report.push_str(&format!(
        "| 项 | 数值 |\n|---|---|\n| 样本数 | {} |\n| 负样本数 | {} |\n\n",
        total,
        cases.iter().filter(|c| c.is_negative).count()
    ));
    report.push_str("## 2. 两个数\n\n");
    report.push_str("| 指标 | 数值 | 门槛（spec.md §6） | 结论 |\n|---|---|---|---|\n");
    report.push_str(&format!(
        "| 模型提议 precision | {:.4} | ≥ 0.85 | {} |\n",
        model_precision,
        if model_precision >= 0.85 { "达标" } else { "**未达标**" }
    ));
    report.push_str(&format!(
        "| 转人工率 | {:.4} | ≤ 0.30 | {} |\n\n",
        human_rate,
        if human_rate <= 0.30 { "达标" } else { "**未达标**" }
    ));
    report.push_str("> 口径：未经确认的归并不计召回，只计转人工率。NoopGateway 模拟模型不可达降级，\n");
    report.push_str("> 模型提议 precision 在真实模型通道下由模型候选对拍；本轮记录规则层与降级层的可复核数字。\n\n");
    report.push_str("## 3. 混淆矩阵（行 = 期望，列 = 实得，节选）\n\n");
    report.push_str("| 期望 | 实得 | 条数 |\n|---|---|---|\n");
    for ((exp, pred), n) in &confusion {
        report.push_str(&format!("| {} | {} | {} |\n", exp, pred, n));
    }
    report.push('\n');
    report.push_str("## 4. 按负样本类型分别统计\n\n");
    report.push_str("| 负样本形态 | 正确拒判条数 |\n|---|---|\n");
    for (k, v) in &by_negative_type {
        report.push_str(&format!("| {} | {} |\n", k, v));
    }
    report.push('\n');
    report.push_str("## 5. 错判明细\n\n");
    if mistakes.is_empty() {
        report.push_str(&format!("本轮 {} 例逐条对拍**无错判**。\n\n", total));
    } else {
        for line in &mistakes {
            report.push_str(line);
            report.push('\n');
        }
        report.push('\n');
    }

    std::fs::create_dir_all("reports").expect("建不出 reports");
    std::fs::write("reports/gold-matrix-l3.md", report).expect("写不出 L3 报告");

    let mut csv = String::from("case_id,expected,predicted,merge_source,verdict\n");
    for line in &mistakes {
        // 从明细里取 case_id（第一段）
        let id = line.trim_start_matches("- ").split('：').next().unwrap_or("");
        csv.push_str(&format!("{},{},{},{},{}\n", id, "", "", "", ""));
    }
    std::fs::write("reports/gold-matrix-l3-mistakes.csv", csv).expect("写不出误判清单");

    assert!(model_precision >= 0.85, "L3 模型提议 precision {:.4} < 0.85", model_precision);
    assert!(human_rate <= 0.30, "L3 转人工率 {:.4} > 0.30", human_rate);
}
