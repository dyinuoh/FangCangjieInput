// SPDX-License-Identifier: GPL-3.0-or-later
//! system.fcd：編譯後的系統詞庫。
//!
//! M0 版的格式（format 1）只放單字碼表，每套碼表一個依碼排序的陣列，
//! 以二分搜尋查詢。之後加入 FST 索引、詞與詞對時提升 format 版本號；
//! 讀取端遇到不認得的版本一律拒絕，不猜。
//!
//! 版面（全部 little-endian）：
//!
//! ```text
//! 檔頭 24 bytes
//!   0  magic        b"FCD\0"
//!   4  format       u32 = 1
//!   8  table_count  u32
//!  12  reserved     u32 = 0
//!  16  checksum     u64  FNV-1a 64，涵蓋第 24 byte 之後的全部內容
//! 碼表目錄，每套 20 bytes
//!   table_id u32, entry_count u32, entries_offset u32, strings_offset u32, strings_len u32
//! 條目陣列，每筆 16 bytes，依 (code, 頻率由高到低, 字) 排序
//!   code [u8; 6]（a–z，不足補 0）, text_len u8, reserved u8, text_offset u32, freq u32
//! 字串區：UTF-8
//! ```

use std::fmt;

pub const MAGIC: &[u8; 4] = b"FCD\0";
pub const FORMAT_VERSION: u32 = 1;
pub const MAX_CODE_LEN: usize = 6;

const HEADER_LEN: usize = 24;
const DIR_ENTRY_LEN: usize = 20;
const ENTRY_LEN: usize = 16;

/// 碼表代號。數值寫進檔案，不可更動。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u32)]
pub enum TableId {
    Cangjie3 = 1,
    Cangjie5 = 2,
}

impl TableId {
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            1 => Some(TableId::Cangjie3),
            2 => Some(TableId::Cangjie5),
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
            FcdError::Unsorted => write!(f, "條目未依碼排序"),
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
    let s = d.get(off..off + 4).ok_or(FcdError::OutOfBounds)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn u64_at(d: &[u8], off: usize) -> Result<u64, FcdError> {
    let s = d.get(off..off + 8).ok_or(FcdError::OutOfBounds)?;
    let mut b = [0u8; 8];
    b.copy_from_slice(s);
    Ok(u64::from_le_bytes(b))
}

/// 已驗證過的一筆碼表條目。
#[derive(Clone, Debug)]
struct Entry {
    code: [u8; MAX_CODE_LEN],
    text_start: u32,
    text_len: u8,
    freq: u32,
}

#[derive(Clone, Debug)]
struct Table {
    id: TableId,
    entries: Vec<Entry>,
    strings_start: usize,
}

/// 載入到記憶體的系統詞庫。建立時已完整驗證，查詢不會失敗也不會 panic。
pub struct Dict {
    data: Box<[u8]>,
    tables: Vec<Table>,
}

impl fmt::Debug for Dict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dict")
            .field("bytes", &self.data.len())
            .field("tables", &self.tables.iter().map(|t| (t.id, t.entries.len())).collect::<Vec<_>>())
            .finish()
    }
}

/// 一個候選字及其系統頻率。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate<'a> {
    pub text: &'a str,
    pub freq: u32,
}

/// 萬用字元查詢的一筆結果，附上實際的碼。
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

fn code_key(code: &str) -> Option<[u8; MAX_CODE_LEN]> {
    let b = code.as_bytes();
    if b.is_empty() || b.len() > MAX_CODE_LEN || !b.iter().all(|c| c.is_ascii_lowercase()) {
        return None;
    }
    let mut k = [0u8; MAX_CODE_LEN];
    k[..b.len()].copy_from_slice(b);
    Some(k)
}

impl Dict {
    /// 從位元組載入並驗證詞庫（會複製一份）。
    pub fn from_bytes(bytes: &[u8]) -> Result<Dict, FcdError> {
        let data: Box<[u8]> = bytes.into();
        if data.len() < HEADER_LEN {
            return Err(FcdError::TooShort);
        }
        if &data[0..4] != MAGIC {
            return Err(FcdError::BadMagic);
        }
        let version = u32_at(&data, 4)?;
        if version != FORMAT_VERSION {
            return Err(FcdError::UnsupportedVersion(version));
        }
        let table_count = u32_at(&data, 8)? as usize;
        let checksum = u64_at(&data, 16)?;
        if fnv1a64(&data[HEADER_LEN..]) != checksum {
            return Err(FcdError::ChecksumMismatch);
        }

        let mut tables: Vec<Table> = Vec::with_capacity(table_count.min(16));
        for t in 0..table_count {
            let dir = HEADER_LEN
                .checked_add(t.checked_mul(DIR_ENTRY_LEN).ok_or(FcdError::OutOfBounds)?)
                .ok_or(FcdError::OutOfBounds)?;
            let raw_id = u32_at(&data, dir)?;
            let id = TableId::from_u32(raw_id).ok_or(FcdError::UnknownTable(raw_id))?;
            if tables.iter().any(|x| x.id == id) {
                return Err(FcdError::DuplicateTable(raw_id));
            }
            let count = u32_at(&data, dir + 4)? as usize;
            let entries_off = u32_at(&data, dir + 8)? as usize;
            let strings_off = u32_at(&data, dir + 12)? as usize;
            let strings_len = u32_at(&data, dir + 16)? as usize;

            let entries_end = count
                .checked_mul(ENTRY_LEN)
                .and_then(|n| n.checked_add(entries_off))
                .ok_or(FcdError::OutOfBounds)?;
            let strings_end = strings_off.checked_add(strings_len).ok_or(FcdError::OutOfBounds)?;
            if entries_end > data.len() || strings_end > data.len() {
                return Err(FcdError::OutOfBounds);
            }
            let strings = &data[strings_off..strings_end];

            let mut entries = Vec::with_capacity(count);
            for i in 0..count {
                let e = entries_off + i * ENTRY_LEN;
                let mut code = [0u8; MAX_CODE_LEN];
                code.copy_from_slice(&data[e..e + MAX_CODE_LEN]);
                let code_len = code.iter().position(|&c| c == 0).unwrap_or(MAX_CODE_LEN);
                if code_len == 0
                    || !code[..code_len].iter().all(|c| c.is_ascii_lowercase())
                    || !code[code_len..].iter().all(|&c| c == 0)
                {
                    return Err(FcdError::BadCode);
                }
                let text_len = data[e + 6];
                let text_start = u32_at(&data, e + 8)?;
                let freq = u32_at(&data, e + 12)?;
                let s = text_start as usize;
                let text = strings
                    .get(s..s + text_len as usize)
                    .ok_or(FcdError::OutOfBounds)?;
                if text.is_empty() || std::str::from_utf8(text).is_err() {
                    return Err(FcdError::BadText);
                }
                if let Some(prev) = entries.last() {
                    let prev: &Entry = prev;
                    if prev.code > code {
                        return Err(FcdError::Unsorted);
                    }
                }
                entries.push(Entry { code, text_start, text_len, freq });
            }
            tables.push(Table { id, entries, strings_start: strings_off });
        }
        Ok(Dict { data, tables })
    }

    pub fn has_table(&self, id: TableId) -> bool {
        self.tables.iter().any(|t| t.id == id)
    }

    pub fn table_ids(&self) -> Vec<TableId> {
        self.tables.iter().map(|t| t.id).collect()
    }

    pub fn entry_count(&self, id: TableId) -> usize {
        self.tables.iter().find(|t| t.id == id).map_or(0, |t| t.entries.len())
    }

    fn text<'a>(&'a self, t: &Table, e: &Entry) -> &'a str {
        let s = t.strings_start + e.text_start as usize;
        // 已在 from_bytes 驗證過範圍與 UTF-8。
        std::str::from_utf8(&self.data[s..s + e.text_len as usize]).unwrap_or("")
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
        let Some(t) = self.tables.iter().find(|t| t.id == table) else { return Vec::new() };

        // 開頭的固定字母可以先用二分搜尋縮小範圍。
        let lit_len = p.iter().position(|&c| c == b'*' || c == b'?').unwrap_or(p.len());
        let (lo, hi) = if lit_len == 0 {
            (0, t.entries.len())
        } else {
            let prefix = &p[..lit_len];
            let lo = t.entries.partition_point(|e| &e.code[..] < prefix);
            let hi = lo + t.entries[lo..].partition_point(|e| e.code.starts_with(prefix));
            (lo, hi)
        };

        let mut found: Vec<(&Entry, usize)> = Vec::new();
        for e in &t.entries[lo..hi] {
            let len = e.code.iter().position(|&c| c == 0).unwrap_or(MAX_CODE_LEN);
            if wildcard_match(p, &e.code[..len]) {
                found.push((e, len));
            }
        }
        found.sort_by(|(a, al), (b, bl)| b.freq.cmp(&a.freq).then(al.cmp(bl)).then(a.code.cmp(&b.code)));

        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (e, len) in found {
            let text = self.text(t, e);
            if !seen.insert(text) {
                continue;
            }
            out.push(Match {
                text,
                code: String::from_utf8_lossy(&e.code[..len]).into_owned(),
                freq: e.freq,
            });
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    /// 查完整碼對應的字，依頻率由高到低（同頻依檔案順序，即碼位）。
    pub fn lookup(&self, table: TableId, code: &str) -> Vec<Candidate<'_>> {
        let Some(key) = code_key(code) else { return Vec::new() };
        let Some(t) = self.tables.iter().find(|t| t.id == table) else { return Vec::new() };
        let start = t.entries.partition_point(|e| e.code < key);
        t.entries[start..]
            .iter()
            .take_while(|e| e.code == key)
            .map(|e| Candidate { text: self.text(t, e), freq: e.freq })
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

/// 把各碼表的原始條目編成 system.fcd 位元組。
pub fn write(tables: &[(TableId, Vec<SourceEntry>)]) -> Result<Vec<u8>, FcdError> {
    let mut body: Vec<u8> = Vec::new();
    let dir_len = tables.len() * DIR_ENTRY_LEN;
    // 目錄先佔位，最後填回。
    body.resize(dir_len, 0);
    let mut seen = Vec::new();

    for (ti, (id, src)) in tables.iter().enumerate() {
        if seen.contains(id) {
            return Err(FcdError::DuplicateTable(*id as u32));
        }
        seen.push(*id);

        let mut items: Vec<&SourceEntry> = src.iter().collect();
        for e in &items {
            if code_key(&e.code).is_none() {
                return Err(FcdError::BadCode);
            }
            if e.text.is_empty() || e.text.len() > u8::MAX as usize {
                return Err(FcdError::BadText);
            }
        }
        items.sort_by(|a, b| {
            a.code
                .cmp(&b.code)
                .then(b.freq.cmp(&a.freq))
                .then(a.text.cmp(&b.text))
        });
        // 同碼同字只留頻率最高的一筆（排序後第一筆）。
        let mut keep = std::collections::HashSet::new();
        items.retain(|e| keep.insert((e.code.as_str(), e.text.as_str())));

        // 字串區：同一個字只存一次。
        let mut strings: Vec<u8> = Vec::new();
        let mut offsets: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
        let mut entry_bytes: Vec<u8> = Vec::with_capacity(items.len() * ENTRY_LEN);
        for e in &items {
            let off = *offsets.entry(e.text.as_str()).or_insert_with(|| {
                let o = strings.len() as u32;
                strings.extend_from_slice(e.text.as_bytes());
                o
            });
            let key = code_key(&e.code).ok_or(FcdError::BadCode)?;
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

        let to_u32 = |v: usize| u32::try_from(v).map_err(|_| FcdError::OutOfBounds);
        let d = ti * DIR_ENTRY_LEN;
        body[d..d + 4].copy_from_slice(&(*id as u32).to_le_bytes());
        body[d + 4..d + 8].copy_from_slice(&to_u32(items.len())?.to_le_bytes());
        body[d + 8..d + 12].copy_from_slice(&to_u32(entries_off)?.to_le_bytes());
        body[d + 12..d + 16].copy_from_slice(&to_u32(strings_off)?.to_le_bytes());
        body[d + 16..d + 20].copy_from_slice(&to_u32(strings.len())?.to_le_bytes());
    }

    let mut out = Vec::with_capacity(HEADER_LEN + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&(tables.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&fnv1a64(&body).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn se(code: &str, text: &str, freq: u32) -> SourceEntry {
        SourceEntry { code: code.into(), text: text.into(), freq }
    }

    pub(crate) fn sample_dict() -> Dict {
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
        ];
        let c5 = vec![se("l", "中", 80888)];
        Dict::from_bytes(&write(&[(TableId::Cangjie3, c3), (TableId::Cangjie5, c5)]).unwrap())
            .unwrap()
    }

    #[test]
    fn roundtrip_and_order() {
        let d = sample_dict();
        assert!(d.has_table(TableId::Cangjie3));
        assert_eq!(d.entry_count(TableId::Cangjie3), 10);
        let su: Vec<_> = d.lookup(TableId::Cangjie3, "su").iter().map(|c| c.text).collect();
        assert_eq!(su, ["已", "己", "巳"]);
        assert_eq!(d.lookup(TableId::Cangjie3, "l")[0].text, "中");
        assert!(d.lookup(TableId::Cangjie3, "zzz").is_empty());
        assert!(d.lookup(TableId::Cangjie3, "").is_empty());
        assert!(d.lookup(TableId::Cangjie3, "ABC").is_empty());
        assert!(d.lookup(TableId::Cangjie3, "abcdefg").is_empty());
        assert_eq!(d.lookup(TableId::Cangjie5, "l").len(), 1);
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
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].text, r[0].code.as_str()), ("們", "oan"));
        let r: Vec<_> = d.search(TableId::Cangjie3, "o*", 10).iter().map(|m| m.text).collect();
        assert_eq!(r, ["們", "什", "午"]);
        assert_eq!(d.search(TableId::Cangjie3, "o*", 2).len(), 2);
        assert!(d.search(TableId::Cangjie3, "**", 10).is_empty());
        assert!(d.search(TableId::Cangjie3, "a1", 10).is_empty());
        assert!(d.search(TableId::Cangjie3, "*z", 10).is_empty());
    }

    #[test]
    fn prefix_is_not_a_match() {
        let d = sample_dict();
        // "hq" 是 "hqi" 的前綴，但不是完整碼。
        assert!(d.lookup(TableId::Cangjie3, "hq").is_empty());
    }

    #[test]
    fn rejects_corruption() {
        let bytes = write(&[(TableId::Cangjie3, vec![se("a", "日", 1)])]).unwrap();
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

    #[test]
    fn rejects_bad_offsets_even_with_valid_checksum() {
        let mut bytes = write(&[(TableId::Cangjie3, vec![se("a", "日", 1)])]).unwrap();
        // 把 entry_count 改成很大，再重算校驗碼。
        bytes[HEADER_LEN + 4..HEADER_LEN + 8].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        let sum = fnv1a64(&bytes[HEADER_LEN..]);
        bytes[16..24].copy_from_slice(&sum.to_le_bytes());
        assert_eq!(Dict::from_bytes(&bytes).unwrap_err(), FcdError::OutOfBounds);
    }

    #[test]
    fn writer_validates_input() {
        assert_eq!(
            write(&[(TableId::Cangjie3, vec![se("A1", "x", 1)])]).unwrap_err(),
            FcdError::BadCode
        );
        assert_eq!(
            write(&[(TableId::Cangjie3, vec![se("a", "", 1)])]).unwrap_err(),
            FcdError::BadText
        );
        assert_eq!(
            write(&[(TableId::Cangjie3, vec![]), (TableId::Cangjie3, vec![])]).unwrap_err(),
            FcdError::DuplicateTable(1)
        );
    }

    #[test]
    fn dedups_same_code_and_text() {
        let bytes = write(&[(
            TableId::Cangjie3,
            vec![se("a", "日", 5), se("a", "日", 1), se("a", "曰", 3)],
        )])
        .unwrap();
        let d = Dict::from_bytes(&bytes).unwrap();
        let a: Vec<_> = d.lookup(TableId::Cangjie3, "a").iter().map(|c| (c.text, c.freq)).collect();
        assert_eq!(a, [("日", 5), ("曰", 3)]);
    }
}
