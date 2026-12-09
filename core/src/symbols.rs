// SPDX-License-Identifier: GPL-3.0-or-later
//! 符號表資料：分類、各分類的符號、中英文名稱與關鍵字、emoji 變體。
//!
//! 資料由 `dictc import-symbols` 從 Unicode／CLDR 與 `data/symbols/categories.txt` 產生
//! `data/symbols.tsv`，再由 `dictc build --symbols` 編進 system.fcd 的文字表 40～44：
//!
//! | 表 | 鍵 | 值 |
//! | --- | --- | --- |
//! | 40 [`LIST_ID`] | 分類代號（3 位十六進位）＋序號（4 位十六進位）＋符號 | 旗標（[`FLAG_EMOJI`]…） |
//! | 41 [`ZH_ID`] | 符號＋Tab＋中文名稱，後接以 `|` 分隔的關鍵字 | 0 |
//! | 42 [`EN_ID`] | 符號＋Tab＋英文名稱（小寫），後接以 `|` 分隔的關鍵字 | 0 |
//! | 43 [`VAR_ID`] | 基本形＋Tab＋序號（2 位十六進位）＋變體 | 旗標 |
//! | 44 [`CAT_ID`] | 分類代號（3 位十六進位）＋分類名稱 | 分類種類（[`KIND_CURATED`]…） |
//! | 45 [`PROBE_ID`] | emoji 版本×10（3 位十進位）＋該版本的一個單一碼位 emoji | 0 |
//!
//! 旗標的第 8～15 位元是 emoji 版本×10（E16.0 → 160）；文字服務用探測字判斷系統 emoji 字型支援到哪一版。
//!
//! 分類代號：0x001～0x00F 精選分類、0x010～0x01F emoji、0x100 起為 Unicode 區塊。

use crate::fcd::Dict;

pub const LIST_ID: u32 = 40;
pub const ZH_ID: u32 = 41;
pub const EN_ID: u32 = 42;
pub const VAR_ID: u32 = 43;
pub const CAT_ID: u32 = 44;
pub const PROBE_ID: u32 = 45;

/// 符號旗標：emoji（用彩色 emoji 字型繪製）。
pub const FLAG_EMOJI: u32 = 1;
/// 符號旗標：有膚色或方向變體。
pub const FLAG_VARIANTS: u32 = 2;

/// 旗標裡的 emoji 版本×10；不是 emoji 時為 0。
pub fn emoji_version(flags: u32) -> u32 {
    (flags >> 8) & 0xFF
}

/// 分類種類：精選分類。
pub const KIND_CURATED: u32 = 0;
/// 分類種類：emoji 分組。
pub const KIND_EMOJI: u32 = 1;
/// 分類種類：Unicode 區塊（「所有符號」底下）。
pub const KIND_BLOCK: u32 = 2;

/// 名稱與關鍵字欄的分隔字元。
pub const KEYWORD_SEP: char = '|';

/// 一個分類。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category<'a> {
    pub id: u16,
    pub name: &'a str,
    pub kind: u32,
}

/// 符號清單鍵：分類代號＋序號＋符號。
pub fn list_key(cat: u16, index: usize, sym: &str) -> String {
    format!("{cat:03x}{index:04x}{sym}")
}

/// 分類表鍵：分類代號＋名稱。
pub fn cat_key(cat: u16, name: &str) -> String {
    format!("{cat:03x}{name}")
}

/// 變體表鍵：基本形＋Tab＋序號＋變體。
pub fn var_key(base: &str, index: usize, variant: &str) -> String {
    format!("{base}\t{index:02x}{variant}")
}

/// 探測字表鍵：emoji 版本×10＋探測字。
pub fn probe_key(version: u32, sym: &str) -> String {
    format!("{version:03}{sym}")
}

/// emoji 各版本的探測字（版本×10、字），依版本排序。
pub fn probes(dict: &Dict) -> Vec<(u32, &str)> {
    dict.text_entries(PROBE_ID)
        .into_iter()
        .filter_map(|(k, _)| Some((k.get(..3)?.parse().ok()?, k.get(3..).filter(|s| !s.is_empty())?)))
        .collect()
}

/// 名稱表鍵：符號＋Tab＋名稱與關鍵字（超過 255 位元組時截斷在字元邊界）。
pub fn name_key(sym: &str, name: &str, keywords: &[&str]) -> String {
    let mut s = format!("{sym}\t{name}");
    for k in keywords {
        if k.is_empty() || *k == name {
            continue;
        }
        let add = format!("{KEYWORD_SEP}{k}");
        if s.len() + add.len() > u8::MAX as usize {
            break;
        }
        s.push_str(&add);
    }
    if s.len() > u8::MAX as usize {
        let mut cut = u8::MAX as usize;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    s
}

fn hex(s: &str) -> Option<u16> {
    u16::from_str_radix(s, 16).ok()
}

/// 詞庫裡的所有分類，依代號排序。
pub fn categories(dict: &Dict) -> Vec<Category<'_>> {
    dict.text_entries(CAT_ID)
        .into_iter()
        .filter_map(|(k, kind)| {
            let id = hex(k.get(..3)?)?;
            Some(Category { id, name: k.get(3..)?, kind })
        })
        .collect()
}

/// 某分類的符號（符號、旗標），依序號排列。
pub fn category_symbols(dict: &Dict, cat: u16) -> Vec<(&str, u32)> {
    dict.text_prefix(LIST_ID, &format!("{cat:03x}"))
        .into_iter()
        .filter_map(|(rest, flags)| Some((rest.get(4..).filter(|s| !s.is_empty())?, flags)))
        .collect()
}

/// 一個符號的旗標（在任何分類中）；不在符號表時為 None。線性掃描，只在少數地方用。
pub fn flags_of(dict: &Dict, sym: &str) -> Option<u32> {
    dict.text_entries(LIST_ID).into_iter().find(|(k, _)| k.get(7..) == Some(sym)).map(|(_, f)| f)
}

fn name_fields<'a>(dict: &'a Dict, table: u32, sym: &str) -> Option<&'a str> {
    if sym.is_empty() {
        return None;
    }
    dict.text_prefix(table, &format!("{sym}\t")).into_iter().next().map(|(rest, _)| rest)
}

/// 符號的中文名稱（不含關鍵字）；只有分類關鍵字、沒有名稱時為 None。
pub fn zh_name<'a>(dict: &'a Dict, sym: &str) -> Option<&'a str> {
    name_fields(dict, ZH_ID, sym).map(|s| s.split(KEYWORD_SEP).next().unwrap_or(s)).filter(|s| !s.is_empty())
}

/// 頁尾與螢幕閱讀器用的名稱：中文名稱，沒有時用英文名稱。
pub fn display_name<'a>(dict: &'a Dict, sym: &str) -> Option<&'a str> {
    zh_name(dict, sym).or_else(|| en_name(dict, sym))
}

/// 符號的英文名稱（不含關鍵字）。
pub fn en_name<'a>(dict: &'a Dict, sym: &str) -> Option<&'a str> {
    name_fields(dict, EN_ID, sym).map(|s| s.split(KEYWORD_SEP).next().unwrap_or(s))
}

/// emoji 的變體（膚色、方向）與旗標，依序號排列；沒有變體時為空。
pub fn variants<'a>(dict: &'a Dict, base: &str) -> Vec<(&'a str, u32)> {
    if base.is_empty() {
        return Vec::new();
    }
    dict.text_prefix(VAR_ID, &format!("{base}\t"))
        .into_iter()
        .filter_map(|(rest, f)| Some((rest.get(2..).filter(|s| !s.is_empty())?, f)))
        .collect()
}

/// 序列裡的膚色：所有膚色修飾字（U+1F3FB–1F3FF）都相同時回傳 1–5；沒有或不一致時回傳 None。
pub fn skin_tone_of(s: &str) -> Option<u8> {
    let mut tone = None;
    for c in s.chars() {
        if ('\u{1F3FB}'..='\u{1F3FF}').contains(&c) {
            let t = (c as u32 - 0x1F3FA) as u8;
            if tone.is_some_and(|x| x != t) {
                return None;
            }
            tone = Some(t);
        }
    }
    tone
}

/// 基本形的某個膚色版本：所有膚色修飾字都是這個膚色的第一個變體（雙人 emoji 取兩人同膚色）。
pub fn toned_variant<'a>(dict: &'a Dict, base: &str, tone: u8) -> Option<&'a str> {
    variants(dict, base).into_iter().map(|(v, _)| v).find(|v| skin_tone_of(v) == Some(tone))
}

/// 國旗與地區旗：兩個區域指示符（🇹🇼），或黑旗加標籤字元（英格蘭、蘇格蘭、威爾斯）。
/// Windows 的 emoji 字型畫不出來：前者畫成兩個字母，後者只畫一面黑旗。
pub fn is_flag(s: &str) -> bool {
    s.chars().filter(|c| ('\u{1F1E6}'..='\u{1F1FF}').contains(c)).count() >= 2
        || (s.starts_with('\u{1F3F4}') && s.chars().any(|c| ('\u{E0020}'..='\u{E007F}').contains(&c)))
}

/// 搜尋結果的相符程度：越大越前面。
fn match_rank(fields: &str, terms: &[&str], prefix_words: bool) -> Option<u32> {
    let mut parts = fields.split(KEYWORD_SEP);
    let name = parts.next().unwrap_or("");
    let keywords: Vec<&str> = parts.collect();
    let mut total = 0;
    for t in terms {
        let in_text = |s: &str| {
            if prefix_words {
                s.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(t))
            } else {
                s.contains(t)
            }
        };
        let r = if name == *t {
            4
        } else if name.starts_with(t) {
            3
        } else if in_text(name) {
            2
        } else if keywords.iter().any(|k| in_text(k)) {
            1
        } else {
            return None;
        };
        total += r;
    }
    Some(total)
}

fn search_table<'a>(dict: &'a Dict, table: u32, terms: &[&str], prefix_words: bool) -> Vec<&'a str> {
    if terms.is_empty() || terms.iter().any(|t| t.is_empty()) {
        return Vec::new();
    }
    let mut found: Vec<(u32, usize, &str)> = Vec::new();
    for (i, (k, _)) in dict.text_entries(table).into_iter().enumerate() {
        let Some((sym, fields)) = k.split_once('\t') else { continue };
        if let Some(r) = match_rank(fields, terms, prefix_words) {
            found.push((r, i, sym));
        }
    }
    // 相符程度高的在前；同級依名稱表的順序（UTF-8 排序，結果穩定）。呼叫端再依常用程度調整。
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found.into_iter().map(|(_, _, s)| s).collect()
}

/// 以中文關鍵字搜尋：每個詞都要出現在名稱或關鍵字中（交集）。
pub fn search_zh<'a>(dict: &'a Dict, terms: &[&str]) -> Vec<&'a str> {
    search_table(dict, ZH_ID, terms, false)
}

/// 以英文搜尋：每個詞都要是名稱或關鍵字中某個單字的開頭（不分大小寫）。
pub fn search_en<'a>(dict: &'a Dict, query: &str) -> Vec<&'a str> {
    let q = query.to_lowercase();
    let terms: Vec<&str> = q.split_whitespace().collect();
    search_table(dict, EN_ID, &terms, true)
}

/// 碼位輸入：`2603` → ☃。不是有效的十六進位、超出範圍、代理字元或控制字元時為 None。
pub fn from_code_point(hex_digits: &str) -> Option<char> {
    if hex_digits.is_empty() || hex_digits.len() > 6 || !hex_digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let c = char::from_u32(u32::from_str_radix(hex_digits, 16).ok()?)?;
    (!c.is_control()).then_some(c)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fcd::{self, TableId};

    /// 測試用的小符號表。
    pub(crate) fn sample_texts() -> Vec<(u32, Vec<(String, u32)>)> {
        let list = vec![
            (list_key(0x001, 0, "，"), 0),
            (list_key(0x001, 1, "、"), 0),
            (list_key(0x001, 2, "……"), 0),
            (list_key(0x007, 0, "♥"), 0),
            (list_key(0x007, 1, "○"), 0),
            (list_key(0x010, 0, "😀"), FLAG_EMOJI),
            (list_key(0x010, 1, "❤️"), FLAG_EMOJI),
            (list_key(0x011, 0, "👍"), FLAG_EMOJI | FLAG_VARIANTS),
            (list_key(0x100, 0, "☃"), 0),
        ];
        let cats = vec![
            (cat_key(0x001, "標點"), KIND_CURATED),
            (cat_key(0x007, "幾何與圖形"), KIND_CURATED),
            (cat_key(0x010, "笑臉與情感"), KIND_EMOJI),
            (cat_key(0x011, "人物與身體"), KIND_EMOJI),
            (cat_key(0x100, "雜項符號"), KIND_BLOCK),
        ];
        let zh = vec![
            (name_key("，", "全形逗號", &["逗號"]), 0),
            (name_key("♥", "紅心", &["心", "撲克牌"]), 0),
            (name_key("❤️", "紅心", &["愛心", "心"]), 0),
            (name_key("😀", "露齒笑臉", &["笑", "臉"]), 0),
            (name_key("👍", "讚", &["大拇指", "手"]), 0),
            (name_key("💔", "心碎", &["心", "分手"]), 0),
        ];
        let en = vec![
            (name_key("♥", "heart suit", &["card", "heart"]), 0),
            (name_key("❤️", "red heart", &["heart", "love"]), 0),
            (name_key("😀", "grinning face", &["face", "grin"]), 0),
            (name_key("☃", "snowman", &[]), 0),
        ];
        let var = vec![
            (var_key("👍", 0, "👍🏻"), FLAG_EMOJI | 10 << 8),
            (var_key("👍", 1, "👍🏼"), FLAG_EMOJI | 10 << 8),
            (var_key("👍", 2, "👍🏽"), FLAG_EMOJI | 10 << 8),
        ];
        let probes = vec![(probe_key(6, "👍"), 0), (probe_key(10, "😀"), 0)];
        vec![(LIST_ID, list), (ZH_ID, zh), (EN_ID, en), (VAR_ID, var), (CAT_ID, cats), (PROBE_ID, probes)]
    }

    pub(crate) fn sample() -> Dict {
        let bytes = fcd::write_ext(&[(TableId::Cangjie3, vec![fcd::SourceEntry { code: "p".into(), text: "心".into(), freq: 1 }])], &sample_texts(), 0).unwrap();
        Dict::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn flags_and_skin_tones() {
        assert!(is_flag("🇹🇼"));
        assert!(is_flag("🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}"));
        assert!(!is_flag("🏴"));
        assert!(!is_flag("🏳️‍🌈"));
        assert_eq!(skin_tone_of("👍🏽"), Some(3));
        assert_eq!(skin_tone_of("🧑🏻‍🤝‍🧑🏿"), None);
        assert_eq!(skin_tone_of("👍"), None);
    }

    #[test]
    fn categories_and_lists() {
        let d = sample();
        let c = categories(&d);
        assert_eq!(c.len(), 5);
        assert_eq!(c[0], Category { id: 1, name: "標點", kind: KIND_CURATED });
        assert_eq!(c[4].kind, KIND_BLOCK);
        assert_eq!(category_symbols(&d, 1), [("，", 0), ("、", 0), ("……", 0)]);
        assert_eq!(category_symbols(&d, 0x11), [("👍", FLAG_EMOJI | FLAG_VARIANTS)]);
        assert!(category_symbols(&d, 0x99).is_empty());
        assert_eq!(flags_of(&d, "😀"), Some(FLAG_EMOJI));
        assert_eq!(flags_of(&d, "x"), None);
    }

    #[test]
    fn names_and_variants() {
        let d = sample();
        assert_eq!(zh_name(&d, "，"), Some("全形逗號"));
        assert_eq!(zh_name(&d, "☃"), None);
        assert_eq!(en_name(&d, "☃"), Some("snowman"));
        let v: Vec<&str> = variants(&d, "👍").into_iter().map(|(s, _)| s).collect();
        assert_eq!(v, ["👍🏻", "👍🏼", "👍🏽"]);
        assert_eq!(emoji_version(variants(&d, "👍")[0].1), 10);
        assert_eq!(probes(&d), [(6, "👍"), (10, "😀")]);
        assert!(variants(&d, "😀").is_empty());
        assert!(variants(&d, "").is_empty());
    }

    #[test]
    fn search_ranks_name_before_keyword() {
        let d = sample();
        // 「心」：名稱開頭為心的（心碎）> 名稱含心的（紅心）> 只有關鍵字有的。
        let r = search_zh(&d, &["心"]);
        assert_eq!(r[0], "💔");
        assert!(r.contains(&"♥") && r.contains(&"❤️"));
        assert!(!r.contains(&"😀"));
        // 交集。
        assert_eq!(search_zh(&d, &["心", "愛"]), ["❤️"]);
        assert!(search_zh(&d, &[]).is_empty());
        let r = search_en(&d, "hea");
        assert_eq!(r.len(), 2);
        assert_eq!(search_en(&d, "Red Heart"), ["❤️"]);
        assert_eq!(search_en(&d, "snow"), ["☃"]);
        assert!(search_en(&d, "eart").is_empty(), "英文只比對單字開頭");
    }

    #[test]
    fn name_key_truncates() {
        let long: Vec<String> = (0..100).map(|i| format!("關鍵字{i}")).collect();
        let refs: Vec<&str> = long.iter().map(String::as_str).collect();
        let k = name_key("♥", "紅心", &refs);
        assert!(k.len() <= 255);
        assert!(k.starts_with("♥\t紅心|關鍵字0"));
        assert!(!k.ends_with(KEYWORD_SEP));
    }

    #[test]
    fn code_points() {
        assert_eq!(from_code_point("2603"), Some('☃'));
        assert_eq!(from_code_point("1F600"), Some('😀'));
        assert_eq!(from_code_point("1f600"), Some('😀'));
        assert_eq!(from_code_point("D800"), None);
        assert_eq!(from_code_point("110000"), None);
        assert_eq!(from_code_point("0007"), None);
        assert_eq!(from_code_point(""), None);
        assert_eq!(from_code_point("xyz"), None);
    }
}
