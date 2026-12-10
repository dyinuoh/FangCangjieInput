// SPDX-License-Identifier: GPL-3.0-or-later
//! 成語快打：從系統詞庫的成語表（[`IDIOM_ID`]）與字索引（[`IDIOM_CHAR_ID`]）找出含有某些字的成語。
//!
//! 成語資料來自教育部《成語典》的詞目（見 data/LICENSES.md），一字不改；
//! 含全形逗號的成語（例如「不入虎穴，焉得虎子」）比對時略過逗號。

use crate::fcd::{Dict, FOLLOW_SEP, IDIOM_CHAR_ID, IDIOM_ID};

/// 詞頻欄位的上限（18 位元）。
const FREQ_MAX: u32 = (1 << 18) - 1;
/// 編號欄位的上限（13 位元）。
const NUM_MAX: u32 = (1 << 13) - 1;

/// 把成語的排序資訊壓成一個數值（越大越前面）：詞頻、主條、《成語典》編號（小的前面）。
pub fn pack(freq: u32, main: bool, num: u32) -> u32 {
    (freq.min(FREQ_MAX) << 14) | (u32::from(main) << 13) | (NUM_MAX - num.min(NUM_MAX))
}

/// [`pack`] 的反向：(詞頻, 主條, 編號)。
pub fn unpack(v: u32) -> (u32, bool, u32) {
    (v >> 14, (v >> 13) & 1 == 1, NUM_MAX - (v & NUM_MAX))
}

/// 字索引的鍵：「字\u{1f}成語」。
pub fn char_key(ch: char, idiom: &str) -> String {
    format!("{ch}{FOLLOW_SEP}{idiom}")
}

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// 成語裡的漢字（去掉逗號等）。
pub fn han_chars(idiom: &str) -> Vec<char> {
    idiom.chars().filter(|&c| is_han(c)).collect()
}

/// 比對位置：數字小的排前面。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// 成語以這些字開頭。
    Start,
    /// 這些字相鄰出現在成語中間。
    Adjacent,
    /// 依序出現，但不相鄰或不在開頭。
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub text: String,
    pub place: Place,
    /// [`pack`] 過的排序值。
    pub value: u32,
}

/// 字串 `keys`（1～2 個漢字）在成語中依序出現的位置分類；沒有出現時回傳 None。
pub fn place_of(idiom: &str, keys: &[char]) -> Option<Place> {
    let hc = han_chars(idiom);
    match keys {
        [a] => {
            let i = hc.iter().position(|c| c == a)?;
            Some(if i == 0 { Place::Start } else { Place::Other })
        }
        [a, b] => {
            if hc.len() >= 2 && hc[0] == *a && hc[1] == *b {
                return Some(Place::Start);
            }
            if hc.windows(2).any(|w| w[0] == *a && w[1] == *b) {
                return Some(Place::Adjacent);
            }
            let i = hc.iter().position(|c| c == a)?;
            hc[i + 1..].contains(b).then_some(Place::Other)
        }
        _ => None,
    }
}

/// 含有 `keys`（1～2 個漢字，依序）的成語。`anywhere` 為 false 時只找以它們開頭的。
pub fn find(dict: &Dict, keys: &str, anywhere: bool) -> Vec<Found> {
    let kc: Vec<char> = keys.chars().collect();
    if kc.is_empty() || kc.len() > 2 || !kc.iter().all(|&c| is_han(c)) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if anywhere {
        for (idiom, value) in dict.text_prefix(IDIOM_CHAR_ID, &format!("{}{FOLLOW_SEP}", kc[0])) {
            if let Some(place) = place_of(idiom, &kc) {
                out.push(Found { text: idiom.to_string(), place, value });
            }
        }
    } else {
        for (rest, value) in dict.text_prefix(IDIOM_ID, keys) {
            out.push(Found { text: format!("{keys}{rest}"), place: Place::Start, value });
        }
    }
    out
}

/// 是不是成語表裡的成語。
pub fn is_idiom(dict: &Dict, text: &str) -> bool {
    dict.text_value(IDIOM_ID, text).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_roundtrip_and_order() {
        assert_eq!(unpack(pack(12, true, 5)), (12, true, 5));
        assert_eq!(unpack(pack(u32::MAX, false, 99999)), (FREQ_MAX, false, NUM_MAX));
        // 詞頻高的先；同詞頻主條先；再來編號小的先。
        assert!(pack(2, false, 9) > pack(1, true, 1));
        assert!(pack(0, true, 9) > pack(0, false, 1));
        assert!(pack(0, false, 1) > pack(0, false, 2));
    }

    #[test]
    fn places() {
        let k = |s: &str| s.chars().collect::<Vec<_>>();
        assert_eq!(place_of("一石二鳥", &k("一")), Some(Place::Start));
        assert_eq!(place_of("一石二鳥", &k("鳥")), Some(Place::Other));
        assert_eq!(place_of("一石二鳥", &k("一石")), Some(Place::Start));
        assert_eq!(place_of("一石二鳥", &k("二鳥")), Some(Place::Adjacent));
        assert_eq!(place_of("一石二鳥", &k("一鳥")), Some(Place::Other));
        assert_eq!(place_of("一石二鳥", &k("鳥一")), None);
        assert_eq!(place_of("不入虎穴，焉得虎子", &k("穴焉")), Some(Place::Adjacent));
        assert_eq!(place_of("一石二鳥", &k("花")), None);
    }
}
