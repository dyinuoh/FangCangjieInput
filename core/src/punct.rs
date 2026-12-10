// SPDX-License-Identifier: GPL-3.0-or-later
//! 標點與全形轉換。

/// 中文全形模式下 ASCII 標點鍵對應的中文標點。沒列出的鍵輸出全形字元；半形模式輸出原字元。
pub fn chinese_punct(c: char) -> Option<&'static str> {
    Some(match c {
        ',' => "，",
        '.' => "。",
        ';' => "；",
        ':' => "：",
        '?' => "？",
        '!' => "！",
        '(' => "（",
        ')' => "）",
        '[' => "「",
        ']' => "」",
        '{' => "『",
        '}' => "』",
        '<' => "《",
        '>' => "》",
        '\\' => "、",
        '^' => "……",
        '_' => "——",
        '~' => "～",
        _ => return None,
    })
}

/// 中文模式 Ctrl＋符號鍵送出的字（傳統倉頡的做法，半形模式也能直接打全形符號）：
/// 有中文標點對應的送中文標點（Ctrl+' 是「、」），其餘符號送全形（Ctrl+Shift+8 →「＊」）。
/// 字母、數字、空白與 `（符號表裡開符號面板）不算。
pub fn ctrl_punct(c: char) -> Option<String> {
    match c {
        '\'' => Some("、".into()),
        '`' => None,
        _ if c.is_ascii_punctuation() => Some(chinese_punct(c).map_or_else(|| to_full_width(c).to_string(), str::to_string)),
        _ => None,
    }
}

/// ASCII 可列印字元轉全形；空白轉全形空白（U+3000）。其他字元不變。
pub fn to_full_width(c: char) -> char {
    match c {
        ' ' => '\u{3000}',
        '!'..='~' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

/// 符號選單的內容（按 ` 開啟），依常用程度排列，每頁 9 個。
pub const SYMBOLS: &[&str] = &[
    "，", "、", "。", "；", "：", "？", "！", "……", "——",
    "「", "」", "『", "』", "（", "）", "《", "》", "〈",
    "〉", "【", "】", "〔", "〕", "“", "”", "‘", "’",
    "·", "•", "※", "～", "＿", "｜", "／", "＼", "＠",
    "＃", "＄", "％", "＆", "＊", "＋", "－", "＝", "×",
    "÷", "±", "≠", "≦", "≧", "∞", "∴", "∵", "√",
    "○", "●", "◎", "◇", "◆", "□", "■", "△", "▲",
    "▽", "▼", "☆", "★", "♀", "♂", "→", "←", "↑",
    "↓", "↖", "↗", "↘", "↙", "°", "℃", "￥", "￠",
    "￡", "㏄", "㎡", "㎝", "㎏", "§", "¶", "©", "®",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_width() {
        assert_eq!(to_full_width('A'), 'Ａ');
        assert_eq!(to_full_width('1'), '１');
        assert_eq!(to_full_width('~'), '～');
        assert_eq!(to_full_width(' '), '　');
        assert_eq!(to_full_width('我'), '我');
        assert_eq!(ctrl_punct(',').as_deref(), Some("，"));
        assert_eq!(ctrl_punct('\'').as_deref(), Some("、"));
        assert_eq!(ctrl_punct('*').as_deref(), Some("＊"));
        assert_eq!(ctrl_punct('-').as_deref(), Some("－"));
        assert_eq!(ctrl_punct('`'), None);
        assert_eq!(ctrl_punct('1'), None);
    }

    #[test]
    fn punct_map() {
        assert_eq!(chinese_punct(','), Some("，"));
        assert_eq!(chinese_punct('^'), Some("……"));
        assert_eq!(chinese_punct('a'), None);
        assert_eq!(chinese_punct('`'), None);
    }

    #[test]
    fn symbols_are_unique() {
        let mut s: Vec<_> = SYMBOLS.to_vec();
        s.sort();
        s.dedup();
        assert_eq!(s.len(), SYMBOLS.len());
    }
}
