//! 规模与鲁棒性压测（任务 43）。
//!
//! 压力集只测「整批能不能在基线内跑完、脏数据会不会静默出错」，
//! 不参与通过判定，也不用它的数字声称任何准确率。
//! 输入由 tools/gen_stress.py 生成；四个可核对的数（份数 / 记录数 / 耗时 / 内存）
//! 落在 reports/stress-benchmark.md，本测试覆盖前三个的内存外自动断言。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("medcom-{}-{}-{}", tag, std::process::id(), nanos));
    std::fs::create_dir_all(&dir).expect("建临时目录");
    dir
}

fn csv_data_rows(path: &Path) -> usize {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_path(path)
        .expect("打开 CSV");
    reader.records().count()
}

#[test]
fn 压力集整批跑完且规模达标() {
    let root = manifest_dir();
    let inbox = root.join("tests/stress/inbox/2026-01");
    let catalog = root.join("catalog/catalog.csv");

    if !inbox.exists() {
        eprintln!(
            "SKIP 压力集未生成；先跑 python3 tools/gen_stress.py --out tests/stress --copies 110"
        );
        return;
    }

    // PDF 在 inbox/<period>/<member_code>/ 的子目录里，递归数。
    fn count_pdfs(dir: &Path) -> usize {
        let mut n = 0;
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    n += count_pdfs(&p);
                } else if p.extension().map(|x| x == "pdf").unwrap_or(false) {
                    n += 1;
                }
            }
        }
        n
    }
    let files = count_pdfs(&inbox);
    assert!(files >= 10, "压力集至少 10 份件，实得 {}", files);

    let out_dir = temp_dir("stress");
    let out = out_dir.join("out");
    let start = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_medcom-report"))
        .arg("extract-batch")
        .arg(&inbox)
        .arg("--period")
        .arg("2026-01")
        .arg("--catalog")
        .arg(&catalog)
        .arg("--out")
        .arg(&out)
        .output()
        .expect("跑 medcom-report");
    let elapsed = start.elapsed();

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "压力集跑批失败：{}\n{}",
        stdout,
        String::from_utf8_lossy(&output.stderr)
    );

    let rows = csv_data_rows(&out.join("summary.csv"));
    let provenance = csv_data_rows(&out.join("provenance.csv"));
    assert!(rows >= 300, "指标记录数应 ≥300，实得 {}", rows);
    assert_eq!(provenance, rows, "压力集也必须溯源完整率 100%");

    // spec.md §1 耗时基线：整批 ≤30 秒
    assert!(
        elapsed.as_secs_f64() <= 30.0,
        "整批耗时 {:.2}s 超过 30s 基线",
        elapsed.as_secs_f64()
    );

    eprintln!(
        "压力集实测：{} 份 · {} 行 · {:.2}s（不用于声称准确率）",
        files,
        rows,
        elapsed.as_secs_f64()
    );
    let _ = std::fs::remove_dir_all(&out_dir);
}
