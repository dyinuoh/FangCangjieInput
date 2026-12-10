// SPDX-License-Identifier: GPL-3.0-or-later
//! 使用者學習（M3）。規則見 docs/design/選詞系統設計-v0.1.md「使用者學習」。
//!
//! 資料流：
//! - 各行程的引擎把學習事件寫成文字行（[`Event::to_line`]），由文字服務附加到
//!   `journal\<pid>.log`；同時更新自己記憶體裡的 [`UserData`]，所以學到的東西在同一個程式裡立刻生效。
//! - 方倉助手定時合併所有 journal 到 user.db，再產生 user.snap（與 system.fcd 同格式）。
//! - 引擎載入新的 user.snap 時，丟掉快照已涵蓋（時間早於快照）的記憶體紀錄，避免重複計分。
//!
//! 只學中文：事件裡的字詞一律是漢字，碼一律是 a–z。

use std::collections::HashMap;
use std::sync::Arc;

use crate::fcd::{
    Dict, TableId, FOLLOW_ID, FOLLOW_SEP, LEXICON_ID, MAX_CODE_LEN, RECENT_SYMBOLS_ID, RUNS_ID, SYMBOL_PREFS_ID, USAGE_ID,
};
use crate::wordcode::{word_code, Rule};

/// 學習加成的半衰期：30 天。
pub const HALF_LIFE_SECS: f64 = 30.0 * 86400.0;
/// 自動造詞：同一串字在幾天內出現第二次。
pub const RUN_WINDOW_SECS: u64 = 14 * 86400;
/// 自動造詞：逐字打的字之間最多停頓多久（毫秒）。
pub const RUN_GAP_MS: u64 = 3000;
/// 自動造詞的長度範圍。
pub const MIN_RUN: usize = 2;
pub const MAX_RUN: usize = 4;
/// 使用者詞的預設頻率（與系統詞頻同一尺度；「中文」約 1960）。
pub const USER_WORD_FREQ: u32 = 1000;
/// 每一分學習加成相當於頻率乘上 e^1.4 ≈ 4 倍。
pub const USAGE_WEIGHT: f64 = 1.4;
/// 一個字最多有幾個碼參與算詞碼（多碼字的組合數上限）。
const MAX_CODE_COMBOS: usize = 8;

pub fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// 全是漢字、長度合理（1～8 字）的字串才學。
pub fn learnable(s: &str) -> bool {
    let n = s.chars().count();
    (1..=8).contains(&n) && s.chars().all(is_han)
}

fn valid_code(c: &str) -> bool {
    (1..=MAX_CODE_LEN).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase())
}

/// 手動加詞的長度範圍。
pub const MIN_WORD: usize = 2;
pub const MAX_WORD: usize = 8;

/// 可以加成使用者詞的字串：2～8 個漢字。
pub fn word_ok(s: &str) -> bool {
    (MIN_WORD..=MAX_WORD).contains(&s.chars().count()) && s.chars().all(is_han)
}

/// 單字碼表的簡易（速成）版本。
pub fn quick_table(base: TableId) -> TableId {
    if base == TableId::Cangjie5 {
        TableId::Quick5
    } else {
        TableId::Quick3
    }
}

/// 倉頡碼的簡易碼：首碼加尾碼（一碼的字只有一碼）。
pub fn quick_code(code: &str) -> String {
    let b = code.as_bytes();
    match b.len() {
        0 => String::new(),
        1 => code.to_string(),
        n => [b[0] as char, b[n - 1] as char].iter().collect(),
    }
}

/// 所有可能出現的單字碼表（主碼表與簡易），算使用者詞碼時逐一處理。
pub const CHAR_TABLES: [TableId; 4] = [TableId::Cangjie3, TableId::Cangjie5, TableId::Quick3, TableId::Quick5];

/// 某個單字碼表的「上次選擇」表代號（學習記錄裡的 3、5、13、15）。
pub fn last_choice_table(tag: u8) -> TableId {
    match tag {
        5 => TableId::LastChoice5,
        13 => TableId::LastChoiceQ3,
        15 => TableId::LastChoiceQ5,
        _ => TableId::LastChoice3,
    }
}

fn valid_tag(tag: u8) -> bool {
    matches!(tag, 3 | 5 | 13 | 15)
}

/// 分數從 `from` 秒衰減到 `to` 秒。
pub fn decay(score: f64, from_secs: u64, to_secs: u64) -> f64 {
    if to_secs <= from_secs {
        return score;
    }
    score * 0.5f64.powf((to_secs - from_secs) as f64 / HALF_LIFE_SECS)
}

/// 單字碼表在學習記錄裡的寫法：三代 3、五代 5、簡易（三代）13、簡易（五代）15。
pub fn table_tag(t: TableId) -> u8 {
    match t {
        TableId::Cangjie5 => 5,
        TableId::Quick3 => 13,
        TableId::Quick5 => 15,
        _ => 3,
    }
}

/// 學習記錄的一筆事件。一行一筆，欄位以 Tab 分隔，第一欄是 Unix 毫秒。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// 從候選窗手動選了某個字詞（不是直接用空白送出首選）：`ms p 碼表 碼 字詞`，
    /// 碼表是 3、5、13（簡易三代）或 15（簡易五代）。
    Pick { ms: u64, table: u8, code: String, text: String },
    /// 在 prev 之後接著選了 next（聯想詞或手動選字）：`ms f 前 後`。
    Follow { ms: u64, prev: String, next: String },
    /// 逐字連打的 2～4 個字：`ms r 字串`。
    Run { ms: u64, text: String },
    /// 使用者以 Ctrl+Alt+= 手動加的詞：`ms w 詞`。
    Word { ms: u64, text: String },
    /// 從符號表選了一個符號：`ms s 符號`。
    Symbol { ms: u64, text: String },
    /// 換了偏好膚色（0 是預設的黃色，1–5 是由淺到深）：`ms t 膚色`。
    SkinTone { ms: u64, tone: u8 },
}

/// 最近使用的符號最多記幾個。
pub const MAX_RECENT_SYMBOLS: usize = 36;
/// 符號偏好表（[`SYMBOL_PREFS_ID`]）裡偏好膚色的鍵。
pub const PREF_SKIN_TONE: &str = "tone";
/// 膚色只有 0–5。
pub const MAX_SKIN_TONE: u8 = 5;

/// 可以記成「最近使用」的符號：不是空的、沒有控制字元、不超過 16 個字元（最長的 emoji 序列約 10 個）。
pub fn symbol_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 16 && !s.chars().any(char::is_control)
}

impl Event {
    pub fn ms(&self) -> u64 {
        match self {
            Event::Pick { ms, .. }
            | Event::Follow { ms, .. }
            | Event::Run { ms, .. }
            | Event::Word { ms, .. }
            | Event::Symbol { ms, .. }
            | Event::SkinTone { ms, .. } => *ms,
        }
    }

    pub fn to_line(&self) -> String {
        match self {
            Event::Pick { ms, table, code, text } => format!("{ms}\tp\t{table}\t{code}\t{text}\n"),
            Event::Follow { ms, prev, next } => format!("{ms}\tf\t{prev}\t{next}\n"),
            Event::Run { ms, text } => format!("{ms}\tr\t{text}\n"),
            Event::Word { ms, text } => format!("{ms}\tw\t{text}\n"),
            Event::Symbol { ms, text } => format!("{ms}\ts\t{text}\n"),
            Event::SkinTone { ms, tone } => format!("{ms}\tt\t{tone}\n"),
        }
    }

    /// 解析一行；格式不對或內容不合規則（非漢字、碼不對）時回傳 None。
    pub fn parse(line: &str) -> Option<Event> {
        let f: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
        let ms: u64 = f.first()?.parse().ok()?;
        let ev = match (f.get(1).copied()?, f.len()) {
            ("p", 5) => {
                let table: u8 = f[2].parse().ok()?;
                if !valid_tag(table) || !valid_code(f[3]) || !learnable(f[4]) {
                    return None;
                }
                Event::Pick { ms, table, code: f[3].into(), text: f[4].into() }
            }
            ("f", 4) if learnable(f[2]) && learnable(f[3]) => Event::Follow { ms, prev: f[2].into(), next: f[3].into() },
            ("r", 3) if learnable(f[2]) && (MIN_RUN..=MAX_RUN).contains(&f[2].chars().count()) => {
                Event::Run { ms, text: f[2].into() }
            }
            ("w", 3) if word_ok(f[2]) => Event::Word { ms, text: f[2].into() },
            ("s", 3) if symbol_ok(f[2]) => Event::Symbol { ms, text: f[2].into() },
            ("t", 3) => {
                let tone: u8 = f[2].parse().ok()?;
                if tone > MAX_SKIN_TONE {
                    return None;
                }
                Event::SkinTone { ms, tone }
            }
            _ => return None,
        };
        Some(ev)
    }
}

/// 單字碼表對應的構詞碼表。
pub fn stem_table(table: TableId) -> Option<TableId> {
    match table {
        TableId::Cangjie3 => Some(TableId::Stem3),
        TableId::Cangjie5 => Some(TableId::Stem5),
        _ => None,
    }
}

/// 可以拿來算詞碼的單字碼：x、z 開頭的難字碼不用（同 cangjie5.dict.yaml 的 exclude_patterns）。
pub fn word_part_ok(code: &str) -> bool {
    !code.starts_with('x') && !code.starts_with('z')
}

/// 一個字算詞碼用的碼：有構詞碼就用構詞碼，否則用單字碼（不含難字碼）。
pub fn char_word_codes(dict: &Dict, table: TableId, ch: &str) -> Vec<String> {
    if let Some(st) = stem_table(table) {
        let stems = dict.codes_of(st, ch);
        if !stems.is_empty() {
            return stems;
        }
    }
    let mut v: Vec<String> = dict.codes_of(table, ch).into_iter().filter(|c| word_part_ok(c)).collect();
    v.sort_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
    v.dedup();
    v
}

/// 以各字的碼算出一個詞在某個單字碼表下的詞碼（多碼字取各種組合）：(詞碼表, 碼)。
/// 倉頡碼表算兩種構詞規則；簡易碼表是連打各字的簡易碼（最長 6 碼，太長的不收）。
pub fn word_codes_for(dict: &Dict, table: TableId, word: &str) -> Vec<(TableId, String)> {
    let mut combos: Vec<Vec<String>> = vec![Vec::new()];
    for c in word.chars() {
        let mut buf = [0u8; 4];
        let codes = char_word_codes(dict, table, c.encode_utf8(&mut buf));
        if codes.is_empty() {
            return Vec::new();
        }
        let mut next = Vec::new();
        for combo in &combos {
            for code in &codes {
                if next.len() < MAX_CODE_COMBOS {
                    let mut v = combo.clone();
                    v.push(code.clone());
                    next.push(v);
                }
            }
        }
        combos = next;
    }
    let mut out = Vec::new();
    for combo in &combos {
        let refs: Vec<&str> = combo.iter().map(String::as_str).collect();
        for (wt, code) in codes_from_parts(table, &refs) {
            if !out.contains(&(wt, code.clone())) {
                out.push((wt, code));
            }
        }
    }
    out
}

/// 由各字（某個單字碼表的）碼算出詞碼：(詞碼表, 碼)。
pub fn codes_from_parts(table: TableId, parts: &[&str]) -> Vec<(TableId, String)> {
    if parts.len() < 2 {
        return Vec::new();
    }
    if matches!(table, TableId::Quick3 | TableId::Quick5) {
        let code: String = parts.concat();
        if code.len() > MAX_CODE_LEN || !valid_code(&code) {
            return Vec::new();
        }
        return vec![(words_table(table, Rule::FirstLast4), code)];
    }
    let mut out = Vec::new();
    for rule in [Rule::FirstLast4, Rule::Rime5] {
        if let Some(code) = word_code(parts, rule) {
            out.push((words_table(table, rule), code));
        }
    }
    out
}

/// 詞碼表代號：單字碼表與構詞規則（簡易不分規則）。
pub fn words_table(table: TableId, rule: Rule) -> TableId {
    match (table, rule) {
        (TableId::Quick3, _) => TableId::QuickWords3,
        (TableId::Quick5, _) => TableId::QuickWords5,
        (TableId::Cangjie5, Rule::FirstLast4) => TableId::Words5R1,
        (TableId::Cangjie5, Rule::Rime5) => TableId::Words5R2,
        (_, Rule::FirstLast4) => TableId::Words3R1,
        (_, Rule::Rime5) => TableId::Words3R2,
    }
}

/// 手動加詞的結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddWord {
    /// 新加入。
    Added,
    /// 本來就有（系統詞或使用者詞）。
    Exists,
    /// 不是 2～8 個漢字。
    Invalid,
    /// 私密欄位，不加。
    Private,
    /// 含有簡體字（打繁出簡時從文件選取的字）；詞庫是繁體，要用繁體加。
    Simplified,
}

/// 引擎看到的使用者資料：最近一次載入的快照，加上之後在這個行程裡學到的東西。
#[derive(Default)]
pub struct UserData {
    snap: Option<Arc<Dict>>,
    usage: HashMap<String, (f64, u64)>,
    last: HashMap<(u8, String), (String, u64)>,
    follow: HashMap<(String, String), (f64, u64)>,
    /// 這個行程裡新造的詞：詞 → 學到的時間。
    words: HashMap<String, u64>,
    /// (詞碼表, 碼) → 詞。
    word_codes: HashMap<(TableId, String), Vec<String>>,
    /// 只出現過一次的連打字串 → 時間。
    runs: HashMap<String, u64>,
    /// 這個行程裡用過的符號與時間，新的在前。
    symbols: Vec<(String, u64)>,
    /// 這個行程裡換過的偏好膚色與時間。
    tone: Option<(u8, u64)>,
}

impl UserData {
    /// 換上新的快照，丟掉快照已涵蓋的記憶體紀錄。
    pub fn set_snapshot(&mut self, snap: Option<Arc<Dict>>) {
        let cutoff = snap.as_ref().map_or(0, |s| s.stamp() as u64 * 1000);
        self.snap = snap;
        self.usage.retain(|_, (_, ms)| *ms > cutoff);
        self.last.retain(|_, (_, ms)| *ms > cutoff);
        self.follow.retain(|_, (_, ms)| *ms > cutoff);
        self.runs.retain(|_, ms| *ms > cutoff);
        self.symbols.retain(|(_, ms)| *ms > cutoff);
        self.tone = self.tone.filter(|(_, ms)| *ms > cutoff);
        let words = &mut self.words;
        words.retain(|_, ms| *ms > cutoff);
        self.word_codes.retain(|_, v| {
            v.retain(|w| words.contains_key(w));
            !v.is_empty()
        });
    }

    pub fn snapshot(&self) -> Option<&Arc<Dict>> {
        self.snap.as_ref()
    }

    /// 最近使用的符號，新的在前：這個行程用過的加上快照裡的（其他程式用過的）。
    pub fn recent_symbols(&self) -> Vec<String> {
        let mut all: Vec<(u64, bool, String)> =
            self.symbols.iter().map(|(s, ms)| (*ms, true, s.clone())).collect();
        if let Some(snap) = &self.snap {
            all.extend(snap.text_entries(RECENT_SYMBOLS_ID).into_iter().map(|(s, secs)| (secs as u64 * 1000, false, s.to_string())));
        }
        // 時間新的在前；同一時間記憶體裡的優先。
        all.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        let mut out: Vec<String> = Vec::new();
        for (_, _, s) in all {
            if !out.contains(&s) {
                out.push(s);
                if out.len() >= MAX_RECENT_SYMBOLS {
                    break;
                }
            }
        }
        out
    }

    /// 用了一個符號：移到最近使用的最前面，回傳要寫進學習記錄的事件。
    pub fn use_symbol(&mut self, text: &str, now_ms: u64) -> Option<Event> {
        if !symbol_ok(text) {
            return None;
        }
        self.symbols.retain(|(s, _)| s != text);
        self.symbols.insert(0, (text.to_string(), now_ms));
        self.symbols.truncate(MAX_RECENT_SYMBOLS);
        Some(Event::Symbol { ms: now_ms, text: text.to_string() })
    }

    /// 偏好膚色（0 是預設的黃色）。
    pub fn skin_tone(&self) -> u8 {
        if let Some((t, _)) = self.tone {
            return t;
        }
        self.snap
            .as_ref()
            .and_then(|s| s.text_value(SYMBOL_PREFS_ID, PREF_SKIN_TONE))
            .map_or(0, |v| v.min(MAX_SKIN_TONE as u32) as u8)
    }

    /// 換偏好膚色；和原本一樣時不產生事件。
    pub fn set_skin_tone(&mut self, tone: u8, now_ms: u64) -> Option<Event> {
        if tone > MAX_SKIN_TONE || tone == self.skin_tone() {
            return None;
        }
        self.tone = Some((tone, now_ms));
        Some(Event::SkinTone { ms: now_ms, tone })
    }

    fn snap_secs(&self) -> u64 {
        self.snap.as_ref().map_or(0, |s| s.stamp() as u64)
    }

    /// 學習加成（約等於衰減後的選用次數）。
    pub fn usage(&self, text: &str, now_ms: u64) -> f64 {
        let now = now_ms / 1000;
        let snap = self
            .snap
            .as_ref()
            .and_then(|s| s.text_value(USAGE_ID, text))
            .map_or(0.0, |v| decay(v as f64 / 1000.0, self.snap_secs(), now));
        let mem = self.usage.get(text).map_or(0.0, |(s, ms)| decay(*s, ms / 1000, now));
        snap + mem
    }

    pub fn last_choice(&self, table: TableId, code: &str) -> Option<String> {
        let tag = table_tag(table);
        if let Some((t, _)) = self.last.get(&(tag, code.to_string())) {
            return Some(t.clone());
        }
        let lt = last_choice_table(tag);
        self.snap.as_ref().and_then(|s| s.lookup(lt, code).first().map(|c| c.text.to_string()))
    }

    /// 使用者詞的頻率；不是使用者詞時回傳 None。
    pub fn word_freq(&self, text: &str) -> Option<u32> {
        if self.words.contains_key(text) {
            return Some(USER_WORD_FREQ);
        }
        self.snap.as_ref().and_then(|s| s.text_value(LEXICON_ID, text))
    }

    /// 某個詞碼的使用者詞（詞、頻率）。
    pub fn words_for_code(&self, words_table: TableId, code: &str) -> Vec<(String, u32)> {
        let mut out: Vec<(String, u32)> = self
            .snap
            .as_ref()
            .map(|s| s.lookup(words_table, code).into_iter().map(|c| (c.text.to_string(), c.freq)).collect())
            .unwrap_or_default();
        if let Some(v) = self.word_codes.get(&(words_table, code.to_string())) {
            for w in v {
                if !out.iter().any(|(t, _)| t == w) {
                    out.push((w.clone(), USER_WORD_FREQ));
                }
            }
        }
        out
    }

    /// 在 prev 之後曾接著選的字詞，分數高的先。
    pub fn follows(&self, prev: &str, now_ms: u64) -> Vec<(String, f64)> {
        let now = now_ms / 1000;
        let mut out: Vec<(String, f64)> = Vec::new();
        if let Some(s) = &self.snap {
            for (next, v) in s.text_prefix(FOLLOW_ID, &format!("{prev}{FOLLOW_SEP}")) {
                out.push((next.to_string(), decay(v as f64 / 1000.0, self.snap_secs(), now)));
            }
        }
        for ((p, n), (score, ms)) in &self.follow {
            if p == prev {
                let s = decay(*score, ms / 1000, now);
                match out.iter_mut().find(|(t, _)| t == n) {
                    Some(x) => x.1 += s,
                    None => out.push((n.clone(), s)),
                }
            }
        }
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// 以 prefix 開頭的使用者詞，取剩下的部分。
    pub fn continuations(&self, prefix: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .snap
            .as_ref()
            .map(|s| s.text_prefix(LEXICON_ID, prefix).into_iter().map(|(t, _)| t.to_string()).collect())
            .unwrap_or_default();
        for w in self.words.keys() {
            if let Some(rest) = w.strip_prefix(prefix) {
                if !rest.is_empty() && !out.iter().any(|x| x == rest) {
                    out.push(rest.to_string());
                }
            }
        }
        out
    }

    fn run_seen(&self, text: &str, now_ms: u64) -> bool {
        let window = RUN_WINDOW_SECS * 1000;
        if self.runs.get(text).is_some_and(|&ms| now_ms.saturating_sub(ms) <= window) {
            return true;
        }
        self.snap
            .as_ref()
            .and_then(|s| s.text_value(RUNS_ID, text))
            .is_some_and(|secs| now_ms.saturating_sub(secs as u64 * 1000) <= window)
    }

    // ---- 學習（同時回傳要寫進學習記錄的事件） ----

    pub fn pick(&mut self, table: TableId, code: &str, text: &str, now_ms: u64) -> Option<Event> {
        if !learnable(text) || !valid_code(code) {
            return None;
        }
        let e = self.usage.entry(text.to_string()).or_insert((0.0, now_ms));
        *e = (decay(e.0, e.1 / 1000, now_ms / 1000) + 1.0, now_ms);
        self.last.insert((table_tag(table), code.to_string()), (text.to_string(), now_ms));
        Some(Event::Pick { ms: now_ms, table: table_tag(table), code: code.into(), text: text.into() })
    }

    pub fn follow(&mut self, prev: &str, next: &str, now_ms: u64) -> Option<Event> {
        if !learnable(prev) || !learnable(next) {
            return None;
        }
        let e = self.follow.entry((prev.to_string(), next.to_string())).or_insert((0.0, now_ms));
        *e = (decay(e.0, e.1 / 1000, now_ms / 1000) + 1.0, now_ms);
        Some(Event::Follow { ms: now_ms, prev: prev.into(), next: next.into() })
    }

    /// 逐字連打了一串字。第二次出現（14 天內）就在這個行程裡先造成詞；
    /// 助手合併記錄時會照同樣的規則寫進 user.db。
    pub fn run(&mut self, dict: &Dict, text: &str, now_ms: u64) -> Option<Event> {
        let n = text.chars().count();
        if !learnable(text) || !(MIN_RUN..=MAX_RUN).contains(&n) {
            return None;
        }
        if dict.word_freq(text).is_some() || self.word_freq(text).is_some() {
            return None;
        }
        if self.run_seen(text, now_ms) {
            self.add_word(dict, text, now_ms);
            self.runs.remove(text);
        } else {
            self.runs.insert(text.to_string(), now_ms);
        }
        Some(Event::Run { ms: now_ms, text: text.into() })
    }

    /// 手動加詞（Ctrl+Alt+=）。已經是系統詞或使用者詞時回傳 [`AddWord::Exists`]，
    /// 但仍寫一筆記錄（使用者可能刪過這個詞，現在要加回來）。
    pub fn add_manual(&mut self, dict: &Dict, text: &str, now_ms: u64) -> (AddWord, Option<Event>) {
        if !word_ok(text) {
            return (AddWord::Invalid, None);
        }
        let exists = dict.word_freq(text).is_some() || self.word_freq(text).is_some();
        if !exists {
            self.add_word(dict, text, now_ms);
        }
        let ev = Some(Event::Word { ms: now_ms, text: text.into() });
        (if exists { AddWord::Exists } else { AddWord::Added }, ev)
    }

    fn add_word(&mut self, dict: &Dict, text: &str, now_ms: u64) {
        self.words.insert(text.to_string(), now_ms);
        for table in CHAR_TABLES {
            if !dict.has_table(table) {
                continue;
            }
            for (wt, code) in word_codes_for(dict, table, text) {
                let v = self.word_codes.entry((wt, code)).or_default();
                if !v.iter().any(|w| w == text) {
                    v.push(text.to_string());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fcd::tests::sample_dict;
    use crate::fcd::{write_ext, SourceEntry};

    #[test]
    fn event_lines_roundtrip() {
        let evs = [
            Event::Pick { ms: 1, table: 3, code: "su".into(), text: "己".into() },
            Event::Follow { ms: 2, prev: "自".into(), next: "己".into() },
            Event::Run { ms: 3, text: "方倉".into() },
            Event::Word { ms: 4, text: "方倉".into() },
            Event::Pick { ms: 5, table: 13, code: "hi".into(), text: "我".into() },
        ];
        for e in &evs {
            assert_eq!(Event::parse(&e.to_line()).as_ref(), Some(e));
        }
        for bad in ["", "x\tp\t3\tsu\t己", "1\tp\t4\tsu\t己", "1\tp\t3\tSU\t己", "1\tp\t3\tsu\tab", "1\tr\t方", "1\tr\t方倉方倉方", "1\tf\t自", "1\tq\tx", "1\tw\t方", "1\tp\t14\tsu\t己", "1\tp\t3\tabcdefg\t己"] {
            assert_eq!(Event::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn user_word_codes_use_stems() {
        let se = |c: &str, t: &str| SourceEntry { code: c.into(), text: t.into(), freq: 1 };
        let bytes = write_ext(
            &[
                (TableId::Cangjie3, vec![se("wirm", "國"), se("jmso", "家"), se("xwirm", "國")]),
                (TableId::Stem3, vec![se("w'irm", "國")]),
            ],
            &[],
            0,
        )
        .unwrap();
        let dict = Dict::from_bytes(&bytes).unwrap();
        let codes = word_codes_for(&dict, TableId::Cangjie3, "國家");
        assert_eq!(codes, [(TableId::Words3R1, "wwjo".to_string()), (TableId::Words3R2, "wmjmo".to_string())]);
        // 沒有構詞碼的字用單字碼，x 開頭的難字碼不用。
        let codes = word_codes_for(&dict, TableId::Cangjie3, "家國");
        assert_eq!(codes, [(TableId::Words3R1, "joww".to_string()), (TableId::Words3R2, "jowim".to_string())]);
    }

    #[test]
    fn decay_halves_in_thirty_days() {
        let d = decay(2.0, 0, 30 * 86400);
        assert!((d - 1.0).abs() < 1e-9);
        assert_eq!(decay(2.0, 100, 50), 2.0);
    }

    #[test]
    fn computes_word_codes_from_char_codes() {
        let d = sample_dict();
        let codes: Vec<(Rule, String)> = word_codes_for(&d, TableId::Cangjie3, "自己")
            .into_iter()
            .map(|(t, c)| (if t == TableId::Words3R1 { Rule::FirstLast4 } else { Rule::Rime5 }, c))
            .collect();
        assert!(codes.contains(&(Rule::FirstLast4, "husu".into())));
        assert!(word_codes_for(&d, TableId::Cangjie3, "自x").is_empty());
    }

    #[test]
    fn learns_in_memory_and_forgets_after_snapshot() {
        let d = sample_dict();
        let mut u = UserData::default();
        let t0 = 1_700_000_000_000u64;
        assert!(u.pick(TableId::Cangjie3, "su", "己", t0).is_some());
        assert!((u.usage("己", t0) - 1.0).abs() < 1e-9);
        assert_eq!(u.last_choice(TableId::Cangjie3, "su").as_deref(), Some("己"));
        assert_eq!(u.last_choice(TableId::Cangjie5, "su"), None);
        assert!(u.pick(TableId::Cangjie3, "su", "abc", t0).is_none());

        // 第一次連打只記下來，第二次才造詞。
        assert!(u.run(&d, "自中", t0).is_some());
        assert_eq!(u.word_freq("自中"), None);
        u.run(&d, "自中", t0 + 1000);
        assert_eq!(u.word_freq("自中"), Some(USER_WORD_FREQ));
        assert_eq!(u.words_for_code(TableId::Words3R1, "hull"), [("自中".to_string(), USER_WORD_FREQ)]);
        // 已經是詞的不學。
        assert!(u.run(&d, "自己", t0).is_none());

        // 超過 14 天才出現第二次：重新計算。
        u.run(&d, "中天", t0);
        u.run(&d, "中天", t0 + (RUN_WINDOW_SECS + 1) * 1000);
        assert_eq!(u.word_freq("中天"), None);

        u.follow("自", "己", t0);
        assert_eq!(u.follows("自", t0)[0].0, "己");

        // 快照（stamp 在這些事件之後）載入後，記憶體紀錄丟掉，改用快照的值。
        let snap = write_ext(
            &[(TableId::LastChoice3, vec![SourceEntry { code: "su".into(), text: "巳".into(), freq: 0 }])],
            &[(USAGE_ID, vec![("己".into(), 3000)])],
            (t0 / 1000 + 3600 * 24 * 30) as u32,
        )
        .unwrap();
        u.set_snapshot(Some(Arc::new(Dict::from_bytes(&snap).unwrap())));
        assert_eq!(u.word_freq("自中"), None);
        assert_eq!(u.last_choice(TableId::Cangjie3, "su").as_deref(), Some("巳"));
        let now = t0 + 3600 * 24 * 60 * 1000;
        assert!((u.usage("己", now) - 1.5).abs() < 1e-6);
        assert!(u.follows("自", now).is_empty());
    }

    #[test]
    fn symbol_events_roundtrip() {
        for e in [Event::Symbol { ms: 1, text: "👍🏽".into() }, Event::SkinTone { ms: 2, tone: 3 }] {
            assert_eq!(Event::parse(&e.to_line()).as_ref(), Some(&e));
        }
        for bad in ["1\ts\t", "1\ts\ta\u{7}", "1\tt\t6", "1\tt\tx", "1\ts\t12345678901234567"] {
            assert_eq!(Event::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn recent_symbols_merge_snapshot_and_memory() {
        let mut u = UserData::default();
        let t0 = 1_700_000_000_000u64;
        assert!(u.use_symbol("○", t0).is_some());
        u.use_symbol("♥", t0 + 1000);
        u.use_symbol("○", t0 + 2000);
        assert_eq!(u.recent_symbols(), ["○", "♥"]);
        assert_eq!(u.skin_tone(), 0);
        assert_eq!(u.set_skin_tone(2, t0), Some(Event::SkinTone { ms: t0, tone: 2 }));
        assert_eq!(u.set_skin_tone(2, t0), None);
        assert_eq!(u.skin_tone(), 2);

        // 快照（stamp 在 t0+1.5 秒）：其他程式用過 ☃（較新）與 ♥；偏好膚色 4。
        let stamp = (t0 / 1000 + 1) as u32;
        let snap = write_ext(
            &[],
            &[
                (RECENT_SYMBOLS_ID, vec![("☃".into(), stamp), ("♥".into(), stamp - 1)]),
                (SYMBOL_PREFS_ID, vec![(PREF_SKIN_TONE.into(), 4)]),
            ],
            stamp,
        )
        .unwrap();
        u.set_snapshot(Some(Arc::new(Dict::from_bytes(&snap).unwrap())));
        // ○（t0+2s）晚於快照，還留在記憶體；膚色事件早於快照，改用快照的值。
        assert_eq!(u.recent_symbols(), ["○", "☃", "♥"]);
        assert_eq!(u.skin_tone(), 4);
    }
}
