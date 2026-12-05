//! 数值列判定与数值归一（对应任务 12：数值归一）。
//!
//! 源产品代码证据：报送表里的数常带千分位（`12,480`）、全角数字
//! （`１２，４８０`）、括号负数（`（１２３）`）以及「没报」占位（`—`、`/`）。
//! `rows.rs` 已有 `is_missing_marker` 与全半角归一，但它是为**标签**写的；
//! 这里专门处理**数值形态**。
//!
//! 定性：**改写**。空值一律返回 `None`，由调用方留空串；**绝不填 0**，
//! 免得「没报」被读成「报了 0」。

/// 一列里非空格达到这个比例判为数据列。
pub const DATA_COLUMN_MIN_NUMERIC_RATIO: f32 = 0.5;

/// 一列至少要有这么多个非空格才算可判（避免单格样本误判）。
pub const DATA_COLUMN_MIN_NONEMPTY_CELLS: usize = 1;

/// 判定一列是不是数据列：非空格里多数是数值形态才算。
///
/// 空串与纯空白不参与分母；表头文字、备注文字都不算数值。
pub fn is_data_column(cells: &[String]) -> bool {
    let nonempty: Vec<&str> = cells
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if nonempty.len() < DATA_COLUMN_MIN_NONEMPTY_CELLS {
        return false;
    }
    let numeric = nonempty
        .iter()
        .filter(|s| normalize_number(s).is_some())
        .count();
    numeric as f32 / nonempty.len() as f32 >= DATA_COLUMN_MIN_NUMERIC_RATIO
}

/// 把报送表里的数值文本归一成纯数字串。
///
/// - 千分位逗号（含全角 `，`）去掉；
/// - 全角数字 / 全角点 / 全角括号转半角；
/// - 括号负数 `(-N)`、`（N）` 转成 `-N`；
/// - 破折号（`—`/`–`/`－`）、斜杠、`N/A`、`无`、`未报`、空白一律视为空值 → `None`；
/// - 末尾的 `%` 剥掉，单位不进数字串（单位由表头/单位列承载）。
///
/// **空值返回 `None`，调用方留空串，不填 0。**
pub fn normalize_number(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_empty_marker(trimmed) {
        return None;
    }

    // 全角 → 半角（FF01..FF5E 整体平移），全角空格同理。
    let mut half = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        let code = ch as u32;
        if (0xFF01..=0xFF5E).contains(&code) {
            half.push(char::from_u32(code - 0xFEE0).unwrap_or(ch));
        } else if code == 0x3000 {
            half.push(' ');
        } else {
            half.push(ch);
        }
    }
    let half = half.trim();

    // 括号负数：（N） / (N) → -N；裸负号单独识别。
    let (parenthesized, body) =
        if let Some(inner) = half.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            (true, inner.trim())
        } else {
            (false, half)
        };
    let negative = parenthesized || half.starts_with('-');
    let body = body.trim_start_matches(['-', '+']).trim();

    // 千分位去逗号（逗号出现在数字之间才算；残留逗号会让 parse 失败）。
    let body: String = body.chars().filter(|c| *c != ',').collect();
    let body = body.strip_suffix('%').unwrap_or(&body).trim();

    if body.is_empty() {
        return None;
    }
    let value = body.parse::<f64>().ok()?;
    if !value.is_finite() {
        return None;
    }
    let sign = if negative && value != 0.0 { "-" } else { "" };
    Some(format!("{}{}", sign, body))
}

/// 单独的「没报」占位符。注意全角减号 `－` 后接数字是负数，不在这里判空。
fn is_empty_marker(text: &str) -> bool {
    matches!(
        text,
        "—" | "–" | "-" | "/" | "／" | "N/A" | "n/a" | "无" | "未报"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 全角负数归一成半角负号() {
        assert_eq!(
            normalize_number("（１２，３４５）").as_deref(),
            Some("-12345")
        );
        assert_eq!(normalize_number("－１２３").as_deref(), Some("-123"));
        assert_eq!(normalize_number("( -4.5 )").as_deref(), Some("-4.5"));
    }

    #[test]
    fn 破折号与斜杠一律是空值不填零() {
        assert_eq!(normalize_number("—"), None);
        assert_eq!(normalize_number("／"), None);
        assert_eq!(normalize_number("N/A"), None);
        assert_eq!(normalize_number("   "), None);
        assert_eq!(normalize_number("0").as_deref(), Some("0"));
    }

    #[test]
    fn 千分位与百分号归一() {
        assert_eq!(normalize_number("12,480").as_deref(), Some("12480"));
        assert_eq!(normalize_number("７８．４％").as_deref(), Some("78.4"));
        assert_eq!(normalize_number("2026年1月"), None);
    }

    #[test]
    fn 列内混合文字时按多数判数据列() {
        assert!(is_data_column(&[
            "12".into(),
            "13".into(),
            "合计".into(),
            "".into()
        ]));
        assert!(!is_data_column(&[
            "指标名称".into(),
            "计量单位".into(),
            "备注".into()
        ]));
        assert!(!is_data_column(&[]));
    }
}
