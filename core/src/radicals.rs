// SPDX-License-Identifier: GPL-3.0-or-later
//! 倉頡字母鍵與字根名稱的對照。

/// a–z 對應的倉頡字根（x 為「難」，z 為「重」）。
const RADICALS: [char; 26] = [
    '日', '月', '金', '木', '水', '火', '土', '竹', '戈', '十', '大', '中', '一', '弓', '人', '心',
    '手', '口', '尸', '廿', '山', '女', '田', '難', '卜', '重',
];

/// 回傳字母鍵對應的字根；不是 a–z 時回傳 `None`。
pub fn radical(key: u8) -> Option<char> {
    let k = key.to_ascii_lowercase();
    if k.is_ascii_lowercase() {
        Some(RADICALS[(k - b'a') as usize])
    } else {
        None
    }
}

/// 把一串倉頡碼轉成字根字串，例如 "amyo" → "日一卜人"。非字母原樣保留。
pub fn to_radicals(code: &str) -> String {
    code.bytes()
        .map(|b| radical(b).unwrap_or(b as char))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_letters() {
        assert_eq!(radical(b'a'), Some('日'));
        assert_eq!(radical(b'X'), Some('難'));
        assert_eq!(radical(b'z'), Some('重'));
        assert_eq!(radical(b'1'), None);
        assert_eq!(to_radicals("amyo"), "日一卜人");
    }
}
