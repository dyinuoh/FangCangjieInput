// SPDX-License-Identifier: GPL-3.0-or-later
//! 發音：輸入法送來的訊息格式，以及把訊息組成要唸的句子（加上字根、注音等學習說明）。
//! 與 Windows 無關，可單獨測試；合成與播放在 `speech`（只在 Windows 上編譯）。
//!
//! 訊息是一行 UTF-8：`版本<Tab>種類<Tab>文字`，版本目前為 1。
//! 種類：`commit`（送出）、`select`（組字區中選字）、`browse`（候選游標移動）、
//! `mode`（中英切換，文字為「中文」或「英文」）、`toggle`（快捷鍵切換發音，文字為「發音開」或「發音關」）、
//! `open`（工作列輸入指示器的右鍵選單要開視窗，文字為 `settings` 或 `speech`；不唸）、
//! `panel`、`symstate`（符號面板，見 [`crate::panel_msg`]）。

use fangcang_core::{radicals, Dict, TableId};

/// 訊息格式版本。
pub const PROTOCOL_VERSION: &str = "1";
/// 一則訊息最多唸幾個字（避免被拿來唸長篇文字）。
pub const MAX_CHARS: usize = 200;
/// 多音字最多唸幾個讀音。
pub const MAX_READINGS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Commit,
    Select,
    Browse,
    Mode,
    Toggle,
    Open,
    /// 開符號面板（見 [`crate::panel_msg`]）。
    Panel,
    /// 輸入法的符號表狀態（見 [`crate::panel_msg`]）。
    SymState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub kind: Kind,
    pub text: String,
}

/// 解析一則訊息；格式不對、版本不符或種類不明時回傳 `None`。
pub fn parse(line: &str) -> Option<Message> {
    let line = line.trim_end_matches(['\r', '\n']);
    let mut f = line.splitn(3, '\t');
    if f.next()? != PROTOCOL_VERSION {
        return None;
    }
    let kind = match f.next()? {
        "commit" => Kind::Commit,
        "select" => Kind::Select,
        "browse" => Kind::Browse,
        "mode" => Kind::Mode,
        "toggle" => Kind::Toggle,
        "open" => Kind::Open,
        "panel" => Kind::Panel,
        "symstate" => Kind::SymState,
        _ => return None,
    };
    Some(Message { kind, text: f.next()?.to_string() })
}

/// CJK 統一漢字（含擴充 A–F、相容字與〇）。
pub fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3007 | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// 只留下漢字（英文、數字、標點不唸），最多 [`MAX_CHARS`] 個字。
pub fn han_only(text: &str) -> String {
    text.chars().filter(|&c| is_han(c)).take(MAX_CHARS).collect()
}

/// 學習說明要唸什麼。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Learn {
    pub radicals: bool,
    pub zhuyin: bool,
    /// 目前使用中的單字碼表（三代或五代），查字根用。
    pub table: TableId,
}

/// 注音的唸法：注音符號照寫，聲調改成文字（例如 ㄇㄧㄥˊ → 「ㄇㄧㄥ 二聲」），
/// 因為語音引擎對單獨的聲調符號沒有固定唸法。
pub fn speakable_zhuyin(z: &str) -> String {
    let (light, rest) = match z.strip_prefix('˙') {
        Some(r) => (true, r),
        None => (false, z),
    };
    let mut body = String::new();
    let mut tone = if light { "輕聲" } else { "一聲" };
    for c in rest.chars() {
        match c {
            'ˊ' => tone = "二聲",
            'ˇ' => tone = "三聲",
            'ˋ' => tone = "四聲",
            '˙' => tone = "輕聲",
            c => body.push(c),
        }
    }
    format!("{body} {tone}")
}

/// 字根：先查目前的碼表，查不到再查另一套（例如五代才有的字）。
fn radicals_of(dict: &Dict, table: TableId, ch: &str) -> Option<String> {
    let other = if table == TableId::Cangjie5 { TableId::Cangjie3 } else { TableId::Cangjie5 };
    [table, other]
        .into_iter()
        .find_map(|t| dict.codes_of(t, ch).into_iter().next())
        .map(|code| radicals::to_radicals(&code))
}

/// 把訊息組成要唸的句子；沒有東西要唸時回傳 `None`。
/// `dict` 是系統詞庫（查字根與注音用）；沒有時就不加學習說明。
pub fn compose(msg: &Message, learn: Learn, dict: Option<&Dict>) -> Option<String> {
    let out = match msg.kind {
        // 固定的幾句，其他內容一律不唸。
        Kind::Mode => matches!(msg.text.as_str(), "中文" | "英文").then(|| msg.text.clone())?,
        Kind::Toggle => matches!(msg.text.as_str(), "發音開" | "發音關").then(|| msg.text.clone())?,
        Kind::Open | Kind::Panel | Kind::SymState => return None,
        Kind::Commit => han_only(&msg.text),
        Kind::Select | Kind::Browse => {
            let text = han_only(&msg.text);
            let mut parts = vec![text.clone()];
            // 學習說明只加在單字上；詞只唸詞本身。
            if let (Some(dict), true) = (dict, text.chars().count() == 1) {
                if learn.radicals {
                    parts.extend(radicals_of(dict, learn.table, &text));
                }
                if learn.zhuyin {
                    parts.extend(dict.zhuyin_of(&text).into_iter().take(MAX_READINGS).map(speakable_zhuyin));
                }
            }
            parts.join("，")
        }
    };
    (!out.is_empty()).then_some(out)
}

/// 碼表選項（HKCU\Software\FangCang\Tables）對應的單字碼表：1、3 為三代，2、4 為五代。
pub fn table_for_option(tables: u32) -> TableId {
    if matches!(tables, 2 | 4) {
        TableId::Cangjie5
    } else {
        TableId::Cangjie3
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fangcang_core::fcd::{write_ext, SourceEntry, LEXICON_ID, ZHUYIN_ID};

    fn dict() -> Dict {
        let se = |code: &str, text: &str| SourceEntry { code: code.into(), text: text.into(), freq: 1 };
        let tables = vec![
            (TableId::Cangjie3, vec![se("ab", "明"), se("mbwu", "電")]),
            (TableId::Cangjie5, vec![se("ab", "明"), se("bbb", "骨")]),
        ];
        let texts = vec![
            (LEXICON_ID, vec![("明".to_string(), 1)]),
            (
                ZHUYIN_ID,
                vec![
                    ("明\tㄇㄧㄥˊ".to_string(), 300),
                    ("行\tㄒㄧㄥˊ".to_string(), 300),
                    ("行\tㄏㄤˊ".to_string(), 200),
                    ("行\tㄏㄤˋ".to_string(), 1),
                    ("行\tㄒㄧㄥˋ".to_string(), 0),
                    ("的\t˙ㄉㄜ".to_string(), 300),
                ],
            ),
        ];
        Dict::from_bytes(&write_ext(&tables, &texts, 0).unwrap()).unwrap()
    }

    fn learn(radicals: bool, zhuyin: bool) -> Learn {
        Learn { radicals, zhuyin, table: TableId::Cangjie3 }
    }

    fn msg(kind: Kind, text: &str) -> Message {
        Message { kind, text: text.into() }
    }

    #[test]
    fn parses_messages() {
        assert_eq!(parse("1\tcommit\t中文abc\r\n"), Some(msg(Kind::Commit, "中文abc")));
        assert_eq!(parse("1\tbrowse\t明"), Some(msg(Kind::Browse, "明")));
        assert_eq!(parse("1\tmode\t中文"), Some(msg(Kind::Mode, "中文")));
        assert_eq!(parse("1\topen\tspeech"), Some(msg(Kind::Open, "speech")));
        assert_eq!(compose(&msg(Kind::Open, "speech"), learn(false, false), None), None);
        assert_eq!(parse("2\tcommit\t中"), None);
        assert_eq!(parse("1\tshout\t中"), None);
        assert_eq!(parse("1\tcommit"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn commit_reads_han_only() {
        let d = dict();
        let l = learn(true, true);
        assert_eq!(compose(&msg(Kind::Commit, "我用 Windows 11，打字。"), l, Some(&d)).as_deref(), Some("我用打字"));
        assert_eq!(compose(&msg(Kind::Commit, "abc 123，"), l, Some(&d)), None);
        // 送出時不加學習說明。
        assert_eq!(compose(&msg(Kind::Commit, "明"), l, Some(&d)).as_deref(), Some("明"));
        let long: String = std::iter::repeat('中').take(500).collect();
        assert_eq!(compose(&msg(Kind::Commit, &long), l, None).unwrap().chars().count(), MAX_CHARS);
    }

    #[test]
    fn fixed_phrases_only_for_mode_and_toggle() {
        let l = learn(false, false);
        assert_eq!(compose(&msg(Kind::Mode, "英文"), l, None).as_deref(), Some("英文"));
        assert_eq!(compose(&msg(Kind::Mode, "隨便什麼"), l, None), None);
        assert_eq!(compose(&msg(Kind::Toggle, "發音關"), l, None).as_deref(), Some("發音關"));
        assert_eq!(compose(&msg(Kind::Toggle, "中文"), l, None), None);
    }

    #[test]
    fn learning_adds_radicals_and_zhuyin_to_single_chars() {
        let d = dict();
        let m = msg(Kind::Browse, "明");
        assert_eq!(compose(&m, learn(false, false), Some(&d)).as_deref(), Some("明"));
        assert_eq!(compose(&m, learn(true, false), Some(&d)).as_deref(), Some("明，日月"));
        assert_eq!(compose(&m, learn(false, true), Some(&d)).as_deref(), Some("明，ㄇㄧㄥ 二聲"));
        assert_eq!(compose(&m, learn(true, true), Some(&d)).as_deref(), Some("明，日月，ㄇㄧㄥ 二聲"));
        // 多音字：常用的在前，最多三個。
        assert_eq!(
            compose(&msg(Kind::Select, "行"), learn(false, true), Some(&d)).as_deref(),
            Some("行，ㄒㄧㄥ 二聲，ㄏㄤ 二聲，ㄏㄤ 四聲")
        );
        // 只有五代有的字，三代模式也查得到字根。
        assert_eq!(compose(&msg(Kind::Browse, "骨"), learn(true, false), Some(&d)).as_deref(), Some("骨，月月月"));
        // 查不到的就只唸字。
        assert_eq!(compose(&msg(Kind::Browse, "龘"), learn(true, true), Some(&d)).as_deref(), Some("龘"));
        // 詞不加說明；沒有詞庫也不加。
        assert_eq!(compose(&msg(Kind::Browse, "明電"), learn(true, true), Some(&d)).as_deref(), Some("明電"));
        assert_eq!(compose(&m, learn(true, true), None).as_deref(), Some("明"));
    }

    #[test]
    fn zhuyin_tones() {
        assert_eq!(speakable_zhuyin("ㄓㄨㄥ"), "ㄓㄨㄥ 一聲");
        assert_eq!(speakable_zhuyin("ㄇㄧㄥˊ"), "ㄇㄧㄥ 二聲");
        assert_eq!(speakable_zhuyin("ㄏㄠˇ"), "ㄏㄠ 三聲");
        assert_eq!(speakable_zhuyin("ㄕˋ"), "ㄕ 四聲");
        assert_eq!(speakable_zhuyin("˙ㄉㄜ"), "ㄉㄜ 輕聲");
        assert_eq!(speakable_zhuyin("ㄏㄨㄛ˙"), "ㄏㄨㄛ 輕聲");
    }

    #[test]
    fn table_option_mapping() {
        assert_eq!(table_for_option(1), TableId::Cangjie3);
        assert_eq!(table_for_option(2), TableId::Cangjie5);
        assert_eq!(table_for_option(3), TableId::Cangjie3);
        assert_eq!(table_for_option(4), TableId::Cangjie5);
        assert_eq!(table_for_option(0), TableId::Cangjie3);
    }
}
