//! 任务 21 —— 区域口径归并：三级判定器（源证据：README「别名精确 → 归一化 → 模型提议 → 人工」，
//! 「人工确认是闸门」；定性：严格不跳级，前一级没中才进下一级；不中就是不中，
//! 只标来源交人工，不写回、不猜数、不 panic）。
//!
//! 三级顺序：① 精确别名（`alias`） ② 归一化别名（`normalized`） ③ 模型语义提议（`model`）。
//! 网关不可达标 `rule_only`；三级都不中标 `unmatched`；两者都 `need_human=true`。

pub mod model;
pub mod modifiers;
pub mod normalize;

use std::collections::BTreeSet;

use crate::catalog::{Catalog, CatalogEntry};
use crate::gateway::ModelGateway;
use crate::model::{merge_source, merge_verdict};

/// 目录精确命中的置信度。
const CONFIDENCE_ALIAS: &str = "1.00";
/// 归一化命中的置信度（低于精确别名）。
const CONFIDENCE_NORMALIZED: &str = "0.90";
/// 归一化后出现歧义候选时的置信度。
const CONFIDENCE_NORMALIZED_AMBIGUOUS: &str = "0.50";

/// 一次归并的判定结论；写进 `merges.csv` 时每个字段都有出处。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeDecision {
    /// 命中的指标主键；未命中为空串。
    pub metric_id: String,
    /// 命中来源：`alias` / `normalized` / `model` / `rule_only` / `unmatched`。
    pub merge_source: String,
    /// 置信度固定两位小数串。
    pub confidence: String,
    /// 命中依据（哪一级、哪个别名、哪条口径；被拦下的候选也写进来）。
    pub evidence: String,
    /// `match` / `ambiguous` / `no_match`。
    pub verdict: String,
    /// 是否需要人工确认：只有目录精确命中为 false。
    pub need_human: bool,
}

impl MergeDecision {
    /// 构造一个命中结论。
    fn hit(
        metric_id: String,
        source: &str,
        confidence: String,
        evidence: String,
        verdict: &str,
        need_human: bool,
    ) -> Self {
        Self {
            metric_id,
            merge_source: source.to_string(),
            confidence,
            evidence,
            verdict: verdict.to_string(),
            need_human,
        }
    }

    /// 构造一个未命中结论（`rule_only` 或 `unmatched`）。
    fn miss(source: &str, evidence: String) -> Self {
        Self {
            metric_id: String::new(),
            merge_source: source.to_string(),
            confidence: String::new(),
            evidence,
            verdict: merge_verdict::NO_MATCH.to_string(),
            need_human: true,
        }
    }
}

/// 单位一致才允许命中；表头没给单位时视为未提供，不据此拦下候选。
fn unit_consistent(header_unit: &str, catalog_unit: &str) -> bool {
    if header_unit.trim().is_empty() || catalog_unit.trim().is_empty() {
        return true;
    }
    normalize::normalize(header_unit) == normalize::normalize(catalog_unit)
}

/// 命中证据：写清别名与口径，便于专员回查。
fn hit_evidence(level: &str, raw: &str, alias: &str, extra: &str, entry: &CatalogEntry) -> String {
    format!(
        "{level}:原串={raw};别名={alias};口径={};{extra}",
        entry.caliber
    )
}

/// 单位不一致的拦截证据。
fn unit_mismatch_note(alias: &str, header_unit: &str, entry: &CatalogEntry) -> String {
    format!(
        "别名[{alias}]因单位不一致被拦：表头单位={header_unit}，目录单位={}",
        entry.unit
    )
}

/// 三级归并判定。
pub fn resolve(
    raw_header: &str,
    unit: &str,
    siblings: &[String],
    template: &str,
    catalog: &Catalog,
    gateway: &dyn ModelGateway,
) -> MergeDecision {
    let stripped = modifiers::strip_modifier(raw_header);
    let mut rejected: Vec<String> = Vec::new();

    // ① 精确别名：修饰词剥离后直接对目录别名做精确匹配。
    if let Some((entry, alias)) = catalog.lookup_with_alias(&stripped.stripped) {
        if unit_consistent(unit, &entry.unit) {
            return MergeDecision::hit(
                entry.metric_id.clone(),
                merge_source::ALIAS,
                CONFIDENCE_ALIAS.to_string(),
                hit_evidence("alias", stripped.raw.as_str(), &alias, "", entry),
                merge_verdict::MATCH,
                false,
            );
        }
        rejected.push(unit_mismatch_note(&alias, unit, entry));
    }

    // ② 归一化匹配：全半角/空白/书名号/括号纯单位后缀对齐后再比别名。
    let normalized_header = normalize::normalize(&stripped.stripped);
    let mut normalized_hits: Vec<(&CatalogEntry, String)> = Vec::new();
    for entry in catalog.entries() {
        for alias in entry.alias_list() {
            if normalize::normalize(&alias) == normalized_header {
                normalized_hits.push((entry, alias));
                break;
            }
        }
    }

    let mut usable: Vec<(&CatalogEntry, String)> = Vec::new();
    for (entry, alias) in normalized_hits {
        if unit_consistent(unit, &entry.unit) {
            usable.push((entry, alias));
        } else {
            rejected.push(unit_mismatch_note(&alias, unit, entry));
        }
    }

    if !usable.is_empty() {
        let ids: BTreeSet<&str> = usable.iter().map(|(entry, _)| entry.metric_id.as_str()).collect();
        let (entry, alias) = usable.first().expect("usable 非空");
        let alias = alias.as_str();
        let extra = format!("归一化串={normalized_header}");
        if ids.len() > 1 {
            let others = ids
                .iter()
                .filter(|id| **id != entry.metric_id)
                .copied()
                .collect::<Vec<_>>()
                .join("、");
            return MergeDecision::hit(
                entry.metric_id.clone(),
                merge_source::NORMALIZED,
                CONFIDENCE_NORMALIZED_AMBIGUOUS.to_string(),
                format!(
                    "{}(歧义候选={others})",
                    hit_evidence("normalized", stripped.raw.as_str(), &alias, &extra, entry)
                ),
                merge_verdict::AMBIGUOUS,
                true,
            );
        }
        return MergeDecision::hit(
            entry.metric_id.clone(),
            merge_source::NORMALIZED,
            CONFIDENCE_NORMALIZED.to_string(),
            hit_evidence("normalized", stripped.raw.as_str(), &alias, &extra, entry),
            merge_verdict::MATCH,
            false,
        );
    }

    // ③ 模型语义提议：只有前两级都没中才调用，模型不可达单独标 rule_only。
    let detailed = match model::propose_detailed(gateway, raw_header, unit, siblings, template, catalog)
    {
        Ok(detailed) => detailed,
        Err(err) => {
            rejected.push(format!("模型不可达：{err}"));
            return MergeDecision::miss(
                merge_source::RULE_ONLY,
                format!("规则未命中（归一化串={normalized_header}）；{}", rejected.join("；")),
            );
        }
    };

    let entries_by_id: std::collections::HashMap<&str, &CatalogEntry> = catalog
        .entries()
        .iter()
        .map(|entry| (entry.metric_id.as_str(), entry))
        .collect();

    let mut proposals: Vec<model::MergeProposal> = detailed
        .proposals
        .into_iter()
        .filter(|proposal| {
            match entries_by_id.get(proposal.metric_id.as_str()) {
                Some(entry) if unit_consistent(unit, &entry.unit) => true,
                Some(entry) => {
                    rejected.push(unit_mismatch_note(&proposal.metric_id, unit, entry));
                    false
                }
                None => false,
            }
        })
        .collect();
    proposals.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));

    if proposals.is_empty() {
        rejected.push(format!("模型结论={}", detailed.verdict));
        return MergeDecision::miss(
            merge_source::UNMATCHED,
            format!("规则与模型都未命中（归一化串={normalized_header}）；{}", rejected.join("；")),
        );
    }

    let top = &proposals[0];
    let tied = proposals
        .iter()
        .filter(|p| p.confidence.total_cmp(&top.confidence) == std::cmp::Ordering::Equal)
        .count();
    let ambiguous = detailed.verdict == merge_verdict::AMBIGUOUS || tied > 1;
    let caliber = entries_by_id
        .get(top.metric_id.as_str())
        .map(|entry| entry.caliber.as_str())
        .unwrap_or("");
    let evidence = format!(
        "model:原串={raw_header};metric_id={};confidence={:.2};reason={};证据={};口径={};模型结论={}",
        top.metric_id,
        top.confidence,
        top.reason,
        top.evidence_spans.join("、"),
        caliber,
        detailed.verdict
    );
    if ambiguous {
        return MergeDecision::hit(
            top.metric_id.clone(),
            merge_source::MODEL,
            format!("{:.2}", top.confidence),
            format!("{evidence}(并列候选={tied})"),
            merge_verdict::AMBIGUOUS,
            true,
        );
    }
    // 模型提议未经人工确认不得进可提交口径。
    MergeDecision::hit(
        top.metric_id.clone(),
        merge_source::MODEL,
        format!("{:.2}", top.confidence),
        evidence,
        merge_verdict::MATCH,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::retry::GatewayError;
    use crate::gateway::schema::{MergeResponse, Proposal};
    use crate::gateway::NoopGateway;
    use std::path::Path;

    fn test_catalog() -> Catalog {
        let rows = "metric_id,name,aliases,unit,caliber\n\
                    M001,门诊诊疗人次,门诊人次|门急诊诊疗人次,人次,统计期内门诊接诊人次\n\
                    M002,住院收入,住院收入（元）,元,统计期内住院收入\n";
        let path = std::env::temp_dir().join(format!(
            "medcom_merge_catalog_{}_{}.csv",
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

    struct StubGateway {
        response: MergeResponse,
    }

    impl ModelGateway for StubGateway {
        fn merge(
            &self,
            _req: &crate::gateway::schema::MergeRequest,
        ) -> Result<MergeResponse, GatewayError> {
            Ok(self.response.clone())
        }
    }

    struct FailingGateway;

    impl ModelGateway for FailingGateway {
        fn merge(
            &self,
            _req: &crate::gateway::schema::MergeRequest,
        ) -> Result<MergeResponse, GatewayError> {
            Err(GatewayError::Unreachable("连接失败".to_string()))
        }
    }

    fn proposal(id: &str, confidence: f64) -> Proposal {
        Proposal {
            metric_id: id.to_string(),
            confidence,
            reason: "表头语义相近".to_string(),
            evidence_spans: vec!["门诊".to_string()],
        }
    }

    #[test]
    fn 精确别名命中不需人工() {
        let d = resolve(
            "门诊人次",
            "人次",
            &[],
            "v1",
            &test_catalog(),
            &NoopGateway,
        );
        assert_eq!(d.metric_id, "M001");
        assert_eq!(d.merge_source, merge_source::ALIAS);
        assert_eq!(d.verdict, merge_verdict::MATCH);
        assert!(!d.need_human);
        assert!(d.evidence.contains("统计期内门诊接诊人次"));
    }

    #[test]
    fn 归一化命中剥离括号单位后缀() {
        let d = resolve(
            "门诊人次（人次）",
            "人次",
            &[],
            "v1",
            &test_catalog(),
            &NoopGateway,
        );
        assert_eq!(d.merge_source, merge_source::NORMALIZED);
        assert_eq!(d.metric_id, "M001");
        assert!(d.evidence.contains("归一化串=门诊人次"));
    }

    #[test]
    fn 模型提议命中但需人工确认() {
        let gateway = StubGateway {
            response: MergeResponse {
                candidates: vec![proposal("M001", 0.91)],
                verdict: merge_verdict::MATCH.to_string(),
            },
        };
        let d = resolve(
            "门诊接诊人数",
            "人次",
            &[],
            "v1",
            &test_catalog(),
            &gateway,
        );
        assert_eq!(d.merge_source, merge_source::MODEL);
        assert_eq!(d.verdict, merge_verdict::MATCH);
        assert_eq!(d.confidence, "0.91");
        assert!(d.need_human);
    }

    #[test]
    fn 三级都不中待人工且不写回() {
        let d = resolve("未知指标", "人次", &[], "v1", &test_catalog(), &NoopGateway);
        assert_eq!(d.metric_id, "");
        assert_eq!(d.merge_source, merge_source::UNMATCHED);
        assert_eq!(d.verdict, merge_verdict::NO_MATCH);
        assert!(d.need_human);
    }

    #[test]
    fn 同名不同单位被拦截() {
        let d = resolve("门诊人次", "例", &[], "v1", &test_catalog(), &NoopGateway);
        assert_eq!(d.merge_source, merge_source::UNMATCHED);
        assert!(d.evidence.contains("单位不一致"));
        assert!(d.evidence.contains("目录单位=人次"));
    }

    #[test]
    fn 两个候选同分判歧义() {
        let gateway = StubGateway {
            response: MergeResponse {
                candidates: vec![proposal("M001", 0.80), proposal("M002", 0.80)],
                verdict: merge_verdict::AMBIGUOUS.to_string(),
            },
        };
        let d = resolve("含糊表头", "", &[], "v1", &test_catalog(), &gateway);
        assert_eq!(d.verdict, merge_verdict::AMBIGUOUS);
        assert_eq!(d.merge_source, merge_source::MODEL);
        assert!(d.need_human);
    }

    #[test]
    fn 模型明确不匹配归为未命中() {
        let gateway = StubGateway {
            response: MergeResponse {
                candidates: vec![],
                verdict: merge_verdict::NO_MATCH.to_string(),
            },
        };
        let d = resolve("完全无关", "人次", &[], "v1", &test_catalog(), &gateway);
        assert_eq!(d.merge_source, merge_source::UNMATCHED);
        assert_eq!(d.verdict, merge_verdict::NO_MATCH);
        assert!(d.need_human);
    }

    #[test]
    fn 模型不可达标规则模式() {
        let d = resolve("未建目录指标", "人次", &[], "v1", &test_catalog(), &FailingGateway);
        assert_eq!(d.merge_source, merge_source::RULE_ONLY);
        assert_eq!(d.verdict, merge_verdict::NO_MATCH);
        assert!(d.need_human);
        assert!(d.evidence.contains("模型不可达"));
    }
}
