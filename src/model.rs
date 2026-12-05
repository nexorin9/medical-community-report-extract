//! 导出包的三张表所对应的行结构。
//!
//! 三张表各自独立成结构而不是一个大结构体，是为了让「汇总表」与「溯源表」
//! 各自有明确的不变量：汇总行必须能按 `record_id` 找回唯一一条溯源行。

use serde::Serialize;

/// 一条指标行（`summary.csv` 的一行）。
///
/// `value` 一律以字符串承载：报表里的数可能带千分位、全角或破折号，
/// 浮点往返会丢精度，也会把「没报」和「报了 0」混成同一个数。
#[derive(Debug, Clone)]
pub struct MetricRow {
    pub period: String,
    pub member_code: String,
    pub member_name: String,
    pub template_version: String,
    pub metric_id: String,
    pub metric_name: String,
    pub value: String,
    pub unit: String,
    pub source_file: String,
    pub source_page: u32,
    pub source_table_index: usize,
    pub source_row: usize,
    pub source_col: usize,
    pub merge_source: String,
    pub merge_confidence: String,
    pub confirmed: String,
}

/// 一条溯源记录（`provenance.csv` 的一行）。
///
/// `page_pt_bbox` 用 `x1;y1;x2;y2` 四个数值的固定串，坐标系为 PDF 用户空间
/// （左下原点，单位 pt），与抽取内核报告的条目坐标同帧 —— 专员拿这个矩形
/// 回到原 PDF 上就能框住那个数。
#[derive(Debug, Clone)]
pub struct ProvenanceRecord {
    pub record_id: String,
    pub period: String,
    pub member_code: String,
    pub template_version: String,
    pub metric_id: String,
    pub file_name: String,
    pub file_sha256: String,
    pub page: u32,
    pub table_index: usize,
    pub row: usize,
    pub col: usize,
    pub page_pt_bbox: String,
    pub snippet: String,
    pub extract_path: String,
    pub confidence: String,
    /// 跨页续表的末页（page_end）；非续表为空。
    pub page_end: Option<u32>,
}

/// 一条「需重处理」记录（`needs_reprocess.csv` 的一行）。
///
/// `reason` 取固定枚举；`action` 写院内口语，告诉专员该退给谁、该做什么。
#[derive(Debug, Clone)]
pub struct ReprocessRecord {
    pub period: String,
    pub member_code: String,
    pub file_name: String,
    pub sha256: String,
    pub page: u32,
    pub reason: String,
    pub detail: String,
    pub action: String,
}

/// 需重处理的原因枚举（固定值，不新增临时原因）。
pub mod reprocess_reason {
    /// 扫描件 / 图片型 PDF，文本层缺失。
    pub const SCANNED: &str = "scanned";
    /// 文本层解码损坏（乱码页），指标值一律留空不猜数。
    pub const BAD_ENCODING: &str = "bad_encoding";
    /// 文件打不开或结构异常。
    pub const PARSE_ERROR: &str = "parse_error";
    /// 外部服务不可达。
    pub const EXTERNAL_UNREACHABLE: &str = "external_unreachable";
    /// 模型服务不可达（已降级为规则模式仍需人工看的项）。
    pub const MODEL_UNREACHABLE: &str = "model_unreachable";
    /// 表格区外有竖排/旋转旁注，本页数字可能错位，退回复核。
    pub const VERTICAL_NOTE: &str = "vertical_note";
    /// 页面本身不是数据表页（封面 / 目录 / 正文段落 / 空白页），不进汇总，
    /// 但**不**退单 —— 这一页本来就没有指标。
    pub const NOT_DATA_PAGE: &str = "not_data_page";
}

/// 页路由层的三个判定结论（与 `tests/gold/l1_route/` 的标注口径逐字一致）。
pub mod route_verdict {
    /// 可以直接进指标抽取。
    pub const EXTRACTABLE: &str = "直接抽";
    /// 不进汇总：要么读不出，要么这页本来就没有指标。
    pub const NEEDS_REPROCESS: &str = "需重处理";
    /// 文本层解码损坏，指标值一律留空不猜数。
    pub const BAD_ENCODING: &str = "坏编码";
}

/// 归并来源枚举：这一行的指标名是怎么对上的。
pub mod merge_source {
    /// 指标目录别名精确命中。
    pub const ALIAS: &str = "alias";
    /// 归一化匹配（全半角 / 空白 / 括号单位后缀剥离）。
    pub const NORMALIZED: &str = "normalized";
    /// 模型语义提议（未确认，不进可提交口径）。
    pub const MODEL: &str = "model";
    /// 模型不可达，只用规则模式。
    pub const RULE_ONLY: &str = "rule_only";
    /// 三级都不中，待人工建目录。
    pub const UNMATCHED: &str = "unmatched";
}

/// 抽取降级原因枚举（固定值，不新增临时原因）。
pub mod fallback_reason {
    /// 该页没检出表格。
    pub const NO_TABLE: &str = "no_table";
    /// 认不出数据列。
    pub const NO_DATA_COLUMN: &str = "no_data_column";
    /// 页读不出来。
    pub const UNREADABLE_PAGE: &str = "unreadable_page";
    /// 文本层解码损坏。
    pub const BAD_ENCODING: &str = "bad_encoding";
    /// -member_code 缺或歧义。
    pub const AMBIGUOUS_MEMBER: &str = "ambiguous_member";
}

/// 取数来源类型：某行取数取自哪条路。
pub mod source_kind {
    pub const DIR_DROP: &str = "dir_drop";
    pub const DB_VIEW: &str = "db_view";
    pub const PLATFORM_API: &str = "platform_api";
}

/// 模型归并的结构化结论。
pub mod merge_verdict {
    pub const MATCH: &str = "match";
    pub const AMBIGUOUS: &str = "ambiguous";
    pub const NO_MATCH: &str = "no_match";
}

/// 归并项的人工决定。
pub mod decision {
    /// 尚未确认（`merges.csv` 的 decision 列初始为空串）。
    pub const PENDING: &str = "";
    pub const CONFIRMED: &str = "confirmed";
    pub const REJECTED: &str = "rejected";
}

/// `merges.csv` 的一行：人工确认表，decision 列是唯一确认点。
#[derive(Debug, Clone)]
pub struct MergeRow {
    pub merge_id: String,
    pub period: String,
    pub member_code: String,
    pub template_version: String,
    /// 原始表头（不改写，供专员核对）。
    pub raw_header: String,
    pub unit: String,
    /// 兄弟表头（同一张表的相邻表头，JSON 数组串）。
    pub sibling_headers: String,
    pub candidate_metric_id: String,
    pub confidence: String,
    /// 命中依据（哪一级、哪个别名、哪条口径）。
    pub evidence: String,
    pub merge_source: String,
    pub decision: String,
    pub decided_by: String,
    pub decided_at: String,
}

/// `audit.csv` 的一行：审计留痕。
#[derive(Debug, Clone)]
pub struct AuditRecord {
    pub ts: String,
    pub stage: String,
    pub actor: String,
    pub object_type: String,
    pub object_id: String,
    pub result: String,
    pub detail: String,
}

/// `model_calls.jsonl` 的一行：模型调用元数据（不含业务原文）。
#[derive(Debug, Clone, Serialize)]
pub struct ModelCallRow {
    pub ts: String,
    pub purpose: String,
    pub model: String,
    pub base_url_host: String,
    pub req_sha256: String,
    pub resp_sha256: String,
    pub elapsed_ms: u64,
    pub chars_in: usize,
    pub chars_out: usize,
    pub verdict: String,
    pub rewritten_by_human: bool,
}

/// 取数统一内部结构（`ingest` 三路适配器的共同输出）。
///
/// 只到机构级报送件，不含任何患者可识别明细。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmissionRecord {
    pub member_code: String,
    pub member_name: String,
    pub period: String,
    pub template_version: String,
    pub file_name: String,
    pub sha256: String,
    pub source_kind: String,
    pub submitted_at: String,
    /// 本地落盘路径（附件下载或投递目录里的真实路径）。
    pub local_path: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 固定枚举值稳定() {
        assert_eq!(merge_source::ALIAS, "alias");
        assert_eq!(merge_source::NORMALIZED, "normalized");
        assert_eq!(merge_source::MODEL, "model");
        assert_eq!(merge_source::RULE_ONLY, "rule_only");
        assert_eq!(fallback_reason::NO_TABLE, "no_table");
        assert_eq!(source_kind::DIR_DROP, "dir_drop");
        assert_eq!(decision::PENDING, "");
    }
}
