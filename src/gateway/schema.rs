//! 任务 20 —— 模型网关的结构化输入输出（源证据：README「模型只做指标表头名的语义归并提议，
//! 不判定对错、不推进任何业务状态」；定性：模型输出必须先过严格结构校验才允许进入归并层）。
//!
//! 用 JSON 而不是自由文本做契约：`verdict` 是固定枚举，候选的 `metric_id` 必须落在
//! 请求给出的目录候选里（由上层判定器核对），缺字段一律判结构化校验失败。

use serde::{Deserialize, Serialize};

use crate::gateway::retry::GatewayError;
use crate::model::merge_verdict;

/// 发给模型的一次归并请求。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeRequest {
    /// 待归并的原始表头。
    pub header_text: String,
    /// 该表头对应的计量单位。
    pub unit: String,
    /// 同一张表的相邻表头，提供上下文。
    pub sibling_headers: Vec<String>,
    /// 模板版本。
    pub template_version: String,
    /// 允许模型挑选的目录候选（不凭空造指标）。
    pub catalog_candidates: Vec<Candidate>,
}

/// 目录候选的精简视图（不把整条口径原文以外的东西发给模型）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub metric_id: String,
    pub name: String,
    pub unit: String,
    pub caliber: String,
}

/// 模型返回的结构化结论。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeResponse {
    /// 提议列表；`no_match` 时允许为空。
    pub candidates: Vec<Proposal>,
    /// 结论：match / ambiguous / no_match。
    pub verdict: String,
}

/// 单个目录候选提议。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proposal {
    pub metric_id: String,
    pub confidence: f64,
    pub reason: String,
    /// 证据片段；缺失按空数组处理，但其余三字段是必需字段。
    #[serde(default)]
    pub evidence_spans: Vec<String>,
}

/// 严格校验模型响应：必须是 JSON、必须有 candidates 数组与合法 verdict、
/// 每个 proposal 必须有 metric_id / confidence / reason。
pub fn validate_response(text: &str) -> Result<MergeResponse, GatewayError> {
    let response: MergeResponse = serde_json::from_str(text)
        .map_err(|err| GatewayError::Schema(format!("模型响应不是合法的结构化 JSON：{err}")))?;

    if !matches!(
        response.verdict.as_str(),
        merge_verdict::MATCH | merge_verdict::AMBIGUOUS | merge_verdict::NO_MATCH
    ) {
        return Err(GatewayError::Schema(format!(
            "verdict 非法：{}（只允许 match/ambiguous/no_match）",
            response.verdict
        )));
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 合法响应通过校验() {
        let text = r#"{"candidates":[{"metric_id":"M001","confidence":0.92,"reason":"别名语义一致","evidence_spans":["门诊人次"]}],"verdict":"match"}"#;
        let resp = validate_response(text).expect("合法响应应通过");
        assert_eq!(resp.verdict, merge_verdict::MATCH);
        assert_eq!(resp.candidates.len(), 1);
        assert_eq!(resp.candidates[0].metric_id, "M001");
    }

    #[test]
    fn 非json响应校验失败() {
        let err = validate_response("这不是 JSON").expect_err("非 JSON 必须失败");
        assert!(matches!(err, GatewayError::Schema(_)));
    }

    #[test]
    fn 缺字段响应校验失败() {
        let no_verdict = r#"{"candidates":[]}"#;
        assert!(matches!(
            validate_response(no_verdict),
            Err(GatewayError::Schema(_))
        ));
        let no_reason = r#"{"candidates":[{"metric_id":"M001","confidence":0.9}],"verdict":"match"}"#;
        assert!(matches!(
            validate_response(no_reason),
            Err(GatewayError::Schema(_))
        ));
    }

    #[test]
    fn 非法verdict校验失败() {
        let text = r#"{"candidates":[],"verdict":"maybe"}"#;
        let err = validate_response(text).expect_err("枚举外的 verdict 必须失败");
        assert!(matches!(err, GatewayError::Schema(_)));
    }
}
