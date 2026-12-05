//! 文档分类与逐页路由。
//!
//! 这一段直接复用抽取内核的主路径第一段：内核用同一套判定决定「这份 PDF
//! 是文本型还是扫描型」「哪几页的文本层不可信」，本产品把它改造成送审闸门 ——
//! 读不出的页不进汇总数字，只进「需重处理」清单。
//!
//! 源产品对照（spec.md → `## 开源对照`）：
//! - `pdf_core::process_pdf` —— 文档类型判定（`TextBased` / `Scanned` /
//!   `ImageBased` / `Mixed` + confidence）与逐页 OCR 原因（`pages_needing_ocr`、
//!   `ocr_reasons_by_page`），本产品**原样复用**，只把结论改写成路由去向；
//! - 坏编码判据复用 `pdf_core` 文本质量检测（`text_quality.rs`）对外表现出的
//!   `suspected_garbled_text` 原因，本产品另加逐页替换字符计数交叉印证。

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use pdf_core::process_pdf;
use serde::{Deserialize, Serialize};

use crate::extract::quality::{self, PageDisposition};
use crate::model::route_verdict;

/// 一份文件的分类结论。
#[derive(Debug, Clone, Serialize)]
pub struct DocumentClass {
    /// 文档类型：`TextBased` / `Scanned` / `ImageBased` / `Mixed`。
    pub pdf_type: String,
    pub page_count: u32,
    /// 判定置信度（0.0–1.0）。
    pub confidence: f32,
    /// 是否检测到编码问题。
    pub has_encoding_issues: bool,
    /// 需要 OCR 的页（1 起）。
    pub pages_needing_ocr: Vec<u32>,
    /// 每页的 OCR 原因。
    pub ocr_reasons: Vec<(u32, String)>,
}

impl DocumentClass {
    /// 某一页的 OCR 原因（内核给出的机器可读原因串）。
    pub fn ocr_reason_for(&self, page: u32) -> Option<String> {
        self.ocr_reasons
            .iter()
            .find(|(p, _)| *p == page)
            .map(|(_, reason)| reason.clone())
    }
}

/// 判定一份报送件的类型与逐页路由结论。
pub fn classify(path: &Path) -> Result<DocumentClass> {
    let result =
        process_pdf(path).map_err(|e| anyhow::anyhow!("读不出 PDF：{}：{}", path.display(), e))?;
    let ocr_reasons = result
        .ocr_reasons_by_page
        .iter()
        .map(|r| (r.page, r.reasons.join(";")))
        .collect();
    Ok(DocumentClass {
        pdf_type: format!("{:?}", result.pdf_type),
        page_count: result.page_count,
        confidence: result.confidence,
        has_encoding_issues: result.has_encoding_issues,
        pages_needing_ocr: result.pages_needing_ocr.clone(),
        ocr_reasons,
    })
}

/// 取出文件内的位置感知条目（带坐标与旋转角）。
///
/// 竖切阶段只用到坐标与文本；旋转角、字体等字段留给后续任务。
pub fn extract_items(path: &Path) -> Result<Vec<pdf_core::TextItem>> {
    let items = pdf_core::extract_text_with_positions_pages(path, None)
        .map_err(|e| anyhow::anyhow!("取不到文本层：{}：{}", path.display(), e))?;
    Ok(items)
}

/// 按页分组条目。
pub fn group_by_page(items: &[pdf_core::TextItem]) -> HashMap<u32, Vec<pdf_core::TextItem>> {
    let mut map: HashMap<u32, Vec<pdf_core::TextItem>> = HashMap::new();
    for item in items {
        map.entry(item.page).or_default().push(item.clone());
    }
    map
}

/// 文件级状态：`pending → routed → ok | needs_reprocess`。
///
/// 文件级状态只回答一件事：**这份件能不能直接交**。一页坏编码或扫描，
/// 整份件就退单；一页封面或目录，不影响整份件（那页本来就没有指标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileState {
    /// 还没路由。
    Pending,
    /// 已逐页路由，等着定最终状态。
    Routed,
    /// 整份件可交。
    Ok,
    /// 整份件有页读不出，退回重处理。
    NeedsReprocess,
}

impl FileState {
    /// 状态名（写进 manifest 与留痕）。
    pub fn as_str(&self) -> &'static str {
        match self {
            FileState::Pending => "pending",
            FileState::Routed => "routed",
            FileState::Ok => "ok",
            FileState::NeedsReprocess => "needs_reprocess",
        }
    }
}

/// 一页的路由结论。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageRouting {
    /// 页码（1 起）。
    pub page: u32,
    /// 路由结论：`直接抽` / `需重处理` / `坏编码`。
    pub verdict: String,
    /// 固定原因枚举（`model::reprocess_reason`）。
    pub reason: String,
    /// 人话说明：为什么这一页是这个去向。
    pub detail: String,
    /// 能不能进指标抽取。
    pub extractable: bool,
    /// 要不要进「需重处理」清单（退单清单）。
    pub needs_reprocess: bool,
}

/// 一份件的路由结论。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRouting {
    /// 文件名。
    pub file_name: String,
    /// 文档类型。
    pub pdf_type: String,
    /// 分类置信度。
    pub confidence: f32,
    /// 是否检测到编码问题（抽取内核的文档级结论）。
    pub has_encoding_issues: bool,
    /// 页数。
    pub page_count: u32,
    /// 文件级状态。
    pub state: FileState,
    /// 逐页结论。
    pub pages: Vec<PageRouting>,
}

impl FileRouting {
    /// 状态跃迁：只允许 `pending → routed → ok | needs_reprocess`。
    fn transition(&mut self, to: FileState) -> Result<()> {
        let allowed = matches!(
            (self.state, to),
            (FileState::Pending, FileState::Routed)
                | (FileState::Routed, FileState::Ok)
                | (FileState::Routed, FileState::NeedsReprocess)
        );
        if !allowed {
            anyhow::bail!(
                "文件级状态非法跃迁：{} → {}",
                self.state.as_str(),
                to.as_str()
            );
        }
        self.state = to;
        Ok(())
    }

    /// 能不能直接交（整份件没有读不出的页）。
    pub fn is_ok(&self) -> bool {
        self.state == FileState::Ok
    }
}

/// 给一份件做逐页路由，落文件级状态。
///
/// **单页失败不中断整份件**：一页读不出只让那一页退单，其余页照常抽。
pub fn route_file(
    file_name: &str,
    class: &DocumentClass,
    items_by_page: &HashMap<u32, Vec<pdf_core::TextItem>>,
) -> Result<FileRouting> {
    let dispositions = quality::dispositions(class, items_by_page);

    let mut routing = FileRouting {
        file_name: file_name.to_string(),
        pdf_type: class.pdf_type.clone(),
        confidence: class.confidence,
        has_encoding_issues: class.has_encoding_issues,
        page_count: class.page_count,
        state: FileState::Pending,
        pages: Vec::new(),
    };
    routing.transition(FileState::Routed)?;

    let mut has_bad_page = false;
    for page in 1..=class.page_count {
        let disposition = dispositions
            .get(&page)
            .cloned()
            .unwrap_or(PageDisposition::Skipped {
                reason: crate::model::reprocess_reason::NOT_DATA_PAGE.to_string(),
                detail: "该页没有可判读的内容，不进汇总".to_string(),
            });
        let (reason, detail) = match &disposition {
            PageDisposition::Extractable => (String::new(), "表格结构完整，进指标抽取".to_string()),
            PageDisposition::Skipped { reason, detail } => (reason.clone(), detail.clone()),
            PageDisposition::NeedsReprocess { reason, detail } => {
                has_bad_page = true;
                (reason.clone(), detail.clone())
            }
        };
        routing.pages.push(PageRouting {
            page,
            verdict: disposition.verdict().to_string(),
            reason,
            detail,
            extractable: disposition.is_extractable(),
            needs_reprocess: disposition.needs_reprocess(),
        });
    }

    routing.transition(if has_bad_page {
        FileState::NeedsReprocess
    } else {
        FileState::Ok
    })?;
    Ok(routing)
}

/// 路由结论的中文标签（三值，与金标准标注口径一致）。
pub fn verdict_labels() -> [&'static str; 3] {
    [
        route_verdict::EXTRACTABLE,
        route_verdict::NEEDS_REPROCESS,
        route_verdict::BAD_ENCODING,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(pdf_type: &str, pages: u32) -> DocumentClass {
        DocumentClass {
            pdf_type: pdf_type.to_string(),
            page_count: pages,
            confidence: 1.0,
            has_encoding_issues: false,
            pages_needing_ocr: Vec::new(),
            ocr_reasons: Vec::new(),
        }
    }

    #[test]
    fn 文件级状态只走合法跃迁() {
        let mut routing = FileRouting {
            file_name: "x.pdf".to_string(),
            pdf_type: "TextBased".to_string(),
            confidence: 1.0,
            has_encoding_issues: false,
            page_count: 1,
            state: FileState::Pending,
            pages: Vec::new(),
        };
        routing.transition(FileState::Routed).unwrap();
        assert!(routing.transition(FileState::Ok).is_ok());
        // ok 之后不能再跳回 needs_reprocess
        assert!(routing.transition(FileState::NeedsReprocess).is_err());
    }

    #[test]
    fn 空白件的页判成不是数据页() {
        let class = class("TextBased", 2);
        let items = group_by_page(&[]);
        let routing = route_file("x.pdf", &class, &items).unwrap();
        assert_eq!(routing.state, FileState::Ok);
        assert_eq!(routing.pages.len(), 2);
        for p in &routing.pages {
            assert_eq!(p.verdict, route_verdict::NEEDS_REPROCESS);
            assert!(!p.extractable);
        }
    }
}
