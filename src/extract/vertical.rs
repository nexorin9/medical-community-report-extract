//! 竖排剔除（对应任务 11：竖排剔除）。
//!
//! 源产品代码证据：内核 `tables::crosses_other_rows` 的判据是「旋转 run 跨过
//! 除自己所在行之外的 ≥2 条行基线」——整列 90° 的列头只占自己的表头行，
//! 不被剔除；跨多行的页边竖排注会被剔除。本模块复用同一判据的产品侧版本。
//!
//! 定性：**改写**（复用内核判据，剔除动作留痕供 audit）。被剔除的文字从格
//! 级绑定里移除，并返回中文原因串；**不静默产空值**——每一条剔除都有说明。

use crate::extract::cellbind::CellBinding;
use crate::extract::positions::PositionedItem;
use crate::extract::quality::ROTATION_TOLERANCE_DEG;
use crate::extract::tables::DetectedTable;

/// 行基线判据的上下内缩（pt），避开条目自身所在行的基线。
const BASELINE_INSET_PT: f32 = 2.0;

/// 跨过至少这么多条别人的基线才算「竖排旁注」。
const MIN_CROSSED_BASELINES: usize = 2;

/// 是不是竖排 / 旋转 run（90° 或 270°，模 360 后比较）。
pub fn is_vertical_run(item: &PositionedItem) -> bool {
    let rotation = item.rotation.rem_euclid(360.0);
    (rotation - 90.0).abs() < ROTATION_TOLERANCE_DEG
        || (rotation - 270.0).abs() < ROTATION_TOLERANCE_DEG
}

/// 这个条目是否跨过表格的 ≥2 条其它行基线。
///
/// `table.rows` 是行基线（降序）；条目纵向范围取 `[y + inset, y + height - inset]`，
/// 去掉自己所在的那一行后仍有 ≥2 条基线落进来才判真。
pub fn spans_multiple_baselines(item: &PositionedItem, table: &DetectedTable) -> bool {
    if !is_vertical_run(item) {
        return false;
    }
    crosses_baselines(item, &table.rows)
}

/// 从格级绑定里剔除竖排旁注，返回每条剔除的原因说明（供 audit.csv）。
///
/// 基线从已有绑定的 y 上边界反推；命中的竖排 run 若文字落在某个格里，同步把
/// 那段文字从绑定里拿掉并更新片段，避免旁注混进指标名或数值。
pub fn strip_vertical(bindings: &mut Vec<CellBinding>, items: &[PositionedItem]) -> Vec<String> {
    let mut baselines: Vec<f32> = bindings
        .iter()
        .map(|b| b.page_pt_bbox.3)
        .filter(|y| y.is_finite())
        .collect();
    baselines.sort_by(|a, b| b.total_cmp(a));
    baselines.dedup_by(|a, b| (*a - *b).abs() < BASELINE_INSET_PT);

    let mut reasons = Vec::new();
    for item in items {
        if !is_vertical_run(item)
            || item.text.trim().is_empty()
            || !crosses_baselines(item, &baselines)
        {
            continue;
        }
        for binding in bindings.iter_mut() {
            if binding.text.contains(&item.text) {
                binding.text = binding.text.replace(&item.text, "").trim().to_string();
                binding.snippet = binding.text.clone();
            }
        }
        reasons.push(format!(
            "剔除第 {} 页竖排旁注「{}」：旋转 {:.0}°、跨多行基线，本页数字可能错位",
            item.page, item.text, item.rotation
        ));
    }
    reasons
}

/// 共用判据：跨过不属于自己的 ≥2 条基线。
fn crosses_baselines(item: &PositionedItem, baselines: &[f32]) -> bool {
    let foot = item.y + BASELINE_INSET_PT;
    let head = item.y + item.height - BASELINE_INSET_PT;
    if head <= foot || baselines.len() < MIN_CROSSED_BASELINES {
        return false;
    }
    let own = baselines
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - foot).abs().total_cmp(&(*b - foot).abs()))
        .map(|(idx, _)| idx);
    baselines
        .iter()
        .enumerate()
        .filter(|(idx, baseline)| Some(*idx) != own && **baseline > foot && **baseline < head)
        .count()
        >= MIN_CROSSED_BASELINES
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::positions::PositionedItem;

    fn vertical(text: &str, y: f32, height: f32, rotation: f32) -> PositionedItem {
        PositionedItem {
            text: text.to_string(),
            x: 500.0,
            y,
            width: 8.0,
            height,
            rotation,
            font_size: 10.0,
            font: "F1".to_string(),
            page: 1,
        }
    }

    fn table() -> DetectedTable {
        DetectedTable {
            page: 1,
            index: 0,
            columns: vec![0.0, 100.0],
            rows: vec![700.0, 680.0, 660.0],
            cells: vec![vec![]],
        }
    }

    fn binding(text: &str, y_max: f32) -> CellBinding {
        CellBinding {
            row: 0,
            col: 0,
            rowspan: 1,
            colspan: 1,
            is_header: false,
            text: text.to_string(),
            page_pt_bbox: (0.0, y_max - 20.0, 100.0, y_max),
            snippet: text.to_string(),
        }
    }

    #[test]
    fn 整列旋转九十度的列头不跨多行不被剔() {
        let head = vertical("上半年", 690.0, 12.0, 90.0);
        assert!(is_vertical_run(&head));
        assert!(!spans_multiple_baselines(&head, &table()));
        let mut bindings = vec![binding("上半年", 700.0)];
        let reasons = strip_vertical(&mut bindings, &[head]);
        assert!(reasons.is_empty());
        assert_eq!(bindings[0].text, "上半年");
    }

    #[test]
    fn 表格旁竖排注跨多行被剔除并留原因() {
        let note = vertical("单位：人次", 600.0, 120.0, 90.0);
        assert!(spans_multiple_baselines(&note, &table()));
        let mut bindings = vec![
            binding("门诊 单位：人次", 700.0),
            binding("12", 680.0),
            binding("8", 660.0),
        ];
        let reasons = strip_vertical(&mut bindings, &[note]);
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("单位：人次"));
        assert_eq!(bindings[0].text, "门诊");
    }

    #[test]
    fn 正常横排条目不误剔() {
        let normal = vertical("指标名称", 600.0, 120.0, 0.0);
        assert!(!is_vertical_run(&normal));
        assert!(!spans_multiple_baselines(&normal, &table()));
        let mut bindings = vec![binding("指标名称", 700.0)];
        assert!(strip_vertical(&mut bindings, &[normal]).is_empty());
        assert_eq!(bindings[0].text, "指标名称");
    }
}
