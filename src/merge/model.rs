//! 任务 21 —— 模型提议层（源证据：README「模型只做指标表头名的语义归并提议，
//! 不判定对错、不推进任何业务状态；候选永远来自目录」；
//! 定性：网关不可达时降级为空提议，由判定器标 `rule_only`，不 panic、不伪造指标）。
//!
//! 公开入口 [`propose`] 只给「有没有提议」；判定器额外用 [`propose_detailed`] 区分
//! 「明确 no_match」与「网关不可达」这两种不同的降级来源。

use std::collections::HashSet;

use crate::catalog::Catalog;
use crate::gateway::retry::GatewayError;
use crate::gateway::schema::{Candidate, MergeRequest};
use crate::gateway::ModelGateway;

/// 一条模型提议。
#[derive(Debug, Clone)]
pub struct MergeProposal {
    pub metric_id: String,
    pub confidence: f64,
    pub reason: String,
    pub evidence_spans: Vec<String>,
}

/// 完整提议结果：保留 verdict 以便区分「不可达」与「明确不匹配」。
#[derive(Debug, Clone)]
pub(crate) struct DetailedProposal {
    pub verdict: String,
    pub proposals: Vec<MergeProposal>,
}

/// 用目录条目组装网关请求（候选不凭空造）。
fn build_request(
    header: &str,
    unit: &str,
    siblings: &[String],
    template: &str,
    catalog: &Catalog,
) -> MergeRequest {
    MergeRequest {
        header_text: header.to_string(),
        unit: unit.to_string(),
        sibling_headers: siblings.to_vec(),
        template_version: template.to_string(),
        catalog_candidates: catalog
            .entries()
            .iter()
            .map(|entry| Candidate {
                metric_id: entry.metric_id.clone(),
                name: entry.name.clone(),
                unit: entry.unit.clone(),
                caliber: entry.caliber.clone(),
            })
            .collect(),
    }
}

/// 调网关并保留 verdict；模型返回的 metric_id 不在目录里时直接丢弃。
pub(crate) fn propose_detailed(
    gateway: &dyn ModelGateway,
    header: &str,
    unit: &str,
    siblings: &[String],
    template: &str,
    catalog: &Catalog,
) -> Result<DetailedProposal, GatewayError> {
    let request = build_request(header, unit, siblings, template, catalog);
    let response = gateway.merge(&request)?;
    let allowed: HashSet<&str> = catalog
        .entries()
        .iter()
        .map(|entry| entry.metric_id.as_str())
        .collect();

    let proposals = response
        .candidates
        .into_iter()
        .filter(|proposal| allowed.contains(proposal.metric_id.as_str()))
        .map(|proposal| MergeProposal {
            metric_id: proposal.metric_id,
            confidence: proposal.confidence,
            reason: proposal.reason,
            evidence_spans: proposal.evidence_spans,
        })
        .collect();

    Ok(DetailedProposal {
        verdict: response.verdict,
        proposals,
    })
}

/// 对一次表头给出最高置信度的提议；不可达时降级为 `Ok(None)`。
pub fn propose(
    gateway: &dyn ModelGateway,
    header: &str,
    unit: &str,
    siblings: &[String],
    template: &str,
    catalog: &Catalog,
) -> Result<Option<MergeProposal>, String> {
    match propose_detailed(gateway, header, unit, siblings, template, catalog) {
        Ok(detailed) => Ok(detailed
            .proposals
            .into_iter()
            .max_by(|a, b| a.confidence.total_cmp(&b.confidence))),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;
    use crate::gateway::NoopGateway;
    use std::path::Path;

    fn test_catalog() -> Catalog {
        // 走真实加载路径，保证别名索引与生产一致。
        let rows = "metric_id,name,aliases,unit,caliber\nM001,门诊诊疗人次,门诊人次,人次,统计期内门诊接诊人次\n";
        let path = std::env::temp_dir().join(format!(
            "medcom_model_catalog_{}_{}.csv",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::write(&path, rows).expect("写临时目录");
        let catalog = Catalog::load(Path::new(&path)).expect("加载目录");
        let _ = std::fs::remove_file(&path);
        catalog
    }

    #[test]
    fn 空网关返回空提议且不panic() {
        let catalog = test_catalog();
        let result = propose(
            &NoopGateway,
            "门诊人次",
            "人次",
            &[],
            "v1",
            &catalog,
        );
        assert!(matches!(result, Ok(None)));
    }
}
