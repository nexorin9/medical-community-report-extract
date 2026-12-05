//! 任务 20 —— 模型网关层（源证据：README「模型只做语义归并提议，不判定对错、不推进任何业务状态；
//! 凭据只从环境变量读」；定性：provider 中立，降级路径不得 panic、不得伪造候选）。
//!
//! 真实实现见 [`openai`]；[`NoopGateway`] 只用于外部服务不可达时的降级，返回空候选与
//! `no_match`，由上层标 `rule_only` 并交人工，绝不把猜测当成命中。

pub mod openai;
pub mod retry;
pub mod schema;

/// provider 中立的模型网关契约。
pub trait ModelGateway {
    /// 对一次表头归并请求给出结构化提议。
    fn merge(
        &self,
        req: &schema::MergeRequest,
    ) -> Result<schema::MergeResponse, retry::GatewayError>;
}

/// 不可达降级用的空网关：不联网、不 panic、不产候选。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopGateway;

impl ModelGateway for NoopGateway {
    fn merge(
        &self,
        _req: &schema::MergeRequest,
    ) -> Result<schema::MergeResponse, retry::GatewayError> {
        Ok(schema::MergeResponse {
            candidates: Vec::new(),
            verdict: crate::model::merge_verdict::NO_MATCH.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 空网关降级不panic且结论为不匹配() {
        let req = schema::MergeRequest {
            header_text: "门诊人次".to_string(),
            unit: "人次".to_string(),
            sibling_headers: vec![],
            template_version: "v1".to_string(),
            catalog_candidates: vec![],
        };
        let resp = NoopGateway
            .merge(&req)
            .expect("空网关必须返回结构而不是错误");
        assert_eq!(resp.verdict, crate::model::merge_verdict::NO_MATCH);
        assert!(resp.candidates.is_empty());
    }
}
