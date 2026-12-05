//! 区域指标目录：一份 CSV，说清「区域统一口径下有哪些指标、各叫什么、怎么算」。
//!
//! 目录在本产品里有两个身份：
//! - **抽取层白名单**：表里的行名只有能对上目录，才算一条指标行；
//!   「合计」「其中：门诊」这类行自然被挡在外面。
//! - **归并层目标集**：归并判定的候选永远来自目录，不允许凭空造指标。
//!
//! 竖切阶段（任务 1）只做「加载 + 别名精确命中」；完整的 schema 校验、
//! 别名索引与冲突处理在任务 13 补齐。

pub mod index;
pub mod loader;

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use serde::Deserialize;

pub use index::AliasIndex;
pub use loader::{load_checked, LoadReport};

/// 目录的一行。
#[derive(Debug, Clone, Deserialize)]
pub struct CatalogEntry {
    /// 指标主键，写进 `summary.csv` 与 `provenance.csv`。
    pub metric_id: String,
    /// 指标正式名称。
    pub name: String,
    /// 成员单位可能使用的写法，以 `|` 分隔。
    #[serde(default)]
    pub aliases: String,
    /// 计量单位。
    #[serde(default)]
    pub unit: String,
    /// 口径说明：这条数到底怎么算出来的。
    #[serde(default)]
    pub caliber: String,
    /// 适用模板版本。
    #[serde(default)]
    pub template_version: String,
}

impl CatalogEntry {
    /// 别名列表：正式名称本身也是别名。
    pub fn alias_list(&self) -> Vec<String> {
        let mut out = vec![self.name.clone()];
        for alias in self.aliases.split('|') {
            let alias = alias.trim();
            if !alias.is_empty() && !out.iter().any(|a| a == alias) {
                out.push(alias.to_string());
            }
        }
        out
    }
}

/// 指标目录。
#[derive(Debug, Clone)]
pub struct Catalog {
    entries: Vec<CatalogEntry>,
    /// 别名 → 目录行下标。别名与指标名都进索引。
    alias_index: HashMap<String, usize>,
}

impl Catalog {
    /// 从 CSV 加载指标目录（带 schema 校验：必填 / 唯一 / 口径告警）。
    pub fn load(path: &Path) -> Result<Self> {
        let (entries, _report) = loader::load_checked(path)?;
        let mut alias_index: HashMap<String, usize> = HashMap::new();
        for (idx, entry) in entries.iter().enumerate() {
            for alias in entry.alias_list() {
                alias_index.entry(alias).or_insert(idx);
            }
        }
        Ok(Self {
            entries,
            alias_index,
        })
    }

    /// 加载目录并带回校验报告（口径缺失 / 单位缺失条目）。
    pub fn load_with_report(path: &Path) -> Result<(Self, LoadReport)> {
        let (entries, report) = loader::load_checked(path)?;
        let mut alias_index: HashMap<String, usize> = HashMap::new();
        for (idx, entry) in entries.iter().enumerate() {
            for alias in entry.alias_list() {
                alias_index.entry(alias).or_insert(idx);
            }
        }
        Ok((
            Self {
                entries,
                alias_index,
            },
            report,
        ))
    }

    /// 目录条目数。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 目录是否为空。
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 全部条目。
    pub fn entries(&self) -> &[CatalogEntry] {
        &self.entries
    }

    /// 按别名精确命中指标目录。
    pub fn lookup(&self, label: &str) -> Option<&CatalogEntry> {
        self.lookup_with_alias(label).map(|(entry, _)| entry)
    }

    /// 按别名精确命中指标目录，并附命中依据（命中的是哪个别名、来自哪一行目录）。
    pub fn lookup_with_alias(&self, label: &str) -> Option<(&CatalogEntry, String)> {
        let label = label.trim();
        if label.is_empty() {
            return None;
        }
        self.alias_index
            .get(label)
            .map(|idx| (&self.entries[*idx], label.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog_from(rows: &str) -> Catalog {
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_reader(rows.as_bytes());
        let entries: Vec<CatalogEntry> = reader
            .deserialize()
            .map(|r| r.expect("row"))
            .collect();
        let mut alias_index = HashMap::new();
        for (idx, entry) in entries.iter().enumerate() {
            for alias in entry.alias_list() {
                alias_index.insert(alias, idx);
            }
        }
        Catalog {
            entries,
            alias_index,
        }
    }

    #[test]
    fn 名称与别名都能命中() {
        let cat = catalog_from(
            "metric_id,name,aliases,unit,caliber\n\
             M001,门诊诊疗人次,门急诊诊疗人次|门诊人次,人次,统计期内门诊接诊人次\n",
        );
        let (entry, hit) = cat.lookup_with_alias("门诊诊疗人次").expect("命中");
        assert_eq!(entry.metric_id, "M001");
        assert_eq!(hit, "门诊诊疗人次");
        assert!(cat.lookup("门急诊诊疗人次").is_some());
        assert!(cat.lookup("门诊人次").is_some());
    }

    #[test]
    fn 未建目录的行不命中() {
        let cat = catalog_from(
            "metric_id,name,aliases,unit,caliber\nM001,门诊诊疗人次,,人次,统计口径\n",
        );
        assert!(cat.lookup("合计").is_none());
        assert!(cat.lookup("其中：门诊手术台次").is_none());
        assert!(cat.lookup("").is_none());
    }
}
