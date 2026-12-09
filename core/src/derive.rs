// SPDX-License-Identifier: GPL-3.0-or-later
//! 由單字碼表推導其他碼表：簡易（速成）單字碼、詞碼。
//! 詞庫編譯工具 dictc 與方倉助手（使用者詞的詞碼）共用。

use std::collections::HashMap;

use crate::fcd::{Dict, SourceEntry, TableId};
use crate::learn::{codes_from_parts, quick_code, stem_table, word_part_ok};

/// 一個字最多取幾個碼參與算詞碼（碼短的先）。
const MAX_CODES_PER_CHAR: usize = 2;
/// 一個詞最多產生幾種碼的組合。
const MAX_COMBOS: usize = 4;

/// 簡易單字碼表：每個字的首碼加尾碼；同碼同字只留頻率最高的一筆。
pub fn quick_chars(chars: &[SourceEntry]) -> Vec<SourceEntry> {
    let mut best: HashMap<(String, &str), u32> = HashMap::new();
    for e in chars {
        let k = (quick_code(&e.code), e.text.as_str());
        let f = best.entry(k).or_insert(e.freq);
        *f = (*f).max(e.freq);
    }
    let mut out: Vec<SourceEntry> =
        best.into_iter().map(|((code, text), freq)| SourceEntry { code, text: text.to_string(), freq }).collect();
    out.sort_by(|a, b| a.code.cmp(&b.code).then(b.freq.cmp(&a.freq)).then(a.text.cmp(&b.text)));
    out
}

/// 字 → 碼（某個單字碼表），用來算詞碼。
pub struct CharCodes {
    table: TableId,
    map: HashMap<String, Vec<String>>,
}

impl CharCodes {
    /// 由 (碼, 字) 建立；只收單字，x、z 開頭的難字碼不收。
    pub fn new<'a>(table: TableId, entries: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for (code, text) in entries {
            if text.chars().count() == 1 && word_part_ok(code) {
                map.entry(text.to_string()).or_default().push(code.to_string());
            }
        }
        for v in map.values_mut() {
            v.sort_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
            v.dedup();
            v.truncate(MAX_CODES_PER_CHAR);
        }
        CharCodes { table, map }
    }

    pub fn from_entries(table: TableId, chars: &[SourceEntry]) -> Self {
        Self::new(table, chars.iter().map(|e| (e.code.as_str(), e.text.as_str())))
    }

    /// 由詞庫建立，並套用詞庫裡的構詞碼表。
    pub fn from_dict(dict: &Dict, table: TableId) -> Self {
        let entries: Vec<(String, String)> = dict.entries(table).into_iter().map(|(c, t, _)| (c, t.to_string())).collect();
        let mut cc = Self::new(table, entries.iter().map(|(c, t)| (c.as_str(), t.as_str())));
        if let Some(st) = stem_table(table) {
            let stems: Vec<(String, String)> = dict.entries(st).into_iter().map(|(c, t, _)| (c, t.to_string())).collect();
            cc.set_stems(stems.iter().map(|(c, t)| (c.as_str(), t.as_str())));
        }
        cc
    }

    /// 構詞碼 (構詞碼, 字)：有構詞碼的字，算詞碼時只用構詞碼。
    pub fn set_stems<'a>(&mut self, stems: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let mut by_char: HashMap<String, Vec<String>> = HashMap::new();
        for (stem, text) in stems {
            by_char.entry(text.to_string()).or_default().push(stem.to_string());
        }
        for (ch, mut v) in by_char {
            v.sort();
            v.dedup();
            v.truncate(MAX_CODES_PER_CHAR);
            self.map.insert(ch, v);
        }
    }

    pub fn table(&self) -> TableId {
        self.table
    }

    /// 一個詞的詞碼：(詞碼表, 碼)。有字查不到碼時回傳 None。
    pub fn word_codes(&self, word: &str) -> Option<Vec<(TableId, String)>> {
        let mut combos: Vec<Vec<&str>> = vec![Vec::new()];
        for c in word.chars() {
            let codes = self.map.get(c.to_string().as_str())?;
            let mut next = Vec::new();
            for combo in &combos {
                for code in codes {
                    if next.len() < MAX_COMBOS {
                        let mut v = combo.clone();
                        v.push(code.as_str());
                        next.push(v);
                    }
                }
            }
            combos = next;
        }
        let mut out = Vec::new();
        for combo in &combos {
            for x in codes_from_parts(self.table, combo) {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
        Some(out)
    }

    /// 一批詞的詞碼表：詞碼表代號 → 條目。回傳 (各詞碼表, 有字查不到碼而略過的詞數)。
    pub fn word_tables(&self, words: &[(String, u32)]) -> (Vec<(TableId, Vec<SourceEntry>)>, usize) {
        let mut tables: Vec<(TableId, Vec<SourceEntry>)> = Vec::new();
        let mut skipped = 0;
        for (w, f) in words {
            let Some(codes) = self.word_codes(w) else {
                skipped += 1;
                continue;
            };
            for (wt, code) in codes {
                let e = SourceEntry { code, text: w.clone(), freq: *f };
                match tables.iter_mut().find(|(t, _)| *t == wt) {
                    Some((_, v)) => v.push(e),
                    None => tables.push((wt, vec![e])),
                }
            }
        }
        (tables, skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn se(code: &str, text: &str, freq: u32) -> SourceEntry {
        SourceEntry { code: code.into(), text: text.into(), freq }
    }

    #[test]
    fn quick_codes_are_first_and_last() {
        let q = quick_chars(&[se("hqi", "我", 9), se("l", "中", 8), se("yk", "文", 7), se("hgi", "我", 3)]);
        let v: Vec<(&str, &str, u32)> = q.iter().map(|e| (e.code.as_str(), e.text.as_str(), e.freq)).collect();
        assert_eq!(v, [("hi", "我", 9), ("l", "中", 8), ("yk", "文", 7)]);
    }

    #[test]
    fn quick_words_concatenate_and_respect_length() {
        let q = quick_chars(&[se("l", "中", 8), se("yk", "文", 7), se("hqi", "我", 9), se("oan", "們", 5)]);
        let cc = CharCodes::from_entries(TableId::Quick3, &q);
        assert_eq!(cc.word_codes("中文").unwrap(), [(TableId::QuickWords3, "lyk".to_string())]);
        assert_eq!(cc.word_codes("我們").unwrap(), [(TableId::QuickWords3, "hion".to_string())]);
        // 7 碼以上不收。
        assert_eq!(cc.word_codes("我們我們").unwrap(), []);
        assert!(cc.word_codes("中x").is_none());
    }

    #[test]
    fn stems_replace_char_codes_and_hard_codes_are_skipped() {
        let mut cc = CharCodes::from_entries(
            TableId::Cangjie5,
            &[se("wirm", "國", 9), se("yk", "文", 7), se("xyk", "文", 1), se("xab", "難", 1)],
        );
        cc.set_stems([("w'irm", "國")]);
        let codes = cc.word_codes("文國").unwrap();
        assert_eq!(codes, [(TableId::Words5R1, "ykww".to_string()), (TableId::Words5R2, "ykwim".to_string())]);
        // 只有難字碼的字算不出詞碼。
        assert!(cc.word_codes("文難").is_none());
    }

    #[test]
    fn cangjie_words_use_both_rules() {
        let cc = CharCodes::from_entries(TableId::Cangjie3, &[se("l", "中", 8), se("yk", "文", 7)]);
        let (tables, skipped) = cc.word_tables(&[("中文".into(), 10), ("中x".into(), 1)]);
        assert_eq!(skipped, 1);
        let ids: Vec<TableId> = tables.iter().map(|(t, _)| *t).collect();
        assert_eq!(ids, [TableId::Words3R1, TableId::Words3R2]);
        assert_eq!(tables[0].1[0].code, "llyk");
    }
}
