//! 位置感知条目（对应任务 5：位置感知抽取）。
//!
//! 源产品代码证据：`pdf_core::types::TextItem` 的 `x/y/width/height` 是文本 run
//! 的**轴对齐盒**，`rotation` 单独承载基线旋转角；竖排文字的盒子被内核翻成
//! 「高瘦」形，但角度仍是 90/270。
//!
//! 定性：**改写**。本模块把内核 `TextItem` 收敛成产品自己的最小条目结构，
//! 只保留位置、角度与字体标识；**不预先把旋转角折算进矩形**，也不丢负坐标，
//! 让后续竖排剔除（任务 11）仍能拿到原始角度证据。

use pdf_core::TextItem;

/// 位置感知条目：轴对齐盒 + 旋转角分开保存。
#[derive(Debug, Clone, PartialEq)]
pub struct PositionedItem {
    /// 原文文本（可为空，空文本也是一条可留痕的条目）。
    pub text: String,
    /// 盒子左边缘（pt，PDF 用户空间，可为负）。
    pub x: f32,
    /// 盒子下边缘（pt，PDF 用户空间，可为负）。
    pub y: f32,
    /// 盒子水平 extent（pt）。
    pub width: f32,
    /// 盒子垂直 extent（pt）。
    pub height: f32,
    /// 基线旋转角（度，[0,360)），**不折算进上面的盒子**。
    pub rotation: f32,
    /// 字号（pt）。
    pub font_size: f32,
    /// 字体标识（内核的 font 名）。
    pub font: String,
    /// 页码（1 起）。
    pub page: u32,
}

impl PositionedItem {
    /// 从内核条目转换：逐字段搬移，不做坐标翻转、不做角度归一化。
    pub fn from_text_item(item: &TextItem) -> Self {
        Self {
            text: item.text.clone(),
            x: item.x,
            y: item.y,
            width: item.width,
            height: item.height,
            rotation: item.rotation,
            font_size: item.font_size,
            font: item.font.clone(),
            page: item.page,
        }
    }
}

/// 按 `(page, y, x)` 稳定排序。
///
/// PDF 的 y 轴向上，页面顶部 y 更大，故 y 用**降序**才是人读的从上到下；
/// x 用升序得到从左到右。`sort_by` 是稳定排序，同键条目的原文先后顺序不会
/// 被打乱；浮点比较统一用 `total_cmp`，避免 NaN 造成结果不确定。
pub fn stable_sort(items: &mut Vec<PositionedItem>) {
    items.sort_by(|a, b| {
        a.page
            .cmp(&b.page)
            .then_with(|| b.y.total_cmp(&a.y))
            .then_with(|| a.x.total_cmp(&b.x))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一条内核测试条目（内核 `TextItem` 没有 `Default`，字段逐个填）。
    fn item(text: &str, x: f32, y: f32, rotation: f32) -> TextItem {
        TextItem {
            text: text.to_string(),
            x,
            y,
            width: text.chars().count() as f32 * 6.0,
            height: 10.0,
            rotation,
            advance_known: true,
            font: "F1".to_string(),
            font_tag: "F1".to_string(),
            legacy_symbol_rewrite: false,
            font_size: 10.0,
            page: 1,
            is_bold: false,
            is_italic: false,
            font_weight: None,
            bold_source: None,
            fixed_pitch: None,
            fill_color: None,
            stroke_color: None,
            render_mode: None,
            is_underline: false,
            is_strikeout: false,
            layout_strikeout: false,
            item_type: pdf_core::types::ItemType::Text,
            mcid: None,
            baseline_shift: 0.0,
        }
    }

    #[test]
    fn 旋转条目的角度与盒形原样保留() {
        let mut src = item("单位：人次", 500.0, 400.0, 90.0);
        src.width = 8.0;
        src.height = 60.0; // 内核给竖排 run 的高瘦盒
        let p = PositionedItem::from_text_item(&src);
        assert_eq!(p.rotation, 90.0);
        assert_eq!((p.width, p.height), (8.0, 60.0));
        assert_eq!((p.x, p.y), (500.0, 400.0));
    }

    #[test]
    fn 负坐标不折算不夹紧() {
        let p = PositionedItem::from_text_item(&item("负坐标", -12.5, -30.25, 0.0));
        assert_eq!(p.x, -12.5);
        assert_eq!(p.y, -30.25);
    }

    #[test]
    fn 超长文本与字体字段完整搬运() {
        let long_text = "数".repeat(4000);
        let mut src = item(&long_text, 0.0, 0.0, 0.0);
        src.font = "VeryLongEmbeddedFontName".repeat(200);
        let p = PositionedItem::from_text_item(&src);
        assert_eq!(p.text, long_text);
        assert_eq!(p.font, src.font);
    }

    #[test]
    fn 空文本仍是一条条目() {
        let p = PositionedItem::from_text_item(&item("", 10.0, 20.0, 0.0));
        assert!(p.text.is_empty());
        assert_eq!(p.page, 1);
    }

    #[test]
    fn 同一序列排序两次结果一致且顺序正确() {
        let raw = vec![
            item("c", 30.0, 700.0, 0.0),
            item("a", 10.0, 700.0, 0.0),
            item("d", 20.0, 680.0, 0.0),
            item("b", 20.0, 700.0, 0.0),
        ];
        let mut first: Vec<PositionedItem> =
            raw.iter().map(PositionedItem::from_text_item).collect();
        let mut second: Vec<PositionedItem> =
            raw.iter().map(PositionedItem::from_text_item).collect();
        stable_sort(&mut first);
        stable_sort(&mut second);
        assert_eq!(first, second);
        assert_eq!(
            first.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "c", "d"]
        );
    }
}
