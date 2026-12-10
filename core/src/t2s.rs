// SPDX-License-Identifier: GPL-3.0-or-later
//! 打繁出簡：把繁體（台灣）轉成簡體，作法同 OpenCC 的 `tw2s`／`tw2sp`。
//!
//! 轉換表在系統詞庫的文字表 [`T2S_ID`]，鍵是「層級代號＋繁\u{1f}簡」（值不用）：
//!
//! | 代號 | 層級 | 來源（OpenCC 字典） |
//! | --- | --- | --- |
//! | `v` | 第一階段：台灣字形 → OpenCC 標準字形 | `TWVariantsRevPhrases`、`TWVariants`（反向） |
//! | `p` | 第一階段（選項「大陸用語」）：台灣用詞 → 大陸用詞（仍是繁體） | `TWPhrasesRev` |
//! | `s` | 第二階段：繁 → 簡 | `TSPhrases`、`TSCharacters` |
//! | `r` | 簡體專用字（簡 → 繁），手動加詞時檢查用 | 由 `s` 層算出 |
//!
//! 每個階段都是「最長詞優先」比對：從左到右，每個位置找最長的鍵，找不到就原字照抄。
//! 第二階段的比對跨過第一階段的分段（例如「看」「著」第一階段各自照抄，第二階段整個對到「看著」）。
//!
//! 轉換結果分成 [`Piece`]：每一塊記得對到原文的哪幾個字，組字區用它把轉換結果分回各段。

use crate::fcd::{Dict, FOLLOW_SEP, T2S_ID};

/// 第一階段：台灣字形。
pub const TAG_VARIANT: char = 'v';
/// 第一階段：台灣用詞 → 大陸用詞。
pub const TAG_TW_PHRASE: char = 'p';
/// 第二階段：繁 → 簡。
pub const TAG_TS: char = 's';
/// 簡體專用字 → 繁。
pub const TAG_SIMPLIFIED: char = 'r';
/// 轉換表的鍵最長幾個字（OpenCC 的詞最長 13 字）。
pub const MAX_KEY_CHARS: usize = 16;

/// 轉換表的鍵。
pub fn key(tag: char, from: &str, to: &str) -> String {
    format!("{tag}{from}{FOLLOW_SEP}{to}")
}

/// 轉換結果的一塊：原文第 start..end 個字（以 char 計）轉成 out。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub start: usize,
    pub end: usize,
    pub out: String,
}

/// 詞庫有沒有轉換表（舊版詞庫沒有，打繁出簡就不轉）。
pub fn available(dict: &Dict) -> bool {
    dict.has_text_table(T2S_ID)
}

fn lookup(dict: &Dict, tags: &[char], s: &str) -> Option<String> {
    for &t in tags {
        let prefix = format!("{t}{s}{FOLLOW_SEP}");
        if let Some((rest, _)) = dict.text_prefix(T2S_ID, &prefix).into_iter().next() {
            return Some(rest.to_string());
        }
    }
    None
}

/// 最長詞優先比對。
fn fmm(dict: &Dict, tags: &[char], chars: &[char]) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut buf = String::new();
    'outer: while i < chars.len() {
        let max = MAX_KEY_CHARS.min(chars.len() - i);
        for len in (1..=max).rev() {
            buf.clear();
            buf.extend(&chars[i..i + len]);
            if let Some(o) = lookup(dict, tags, &buf) {
                out.push(Piece { start: i, end: i + len, out: o });
                i += len;
                continue 'outer;
            }
        }
        out.push(Piece { start: i, end: i + 1, out: chars[i].to_string() });
        i += 1;
    }
    out
}

/// 轉換整串文字。`tw_phrases`：台灣用詞也換成大陸用詞。
/// 回傳的各塊依原文順序、不重疊、涵蓋全部原文。詞庫沒有轉換表時原樣回傳（逐字）。
pub fn convert(dict: &Dict, text: &str, tw_phrases: bool) -> Vec<Piece> {
    let chars: Vec<char> = text.chars().collect();
    if !available(dict) {
        return chars.iter().enumerate().map(|(i, c)| Piece { start: i, end: i + 1, out: c.to_string() }).collect();
    }
    let stage1: &[char] = if tw_phrases { &[TAG_TW_PHRASE, TAG_VARIANT] } else { &[TAG_VARIANT] };
    let p1 = fmm(dict, stage1, &chars);
    // 第一階段的結果串起來，記得每個字來自哪一塊。
    let mut s1: Vec<char> = Vec::with_capacity(chars.len());
    let mut owner: Vec<usize> = Vec::with_capacity(chars.len());
    for (k, p) in p1.iter().enumerate() {
        for c in p.out.chars() {
            s1.push(c);
            owner.push(k);
        }
    }
    let mut out: Vec<Piece> = Vec::new();
    for q in fmm(dict, &[TAG_TS], &s1) {
        let start = p1[owner[q.start]].start;
        let end = p1[owner[q.end - 1]].end;
        match out.last_mut() {
            // 第一階段的一塊被第二階段拆開（例如「部落格」→「博客」再逐字轉）：併回同一塊。
            Some(last) if start < last.end => {
                last.end = last.end.max(end);
                last.out.push_str(&q.out);
            }
            _ => out.push(Piece { start, end, out: q.out }),
        }
    }
    out
}

/// 轉換整串文字，只要結果。
pub fn convert_str(dict: &Dict, text: &str, tw_phrases: bool) -> String {
    convert(dict, text, tw_phrases).into_iter().map(|p| p.out).collect()
}

/// 轉換 `text`，並把前文 `context`（已經送出的繁體字）一起比對，只回傳 `text` 的部分。
/// 組字區關閉、逐字送出時用：「看」送出後再打「著」，也能對到「看著」→「看着」。
/// 前文已經送出改不了，所以跨前文的詞只取屬於 `text` 的那幾個字。
/// `text` 自己開頭就是一個詞時（例如前文「看」、再打「著作」），以 `text` 自己的詞為準。
pub fn convert_after(dict: &Dict, context: &str, text: &str, tw_phrases: bool) -> String {
    let alone = convert(dict, text, tw_phrases);
    if context.is_empty() || alone.first().is_none_or(|p| p.end - p.start > 1) {
        return alone.into_iter().map(|p| p.out).collect();
    }
    let n0 = context.chars().count();
    let full: Vec<char> = context.chars().chain(text.chars()).collect();
    let mut out = String::new();
    for p in convert(dict, &full.iter().collect::<String>(), tw_phrases) {
        if p.end <= n0 {
            continue;
        }
        if p.start >= n0 {
            out.push_str(&p.out);
            continue;
        }
        // 跨前文的一塊：字數不變時逐字對應，取後面屬於 text 的字；否則 text 的部分單獨轉。
        let src_len = p.end - p.start;
        let mine = p.end - n0;
        if p.out.chars().count() == src_len {
            out.extend(p.out.chars().skip(src_len - mine));
        } else {
            let part: String = full[n0..p.end].iter().collect();
            out.push_str(&convert_str(dict, &part, tw_phrases));
        }
    }
    out
}

/// 文字裡第一個簡體專用字（例如「们」「发」）；沒有時回傳 None。
pub fn first_simplified(dict: &Dict, text: &str) -> Option<char> {
    if !available(dict) {
        return None;
    }
    text.chars().find(|c| {
        let mut b = [0u8; 4];
        lookup(dict, &[TAG_SIMPLIFIED], c.encode_utf8(&mut b)).is_some()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fcd::tests::sample_dict_ext;

    /// 測試用的轉換表（取自 OpenCC 的條目）。
    pub(crate) fn t2s_entries() -> Vec<(String, u32)> {
        let rows: &[(char, &str, &str)] = &[
            ('s', "們", "们"),
            ('s', "電", "电"),
            ('s', "腦", "脑"),
            ('s', "灣", "湾"),
            ('s', "從", "从"),
            ('s', "頭", "头"),
            ('s', "髮", "发"),
            ('s', "發", "发"),
            ('s', "乾", "干"),
            ('s', "後", "后"),
            ('s', "體", "体"),
            ('s', "軟", "软"),
            ('s', "鳥", "鸟"),
            ('s', "說", "说"),
            ('s', "乾隆", "乾隆"),
            ('s', "看著", "看着"),
            ('s', "著作", "著作"),
            ('s', "計畫", "计划"),
            ('s', "畫", "画"),
            ('s', "計", "计"),
            ('s', "臺", "台"),
            ('v', "着", "著"),
            ('p', "軟體", "軟件"),
            ('p', "部落格", "博客"),
            ('r', "们", "們"),
            ('r', "发", "發"),
            ('r', "电", "電"),
        ];
        rows.iter().map(|(t, a, b)| (key(*t, a, b), 0)).collect()
    }

    fn dict() -> Dict {
        sample_dict_ext(vec![(T2S_ID, t2s_entries())])
    }

    #[test]
    fn converts_by_longest_phrase() {
        let d = dict();
        assert_eq!(convert_str(&d, "我們的電腦", false), "我们的电脑");
        assert_eq!(convert_str(&d, "頭髮很乾", false), "头发很干");
        assert_eq!(convert_str(&d, "乾隆", false), "乾隆");
        assert_eq!(convert_str(&d, "看著", false), "看着");
        assert_eq!(convert_str(&d, "著作", false), "著作");
        assert_eq!(convert_str(&d, "著", false), "著");
        assert_eq!(convert_str(&d, "計畫", false), "计划");
        assert_eq!(convert_str(&d, "臺灣，ABC！", false), "台湾，ABC！");
    }

    #[test]
    fn taiwan_phrases_are_optional() {
        let d = dict();
        assert_eq!(convert_str(&d, "軟體", false), "软体");
        assert_eq!(convert_str(&d, "軟體", true), "软件");
        assert_eq!(convert_str(&d, "我的部落格", true), "我的博客");
        // 台灣字形先換成標準字形再轉。
        assert_eq!(convert_str(&d, "看着", false), "看着");
    }

    #[test]
    fn pieces_map_back_to_source() {
        let d = dict();
        let p = convert(&d, "看著我們", false);
        assert_eq!(
            p,
            vec![
                Piece { start: 0, end: 2, out: "看着".into() },
                Piece { start: 2, end: 3, out: "我".into() },
                Piece { start: 3, end: 4, out: "们".into() },
            ]
        );
        // 字數改變的詞：整個詞一塊。
        let p = convert(&d, "部落格好", true);
        assert_eq!(p[0], Piece { start: 0, end: 3, out: "博客".into() });
        assert_eq!(p[1], Piece { start: 3, end: 4, out: "好".into() });
    }

    #[test]
    fn context_affects_only_new_text() {
        let d = dict();
        assert_eq!(convert_after(&d, "看", "著", false), "着");
        assert_eq!(convert_after(&d, "", "著", false), "著");
        assert_eq!(convert_after(&d, "乾", "隆", false), "隆");
        assert_eq!(convert_after(&d, "我", "們", false), "们");
        assert_eq!(convert_after(&d, "部落", "格", true), "格");
        // 新打的字自己開頭就是詞：不跟前文合。
        assert_eq!(convert_after(&d, "看", "著作", false), "著作");
        assert_eq!(convert_after(&d, "看", "著我", false), "着我");
    }

    #[test]
    fn finds_simplified_chars() {
        let d = dict();
        assert_eq!(first_simplified(&d, "我们"), Some('们'));
        assert_eq!(first_simplified(&d, "我們"), None);
    }

    #[test]
    fn without_table_text_is_unchanged() {
        let d = crate::fcd::tests::sample_dict();
        assert!(!available(&d));
        assert_eq!(convert_str(&d, "我們", true), "我們");
        assert_eq!(first_simplified(&d, "们"), None);
    }
}
