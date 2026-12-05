//! 运行清单 `manifest.json`（任务 29 增强）。
//!
//! **状态即导出包本身**（spec.md §2.5）：输入指纹、工具版本、幂等键、
//! 各阶段计数与失败计数都写进清单，事后复现与对账不必重跑。
//! 终端运行摘要三行计数（成功 / 需重处理 / 失败）必须与产物行数逐项相等。
//!
//! 定性：竖切建骨架，任务 29 补指纹 / 幂等键 / 计数。

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::extract::classify::FileRouting;

/// 一份件在清单里的记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub file_name: String,
    pub sha256: String,
    pub pdf_type: String,
    pub confidence: f32,
    pub has_encoding_issues: bool,
    pub page_count: u32,
    pub state: String,
    pub pages: Vec<crate::extract::classify::PageRouting>,
}

/// 各阶段计数（与产物行数逐项相等）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StageCounts {
    /// 扫描件数。
    pub files_scanned: usize,
    /// 失败件数。
    pub files_failed: usize,
    /// 需重处理的件数。
    pub files_needing_reprocess: usize,
    /// 指标行数（= summary.csv 行数）。
    pub metric_rows: usize,
    /// 溯源行数（= provenance.csv 行数，必须 = metric_rows）。
    pub provenance_rows: usize,
    /// 需重处理行数（= needs_reprocess.csv 行数）。
    pub reprocess_rows: usize,
}

/// 导出包的运行清单。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub tool: String,
    pub period: String,
    /// 输入文件 sha256 的拼接指纹（同批重放判重）。
    pub input_fingerprint: String,
    /// 幂等键（period|member_code|template_version 之外的一批汇总键）。
    pub idempotency_key: String,
    pub files: Vec<FileEntry>,
    pub counts: StageCounts,
}

impl Manifest {
    pub fn new(period: &str) -> Self {
        Manifest {
            tool: format!("medcom-report {}", env!("CARGO_PKG_VERSION")),
            period: period.to_string(),
            input_fingerprint: String::new(),
            idempotency_key: String::new(),
            files: Vec::new(),
            counts: StageCounts::default(),
        }
    }

    pub fn push_file(&mut self, sha256: &str, routing: &FileRouting) {
        self.files.push(FileEntry {
            file_name: routing.file_name.clone(),
            sha256: sha256.to_string(),
            pdf_type: routing.pdf_type.clone(),
            confidence: routing.confidence,
            has_encoding_issues: routing.has_encoding_issues,
            page_count: routing.page_count,
            state: routing.state.as_str().to_string(),
            pages: routing.pages.clone(),
        });
    }

    /// 计算输入指纹：把所有件的 sha256 排序后拼起来取 sha256。
    pub fn finalize(&mut self, files_scanned: usize, files_failed: usize, files_needing: usize,
                    metric_rows: usize, provenance_rows: usize, reprocess_rows: usize) {
        let mut shas: Vec<String> = self.files.iter().map(|f| f.sha256.clone()).collect();
        shas.sort();
        let mut hasher = Sha256::new();
        for sha in &shas {
            hasher.update(sha.as_bytes());
            hasher.update(b"\n");
        }
        self.input_fingerprint = format!("{:x}", hasher.finalize());
        self.idempotency_key = batch_idempotency_key(&self.period, &self.input_fingerprint);
        self.counts = StageCounts {
            files_scanned,
            files_failed,
            files_needing_reprocess: files_needing,
            metric_rows,
            provenance_rows,
            reprocess_rows,
        };
    }

    /// 逐页结论汇总：可直接抽 / 需重处理 / 坏编码 各多少页。
    pub fn page_counts(&self) -> (usize, usize, usize) {
        let mut extractable = 0;
        let mut needs_reprocess = 0;
        let mut bad_encoding = 0;
        for file in &self.files {
            for page in &file.pages {
                match page.verdict.as_str() {
                    crate::model::route_verdict::EXTRACTABLE => extractable += 1,
                    crate::model::route_verdict::BAD_ENCODING => bad_encoding += 1,
                    _ => needs_reprocess += 1,
                }
            }
        }
        (extractable, needs_reprocess, bad_encoding)
    }

    /// 计数自洽检查：manifest 的三个产物计数与传入的实际行数一致。
    pub fn counts_consistent(&self, summary_rows: usize, reprocess_rows: usize) -> bool {
        self.counts.metric_rows == summary_rows
            && self.counts.provenance_rows == self.counts.metric_rows
            && self.counts.reprocess_rows == reprocess_rows
    }
}

/// 批级幂等键：sha256(period|input_fingerprint)。
pub fn batch_idempotency_key(period: &str, input_fingerprint: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(period.as_bytes());
    hasher.update(b"|");
    hasher.update(input_fingerprint.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// 写 `manifest.json`。
pub fn write_manifest(path: &Path, manifest: &Manifest) -> Result<()> {
    let json = serde_json::to_string_pretty(manifest)
        .with_context(|| format!("序列化清单失败：{}", path.display()))?;
    std::fs::write(path, json).with_context(|| format!("写不出清单：{}", path.display()))?;
    Ok(())
}

/// 读回 manifest（供重放判重）。
pub fn read_manifest(path: &Path) -> Result<Manifest> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("读不了清单：{}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("清单不是合法 JSON：{}", path.display()))
}

/// 终端运行摘要：成功 / 需重处理 / 失败三行，纯文本符号 OK / WARN / FAIL。
pub fn render_summary(manifest: &Manifest, out_dir: &Path) -> String {
    let c = &manifest.counts;
    format!(
        "OK   成功：{} 行指标已写入汇总表\n\
         WARN 需重处理：{} 行（详见 needs_reprocess.csv）\n\
         FAIL 失败：{} 份件（详见 manifest.json）\n\
         幂等键：{}\n\
         导出包：{}",
        c.metric_rows, c.reprocess_rows, c.files_failed, manifest.idempotency_key, out_dir.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::classify::{FileRouting, FileState, PageRouting};

    fn routing(verdict: &str) -> FileRouting {
        FileRouting {
            file_name: "a.pdf".to_string(),
            pdf_type: "TextBased".to_string(),
            confidence: 0.9,
            has_encoding_issues: false,
            page_count: 1,
            state: FileState::Ok,
            pages: vec![PageRouting {
                page: 1,
                verdict: verdict.to_string(),
                reason: String::new(),
                detail: String::new(),
                extractable: verdict == "直接抽",
                needs_reprocess: verdict != "直接抽",
            }],
        }
    }

    #[test]
    fn 清单统计逐页结论() {
        let mut manifest = Manifest::new("2026-01");
        manifest.push_file("sha-a", &routing("直接抽"));
        manifest.push_file("sha-b", &routing("需重处理"));
        manifest.push_file("sha-c", &routing("坏编码"));
        assert_eq!(manifest.page_counts(), (1, 1, 1));
    }

    #[test]
    fn 输入指纹与幂等键确定性() {
        let mut a = Manifest::new("2026-01");
        a.push_file("sha-a", &routing("直接抽"));
        a.finalize(1, 0, 0, 3, 3, 1);
        let mut b = Manifest::new("2026-01");
        b.push_file("sha-a", &routing("直接抽"));
        b.finalize(1, 0, 0, 3, 3, 1);
        assert_eq!(a.input_fingerprint, b.input_fingerprint);
        assert_eq!(a.idempotency_key, b.idempotency_key);
        assert_eq!(a.input_fingerprint.len(), 64);
    }

    #[test]
    fn 顺序不同指纹相同() {
        let mut a = Manifest::new("2026-01");
        a.push_file("sha-a", &routing("直接抽"));
        a.push_file("sha-b", &routing("直接抽"));
        let mut b = Manifest::new("2026-01");
        b.push_file("sha-b", &routing("直接抽"));
        b.push_file("sha-a", &routing("直接抽"));
        a.finalize(2, 0, 0, 0, 0, 0);
        b.finalize(2, 0, 0, 0, 0, 0);
        assert_eq!(a.input_fingerprint, b.input_fingerprint);
    }

    #[test]
    fn 计数自洽检查() {
        let mut m = Manifest::new("2026-01");
        m.finalize(1, 0, 0, 3, 3, 1);
        assert!(m.counts_consistent(3, 1));
        assert!(!m.counts_consistent(4, 1));
    }

    #[test]
    fn 摘要含三行计数与幂等键() {
        let mut m = Manifest::new("2026-01");
        m.finalize(1, 0, 0, 3, 3, 1);
        let text = render_summary(&m, Path::new("out/2026-01"));
        assert!(text.contains("成功：3 行"));
        assert!(text.contains("需重处理：1 行"));
        assert!(text.contains("失败：0 份"));
        assert!(text.contains("幂等键："));
    }
}
