//! 指标目录别名精确索引（任务 13）。
//!
//! 命中即返回，并附「命中了哪个别名、来自哪一行目录」的依据 —— 归并结果
//! 不能只留结论不留依据，专员要在 merges.csv 上核对。
//!
//! 定性：**新建**。

use std::collections::HashMap;

use super::CatalogEntry;

/// 别名索引：别名 → (目录行下标, 命中的别名串)。
#[derive(Debug, Default)]
pub struct AliasIndex {
    inner: HashMap<String, (usize, String)>,
}

impl AliasIndex {
    /// 从目录条目建索引，正式名称与别名都进。
    pub fn build(entries: &[CatalogEntry]) -> Self {
        let mut inner = HashMap::new();
        for (idx, entry) in entries.iter().enumerate() {
            for alias in entry.alias_list() {
                // 同名冲突时保留先出现的（目录顺序即优先级），不静默覆盖为后出现的
                inner.entry(alias.clone()).or_insert((idx, alias));
            }
        }
        Self { inner }
    }

    /// 精确命中，返回 (目录行下标, 命中别名)。
    pub fn lookup(&self, label: &str) -> Option<(usize, String)> {
        let label = label.trim();
        if label.is_empty() {
            return None;
        }
        self.inner.get(label).cloned()
    }

    /// 索引条目数。
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str, aliases: &str) -> CatalogEntry {
        CatalogEntry {
            metric_id: id.to_string(),
            name: name.to_string(),
            aliases: aliases.to_string(),
            unit: "人次".to_string(),
            caliber: "口径".to_string(),
            template_version: "v1".to_string(),
        }
    }

    #[test]
    fn 名称与别名都命中并附依据() {
        let idx = AliasIndex::build(&[entry("M001", "门诊诊疗人次", "门急诊诊疗人次|门诊人次")]);
        assert_eq!(idx.lookup("门诊诊疗人次"), Some((0, "门诊诊疗人次".to_string())));
        assert_eq!(idx.lookup("门诊人次"), Some((0, "门诊人次".to_string())));
        assert!(idx.lookup("床位使用率").is_none());
    }

    #[test]
    fn 别名冲突保留先出现的() {
        let idx = AliasIndex::build(&[
            entry("M001", "门诊诊疗人次", "诊疗人次"),
            entry("M006", "急诊诊疗人次", "诊疗人次"),
        ]);
        let (row, _) = idx.lookup("诊疗人次").unwrap();
        assert_eq!(row, 0);
    }

    #[test]
    fn 空串不命中() {
        let idx = AliasIndex::build(&[entry("M001", "门诊诊疗人次", "")]);
        assert!(idx.lookup("").is_none());
        assert!(idx.lookup("   ").is_none());
    }
}
