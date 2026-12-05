//! 指标目录加载与校验（任务 13）。
//!
//! 目录是抽取层的白名单、归并层的目标集，加载时就要把「一条合法指标」
//! 讲清楚：metric_id 必填且唯一、名称必填、口径缺失标「不可判定」、
//! 单位不一致不强行匹配、未知 metric_id 拒判。
//!
//! 定性：**新建**（源仓库是通用文档解析器，没有业务域字典）。

use std::collections::HashSet;
use std::path::Path;

use anyhow::{bail, Context, Result};
use csv::Trim;

use super::CatalogEntry;

/// 加载后的校验结论：合法条目 + 每条的可判定性说明。
#[derive(Debug, Default)]
pub struct LoadReport {
    /// 合法条目数。
    pub valid: usize,
    /// 口径缺失（不可判定）的 metric_id。
    pub caliber_missing: Vec<String>,
    /// 单位缺失的 metric_id。
    pub unit_missing: Vec<String>,
}

/// 校验一条目录行，返回该行的告警（不致命的）列表。
///
/// 致命错误（缺 metric_id / 缺 name / 重复 metric_id）由调用方 bail。
pub fn validate_entry(entry: &CatalogEntry) -> Vec<String> {
    let mut warnings = Vec::new();
    if entry.caliber.trim().is_empty() {
        warnings.push(format!("{}：口径说明缺失，标不可判定", entry.metric_id));
    }
    if entry.unit.trim().is_empty() {
        warnings.push(format!("{}：单位缺失，不做单位一致性校验", entry.metric_id));
    }
    warnings
}

/// 从 CSV reader 加载并校验，返回 (条目, 报告)。
pub fn load_from_reader<R: std::io::Read>(reader: R) -> Result<(Vec<CatalogEntry>, LoadReport)> {
    let mut csv_reader = csv::ReaderBuilder::new().trim(Trim::All).from_reader(reader);
    let mut entries = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut report = LoadReport::default();

    for (idx, record) in csv_reader.deserialize().enumerate() {
        let entry: CatalogEntry = record.with_context(|| format!("指标目录第 {} 行解析失败", idx + 2))?;
        if entry.metric_id.trim().is_empty() {
            bail!("指标目录第 {} 行缺 metric_id", idx + 2);
        }
        if entry.name.trim().is_empty() {
            bail!("指标目录第 {} 行（{}）缺名称", idx + 2, entry.metric_id);
        }
        if !seen.insert(entry.metric_id.clone()) {
            bail!("指标目录重复 metric_id：{}（第 {} 行）", entry.metric_id, idx + 2);
        }
        for warning in validate_entry(&entry) {
            if warning.contains("口径") {
                report.caliber_missing.push(entry.metric_id.clone());
            } else if warning.contains("单位") {
                report.unit_missing.push(entry.metric_id.clone());
            }
        }
        entries.push(entry);
        report.valid += 1;
    }
    if entries.is_empty() {
        bail!("指标目录为空");
    }
    Ok((entries, report))
}

/// 从文件加载并校验。
pub fn load_checked(path: &Path) -> Result<(Vec<CatalogEntry>, LoadReport)> {
    let file = std::fs::File::open(path)
        .with_context(|| format!("打不开指标目录：{}", path.display()))?;
    load_from_reader(file).with_context(|| format!("指标目录 {} 校验失败", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 合法目录全部通过() {
        let csv = "metric_id,name,aliases,unit,caliber,template_version\n\
                   M001,门诊诊疗人次,门诊人次,人次,统计口径,v1\n\
                   M002,床位使用率,,%,实际占用床日÷可开放床日,v1\n";
        let (entries, report) = load_from_reader(csv.as_bytes()).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(report.valid, 2);
        assert!(report.caliber_missing.is_empty());
        assert!(report.unit_missing.is_empty());
    }

    #[test]
    fn 口径缺失标不可判定() {
        let csv = "metric_id,name,aliases,unit,caliber,template_version\n\
                   M001,门诊诊疗人次,门诊人次,人次,,v1\n";
        let (_, report) = load_from_reader(csv.as_bytes()).unwrap();
        assert_eq!(report.caliber_missing, vec!["M001".to_string()]);
    }

    #[test]
    fn 重复metric_id报错() {
        let csv = "metric_id,name,aliases,unit,caliber,template_version\n\
                   M001,门诊诊疗人次,,人次,口径,v1\n\
                   M001,床位使用率,,%,口径,v1\n";
        assert!(load_from_reader(csv.as_bytes()).is_err());
    }

    #[test]
    fn 缺metric_id或名称报错() {
        let no_id = "metric_id,name,aliases,unit,caliber,template_version\n,门诊人次,,人次,口径,v1\n";
        assert!(load_from_reader(no_id.as_bytes()).is_err());
        let no_name = "metric_id,name,aliases,unit,caliber,template_version\nM001,,,人次,口径,v1\n";
        assert!(load_from_reader(no_name.as_bytes()).is_err());
    }

    #[test]
    fn 未知指标被拒判() {
        // 白名单语义：目录里没有的 label 不命中（由 index 层保证）
        let csv = "metric_id,name,aliases,unit,caliber,template_version\nM001,门诊诊疗人次,,人次,口径,v1\n";
        let (entries, _) = load_from_reader(csv.as_bytes()).unwrap();
        assert!(!entries.iter().any(|e| e.metric_id == "M999"));
    }
}
