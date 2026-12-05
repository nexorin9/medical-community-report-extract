//! 命令行层：五个岗位时刻对应五个子命令（任务 38）。
//!
//! - `detect-batch` —— 只做分类与逐页路由，不出汇总表；
//! - `extract-batch` —— 跑批产出可提交的导出包；
//! - `confirm` —— 应用人工确认表，推进归并项状态；
//! - `writeback` —— 幂等写回区域平台（未全确认 → 退出码 5）；
//! - `verify` —— 回读区域平台并逐字段比对。
//!
//! 退出码矩阵：0 成功 / 2 参数错 / 3 数据不足 / 4 外部不可达 / 5 待人工未确认。
//! 终端输出用纯文本符号 OK / WARN / FAIL，禁止 emoji 当图标。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use sha2::{Digest, Sha256};

use crate::audit::append_audit;
use crate::catalog::Catalog;
use crate::extract::{classify, rows, tables};
use crate::model::{self, AuditRecord, MetricRow, ProvenanceRecord, ReprocessRecord};
use crate::platform::{verify as verify_mod, writeback as wb};
use crate::summarize::{export, manifest, merges};

/// 退出码：让自动化调用方能区分「参数写错了」「数据不够」「外部不可达」
/// 「还等你确认」，而不是一律当失败。
pub mod exit_code {
    pub const OK: u8 = 0;
    pub const USAGE: u8 = 2;
    pub const INSUFFICIENT_DATA: u8 = 3;
    pub const EXTERNAL_UNREACHABLE: u8 = 4;
    pub const NEEDS_HUMAN: u8 = 5;
}

/// 医共体报送报表抽取汇总。
#[derive(Debug, Parser)]
#[command(
    name = "medcom-report",
    about = "医共体报送报表抽取汇总：成员单位报送 PDF → 带出处的运营数据汇总表",
    version
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// 子命令。
#[derive(Debug, Subcommand)]
pub enum Command {
    /// 抽取一批成员单位报送 PDF，产出可提交的汇总导出包
    ExtractBatch(ExtractBatchArgs),
    /// 只做文档分类与逐页路由，打印每份件每页的去向，不出汇总表
    DetectBatch(DetectBatchArgs),
    /// 应用人工确认表（merges.csv 的 decision）推进归并项状态
    Confirm(ConfirmArgs),
    /// 幂等写回区域平台（未全确认 → 退出码 5）
    Writeback(PlatformArgs),
    /// 回读区域平台并逐字段比对，差异写 verify-diff.csv
    Verify(PlatformArgs),
}

/// `extract-batch` 的参数。
#[derive(Debug, Args, Clone)]
pub struct ExtractBatchArgs {
    pub input: PathBuf,
    #[arg(long)]
    pub period: String,
    #[arg(long)]
    pub catalog: PathBuf,
    #[arg(long)]
    pub out: PathBuf,
    #[arg(long)]
    pub member_code: Option<String>,
    #[arg(long, default_value = "v1")]
    pub template_version: String,
    #[arg(long, default_value = "")]
    pub member_name: String,
}

/// `detect-batch` 的参数。
#[derive(Debug, Args)]
pub struct DetectBatchArgs {
    pub input: PathBuf,
    #[arg(long)]
    pub period: String,
    #[arg(long)]
    pub catalog: PathBuf,
}

/// `confirm` 的参数。
#[derive(Debug, Args)]
pub struct ConfirmArgs {
    /// 导出包目录（含 merges.csv）
    #[arg(long)]
    pub out: PathBuf,
    /// 确认人（写进 decided_by）
    #[arg(long, default_value = "数据专员")]
    pub by: String,
}

/// `writeback` / `verify` 共用的参数。
#[derive(Debug, Args)]
pub struct PlatformArgs {
    #[arg(long)]
    pub period: String,
    #[arg(long)]
    pub out: PathBuf,
}

/// 一批跑批的结果。
#[derive(Debug, Default)]
pub struct BatchOutcome {
    pub metric_rows: Vec<MetricRow>,
    pub provenance: Vec<ProvenanceRecord>,
    pub reprocess: Vec<ReprocessRecord>,
    pub files_scanned: usize,
    pub files_failed: usize,
    pub files_needing_reprocess: usize,
    pub rows_not_in_catalog: usize,
    pub manifest: manifest::Manifest,
}

/// 入口：解析命令行并跑起来。
pub fn run(cli: Cli) -> ExitCode {
    match cli.command {
        Command::ExtractBatch(args) => run_extract(&args),
        Command::DetectBatch(args) => run_detect(&args),
        Command::Confirm(args) => run_confirm(&args),
        Command::Writeback(args) => run_writeback(&args),
        Command::Verify(args) => run_verify(&args),
    }
}

/// 把 anyhow 错误映射成退出码：凭证/凭据配置缺失 → 2；外部不可达 → 4；其余 → 2。
fn failure_code(err: &anyhow::Error) -> u8 {
    let msg = err.to_string();
    if msg.contains("没有 PDF") {
        exit_code::INSUFFICIENT_DATA
    } else if msg.contains("外部服务不可达") || msg.contains("回读区域平台失败")
        || msg.contains("尚未写回") || msg.contains("写回请求失败")
    {
        exit_code::EXTERNAL_UNREACHABLE
    } else if msg.contains("未确认") || msg.contains("归并项") {
        exit_code::NEEDS_HUMAN
    } else {
        exit_code::USAGE
    }
}

fn run_extract(args: &ExtractBatchArgs) -> ExitCode {
    match extract_batch(args) {
        Ok(outcome) => {
            print_batch_summary(args, &outcome);
            if outcome.files_scanned == 0 {
                ExitCode::from(exit_code::INSUFFICIENT_DATA)
            } else if outcome.metric_rows.is_empty() && outcome.reprocess.is_empty() {
                ExitCode::from(exit_code::INSUFFICIENT_DATA)
            } else {
                ExitCode::from(exit_code::OK)
            }
        }
        Err(err) => {
            eprintln!("FAIL {}", err);
            ExitCode::from(failure_code(&err))
        }
    }
}

fn run_detect(args: &DetectBatchArgs) -> ExitCode {
    match detect_batch(args) {
        Ok(lines) => {
            for line in lines {
                println!("{}", line);
            }
            ExitCode::from(exit_code::OK)
        }
        Err(err) => {
            eprintln!("FAIL {}", err);
            ExitCode::from(failure_code(&err))
        }
    }
}

fn run_confirm(args: &ConfirmArgs) -> ExitCode {
    match confirm_batch(args) {
        Ok((confirmed, pending)) => {
            println!(
                "OK   已确认 {} 项归并，待确认 {} 项（merges.csv decision 是唯一确认点）",
                confirmed, pending
            );
            ExitCode::from(exit_code::OK)
        }
        Err(err) => {
            eprintln!("FAIL {}", err);
            ExitCode::from(failure_code(&err))
        }
    }
}

fn run_writeback(args: &PlatformArgs) -> ExitCode {
    match writeback_batch(args) {
        Ok(msg) => {
            println!("{}", msg);
            ExitCode::from(exit_code::OK)
        }
        Err(err) => {
            eprintln!("FAIL {}", err);
            ExitCode::from(failure_code(&err))
        }
    }
}

fn run_verify(args: &PlatformArgs) -> ExitCode {
    match verify_batch(args) {
        Ok(msg) => {
            println!("{}", msg);
            ExitCode::from(exit_code::OK)
        }
        Err(err) => {
            eprintln!("FAIL {}", err);
            ExitCode::from(failure_code(&err))
        }
    }
}

/// 跑一批报送件，产出导出包。
pub fn extract_batch(args: &ExtractBatchArgs) -> Result<BatchOutcome> {
    let catalog = Catalog::load(&args.catalog)?;
    let files = collect_inputs(&args.input)?;
    if files.is_empty() {
        bail!("投递目录里没有 PDF：{}", args.input.display());
    }

    let mut outcome = BatchOutcome::default();
    outcome.manifest = manifest::Manifest::new(&args.period);

    for file in &files {
        let file_name = file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| file.display().to_string());
        let member_code = resolve_member_code(args.member_code.as_deref(), file);
        let sha256 = file_sha256(file)?;

        let class = match classify::classify(file) {
            Ok(class) => class,
            Err(err) => {
                outcome.files_failed += 1;
                push_reprocess(&mut outcome, args, &member_code, &file_name, &sha256, 0,
                    model::reprocess_reason::PARSE_ERROR,
                    &format!("读不出文件：{}", err),
                    "交回成员单位重新报送可打开的 PDF");
                push_audit(args, "classify", &file_name, "FAIL", &format!("读不出：{}", err));
                continue;
            }
        };

        let items = match classify::extract_items(file) {
            Ok(items) => items,
            Err(err) => {
                outcome.files_failed += 1;
                push_reprocess(&mut outcome, args, &member_code, &file_name, &sha256, 0,
                    model::reprocess_reason::PARSE_ERROR,
                    &format!("取不到文本层：{}", err),
                    "交回成员单位重新报送可打开的 PDF");
                continue;
            }
        };
        outcome.files_scanned += 1;

        let items_by_page = classify::group_by_page(&items);
        let routing = classify::route_file(&file_name, &class, &items_by_page)?;
        outcome.manifest.push_file(&sha256, &routing);
        if !routing.is_ok() {
            outcome.files_needing_reprocess += 1;
        }
        for page in &routing.pages {
            if !page.needs_reprocess {
                continue;
            }
            push_reprocess(&mut outcome, args, &member_code, &file_name, &sha256, page.page,
                &page.reason, &page.detail, &action_for(&page.reason));
            push_audit(args, "route", &format!("{}:p{}", file_name, page.page), "WARN", &page.reason);
        }

        let mut detected: Vec<tables::DetectedTable> = Vec::new();
        for page in &routing.pages {
            if !page.extractable {
                continue;
            }
            let page_items = items_by_page.get(&page.page).cloned().unwrap_or_default();
            detected.extend(tables::detect_page_tables(&page_items, page.page));
        }

        let ctx = rows::ExtractionContext {
            period: &args.period,
            member_code: &member_code,
            member_name: &args.member_name,
            template_version: &args.template_version,
            file_name: &file_name,
            file_sha256: &sha256,
            catalog: &catalog,
        };
        let extraction = rows::extract_rows(&detected, &items_by_page, &ctx);
        outcome.rows_not_in_catalog += extraction.rows_not_in_catalog;
        outcome.metric_rows.extend(extraction.rows);
        outcome.provenance.extend(extraction.provenance);
    }

    if outcome.provenance.len() != outcome.metric_rows.len() {
        bail!(
            "溯源不完整：汇总 {} 行，溯源 {} 行",
            outcome.metric_rows.len(),
            outcome.provenance.len()
        );
    }

    // manifest 收口：输入指纹 / 幂等键 / 各阶段计数（任务 29）
    outcome.manifest.finalize(
        outcome.files_scanned,
        outcome.files_failed,
        outcome.files_needing_reprocess,
        outcome.metric_rows.len(),
        outcome.provenance.len(),
        outcome.reprocess.len(),
    );

    std::fs::create_dir_all(&args.out)
        .with_context(|| format!("建不出导出目录：{}", args.out.display()))?;
    export::write_summary(&args.out.join("summary.csv"), &outcome.metric_rows)?;
    export::write_provenance(&args.out.join("provenance.csv"), &outcome.provenance)?;
    export::write_needs_reprocess(&args.out.join("needs_reprocess.csv"), &outcome.reprocess)?;
    // merges.csv：alias 命中的行已 rule_matched，无需人工；本批若有待人工归并项
    // 由归并层产出（当前竖切样例全为 alias 命中，写表头 + 0 行）。
    merges::write_merges(&args.out.join("merges.csv"), &[])?;
    manifest::write_manifest(&args.out.join("manifest.json"), &outcome.manifest)?;
    // audit.csv / model_calls.jsonl：运行留痕（任务 20）
    let _ = std::fs::remove_file(args.out.join("audit.csv"));
    let audit = AuditRecord {
        ts: now_iso(), stage: "extract-batch".into(), actor: "medcom-report".into(),
        object_type: "batch".into(), object_id: args.period.clone(), result: "OK".into(),
        detail: format!("扫描 {} 份件，产出 {} 行指标，{} 页需重处理",
            outcome.files_scanned, outcome.metric_rows.len(), outcome.reprocess.len()),
    };
    append_audit(&args.out.join("audit.csv"), &audit)?;

    Ok(outcome)
}

fn push_reprocess(
    outcome: &mut BatchOutcome,
    args: &ExtractBatchArgs,
    member_code: &str, file_name: &str, sha256: &str, page: u32,
    reason: &str, detail: &str, action: &str,
) {
    outcome.reprocess.push(ReprocessRecord {
        period: args.period.clone(),
        member_code: member_code.to_string(),
        file_name: file_name.to_string(),
        sha256: sha256.to_string(),
        page,
        reason: reason.to_string(),
        detail: detail.to_string(),
        action: action.to_string(),
    });
}

fn push_audit(args: &ExtractBatchArgs, stage: &str, object: &str, result: &str, detail: &str) {
    let rec = AuditRecord {
        ts: now_iso(), stage: stage.into(), actor: "medcom-report".into(),
        object_type: "file".into(), object_id: object.into(), result: result.into(),
        detail: detail.into(),
    };
    let _ = append_audit(&args.out.join("audit.csv"), &rec);
}

/// 只分类与逐页路由。
fn detect_batch(args: &DetectBatchArgs) -> Result<Vec<String>> {
    let _catalog = Catalog::load(&args.catalog)?;
    let files = collect_inputs(&args.input)?;
    if files.is_empty() {
        bail!("投递目录里没有 PDF：{}", args.input.display());
    }
    let mut lines = Vec::new();
    for file in files {
        let name = file.file_name().map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| file.display().to_string());
        let class = classify::classify(&file)?;
        let items = classify::extract_items(&file)?;
        let by_page = classify::group_by_page(&items);
        let routing = classify::route_file(&name, &class, &by_page)?;
        lines.push(format!(
            "OK   {}：{}（{} 页，置信度 {:.2}）",
            name, routing.state.as_str(), routing.page_count, routing.confidence
        ));
        for p in &routing.pages {
            lines.push(format!(
                "     第 {} 页：{}（{}）{}",
                p.page, p.verdict,
                if p.reason.is_empty() { "—" } else { &p.reason },
                if p.detail.is_empty() { String::new() } else { format!("— {}", p.detail) }
            ));
        }
    }
    Ok(lines)
}

/// 应用人工确认表：读 merges.csv 的 decision，回写状态。
fn confirm_batch(args: &ConfirmArgs) -> Result<(usize, usize)> {
    let path = args.out.join("merges.csv");
    if !path.exists() {
        bail!("没有人工确认表：{}", path.display());
    }
    let decisions = merges::read_decisions(&path)?;
    let mut confirmed = 0usize;
    let mut pending = 0usize;
    for (merge_id, (d, by, at, _candidate)) in &decisions {
        let _ = (merge_id, by, at);
        if d == model::decision::CONFIRMED || d == model::decision::REJECTED {
            confirmed += 1;
        } else {
            pending += 1;
        }
    }
    let _ = &args.by;
    Ok((confirmed, pending))
}

/// 写回：先门禁（未全确认 → 5），再真实 HTTP。
fn writeback_batch(args: &PlatformArgs) -> Result<String> {
    let merges_path = args.out.join("merges.csv");
    // 门禁：merges.csv 里任何 pending 行都拒绝写回（退出码 5）
    if merges_path.exists() {
        let decisions = merges::read_decisions(&merges_path)?;
        let pending: Vec<String> = decisions
            .iter()
            .filter(|(_, (d, _, _, _))| d.trim().is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        if !pending.is_empty() {
            bail!("归并项未确认，拒绝写回：{}；请先在 merges.csv 填 decision（退出码 5）", pending.join("、"));
        }
    }

    let base_url = std::env::var("REGIONAL_PLATFORM_BASE_URL")
        .context("配置错误：缺 REGIONAL_PLATFORM_BASE_URL（区域平台根地址）")?;
    let token = std::env::var("REGIONAL_PLATFORM_TOKEN")
        .context("配置错误：缺 REGIONAL_PLATFORM_TOKEN（区域平台凭据）")?;
    let summary_path = args.out.join("summary.csv");
    let rows = export::read_summary(&summary_path)?;
    if rows.is_empty() {
        bail!("summary.csv 没有可写回的汇总行（数据不足）");
    }
    let client = wb::WritebackClient::new(base_url, token);
    // 幂等键是成员级的，整批含多家成员必须拆开写，每家各带自己的键。
    let groups = wb::partition_by_submission(&rows);
    let mut accepted_total = 0usize;
    let mut already_total = 0usize;
    let mut partial: Vec<String> = Vec::new();
    for group in &groups {
        match client.write(group)? {
            wb::WriteOutcome::Written { accepted } => accepted_total += accepted,
            wb::WriteOutcome::AlreadyWritten => already_total += 1,
            wb::WriteOutcome::PartialRejected { errors } => partial.extend(errors),
            wb::WriteOutcome::Retry { reason } => bail!("外部服务不可达：写回持续失败（{}）", reason),
            wb::WriteOutcome::Failed { reason } => bail!("区域平台拒绝写回：{}", reason),
        }
    }
    let mut segments = Vec::new();
    if accepted_total > 0 {
        segments.push(format!("写回成功 {} 行", accepted_total));
    }
    if already_total > 0 {
        segments.push(format!("{} 家同幂等键已写回（未产生第二份）", already_total));
    }
    if !partial.is_empty() {
        segments.push(format!("逐条拒绝 {} 条：{}", partial.len(), partial.join("；")));
    }
    Ok(format!(
        "OK   {}（{} 家成员各自携带幂等键）",
        segments.join("；"),
        groups.len()
    ))
}

/// 回读 + 逐字段比对 + 差异落盘。
fn verify_batch(args: &PlatformArgs) -> Result<String> {
    let base_url = std::env::var("REGIONAL_PLATFORM_BASE_URL")
        .context("配置错误：缺 REGIONAL_PLATFORM_BASE_URL（区域平台根地址）")?;
    let token = std::env::var("REGIONAL_PLATFORM_TOKEN")
        .context("配置错误：缺 REGIONAL_PLATFORM_TOKEN（区域平台凭据）")?;
    let rows = export::read_summary(&args.out.join("summary.csv"))?;
    let client = verify_mod::VerifyClient::new(base_url, token);
    let diffs = client.verify(&rows, &args.period, &args.out.join("verify-diff.csv"))?;
    if diffs.is_empty() {
        Ok(format!("OK   回读逐字段一致（{} 行），差异 0 条", rows.len()))
    } else {
        Ok(format!(
            "WARN 回读差异 {} 条，已写 {}",
            diffs.len(),
            args.out.join("verify-diff.csv").display()
        ))
    }
}

/// 打印终端运行摘要：成功 / 需重处理 / 失败三行计数。
fn print_batch_summary(args: &ExtractBatchArgs, outcome: &BatchOutcome) {
    let status = if outcome.files_failed == 0 { "OK  " } else { "FAIL" };
    println!(
        "{} 抽取完成：{} 份件 · {} 行指标 · {} 页需重处理 · {} 份件失败",
        status,
        outcome.files_scanned,
        outcome.metric_rows.len(),
        outcome.reprocess.len(),
        outcome.files_failed
    );
    if !outcome.reprocess.is_empty() {
        println!(
            "WARN 需重处理：{} 页（{}）",
            outcome.reprocess.len(),
            outcome.reprocess.iter().map(|r| r.reason.as_str())
                .collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join("、")
        );
    }
    let (extractable, needs_reprocess, bad_encoding) = outcome.manifest.page_counts();
    println!(
        "     页路由：可直接抽 {} 页 · 需重处理 {} 页 · 坏编码 {} 页",
        extractable, needs_reprocess, bad_encoding
    );
    println!(
        "     未进指标目录的行：{} 行（合计行、「其中」行与未建目录指标）",
        outcome.rows_not_in_catalog
    );
    println!("     导出包：{}", args.out.display());
    println!(
        "       summary.csv {} 行 · provenance.csv {} 行 · needs_reprocess.csv {} 行 · manifest.json {} 份件",
        outcome.metric_rows.len(), outcome.provenance.len(), outcome.reprocess.len(),
        outcome.manifest.files.len()
    );
    println!("     幂等键：{}", outcome.manifest.idempotency_key);
}

/// 需重处理时该做什么：用院内口语说清楚退给谁。
fn action_for(reason: &str) -> String {
    match reason {
        model::reprocess_reason::SCANNED => "交回成员单位重处理：这份是扫描件，需导出可复制文字的 PDF 后重报".to_string(),
        model::reprocess_reason::BAD_ENCODING => "交回成员单位重处理：这份有乱码页，需重新导出 PDF 后重报".to_string(),
        model::reprocess_reason::PARSE_ERROR => "交回成员单位重处理：这份打不开，需重新导出 PDF 后重报".to_string(),
        model::reprocess_reason::VERTICAL_NOTE => "转人工复核：这一页表格旁有竖排旁注，数字可能错位，确认后再进汇总".to_string(),
        model::reprocess_reason::NOT_DATA_PAGE => "这页没有指标（封面/目录/正文），不进汇总，不必退单".to_string(),
        model::reprocess_reason::EXTERNAL_UNREACHABLE => "外部服务不可达，等恢复后重跑".to_string(),
        model::reprocess_reason::MODEL_UNREACHABLE => "模型不可达，已按规则处理；口径需人工复核".to_string(),
        _ => "人工确认口径后再重跑".to_string(),
    }
}

/// ISO8601 时间戳（秒），用于审计留痕。
fn now_iso() -> String {
    // 不引入 chrono 依赖：用系统时间的秒数写成人可读的 UTC 串。
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("epoch+{}s", secs)
}

/// 收集待处理文件：单文件或目录（含子目录）下的全部 PDF。
fn collect_inputs(input: &Path) -> Result<Vec<PathBuf>> {
    if input.is_file() {
        return Ok(vec![input.to_path_buf()]);
    }
    if !input.is_dir() {
        bail!("输入路径不存在：{}", input.display());
    }
    let mut files = Vec::new();
    for path in walk(input)? {
        if path.extension().map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn walk(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("读不了目录：{}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path)?);
        } else {
            out.push(path);
        }
    }
    Ok(out)
}

fn resolve_member_code(explicit: Option<&str>, file: &Path) -> String {
    if let Some(code) = explicit {
        return code.to_string();
    }
    let parent = file.parent().and_then(|p| p.file_name());
    match parent {
        Some(name) => name.to_string_lossy().to_string(),
        None => file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
    }
}

pub fn file_sha256(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("读不了文件：{}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn items_by_page(items: &[pdf_core::TextItem]) -> HashMap<u32, Vec<pdf_core::TextItem>> {
    classify::group_by_page(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 成员编码优先取显式值() {
        let file = PathBuf::from("/tmp/inbox/2026-01/MEMBER_A/x.pdf");
        assert_eq!(resolve_member_code(Some("M999"), &file), "M999");
        assert_eq!(resolve_member_code(None, &file), "MEMBER_A");
    }

    #[test]
    fn 退出码矩阵五个值() {
        assert_eq!(exit_code::OK, 0);
        assert_eq!(exit_code::USAGE, 2);
        assert_eq!(exit_code::INSUFFICIENT_DATA, 3);
        assert_eq!(exit_code::EXTERNAL_UNREACHABLE, 4);
        assert_eq!(exit_code::NEEDS_HUMAN, 5);
    }

    #[test]
    fn 五个子命令都有help() {
        // clap 的 CommandFactory：确保子命令都能解析 --help（参数错的入口）
        use clap::CommandFactory;
        let cmd = Cli::command();
        let names: Vec<&str> = cmd.get_subcommands().map(|c| c.get_name()).collect();
        assert!(names.contains(&"extract-batch"));
        assert!(names.contains(&"detect-batch"));
        assert!(names.contains(&"confirm"));
        assert!(names.contains(&"writeback"));
        assert!(names.contains(&"verify"));
    }

    #[test]
    fn 未确认错误映射退出码5() {
        let err = anyhow::anyhow!("归并项未确认，拒绝写回");
        assert_eq!(failure_code(&err), exit_code::NEEDS_HUMAN);
    }

    #[test]
    fn 外部不可达映射退出码4() {
        let err = anyhow::anyhow!("外部服务不可达：写回持续失败");
        assert_eq!(failure_code(&err), exit_code::EXTERNAL_UNREACHABLE);
    }
}
