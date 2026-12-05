//! 任务 20 —— 审计留痕（源证据：README「调用元数据留痕但不落业务原文」、
//! 「凭据不进日志」；定性：只追加不改历史，CSV 带 BOM 且表头只写一次，
//! 模型调用只落指纹与元数据，不落表头原文或数值）。
//!
//! `audit.csv` 给专员看「谁在什么时候对哪个对象做了什么」；
//! `model_calls.jsonl` 给复核看「哪次调用用了哪个模型、耗时多少、请求/响应指纹是什么」。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

use crate::model::{AuditRecord, ModelCallRow};

/// `audit.csv` 的固定表头。
pub const AUDIT_HEADER: &str = "ts,stage,actor,object_type,object_id,result,detail";
/// UTF-8 BOM：只在文件新建时写一次。
const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// CSV 字段转义：含分隔符、引号或换行时加引号，内部引号翻倍。
fn csv_field(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') || value.contains('\r') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// 追加一条审计记录；文件不存在或为空时先写 BOM 与表头。
pub fn append_audit(path: &Path, rec: &AuditRecord) -> Result<()> {
    let is_new = match fs::metadata(path) {
        Ok(meta) => meta.len() == 0,
        Err(_) => true,
    };
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("打不开审计文件：{}", path.display()))?;

    if is_new {
        file.write_all(UTF8_BOM)
            .with_context(|| "写 BOM 失败".to_string())?;
        writeln!(file, "{AUDIT_HEADER}").with_context(|| "写审计表头失败".to_string())?;
    }

    let row = [
        csv_field(&rec.ts),
        csv_field(&rec.stage),
        csv_field(&rec.actor),
        csv_field(&rec.object_type),
        csv_field(&rec.object_id),
        csv_field(&rec.result),
        csv_field(&rec.detail),
    ]
    .join(",");
    writeln!(file, "{row}").with_context(|| "写审计行失败".to_string())?;
    Ok(())
}

/// 追加一行模型调用元数据（JSONL）；只写指纹与元数据，绝不写业务原文。
pub fn append_model_call(path: &Path, rec: &ModelCallRow) -> Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("打不开模型调用日志：{}", path.display()))?;
    let line = serde_json::to_string(rec).context("序列化模型调用元数据失败")?;
    writeln!(file, "{line}").with_context(|| "写模型调用行失败".to_string())?;
    Ok(())
}

/// 字符串的 sha256 十六进制串，用作请求/响应指纹。
pub fn sha256_hex(s: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(s.as_bytes());
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "medcom_audit_{}_{}_{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    fn record(result: &str, detail: &str) -> AuditRecord {
        AuditRecord {
            ts: "2026-01-01T00:00:00Z".to_string(),
            stage: "merge".to_string(),
            actor: "system".to_string(),
            object_type: "merge".to_string(),
            object_id: "M001".to_string(),
            result: result.to_string(),
            detail: detail.to_string(),
        }
    }

    fn call_row() -> ModelCallRow {
        ModelCallRow {
            ts: "2026-01-01T00:00:00Z".to_string(),
            purpose: "merge".to_string(),
            model: "test-model".to_string(),
            base_url_host: "example.com".to_string(),
            req_sha256: sha256_hex("req"),
            resp_sha256: sha256_hex("resp"),
            elapsed_ms: 12,
            chars_in: 100,
            chars_out: 50,
            verdict: "match".to_string(),
            rewritten_by_human: false,
        }
    }

    #[test]
    fn 追加两行后行数正确() {
        let path = temp_path("rows.csv");
        append_audit(&path, &record("ok", "第一条")).expect("第一次追加");
        append_audit(&path, &record("pending", "第二条")).expect("第二次追加");
        let bytes = fs::read(&path).expect("读回审计文件");
        let text = String::from_utf8(bytes).expect("UTF-8");
        assert_eq!(text.lines().count(), 3); // BOM+表头 + 两条记录
        assert!(text.contains("第一条"));
        assert!(text.contains("第二条"));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn bom只在新建时写一次() {
        let path = temp_path("bom.csv");
        append_audit(&path, &record("ok", "一")).expect("第一次追加");
        append_audit(&path, &record("ok", "二")).expect("第二次追加");
        let bytes = fs::read(&path).expect("读回审计文件");
        assert_eq!(&bytes[0..3], UTF8_BOM);
        let occurrences = bytes
            .windows(3)
            .filter(|window| *window == UTF8_BOM)
            .count();
        assert_eq!(occurrences, 1);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn 模型调用日志每行可解析为json() {
        let path = temp_path("calls.jsonl");
        append_model_call(&path, &call_row()).expect("第一次追加");
        append_model_call(&path, &call_row()).expect("第二次追加");
        let text = fs::read_to_string(&path).expect("读回模型调用日志");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        for line in lines {
            let value: serde_json::Value = serde_json::from_str(line).expect("每行都是合法 JSON");
            assert_eq!(value["verdict"], "match");
            assert!(value["req_sha256"].as_str().is_some());
            assert!(value["chars_in"].is_number());
        }
        let _ = fs::remove_file(&path);
    }
}
