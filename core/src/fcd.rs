// SPDX-License-Identifier: GPL-3.0-or-later
//! system.fcd：編譯後的系統詞庫。
//!
//! format 2（M2）：
//! - 碼表：單字碼表（倉頡三代、五代）與詞碼表（依構詞規則算出的詞碼 → 詞），
//!   每套一個依碼排序的陣列，以二分搜尋查詢。
//! - 詞彙表（lexicon）：所有字與詞的頻率，依 UTF-8 文字排序，用來在組字區自動挑字
//!   （這串字是不是詞、多常見）與聯想（以某些字開頭的詞）。
//!
//! 使用者詞庫快照 user.snap（M3）用同一個格式，另外有：
//! - 文字表 33～35：學習加成（字詞 → 分數×1000）、接續紀錄（「前\u{1f}後」→ 分數×1000）、
//!   只出現過一次的連打字串（字串 → 最後出現的 Unix 秒）。
//! - 碼表 48～51：各碼的「上次選擇」（三代、五代、簡易三代、簡易五代）。
//!
//! 簡易（速成，M3 之後）：碼表 3、4 是單字的簡易碼，20、21 是連打各字簡易碼的詞碼。
//! - 檔頭的 stamp 欄位：快照產生的 Unix 秒（系統詞庫為 0）。
//!
//! 讀取端遇到不認得的版本一律拒絕，不猜。載入時完整驗證一次，之後直接讀位元組，
//! 不另外建資料結構，所以可以直接查記憶體對映的檔案，各行程共用同一份實體記憶體。
//!
//! 版面（全部 little-endian）：
//!
//! ```text
//! 檔頭 24 bytes
//!   0  magic        b"FCD\0"
//!   4  format       u32 = 2
//!   8  table_count  u32（含 lexicon）
//!  12  stamp        u32（快照產生的 Unix 秒；系統詞庫為 0）
//!  16  checksum     u64  FNV-1a 64，涵蓋第 24 byte 之後的全部內容
//! 目錄，每套 20 bytes
//!   table_id u32, entry_count u32, entries_offset u32, strings_offset u32, strings_len u32
//! 碼表條目，每筆 16 bytes，依 (code, 頻率由高到低, 字) 排序
//!   code [u8; 6]（a–z，不足補 0）, text_len u8, reserved u8, text_offset u32, freq u32
//! 文字表條目（table_id = 32～47，32 為 lexicon），每筆 12 bytes，依 UTF-8 文字排序、不重複
//!   text_offset u32, text_len u8, reserved [u8; 3], freq u32
//! 字串區：UTF-8
//! ```

use std::cmp::Ordering;
use std::fmt;

pub const MAGIC: &[u8; 4] = b"FCD\0";
pub const FORMAT_VERSION: u32 = 2;
pub const MAX_CODE_LEN: usize = 6;
/// lexicon 在目錄裡的代號。
pub const LEXICON_ID: u32 = 32;
/// 使用者快照：學習加成（字詞 → 分數×1000，已衰減到快照時間）。
pub const USAGE_ID: u32 = 33;
/// 使用者快照：接續紀錄（「前\u{1f}後」→ 分數×1000）。
pub const FOLLOW_ID: u32 = 34;
/// 使用者快照：只出現過一次的連打字串（字串 → 最後出現的 Unix 秒）。
pub const RUNS_ID: u32 = 35;
/// 接續紀錄鍵中前後兩段的分隔字元。
pub const FOLLOW_SEP: char = '\u{1f}';
/// 系統詞庫：單字的注音讀音（「字\t注音」→ 讀音的常用程度，越大越常用）。發音的學習功能用。
pub const ZHUYIN_ID: u32 = 36;
/// 系統詞庫：成語（成語 → 排序值，見 [`crate::idiom::pack`]）。成語快打用。
pub const IDIOM_ID: u32 = 37;
/// 系統詞庫：字到成語的索引（「字\u{1f}成語」→ 排序值）。成語快打比對任意位置用。
pub const IDIOM_CHAR_ID: u32 = 38;
/// 系統詞庫：打繁出簡的轉換表（「層級代號＋繁\u{1f}簡」→ 0，見 [`crate::t2s`]）。
pub const T2S_ID: u32 = 39;
/// 使用者快照：最近使用的符號（符號 → 最後使用的 Unix 秒）。
pub const RECENT_SYMBOLS_ID: u32 = 46;
/// 使用者快照：符號表的偏好（例如 "tone" → 偏好膚色 0–5）。
pub const SYMBOL_PREFS_ID: u32 = 47;

fn is_text_table(id: u32) -> bool {
    (32..48).contains(&id)
}

const HEADER_LEN: usize = 24;
const DIR_ENTRY_LEN: usize = 20;
const ENTRY_LEN: usize = 16;
const LEX_ENTRY_LEN: usize = 12;

/// 碼表代號。數值寫進檔案，不可更動。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u32)]
pub enum TableId {
    /// 倉頡三代單字碼表。
    Cangjie3 = 1,
    /// 倉頡五代單字碼表。
    Cangjie5 = 2,
    /// 簡易（速成）單字碼表：三代碼的首碼加尾碼。
    Quick3 = 3,
    /// 簡易單字碼表：五代碼的首碼加尾碼。
    Quick5 = 4,
    /// 以三代單字碼、規則一（首尾四碼）算出的詞碼。
    Words3R1 = 16,
    /// 以三代單字碼、規則二（RIME 五碼構詞）算出的詞碼。
    Words3R2 = 17,
    /// 以五代單字碼、規則一算出的詞碼。
    Words5R1 = 18,
    /// 以五代單字碼、規則二算出的詞碼。
    Words5R2 = 19,
    /// 簡易詞碼（連打各字的三代簡易碼，最長 6 碼）。
    QuickWords3 = 20,
    /// 簡易詞碼（連打各字的五代簡易碼）。
    QuickWords5 = 21,
    /// 構詞碼表（三代）：rime-cangjie cangjie5.stem 中三代碼與五代碼相同的字。
    /// 碼是算詞碼時取代單字碼的構詞碼，可含 '（RIME 的 tail_anchor，標出取尾碼的位置）。
    Stem3 = 22,
    /// 構詞碼表（五代）：rime-cangjie cangjie5.stem。
    Stem5 = 23,
    /// 使用者快照：三代各碼的上次選擇。
    LastChoice3 = 48,
    /// 使用者快照：五代各碼的上次選擇。
    LastChoice5 = 49,
    /// 使用者快照：簡易（三代）各碼的上次選擇。
    LastChoiceQ3 = 50,
    /// 使用者快照：簡易（五代）各碼的上次選擇。
    LastChoiceQ5 = 51,
}

impl TableId {
    /// 構詞碼表的碼可以含 '。
    pub fn is_stem(self) -> bool {
        matches!(self, TableId::Stem3 | TableId::Stem5)
    }

    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            1 => Some(TableId::Cangjie3),
            2 => Some(TableId::Cangjie5),
            3 => Some(TableId::Quick3),
            4 => Some(TableId::Quick5),
            16 => Some(TableId::Words3R1),
            17 => Some(TableId::Words3R2),
            18 => Some(TableId::Words5R1),
            19 => Some(TableId::Words5R2),
            20 => Some(TableId::QuickWords3),
            21 => Some(TableId::QuickWords5),
            22 => Some(TableId::Stem3),
            23 => Some(TableId::Stem5),
            48 => Some(TableId::LastChoice3),
            49 => Some(TableId::LastChoice5),
            50 => Some(TableId::LastChoiceQ3),
            51 => Some(TableId::LastChoiceQ5),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FcdError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u32),
    ChecksumMismatch,
    OutOfBounds,
    BadText,
    BadCode,
    UnknownTable(u32),
    DuplicateTable(u32),
    Unsorted,
}

impl fmt::Display for FcdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FcdError::TooShort => write!(f, "檔案太短"),
            FcdError::BadMagic => write!(f, "不是 system.fcd 檔案"),
            FcdError::UnsupportedVersion(v) => write!(f, "不支援的格式版本 {v}"),
            FcdError::ChecksumMismatch => write!(f, "校驗碼不符，檔案可能損毀"),
            FcdError::OutOfBounds => write!(f, "內容超出檔案範圍"),
            FcdError::BadText => write!(f, "字串不是有效的 UTF-8"),
            FcdError::BadCode => write!(f, "倉頡碼含有 a–z 以外的字元"),
            FcdError::UnknownTable(t) => write!(f, "未知的碼表代號 {t}"),
            FcdError::DuplicateTable(t) => write!(f, "碼表 {t} 重複"),
            FcdError::Unsorted => write!(f, "條目未依順序排列或重複"),
        }
    }
}

impl std::error::Error for FcdError {}

/// FNV-1a 64 位元雜湊，用來偵測檔案損毀（不是安全用途）。
pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn u32_at(d: &[u8], off: usize) -> Result<u32, FcdError> {
    let s = d.get(off..off.checked_add(4).ok_or(FcdError::OutOfBounds)?).ok_or(FcdError::OutOfBounds)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn u64_at(d: &[u8], off: usize) -> Result<u64, FcdError> {
    let s = d.get(off..off + 8).ok_or(FcdError::OutOfBounds)?;
    let mut b = [0u8; 8];
    b.copy_from_slice(s);
    Ok(u64::from_le_bytes(b))
}

/// 已驗證過的位元組：直接讀，不再檢查範圍（範圍在載入時驗證過）。
fn rd32(d: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([d[off], d[off + 1], d[off + 2], d[off + 3]])
}

fn code_len(code: &[u8]) -> usize {
    code.iter().position(|&c| c == 0).unwrap_or(code.len())
}

#[derive(Clone, Copy, Debug)]
struct Section {
    count: usize,
    entries_off: usize,
    strings_off: usize,
}

#[derive(Clone, Copy, Debug)]
struct Table {
    id: TableId,
    sec: Section,
}

enum Bytes {
    Owned(Box<[u8]>),
    Static(&'static [u8]),
}

/// 載入的系統詞庫。建立時已完整驗證，查詢不會失敗也不會 panic。
pub struct Dict {
    data: Bytes,
    tables: Vec<Table>,
    /// 文字表（代號、範圍）；lexicon 是代號 32。
    texts: Vec<(u32, Section)>,
    total_freq: u64,
    stamp: u32,
}

impl fmt::Debug for Dict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dict")
            .field("bytes", &self.bytes().len())
            .field("tables", &self.tables.iter().map(|t| (t.id, t.sec.count)).collect::<Vec<_>>())
            .field("texts", &self.texts.iter().map(|(id, s)| (*id, s.count)).collect::<Vec<_>>())
            .finish()
    }
}

/// 一個候選字（詞）及其系統頻率。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate<'a> {
    pub text: &'a str,
    pub freq: u32,
}

/// 萬用字元或前綴查詢的一筆結果，附上實際的碼。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match<'a> {
    pub text: &'a str,
    pub code: String,
    pub freq: u32,
}

/// `?` 恰好一碼、`*` 零或多碼。
fn wildcard_match(p: &[u8], s: &[u8]) -> bool {
    // 經典的貪婪回溯法，O(len(p)·len(s))，碼最長 6，成本可忽略。
    let (mut pi, mut si) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// 碼的字元：a–z；構詞碼表另可有 '。
fn code_byte_ok(c: u8, stem: bool) -> bool {
    c.is_ascii_lowercase() || (stem && c == b'\'')
}

fn code_key(code: &str) -> Option<[u8; MAX_CODE_LEN]> {
    code_key_in(code, false)
}

fn code_key_in(code: &str, stem: bool) -> Option<[u8; MAX_CODE_LEN]> {
    let b = code.as_bytes();
    if b.is_empty() || b.len() > MAX_CODE_LEN || !b.iter().all(|&c| code_byte_ok(c, stem)) {
        return None;
    }
    let mut k = [0u8; MAX_CODE_LEN];
    k[..b.len()].copy_from_slice(b);
    Some(k)
}

/// 讀目錄中一項的範圍並檢查。
fn section(d: &[u8], dir: usize, entry_len: usize) -> Result<(Section, usize), FcdError> {
    let count = u32_at(d, dir + 4)? as usize;
    let entries_off = u32_at(d, dir + 8)? as usize;
    let strings_off = u32_at(d, dir + 12)? as usize;
    let strings_len = u32_at(d, dir + 16)? as usize;
    let entries_end = count
        .checked_mul(entry_len)
        .and_then(|n| n.checked_add(entries_off))
        .ok_or(FcdError::OutOfBounds)?;
    let strings_end = strings_off.checked_add(strings_len).ok_or(FcdError::OutOfBounds)?;
    if entries_off < HEADER_LEN || entries_end > d.len() || strings_end > d.len() {
        return Err(FcdError::OutOfBounds);
    }
    Ok((Section { count, entries_off, strings_off }, strings_len))
}

fn check_text(strings: &[u8], start: usize, len: usize) -> Result<&[u8], FcdError> {
    let t = strings.get(start..start + len).ok_or(FcdError::OutOfBounds)?;
    if t.is_empty() || std::str::from_utf8(t).is_err() {
        return Err(FcdError::BadText);
    }
    Ok(t)
}

impl Dict {
    /// 從位元組載入並驗證詞庫（會複製一份）。
    pub fn from_bytes(bytes: &[u8]) -> Result<Dict, FcdError> {
        Self::load(Bytes::Owned(bytes.into()))
    }

    /// 直接使用呼叫端的記憶體（例如記憶體對映的檔案），不複製。
    ///
    /// # Safety
    /// `bytes` 在回傳的 `Dict`（及其所有複本）存在期間都必須有效且不被修改。
    pub unsafe fn from_static(bytes: &'static [u8]) -> Result<Dict, FcdError> {
        Self::load(Bytes::Static(bytes))
    }

    fn bytes(&self) -> &[u8] {
        match &self.data {
            Bytes::Owned(b) => b,
            Bytes::Static(b) => b,
        }
    }

    fn load(data: Bytes) -> Result<Dict, FcdError> {
        let mut dict = Dict { data, tables: Vec::new(), texts: Vec::new(), total_freq: 0, stamp: 0 };
        let (tables, texts, total) = Self::validate(dict.bytes())?;
        dict.stamp = u32_at(dict.bytes(), 12)?;
        dict.tables = tables;
        dict.texts = texts;
        dict.total_freq = total;
        Ok(dict)
    }

    #[allow(clippy::type_complexity)]
    fn validate(data: &[u8]) -> Result<(Vec<Table>, Vec<(u32, Section)>, u64), FcdError> {
        if data.len() < HEADER_LEN {
            return Err(FcdError::TooShort);
        }
        if &data[0..4] != MAGIC {
            return Err(FcdError::BadMagic);
        }
        let version = u32_at(data, 4)?;
        if version != FORMAT_VERSION {
            return Err(FcdError::UnsupportedVersion(version));
        }
        let table_count = u32_at(data, 8)? as usize;
        let checksum = u64_at(data, 16)?;
        if fnv1a64(&data[HEADER_LEN..]) != checksum {
            return Err(FcdError::ChecksumMismatch);
        }

        let mut tables: Vec<Table> = Vec::with_capacity(table_count.min(16));
        let mut texts: Vec<(u32, Section)> = Vec::new();
        let mut total = 0u64;
        for t in 0..table_count {
            let dir = t
                .checked_mul(DIR_ENTRY_LEN)
                .and_then(|n| n.checked_add(HEADER_LEN))
                .ok_or(FcdError::OutOfBounds)?;
            let raw_id = u32_at(data, dir)?;

            if is_text_table(raw_id) {
                if texts.iter().any(|(id, _)| *id == raw_id) {
                    return Err(FcdError::DuplicateTable(raw_id));
                }
                let (sec, slen) = section(data, dir, LEX_ENTRY_LEN)?;
                let strings = &data[sec.strings_off..sec.strings_off + slen];
                let mut prev: Option<&[u8]> = None;
                for i in 0..sec.count {
                    let e = sec.entries_off + i * LEX_ENTRY_LEN;
                    let start = rd32(data, e) as usize;
                    let len = data[e + 4] as usize;
                    let text = check_text(strings, start, len)?;
                    if prev.is_some_and(|p| p >= text) {
                        return Err(FcdError::Unsorted);
                    }
                    prev = Some(text);
                    if raw_id == LEXICON_ID {
                        total += rd32(data, e + 8) as u64;
                    }
                }
                texts.push((raw_id, sec));
                continue;
            }

            let id = TableId::from_u32(raw_id).ok_or(FcdError::UnknownTable(raw_id))?;
            if tables.iter().any(|x| x.id == id) {
                return Err(FcdError::DuplicateTable(raw_id));
            }
            let (sec, slen) = section(data, dir, ENTRY_LEN)?;
            let strings = &data[sec.strings_off..sec.strings_off + slen];
            let mut prev: Option<&[u8]> = None;
            for i in 0..sec.count {
                let e = sec.entries_off + i * ENTRY_LEN;
                let code = &data[e..e + MAX_CODE_LEN];
                let n = code_len(code);
                if n == 0
                    || !code[..n].iter().all(|&c| code_byte_ok(c, id.is_stem()))
                    || !code[n..].iter().all(|&c| c == 0)
                {
                    return Err(FcdError::BadCode);
                }
                check_text(strings, rd32(data, e + 8) as usize, data[e + 6] as usize)?;
                if prev.is_some_and(|p| p > code) {
                    return Err(FcdError::Unsorted);
                }
                prev = Some(code);
            }
            tables.push(Table { id, sec });
        }
        Ok((tables, texts, total))
    }

    pub fn has_table(&self, id: TableId) -> bool {
        self.tables.iter().any(|t| t.id == id)
    }

    pub fn table_ids(&self) -> Vec<TableId> {
        self.tables.iter().map(|t| t.id).collect()
    }

    pub fn entry_count(&self, id: TableId) -> usize {
        self.table(id).map_or(0, |t| t.sec.count)
    }

    /// lexicon 的筆數。
    pub fn lexicon_len(&self) -> usize {
        self.text_section(LEXICON_ID).map_or(0, |l| l.count)
    }

    /// 檔頭的 stamp（快照產生的 Unix 秒；系統詞庫為 0）。
    pub fn stamp(&self) -> u32 {
        self.stamp
    }

    /// 詞庫有沒有這張文字表。
    pub fn has_text_table(&self, id: u32) -> bool {
        self.text_section(id).is_some()
    }

    fn text_section(&self, id: u32) -> Option<&Section> {
        self.texts.iter().find(|(t, _)| *t == id).map(|(_, s)| s)
    }

    /// 某一套碼表的全部條目（碼、字、頻率），依碼排序。
    pub fn entries(&self, table: TableId) -> Vec<(String, &str, u32)> {
        let Some(t) = self.table(table) else { return Vec::new() };
        (0..t.sec.count)
            .map(|i| {
                let c = self.code_at(t, i);
                (String::from_utf8_lossy(&c[..code_len(c)]).into_owned(), self.text_at(t, i), self.freq_at(t, i))
            })
            .collect()
    }

    /// 文字表的全部條目（文字、數值），依文字排序。
    pub fn text_entries(&self, id: u32) -> Vec<(&str, u32)> {
        let Some(l) = self.text_section(id) else { return Vec::new() };
        (0..l.count)
            .map(|i| (std::str::from_utf8(self.lex_text(l, i)).unwrap_or(""), self.lex_freq(l, i)))
            .collect()
    }

    /// 文字表裡某個字串的數值。
    pub fn text_value(&self, id: u32, text: &str) -> Option<u32> {
        let l = self.text_section(id)?;
        let key = text.as_bytes();
        let i = self.lex_lower_bound(l, key);
        (i < l.count && self.lex_text(l, i) == key).then(|| self.lex_freq(l, i))
    }

    /// 文字表裡以 `prefix` 開頭的條目（去掉 prefix 後的部分、數值），依文字排序。
    pub fn text_prefix(&self, id: u32, prefix: &str) -> Vec<(&str, u32)> {
        let Some(l) = self.text_section(id) else { return Vec::new() };
        let key = prefix.as_bytes();
        let mut out = Vec::new();
        for i in self.lex_lower_bound(l, key)..l.count {
            let t = self.lex_text(l, i);
            if !t.starts_with(key) {
                break;
            }
            if t.len() > key.len() {
                out.push((std::str::from_utf8(&t[key.len()..]).unwrap_or(""), self.lex_freq(l, i)));
            }
        }
        out
    }

    /// 一個字的注音讀音，常用的在前（同樣常用時依注音排序）。詞庫沒有注音表或查不到時回傳空的。
    pub fn zhuyin_of(&self, ch: &str) -> Vec<&str> {
        if ch.is_empty() {
            return Vec::new();
        }
        let mut v = self.text_prefix(ZHUYIN_ID, &format!("{ch}\t"));
        v.retain(|(z, _)| !z.is_empty() && !z.contains('\t'));
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        v.into_iter().map(|(z, _)| z).collect()
    }

    /// lexicon 全部頻率的總和（把頻率換成機率用）。
    pub fn total_freq(&self) -> u64 {
        self.total_freq
    }

    fn table(&self, id: TableId) -> Option<&Table> {
        self.tables.iter().find(|t| t.id == id)
    }

    // ---- 碼表條目 ----

    fn code_at(&self, t: &Table, i: usize) -> &[u8] {
        let e = t.sec.entries_off + i * ENTRY_LEN;
        &self.bytes()[e..e + MAX_CODE_LEN]
    }

    fn freq_at(&self, t: &Table, i: usize) -> u32 {
        rd32(self.bytes(), t.sec.entries_off + i * ENTRY_LEN + 12)
    }

    fn text_at(&self, t: &Table, i: usize) -> &str {
        let d = self.bytes();
        let e = t.sec.entries_off + i * ENTRY_LEN;
        let s = t.sec.strings_off + rd32(d, e + 8) as usize;
        // 已在載入時驗證過範圍與 UTF-8。
        std::str::from_utf8(&d[s..s + d[e + 6] as usize]).unwrap_or("")
    }

    /// 第一個 `code >= key` 的位置。
    fn lower_bound(&self, t: &Table, key: &[u8]) -> usize {
        let (mut lo, mut hi) = (0, t.sec.count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.code_at(t, mid) < key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// 碼以 `prefix` 開頭的條目範圍。
    fn prefix_range(&self, t: &Table, prefix: &[u8]) -> (usize, usize) {
        if prefix.is_empty() {
            return (0, t.sec.count);
        }
        let lo = self.lower_bound(t, prefix);
        // [lo, count) 中以 prefix 開頭的條目連在一起，再二分找出結尾。
        let (mut a, mut b) = (lo, t.sec.count);
        while a < b {
            let mid = (a + b) / 2;
            if self.code_at(t, mid).starts_with(prefix) {
                a = mid + 1;
            } else {
                b = mid;
            }
        }
        (lo, a)
    }

    /// 萬用字元查詢：`?` 代表恰好一碼，`*` 代表零或多碼；其餘須為 a–z。
    /// 依頻率由高到低、再依碼長與碼排序；同一個字只留最常用的那個碼。最多回傳 `limit` 筆。
    /// 樣式不含任何字母時回傳空清單（避免列出整個碼表）。
    pub fn search(&self, table: TableId, pattern: &str, limit: usize) -> Vec<Match<'_>> {
        let p = pattern.as_bytes();
        if p.is_empty()
            || p.len() > MAX_CODE_LEN
            || !p.iter().all(|&c| c.is_ascii_lowercase() || c == b'*' || c == b'?')
            || !p.iter().any(|c| c.is_ascii_lowercase())
        {
            return Vec::new();
        }
        let Some(t) = self.table(table) else { return Vec::new() };

        // 開頭的固定字母可以先用二分搜尋縮小範圍。
        let lit_len = p.iter().position(|&c| c == b'*' || c == b'?').unwrap_or(p.len());
        let (lo, hi) = self.prefix_range(t, &p[..lit_len]);

        let mut found: Vec<(usize, usize)> = Vec::new();
        for i in lo..hi {
            let code = self.code_at(t, i);
            let len = code_len(code);
            if wildcard_match(p, &code[..len]) {
                found.push((i, len));
            }
        }
        found.sort_by(|&(a, al), &(b, bl)| {
            self.freq_at(t, b)
                .cmp(&self.freq_at(t, a))
                .then(al.cmp(&bl))
                .then(self.code_at(t, a).cmp(self.code_at(t, b)))
        });

        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (i, len) in found {
            let text = self.text_at(t, i);
            if !seen.insert(text) {
                continue;
            }
            out.push(Match {
                text,
                code: String::from_utf8_lossy(&self.code_at(t, i)[..len]).into_owned(),
                freq: self.freq_at(t, i),
            });
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    /// 查完整碼對應的字（詞），依頻率由高到低（同頻依文字）。
    pub fn lookup(&self, table: TableId, code: &str) -> Vec<Candidate<'_>> {
        let Some(key) = code_key(code) else { return Vec::new() };
        let Some(t) = self.table(table) else { return Vec::new() };
        let start = self.lower_bound(t, &key);
        (start..t.sec.count)
            .take_while(|&i| self.code_at(t, i) == key)
            .map(|i| Candidate { text: self.text_at(t, i), freq: self.freq_at(t, i) })
            .collect()
    }

    /// 某個字在單字碼表中的所有碼（反查，供算詞碼與測試用；線性掃描，不在按鍵路徑上用）。
    pub fn codes_of(&self, table: TableId, text: &str) -> Vec<String> {
        let Some(t) = self.table(table) else { return Vec::new() };
        (0..t.sec.count)
            .filter(|&i| self.text_at(t, i) == text)
            .map(|i| {
                let c = self.code_at(t, i);
                String::from_utf8_lossy(&c[..code_len(c)]).into_owned()
            })
            .collect()
    }

    // ---- lexicon ----

    fn lex_text(&self, l: &Section, i: usize) -> &[u8] {
        let d = self.bytes();
        let e = l.entries_off + i * LEX_ENTRY_LEN;
        let s = l.strings_off + rd32(d, e) as usize;
        &d[s..s + d[e + 4] as usize]
    }

    fn lex_freq(&self, l: &Section, i: usize) -> u32 {
        rd32(self.bytes(), l.entries_off + i * LEX_ENTRY_LEN + 8)
    }

    fn lex_lower_bound(&self, l: &Section, key: &[u8]) -> usize {
        let (mut lo, mut hi) = (0, l.count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.lex_text(l, mid) < key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// 字或詞在 lexicon 裡的頻率；不在 lexicon 時回傳 None。
    pub fn word_freq(&self, text: &str) -> Option<u32> {
        self.text_value(LEXICON_ID, text)
    }

    /// 以 `prefix` 開頭、比它長的詞，回傳去掉 prefix 後的部分，依頻率由高到低，最多 `limit` 筆。
    pub fn continuations(&self, prefix: &str, limit: usize) -> Vec<Candidate<'_>> {
        let Some(l) = self.text_section(LEXICON_ID) else { return Vec::new() };
        let key = prefix.as_bytes();
        if key.is_empty() || limit == 0 {
            return Vec::new();
        }
        let lo = self.lex_lower_bound(l, key);
        let mut found: Vec<(u32, usize)> = Vec::new();
        for i in lo..l.count {
            let t = self.lex_text(l, i);
            if !t.starts_with(key) {
                break;
            }
            if t.len() > key.len() {
                found.push((self.lex_freq(l, i), i));
            }
        }
        // 頻率高的先；同頻依文字，結果穩定。
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        found
            .into_iter()
            .take(limit)
            .map(|(freq, i)| {
                let t = self.lex_text(l, i);
                Candidate { text: std::str::from_utf8(&t[key.len()..]).unwrap_or(""), freq }
            })
            .collect()
    }
}

/// 編譯詞庫用的一筆原始資料。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceEntry {
    pub code: String,
    pub text: String,
    pub freq: u32,
}

fn to_u32(v: usize) -> Result<u32, FcdError> {
    u32::try_from(v).map_err(|_| FcdError::OutOfBounds)
}

fn put_dir(body: &mut [u8], index: usize, id: u32, count: usize, eoff: usize, soff: usize, slen: usize) -> Result<(), FcdError> {
    let d = index * DIR_ENTRY_LEN;
    body[d..d + 4].copy_from_slice(&id.to_le_bytes());
    body[d + 4..d + 8].copy_from_slice(&to_u32(count)?.to_le_bytes());
    body[d + 8..d + 12].copy_from_slice(&to_u32(eoff)?.to_le_bytes());
    body[d + 12..d + 16].copy_from_slice(&to_u32(soff)?.to_le_bytes());
    body[d + 16..d + 20].copy_from_slice(&to_u32(slen)?.to_le_bytes());
    Ok(())
}

/// 把各碼表與 lexicon（字詞、頻率）編成 system.fcd 位元組。lexicon 可為空（不寫入）。
pub fn write(tables: &[(TableId, Vec<SourceEntry>)], lexicon: &[(String, u32)]) -> Result<Vec<u8>, FcdError> {
    let texts = if lexicon.is_empty() { Vec::new() } else { vec![(LEXICON_ID, lexicon.to_vec())] };
    write_ext(tables, &texts, 0)
}

/// 一般化的寫入：碼表、文字表（代號 32～47）與檔頭 stamp。空的文字表不寫入。
#[allow(clippy::type_complexity)]
pub fn write_ext(
    tables: &[(TableId, Vec<SourceEntry>)],
    texts: &[(u32, Vec<(String, u32)>)],
    stamp: u32,
) -> Result<Vec<u8>, FcdError> {
    let texts: Vec<&(u32, Vec<(String, u32)>)> = texts.iter().filter(|(_, v)| !v.is_empty()).collect();
    for (i, (id, _)) in texts.iter().enumerate() {
        if !is_text_table(*id) {
            return Err(FcdError::UnknownTable(*id));
        }
        if texts[..i].iter().any(|(x, _)| x == id) {
            return Err(FcdError::DuplicateTable(*id));
        }
    }
    let n_dir = tables.len() + texts.len();
    let mut body: Vec<u8> = vec![0; n_dir * DIR_ENTRY_LEN];
    let mut seen = Vec::new();

    for (ti, (id, src)) in tables.iter().enumerate() {
        if seen.contains(id) {
            return Err(FcdError::DuplicateTable(*id as u32));
        }
        seen.push(*id);

        let mut items: Vec<&SourceEntry> = src.iter().collect();
        for e in &items {
            if code_key_in(&e.code, id.is_stem()).is_none() {
                return Err(FcdError::BadCode);
            }
            if e.text.is_empty() || e.text.len() > u8::MAX as usize {
                return Err(FcdError::BadText);
            }
        }
        items.sort_by(|a, b| a.code.cmp(&b.code).then(b.freq.cmp(&a.freq)).then(a.text.cmp(&b.text)));
        // 同碼同字只留頻率最高的一筆（排序後第一筆）。
        let mut keep = std::collections::HashSet::new();
        items.retain(|e| keep.insert((e.code.as_str(), e.text.as_str())));

        // 字串區：同一個字只存一次。
        let mut strings: Vec<u8> = Vec::new();
        let mut offsets: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
        let mut entry_bytes: Vec<u8> = Vec::with_capacity(items.len() * ENTRY_LEN);
        for e in &items {
            let off = match offsets.get(e.text.as_str()) {
                Some(&o) => o,
                None => {
                    let o = to_u32(strings.len())?;
                    strings.extend_from_slice(e.text.as_bytes());
                    offsets.insert(e.text.as_str(), o);
                    o
                }
            };
            let key = code_key_in(&e.code, id.is_stem()).ok_or(FcdError::BadCode)?;
            entry_bytes.extend_from_slice(&key);
            entry_bytes.push(e.text.len() as u8);
            entry_bytes.push(0);
            entry_bytes.extend_from_slice(&off.to_le_bytes());
            entry_bytes.extend_from_slice(&e.freq.to_le_bytes());
        }

        let entries_off = HEADER_LEN + body.len();
        body.extend_from_slice(&entry_bytes);
        let strings_off = HEADER_LEN + body.len();
        body.extend_from_slice(&strings);
        put_dir(&mut body, ti, *id as u32, items.len(), entries_off, strings_off, strings.len())?;
    }

    for (ti, (text_id, lexicon)) in texts.iter().enumerate() {
        let mut items: Vec<&(String, u32)> = lexicon.iter().collect();
        for (t, _) in &items {
            if t.is_empty() || t.len() > u8::MAX as usize {
                return Err(FcdError::BadText);
            }
        }
        // 依 UTF-8 位元組排序；同一個字詞只留頻率最高的。
        items.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()).then(b.1.cmp(&a.1)));
        items.dedup_by(|b, a| a.0 == b.0);

        let mut strings: Vec<u8> = Vec::new();
        let mut entry_bytes: Vec<u8> = Vec::with_capacity(items.len() * LEX_ENTRY_LEN);
        for (t, f) in &items {
            entry_bytes.extend_from_slice(&to_u32(strings.len())?.to_le_bytes());
            entry_bytes.push(t.len() as u8);
            entry_bytes.extend_from_slice(&[0, 0, 0]);
            entry_bytes.extend_from_slice(&f.to_le_bytes());
            strings.extend_from_slice(t.as_bytes());
        }
        let entries_off = HEADER_LEN + body.len();
        body.extend_from_slice(&entry_bytes);
        let strings_off = HEADER_LEN + body.len();
        body.extend_from_slice(&strings);
        put_dir(&mut body, tables.len() + ti, *text_id, items.len(), entries_off, strings_off, strings.len())?;
    }

    let mut out = Vec::with_capacity(HEADER_LEN + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&to_u32(n_dir)?.to_le_bytes());
    out.extend_from_slice(&stamp.to_le_bytes());
    out.extend_from_slice(&fnv1a64(&body).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

impl PartialOrd for Candidate<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Candidate<'_> {
    /// 頻率高的排前，同頻依文字。
    fn cmp(&self, other: &Self) -> Ordering {
        other.freq.cmp(&self.freq).then(self.text.cmp(other.text))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn se(code: &str, text: &str, freq: u32) -> SourceEntry {
        SourceEntry { code: code.into(), text: text.into(), freq }
    }

    /// 測試用的小詞庫：單字取自真實碼表，詞碼依規則一、二算出，頻率近似 phrase.occ。
    pub(crate) fn sample_dict() -> Dict {
        sample_dict_ext(Vec::new())
    }

    /// 測試用的小詞庫，另加文字表（例如符號表）。
    pub(crate) fn sample_dict_ext(extra: Vec<(u32, Vec<(String, u32)>)>) -> Dict {
        let c3 = vec![
            se("l", "中", 80888),
            se("yk", "文", 34721),
            se("su", "已", 9000),
            se("su", "己", 6000),
            se("su", "巳", 50),
            se("oj", "什", 7000),
            se("oj", "午", 3000),
            se("hqi", "我", 90000),
            se("oan", "們", 70000),
            se("mbwu", "電", 26393),
            se("bvvw", "腦", 6878),
            se("hbu", "自", 30000),
            se("oin", "今", 19140),
            se("mk", "天", 41410),
            se("onmk", "侯", 431),
            se("ir", "台", 53731),
            se("egcrf", "灣", 20000),
            se("mf", "下", 40000),
            se("hoooo", "從", 21443),
        ];
        // 五代：「中」相同；「骨」只在五代；「己」五代另有碼 sv（測三五代並用）。
        let c5 = vec![se("l", "中", 80888), se("bbb", "骨", 5000), se("sv", "己", 6000)];
        let w1 = vec![
            se("llyk", "中文", 1960),
            se("mubw", "電腦", 4748),
            se("onmk", "今天", 9490),
            se("hion", "我們", 39591),
            se("husu", "自己", 35000),
            se("mfoj", "下午", 5000),
            se("iref", "台灣", 24111),
            se("hooo", "製作人", 152),
        ];
        let w2 = vec![se("llyk", "中文", 1960), se("mubvw", "電腦", 4748)];
        // 簡易：由三代碼推導。
        let q3 = crate::derive::quick_chars(&c3);
        let words: Vec<(String, u32)> = w1.iter().map(|e| (e.text.clone(), e.freq)).collect();
        let (qw, _) = crate::derive::CharCodes::from_entries(TableId::Quick3, &q3).word_tables(&words);
        let qw3 = qw.into_iter().next().map(|(_, v)| v).unwrap_or_default();
        let mut lex: Vec<(String, u32)> = c3.iter().map(|e| (e.text.clone(), e.freq)).collect();
        lex.extend(w1.iter().map(|e| (e.text.clone(), e.freq)));
        lex.extend([("台北".to_string(), 9797), ("台北市".to_string(), 3473), ("電影".to_string(), 8000)]);
        let mut texts = vec![(LEXICON_ID, lex)];
        texts.extend(extra);
        Dict::from_bytes(
            &write_ext(
                &[
                    (TableId::Cangjie3, c3),
                    (TableId::Cangjie5, c5),
                    (TableId::Words3R1, w1),
                    (TableId::Words3R2, w2),
                    (TableId::Quick3, q3),
                    (TableId::QuickWords3, qw3),
                ],
                &texts,
                0,
            )
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn roundtrip_and_order() {
        let d = sample_dict();
        assert!(d.has_table(TableId::Cangjie3));
        assert_eq!(d.entry_count(TableId::Cangjie3), 19);
        let su: Vec<_> = d.lookup(TableId::Cangjie3, "su").iter().map(|c| c.text).collect();
        assert_eq!(su, ["已", "己", "巳"]);
        assert_eq!(d.lookup(TableId::Cangjie3, "l")[0].text, "中");
        assert!(d.lookup(TableId::Cangjie3, "zzz").is_empty());
        assert!(d.lookup(TableId::Cangjie3, "").is_empty());
        assert!(d.lookup(TableId::Cangjie3, "ABC").is_empty());
        assert!(d.lookup(TableId::Cangjie3, "abcdefg").is_empty());
        assert_eq!(d.lookup(TableId::Cangjie5, "l").len(), 1);
        let hi: Vec<_> = d.lookup(TableId::Quick3, "hi").iter().map(|c| c.text).collect();
        assert_eq!(hi, ["我"]);
        let lyk: Vec<_> = d.lookup(TableId::QuickWords3, "lyk").iter().map(|c| c.text).collect();
        assert_eq!(lyk, ["中文"]);
        assert_eq!(d.lookup(TableId::Words3R1, "onmk")[0].text, "今天");
        assert_eq!(d.codes_of(TableId::Cangjie3, "我"), ["hqi"]);
    }

    #[test]
    fn static_bytes_need_no_copy() {
        let bytes = write(&[(TableId::Cangjie3, vec![se("a", "日", 1)])], &[]).unwrap();
        let leaked: &'static [u8] = Box::leak(bytes.into_boxed_slice());
        let d = unsafe { Dict::from_static(leaked) }.unwrap();
        assert_eq!(d.lookup(TableId::Cangjie3, "a")[0].text, "日");
        assert_eq!(d.lexicon_len(), 0);
        assert_eq!(d.word_freq("日"), None);
    }

    #[test]
    fn lexicon_lookup_and_continuations() {
        let d = sample_dict();
        assert_eq!(d.word_freq("自己"), Some(35000));
        assert_eq!(d.word_freq("自已"), None);
        assert_eq!(d.word_freq("我"), Some(90000));
        assert!(d.total_freq() > 0);
        let c: Vec<_> = d.continuations("台", 10).iter().map(|c| c.text).collect();
        assert_eq!(c, ["灣", "北", "北市"]);
        assert_eq!(d.continuations("台", 1).len(), 1);
        assert!(d.continuations("台北市", 10).is_empty());
        assert!(d.continuations("", 10).is_empty());
        let c: Vec<_> = d.continuations("電", 10).iter().map(|c| c.text).collect();
        assert_eq!(c, ["影", "腦"]);
    }

    #[test]
    fn user_snapshot_tables() {
        let bytes = write_ext(
            &[(TableId::LastChoice3, vec![se("su", "己", 0)]), (TableId::Words3R1, vec![se("yhoh", "方倉", 1000)])],
            &[
                (LEXICON_ID, vec![("方倉".into(), 1000)]),
                (USAGE_ID, vec![("己".into(), 2500)]),
                (FOLLOW_ID, vec![(format!("自{FOLLOW_SEP}己"), 1000), (format!("自{FOLLOW_SEP}由"), 3000)]),
                (RUNS_ID, vec![]),
            ],
            1_700_000_000,
        )
        .unwrap();
        let d = Dict::from_bytes(&bytes).unwrap();
        assert_eq!(d.stamp(), 1_700_000_000);
        assert_eq!(d.lookup(TableId::LastChoice3, "su")[0].text, "己");
        assert_eq!(d.text_value(USAGE_ID, "己"), Some(2500));
        assert_eq!(d.text_value(USAGE_ID, "已"), None);
        assert_eq!(d.text_value(RUNS_ID, "x"), None);
        assert_eq!(d.text_prefix(FOLLOW_ID, &format!("自{FOLLOW_SEP}")), [("己", 1000), ("由", 3000)]);
        assert_eq!(d.text_entries(LEXICON_ID), [("方倉", 1000)]);
        assert_eq!(d.entries(TableId::Words3R1), [("yhoh".to_string(), "方倉", 1000)]);
        assert_eq!(d.total_freq(), 1000);
        assert_eq!(write_ext(&[], &[(99, vec![("a".into(), 1)])], 0).unwrap_err(), FcdError::UnknownTable(99));
    }

    #[test]
    fn wildcard_matching() {
        assert!(wildcard_match(b"h?i", b"hqi"));
        assert!(!wildcard_match(b"h?i", b"hi"));
        assert!(wildcard_match(b"h*", b"h"));
        assert!(wildcard_match(b"h*", b"hqi"));
        assert!(wildcard_match(b"*i", b"hqi"));
        assert!(wildcard_match(b"*q*", b"hqi"));
        assert!(!wildcard_match(b"*x*", b"hqi"));
        assert!(wildcard_match(b"m*u", b"mbwu"));
        assert!(!wildcard_match(b"m*w", b"mbwu"));
    }

    #[test]
    fn search_with_wildcards() {
        let d = sample_dict();
        let r: Vec<_> = d.search(TableId::Cangjie3, "s?", 10).iter().map(|m| m.text).collect();
        assert_eq!(r, ["已", "己", "巳"]);
        let r = d.search(TableId::Cangjie3, "*n", 10);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].text, r[0].code.as_str()), ("們", "oan"));
        let r: Vec<_> = d.search(TableId::Cangjie3, "o*", 10).iter().map(|m| m.text).collect();
        assert_eq!(r, ["們", "今", "什", "午", "侯"]);
        assert_eq!(d.search(TableId::Cangjie3, "o*", 2).len(), 2);
        assert!(d.search(TableId::Cangjie3, "**", 10).is_empty());
        assert!(d.search(TableId::Cangjie3, "a1", 10).is_empty());
        assert!(d.search(TableId::Cangjie3, "*z", 10).is_empty());
        // 前綴補全：h 開頭的詞碼。
        let r: Vec<_> = d.search(TableId::Words3R1, "h*", 10).iter().map(|m| m.text).collect();
        assert_eq!(r, ["我們", "自己", "製作人"]);
    }

    #[test]
    fn prefix_is_not_a_match() {
        let d = sample_dict();
        // "hq" 是 "hqi" 的前綴，但不是完整碼。
        assert!(d.lookup(TableId::Cangjie3, "hq").is_empty());
    }

    #[test]
    fn rejects_corruption() {
        let bytes = write(&[(TableId::Cangjie3, vec![se("a", "日", 1)])], &[("日".into(), 1)]).unwrap();
        assert!(Dict::from_bytes(&bytes).is_ok());

        assert_eq!(Dict::from_bytes(&bytes[..10]).unwrap_err(), FcdError::TooShort);

        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert_eq!(Dict::from_bytes(&bad).unwrap_err(), FcdError::BadMagic);

        let mut bad = bytes.clone();
        bad[4] = 99;
        assert_eq!(Dict::from_bytes(&bad).unwrap_err(), FcdError::UnsupportedVersion(99));

        let mut bad = bytes.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0xff;
        assert_eq!(Dict::from_bytes(&bad).unwrap_err(), FcdError::ChecksumMismatch);

        // 每一種截斷都不能 panic。
        for n in 0..bytes.len() {
            let _ = Dict::from_bytes(&bytes[..n]);
        }
    }

    fn resum(bytes: &mut [u8]) {
        let sum = fnv1a64(&bytes[HEADER_LEN..]);
        bytes[16..24].copy_from_slice(&sum.to_le_bytes());
    }

    #[test]
    fn rejects_bad_offsets_even_with_valid_checksum() {
        let mut bytes = write(&[(TableId::Cangjie3, vec![se("a", "日", 1)])], &[]).unwrap();
        // 把 entry_count 改成很大，再重算校驗碼。
        bytes[HEADER_LEN + 4..HEADER_LEN + 8].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        resum(&mut bytes);
        assert_eq!(Dict::from_bytes(&bytes).unwrap_err(), FcdError::OutOfBounds);

        // lexicon 的文字位移超出字串區。
        let mut bytes = write(&[], &[("日".into(), 1)]).unwrap();
        let eoff = u32_at(&bytes, HEADER_LEN + 8).unwrap() as usize;
        bytes[eoff..eoff + 4].copy_from_slice(&1000u32.to_le_bytes());
        resum(&mut bytes);
        assert_eq!(Dict::from_bytes(&bytes).unwrap_err(), FcdError::OutOfBounds);

        // 每個位元組被改壞（並重算校驗碼）都不能 panic。
        let good = write(&[(TableId::Cangjie3, vec![se("a", "日", 1), se("b", "月", 2)])], &[("日".into(), 1), ("月".into(), 2)]).unwrap();
        for i in HEADER_LEN..good.len() {
            for v in [0u8, 0xff, 0x7f] {
                let mut b = good.clone();
                b[i] = v;
                resum(&mut b);
                if let Ok(d) = Dict::from_bytes(&b) {
                    let _ = d.lookup(TableId::Cangjie3, "a");
                    let _ = d.search(TableId::Cangjie3, "*", 5);
                    let _ = d.continuations("日", 5);
                    let _ = d.word_freq("月");
                }
            }
        }
    }

    #[test]
    fn writer_validates_input() {
        assert_eq!(write(&[(TableId::Cangjie3, vec![se("A1", "x", 1)])], &[]).unwrap_err(), FcdError::BadCode);
        assert_eq!(write(&[(TableId::Cangjie3, vec![se("a", "", 1)])], &[]).unwrap_err(), FcdError::BadText);
        assert_eq!(
            write(&[(TableId::Cangjie3, vec![]), (TableId::Cangjie3, vec![])], &[]).unwrap_err(),
            FcdError::DuplicateTable(1)
        );
        assert_eq!(write(&[], &[(String::new(), 1)]).unwrap_err(), FcdError::BadText);
    }

    #[test]
    fn dedups_same_code_and_text() {
        let bytes = write(
            &[(TableId::Cangjie3, vec![se("a", "日", 5), se("a", "日", 1), se("a", "曰", 3)])],
            &[("日".into(), 1), ("日".into(), 5)],
        )
        .unwrap();
        let d = Dict::from_bytes(&bytes).unwrap();
        let a: Vec<_> = d.lookup(TableId::Cangjie3, "a").iter().map(|c| (c.text, c.freq)).collect();
        assert_eq!(a, [("日", 5), ("曰", 3)]);
        assert_eq!(d.lexicon_len(), 1);
        assert_eq!(d.word_freq("日"), Some(5));
    }

    #[test]
    fn zhuyin_readings_sorted_by_rank() {
        let z = vec![
            ("行	ㄏㄤˊ".to_string(), 2),
            ("行	ㄒㄧㄥˊ".to_string(), 3),
            ("行	ㄏㄤˋ".to_string(), 0),
            ("行人	ㄒㄧㄥˊ".to_string(), 9),
            ("明	ㄇㄧㄥˊ".to_string(), 3),
        ];
        let bytes = write_ext(&[(TableId::Cangjie3, vec![se("a", "日", 1)])], &[(ZHUYIN_ID, z)], 0).unwrap();
        let d = Dict::from_bytes(&bytes).unwrap();
        assert_eq!(d.zhuyin_of("行"), ["ㄒㄧㄥˊ", "ㄏㄤˊ", "ㄏㄤˋ"]);
        assert_eq!(d.zhuyin_of("明"), ["ㄇㄧㄥˊ"]);
        assert!(d.zhuyin_of("日").is_empty());
        assert!(d.zhuyin_of("").is_empty());
    }
}
