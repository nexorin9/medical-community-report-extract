//! 端到端竖切：真实形态的成员单位报送 PDF → 带原文锚点的指标行 → 导出包。
//!
//! 这条测试跑的是真实二进制（`cargo run --` 走的那条路径），不是替身：
//! 输入是 `tests/samples/` 下那份含合并表头、跨页续表、脏行与一页坏编码的
//! 脱敏报送件，产出是可提交的三张表。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> PathBuf {
    manifest_dir().join("tests/samples/2026-01/MEMBER_A/member_unit_a_2026_01.pdf")
}

fn catalog() -> PathBuf {
    manifest_dir().join("catalog/catalog.csv")
}

/// 一次性临时目录，测完即删。
fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("medcom-{}-{}-{}", tag, std::process::id(), nanos));
    std::fs::create_dir_all(&dir).expect("建临时目录");
    dir
}

fn read_csv(path: &Path) -> Vec<std::collections::HashMap<String, String>> {
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::None)
        .from_path(path)
        .unwrap_or_else(|e| panic!("读不了 {}：{}", path.display(), e));
    let headers: Vec<String> = reader
        .headers()
        .unwrap_or_else(|e| panic!("读表头 {}：{}", path.display(), e))
        .iter()
        .map(|h| h.to_string())
        .collect();
    reader
        .records()
        .map(|r| {
            let record = r.expect("csv 行");
            headers
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    (
                        name.clone(),
                        record.get(i).unwrap_or_default().to_string(),
                    )
                })
                .collect()
        })
        .collect()
}

#[test]
fn 竖切跑批产出带锚点的导出包() {
    let out_dir = temp_dir("vertical-slice");
    let out_path = out_dir.join("2026-01");

    let output = Command::new(env!("CARGO_BIN_EXE_medcom-report"))
        .arg("extract-batch")
        .arg(fixture())
        .arg("--period")
        .arg("2026-01")
        .arg("--catalog")
        .arg(catalog())
        .arg("--out")
        .arg(&out_path)
        .output()
        .expect("跑 medcom-report");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "跑批失败：{}\n{}",
        stdout,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("抽取完成"),
        "终端摘要应给出抽取计数，实得：{}",
        stdout
    );

    // ---- summary.csv：至少 1 行指标，列序固定，带 UTF-8 BOM ----
    let summary_path = out_path.join("summary.csv");
    let raw = std::fs::read(&summary_path).expect("读 summary.csv");
    assert_eq!(
        &raw[..3],
        &[0xEF, 0xBB, 0xBF],
        "summary.csv 应带 UTF-8 BOM，Windows Excel 直开不乱码"
    );
    let summary = read_csv(&summary_path);
    assert!(
        summary.len() >= 1,
        "summary.csv 至少 1 行指标，实得 {} 行",
        summary.len()
    );
    assert_eq!(
        summary[0].get("period").map(String::as_str),
        Some("2026-01")
    );
    assert_eq!(
        summary[0].get("member_code").map(String::as_str),
        Some("MEMBER_A"),
        "成员编码取投递目录的目录名"
    );

    // 目录命中的指标，带上原文写法的值
    let m001 = summary
        .iter()
        .find(|r| r.get("metric_id").map(String::as_str) == Some("M001"))
        .expect("M001 门诊诊疗人次应命中目录");
    assert_eq!(m001.get("value").map(String::as_str), Some("12,480"));
    assert_eq!(m001.get("unit").map(String::as_str), Some("人次"));
    assert_eq!(m001.get("source_page").map(String::as_str), Some("2"));
    assert_eq!(m001.get("merge_source").map(String::as_str), Some("alias"));

    // 破折号表示没报：值留空，不填 0
    let m003 = summary
        .iter()
        .find(|r| r.get("metric_id").map(String::as_str) == Some("M003"))
        .expect("M003 远程会诊例次应命中目录");
    assert_eq!(
        m003.get("value").map(String::as_str),
        Some(""),
        "「—」表示本期未报，值应留空而不是 0"
    );

    // ---- provenance.csv：每条汇总行一条溯源，坐标与原文片段都不空 ----
    let provenance = read_csv(&out_path.join("provenance.csv"));
    assert_eq!(
        provenance.len(),
        summary.len(),
        "溯源行数应与汇总行数一致"
    );
    for record in &provenance {
        let bbox = record.get("page_pt_bbox").expect("page_pt_bbox");
        assert!(!bbox.trim().is_empty(), "page_pt_bbox 不得为空");
        let parts: Vec<&str> = bbox.split(';').collect();
        assert_eq!(parts.len(), 4, "page_pt_bbox 应是四个数值的固定串：{}", bbox);
        for part in parts {
            assert!(
                part.trim().parse::<f32>().is_ok(),
                "page_pt_bbox 分量应为数值：{}",
                part
            );
        }
        assert!(
            !record.get("snippet").expect("snippet").trim().is_empty(),
            "snippet 不得为空"
        );
        assert_eq!(
            record.get("record_id").map(String::as_str).map(str::len),
            Some(64),
            "record_id 应是 sha256 十六进制"
        );
        assert_eq!(record.get("file_sha256").map(|s| s.len()), Some(64));
    }

    // 汇总行能按 record_id 找回唯一一条溯源行
    let ids: std::collections::HashSet<&String> =
        provenance.iter().filter_map(|r| r.get("record_id")).collect();
    assert_eq!(ids.len(), provenance.len(), "record_id 不得重复");

    // ---- needs_reprocess.csv：坏编码页单独列出来 ----
    let reprocess = read_csv(&out_path.join("needs_reprocess.csv"));
    assert!(
        reprocess.len() >= 1,
        "坏编码页应进需重处理清单，实得 {} 行",
        reprocess.len()
    );
    let bad = reprocess
        .iter()
        .find(|r| r.get("reason").map(String::as_str) == Some("bad_encoding"))
        .expect("应有 bad_encoding 行");
    assert_eq!(bad.get("page").map(String::as_str), Some("4"));
    assert!(
        !bad.get("action").expect("action").trim().is_empty(),
        "action 写清该做什么"
    );
    assert!(
        !bad.get("detail").expect("detail").trim().is_empty(),
        "detail 写清为什么"
    );

    // 坏编码页的值不得进汇总表
    assert!(
        !summary
            .iter()
            .any(|r| r.get("source_page").map(String::as_str) == Some("4")),
        "读不出的页不得进汇总表"
    );

    std::fs::remove_dir_all(&out_dir).ok();
}

#[test]
fn 投递目录里没有件时报数据不足() {
    let empty = temp_dir("empty-inbox");
    let output = Command::new(env!("CARGO_BIN_EXE_medcom-report"))
        .arg("extract-batch")
        .arg(&empty)
        .arg("--period")
        .arg("2026-01")
        .arg("--catalog")
        .arg(catalog())
        .arg("--out")
        .arg(empty.join("out"))
        .output()
        .expect("跑 medcom-report");

    assert_eq!(
        output.status.code(),
        Some(3),
        "目录里没有件应报数据不足（退出码 3），实得 {:?}\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(&empty.display().to_string()),
        "报错文案应点名目录路径"
    );

    std::fs::remove_dir_all(&empty).ok();
}
