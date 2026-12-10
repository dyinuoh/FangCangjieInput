// SPDX-License-Identifier: GPL-3.0-or-later
//! dictc：方倉詞庫編譯工具。
//!
//! ```text
//! dictc import-ibus <ibus 碼表.txt> [--freq phrase.occ] -o data/cangjie3.tsv
//!     把 ibus-table 格式的倉頡碼表轉成 `碼<Tab>字<Tab>頻率`；
//!     頻率取自小麥注音 phrase.occ 的單字次數，查不到為 0。
//! dictc import-rime <cangjie5.base.dict.yaml> [--freq phrase.occ] -o data/cangjie5.tsv
//!     把 RIME 碼表（text<Tab>code）轉成 `碼<Tab>字<Tab>頻率`。
//! dictc import-rime-stem <cangjie5.stem.dict.yaml> -o data/cangjie5-stem.tsv
//!     把 RIME 構詞碼表（text<Tab>code<Tab>stem）轉成 `構詞碼<Tab>字<Tab>五代碼`。
//! dictc import-words --freq phrase.occ -o data/words.tsv
//!     從小麥注音 phrase.occ 取出兩字以上、全為漢字且次數大於 0 的詞，寫成 `詞<Tab>頻率`。
//! dictc import-zhuyin <BPMFBase.txt> --h1 heterophony1.list --h2 heterophony2.list --h3 heterophony3.list
//!             [--mappings BPMFMappings.txt --freq phrase.occ] -o data/zhuyin.tsv
//!     從小麥注音的單字讀音表取出漢字的注音，寫成 `字<Tab>注音<Tab>常用程度`；
//!     多音字依 heterophony1～3（第一～三常用讀音）排名，同名次再比該讀音在詞裡出現的次數。
//! dictc import-symbols --unicode data/unicode --cldr data/cldr --categories data/symbols/categories.txt
//!             --blocks-zh data/symbols/blocks-zh.tsv -o data/symbols.tsv
//!     從 Unicode、CLDR 與自編分類表產生符號表資料（見 symbols.rs）。
//! dictc import-opencc <OpenCC 的 data/dictionary 資料夾> -o data/t2s.tsv
//!     打繁出簡的轉換表：從 OpenCC 的 TSCharacters、TSPhrases、TWVariants、TWVariantsRevPhrases、
//!     TWPhrasesRev 取出，寫成 `層級<Tab>繁<Tab>簡`（層級見 fangcang_core::t2s）。
//!     每個鍵只取第一個值；簡體在 BMP 以外的單字（多數字型顯示不出來）不收，保留繁體。
//! dictc build --cangjie3 data/cangjie3.tsv [--cangjie5 data/cangjie5.tsv] [--extra data/cangjie-extra.tsv]
//!             [--stem data/cangjie5-stem.tsv] [--words data/words.tsv] [--zhuyin data/zhuyin.tsv]
//!             [--symbols data/symbols.tsv] [--idioms data/idioms.tsv] [--t2s data/t2s.tsv] -o system.fcd
//!     --extra：手動補充的單字碼（格式同碼表），同時加入三代與五代碼表；碼表已有同碼同字的就略過。
//!     --idioms：成語表（tools/idioms/import_idioms.py 產生）；編成成語表與字索引，全為漢字的成語也併入詞表。
//!     --t2s：打繁出簡的轉換表（import-opencc 產生）；另由它與字頻算出簡體專用字表（手動加詞檢查用）。
//!     把碼表與詞表編成 system.fcd：單字碼表、簡易碼表、構詞碼表、依兩種構詞規則算出的詞碼表、字詞頻率表、注音表。
//! dictc lookup <system.fcd> <碼> [--table 3|5|w1|w2|w51|w52|q|q5|qw|qw5|s3|s5]
//!     查碼，檢查編譯結果用。
//! dictc type <system.fcd> "<碼> <碼> …"
//!     模擬在組字區逐段打碼、按空白，印出組字區與聯想詞，檢查自動挑字用。
//! dictc t2s <system.fcd> "<繁體文字>" [--tw 1]
//!     打繁出簡：印出轉換結果（--tw 1 時也換大陸用語），檢查轉換表用。
//! ```

use std::collections::HashMap;
use std::fs;
use std::process::ExitCode;

use fangcang_core::fcd::{self, SourceEntry, TableId};
use fangcang_core::idiom;
use fangcang_core::t2s;
use fangcang_core::derive::{quick_chars, CharCodes};
use fangcang_core::learn::quick_table;
use fangcang_core::Dict;

mod symbols;

pub(crate) type Result<T> = std::result::Result<T, String>;

pub(crate) fn usage() -> String {
    "用法：\n  dictc import-ibus <ibus 碼表.txt> [--freq phrase.occ] -o <輸出.tsv>\n  \
     dictc import-rime <cangjie5.base.dict.yaml> [--freq phrase.occ] -o <輸出.tsv>\n  \
     dictc import-rime-stem <cangjie5.stem.dict.yaml> -o <輸出.tsv>\n  \
     dictc import-words --freq phrase.occ -o <words.tsv>\n  \
     dictc import-zhuyin <BPMFBase.txt> [--h1 heterophony1.list] [--h2 …] [--h3 …] [--mappings BPMFMappings.txt --freq phrase.occ] -o <zhuyin.tsv>\n  \
     dictc build --cangjie3 <cangjie3.tsv> [--cangjie5 <cangjie5.tsv>] [--extra <extra.tsv>] [--stem <stem.tsv>] [--words <words.tsv>] [--zhuyin <zhuyin.tsv>] [--symbols <symbols.tsv>] [--idioms <idioms.tsv>] [--t2s <t2s.tsv>] -o <system.fcd>\n  \
     dictc import-opencc <OpenCC data/dictionary 資料夾> -o <t2s.tsv>\n  \
     dictc import-symbols --unicode <資料夾> --cldr <資料夾> --categories <categories.txt> [--blocks-zh <blocks-zh.tsv>] -o <symbols.tsv>\n  \
     dictc lookup <system.fcd> <碼> [--table 3|5|w1|w2|w51|w52|q|q5|qw|qw5|s3|s5]
       dictc type <system.fcd> \"<碼> <碼> …\"\n  \
     dictc t2s <system.fcd> \"<繁體文字>\" [--tw 1]"
        .to_string()
}

/// 解析 `--名稱 值` 形式的選項，其餘當作位置參數。
fn parse_args(args: &[String]) -> Result<(Vec<String>, HashMap<String, String>)> {
    let mut pos = Vec::new();
    let mut opts = HashMap::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if let Some(name) = a.strip_prefix("--").or_else(|| a.strip_prefix('-')) {
            let v = it.next().ok_or_else(|| format!("選項 {a} 缺少值"))?;
            opts.insert(name.to_string(), v.clone());
        } else {
            pos.push(a.clone());
        }
    }
    Ok((pos, opts))
}

pub(crate) fn read_text(path: &str) -> Result<String> {
    let bytes = fs::read(path).map_err(|e| format!("讀取 {path} 失敗：{e}"))?;
    let s = String::from_utf8(bytes).map_err(|_| format!("{path} 不是 UTF-8"))?;
    Ok(s.strip_prefix('\u{feff}').unwrap_or(&s).to_string())
}

fn is_code(s: &str) -> bool {
    !s.is_empty() && s.len() <= fcd::MAX_CODE_LEN && s.bytes().all(|b| b.is_ascii_lowercase())
}

/// 讀小麥注音 phrase.occ：每行 `字詞 次數`。
fn read_freq(path: &str) -> Result<HashMap<String, u32>> {
    let mut m = HashMap::new();
    for line in read_text(path)?.lines() {
        let mut p = line.split_whitespace();
        if let (Some(w), Some(n), None) = (p.next(), p.next(), p.next()) {
            if let Ok(n) = n.parse::<u32>() {
                m.insert(w.to_string(), n);
            }
        }
    }
    Ok(m)
}

/// 從 ibus-table 檔取出 BEGIN_TABLE 與 END_TABLE 之間、碼為 a–z 的條目。
fn parse_ibus(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut in_table = false;
    for line in text.lines() {
        let t = line.trim_end_matches('\r');
        match t {
            "BEGIN_TABLE" => in_table = true,
            "END_TABLE" => in_table = false,
            _ if in_table => {
                let mut f = t.split('\t');
                if let (Some(code), Some(ch)) = (f.next(), f.next()) {
                    if is_code(code) && !ch.is_empty() {
                        out.push((code.to_string(), ch.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn import_ibus(pos: &[String], opts: &HashMap<String, String>) -> Result<()> {
    let src = pos.first().ok_or_else(usage)?;
    let out = opts.get("o").ok_or_else(usage)?;
    let freq = match opts.get("freq") {
        Some(p) => read_freq(p)?,
        None => HashMap::new(),
    };
    let entries = parse_ibus(&read_text(src)?);
    if entries.is_empty() {
        return Err(format!("{src} 中沒有找到任何碼表條目"));
    }
    let mut s = String::new();
    s.push_str("# 方倉輸入法碼表：碼<Tab>字<Tab>頻率\n");
    s.push_str("# 由 tools/dictc import-ibus 產生，來源與授權見 data/LICENSES.md\n");
    let mut with_freq = 0usize;
    for (code, ch) in &entries {
        let f = freq.get(ch).copied().unwrap_or(0);
        if f > 0 {
            with_freq += 1;
        }
        s.push_str(&format!("{code}\t{ch}\t{f}\n"));
    }
    fs::write(out, s).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    eprintln!("已寫入 {out}：{} 筆，其中 {with_freq} 筆有頻率", entries.len());
    Ok(())
}

/// RIME 碼表檔（*.dict.yaml）`...` 之後的條目，每行以 Tab 分欄；# 開頭與空行略過。
fn parse_rime(text: &str) -> Vec<Vec<&str>> {
    let mut out = Vec::new();
    let mut body = false;
    for line in text.lines() {
        let t = line.trim_end_matches('\r');
        if !body {
            body = t == "...";
            continue;
        }
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        out.push(t.split('\t').collect());
    }
    out
}

/// 一個字（不含組合字元等多碼點字串）。
fn single_char(s: &str) -> bool {
    s.chars().count() == 1
}

fn import_rime(pos: &[String], opts: &HashMap<String, String>) -> Result<()> {
    let src = pos.first().ok_or_else(usage)?;
    let out = opts.get("o").ok_or_else(usage)?;
    let freq = match opts.get("freq") {
        Some(p) => read_freq(p)?,
        None => HashMap::new(),
    };
    let text = read_text(src)?;
    let rows = parse_rime(&text);
    let mut s = String::new();
    s.push_str("# 方倉輸入法碼表：碼<Tab>字<Tab>頻率\n");
    s.push_str("# 由 tools/dictc import-rime 產生，來源與授權見 data/LICENSES.md\n");
    let (mut n, mut with_freq, mut skipped) = (0usize, 0usize, 0usize);
    for f in &rows {
        match f.as_slice() {
            [ch, code, ..] if single_char(ch) && is_code(code) => {
                let fr = freq.get(*ch).copied().unwrap_or(0);
                if fr > 0 {
                    with_freq += 1;
                }
                s.push_str(&format!("{code}\t{ch}\t{fr}\n"));
                n += 1;
            }
            _ => skipped += 1,
        }
    }
    if n == 0 {
        return Err(format!("{src} 中沒有找到任何碼表條目"));
    }
    fs::write(out, s).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    eprintln!("已寫入 {out}：{n} 筆，其中 {with_freq} 筆有頻率；略過 {skipped} 行");
    Ok(())
}

/// 構詞碼：a–z 與 '，不以 ' 開頭，最長 MAX_CODE_LEN。
fn is_stem(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= fcd::MAX_CODE_LEN
        && !s.starts_with('\'')
        && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'\'')
}

fn import_rime_stem(pos: &[String], opts: &HashMap<String, String>) -> Result<()> {
    let src = pos.first().ok_or_else(usage)?;
    let out = opts.get("o").ok_or_else(usage)?;
    let text = read_text(src)?;
    let mut s = String::new();
    s.push_str("# 方倉輸入法構詞碼表：構詞碼<Tab>字<Tab>五代碼\n");
    s.push_str("# 由 tools/dictc import-rime-stem 產生，來源與授權見 data/LICENSES.md\n");
    let mut n = 0usize;
    for f in parse_rime(&text) {
        match f.as_slice() {
            [ch, code, stem, ..] if single_char(ch) && is_code(code) && is_stem(stem) => {
                s.push_str(&format!("{stem}\t{ch}\t{code}\n"));
                n += 1;
            }
            [ch, code, stem, ..] => eprintln!("略過：{ch}\t{code}\t{stem}（構詞碼超過 {} 碼或格式不符）", fcd::MAX_CODE_LEN),
            _ => {}
        }
    }
    fs::write(out, s).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    eprintln!("已寫入 {out}：{n} 筆");
    Ok(())
}

/// 讀 `構詞碼<Tab>字<Tab>五代碼` 檔。
fn read_stems(path: &str) -> Result<Vec<(String, String, String)>> {
    let mut v = Vec::new();
    for (i, line) in read_text(path)?.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            [stem, ch, code] if is_stem(stem) && single_char(ch) && is_code(code) => {
                v.push((stem.to_string(), ch.to_string(), code.to_string()))
            }
            _ => return Err(format!("{path} 第 {} 行格式錯誤：{line}", i + 1)),
        }
    }
    Ok(v)
}

/// CJK 統一漢字（含擴充 A–F 與相容字）。
fn is_han(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// 從 phrase.occ 取出詞：兩字以上、全為漢字、次數大於 0；依次數由高到低。
fn select_words(freq: &HashMap<String, u32>) -> Vec<(&str, u32)> {
    let mut words: Vec<(&str, u32)> = freq
        .iter()
        .filter(|(w, &n)| n > 0 && w.chars().count() >= 2 && w.chars().all(is_han))
        .map(|(w, &n)| (w.as_str(), n))
        .collect();
    words.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    words
}

fn import_words(opts: &HashMap<String, String>) -> Result<()> {
    let src = opts.get("freq").ok_or_else(usage)?;
    let out = opts.get("o").ok_or_else(usage)?;
    let freq = read_freq(src)?;
    let words = select_words(&freq);
    let mut s = String::new();
    s.push_str("# 方倉輸入法詞表：詞<Tab>頻率\n");
    s.push_str("# 由 tools/dictc import-words 產生，來源與授權見 data/LICENSES.md\n");
    for (w, n) in &words {
        s.push_str(&format!("{w}\t{n}\n"));
    }
    fs::write(out, s).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    eprintln!("已寫入 {out}：{} 個詞", words.len());
    Ok(())
}

/// 讀 `詞<Tab>頻率` 檔；# 開頭與空行略過。
fn read_words(path: &str) -> Result<Vec<(String, u32)>> {
    let mut v = Vec::new();
    for (i, line) in read_text(path)?.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || format!("{path} 第 {} 行格式錯誤：{line}", i + 1);
        let (w, n) = line.split_once('\t').ok_or_else(bad)?;
        let n = n.trim().parse::<u32>().map_err(|_| bad())?;
        if w.is_empty() {
            return Err(bad());
        }
        v.push((w.to_string(), n));
    }
    Ok(v)
}

/// 注音符號（含聲調與輕聲記號）。
fn is_zhuyin(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| matches!(c, '\u{3105}'..='\u{312F}' | '\u{31A0}'..='\u{31BF}' | 'ˊ' | 'ˇ' | 'ˋ' | '˙'))
}

/// 小麥注音 heterophony 清單：每行 `字 注音`。
fn read_heterophony(path: &str) -> Result<Vec<(String, String)>> {
    Ok(read_text(path)?
        .lines()
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            match (p.next(), p.next()) {
                (Some(c), Some(z)) => Some((c.to_string(), z.to_string())),
                _ => None,
            }
        })
        .collect())
}

/// 從 BPMFBase.txt（`字 注音 拼音 鍵 編碼`）取出單一漢字的讀音，依 heterophony 清單給常用程度。
fn parse_zhuyin(base: &str, ranks: &HashMap<(String, String), u32>) -> Vec<(String, String, u32)> {
    let mut out: Vec<(String, String, u32)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in base.lines() {
        let mut p = line.split_whitespace();
        let (Some(ch), Some(z)) = (p.next(), p.next()) else { continue };
        if !single_char(ch) || !ch.chars().all(is_han) || !is_zhuyin(z) {
            continue;
        }
        if seen.insert((ch.to_string(), z.to_string())) {
            let rank = ranks.get(&(ch.to_string(), z.to_string())).copied().unwrap_or(0);
            out.push((ch.to_string(), z.to_string(), rank));
        }
    }
    out
}

/// 每個（字, 讀音）在詞裡出現的總次數：BPMFMappings（`詞 注音 注音 …`）配上 phrase.occ 的詞頻。
fn reading_usage(mappings: &str, freq: &HashMap<String, u32>) -> HashMap<(String, String), u64> {
    let mut usage: HashMap<(String, String), u64> = HashMap::new();
    for line in mappings.lines() {
        let mut p = line.split_whitespace();
        let Some(word) = p.next() else { continue };
        let readings: Vec<&str> = p.collect();
        let chars: Vec<char> = word.chars().collect();
        if chars.len() != readings.len() {
            continue;
        }
        let n = u64::from(freq.get(word).copied().unwrap_or(0));
        if n == 0 {
            continue;
        }
        for (c, z) in chars.iter().zip(readings) {
            *usage.entry((c.to_string(), z.to_string())).or_default() += n;
        }
    }
    usage
}

/// 常用程度：heterophony 名次（第一常用 3 … 第三 1）優先，同名次再比詞中出現次數。
const USAGE_CAP: u64 = 99_999_999;
fn zhuyin_rank(rank: u32, usage: u64) -> u32 {
    rank * 100_000_000 + usage.min(USAGE_CAP) as u32
}

fn import_zhuyin(pos: &[String], opts: &HashMap<String, String>) -> Result<()> {
    let [src] = pos else { return Err(usage()) };
    let out = opts.get("o").ok_or_else(usage)?;
    let mut ranks = HashMap::new();
    for (name, rank) in [("h3", 1), ("h2", 2), ("h1", 3)] {
        if let Some(p) = opts.get(name) {
            for key in read_heterophony(p)? {
                ranks.insert(key, rank);
            }
        }
    }
    let usage = match (opts.get("mappings"), opts.get("freq")) {
        (Some(m), Some(f)) => reading_usage(&read_text(m)?, &read_freq(f)?),
        _ => HashMap::new(),
    };
    let ranks: HashMap<(String, String), u32> = {
        let mut keys: Vec<&(String, String)> = ranks.keys().chain(usage.keys()).collect();
        keys.sort();
        keys.dedup();
        keys.into_iter()
            .map(|k| (k.clone(), zhuyin_rank(ranks.get(k).copied().unwrap_or(0), usage.get(k).copied().unwrap_or(0))))
            .collect()
    };
    let rows = parse_zhuyin(&read_text(src)?, &ranks);
    let mut s = String::new();
    s.push_str("# 方倉輸入法注音表：字<Tab>注音<Tab>常用程度（越大越常用）\n");
    s.push_str("# 由 tools/dictc import-zhuyin 產生，來源與授權見 data/LICENSES.md\n");
    for (c, z, r) in &rows {
        s.push_str(&format!("{c}\t{z}\t{r}\n"));
    }
    fs::write(out, s).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    eprintln!("已寫入 {out}：{} 筆讀音", rows.len());
    Ok(())
}

/// 讀 `字<Tab>注音<Tab>常用程度` 檔，轉成注音表的條目（「字\t注音」→ 常用程度）。
fn read_zhuyin(path: &str) -> Result<Vec<(String, u32)>> {
    let mut v = Vec::new();
    for (i, line) in read_text(path)?.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        let bad = || format!("{path} 第 {} 行格式錯誤：{line}", i + 1);
        if f.len() != 3 || !single_char(f[0]) || !is_zhuyin(f[1]) {
            return Err(bad());
        }
        let rank = f[2].parse::<u32>().map_err(|_| bad())?;
        v.push((format!("{}\t{}", f[0], f[1]), rank));
    }
    Ok(v)
}

/// 讀 `碼<Tab>字<Tab>頻率` 檔；# 開頭與空行略過。
fn read_tsv(path: &str) -> Result<Vec<SourceEntry>> {
    let mut v = Vec::new();
    for (i, line) in read_text(path)?.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        let bad = || format!("{path} 第 {} 行格式錯誤：{line}", i + 1);
        if f.len() < 2 || !is_code(f[0]) || f[1].is_empty() {
            return Err(bad());
        }
        let freq = match f.get(2) {
            Some(n) => n.parse::<u32>().map_err(|_| bad())?,
            None => 0,
        };
        v.push(SourceEntry { code: f[0].to_string(), text: f[1].to_string(), freq });
    }
    Ok(v)
}

/// 讀成語表：`成語<Tab>編號<Tab>主條（1／0）`。
fn read_idioms(path: &str) -> Result<Vec<(String, u32, bool)>> {
    let mut v = Vec::new();
    for (i, line) in read_text(path)?.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || format!("{path} 第 {} 行格式錯誤：{line}", i + 1);
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 3 || f[0].is_empty() || !f[0].chars().any(is_han) {
            return Err(bad());
        }
        let num = f[1].parse::<u32>().map_err(|_| bad())?;
        let main = match f[2] {
            "1" => true,
            "0" => false,
            _ => return Err(bad()),
        };
        v.push((f[0].to_string(), num, main));
    }
    Ok(v)
}

/// 成語表與字索引（見 fangcang_core::idiom）。詞頻取自詞表。
#[allow(clippy::type_complexity)]
fn idiom_tables(idioms: &[(String, u32, bool)], words: &[(String, u32)]) -> (Vec<(String, u32)>, Vec<(String, u32)>) {
    let freq: HashMap<&str, u32> = words.iter().map(|(w, n)| (w.as_str(), *n)).collect();
    let mut table = Vec::new();
    let mut index = Vec::new();
    for (text, num, main) in idioms {
        let f = freq.get(text.as_str()).copied().unwrap_or(0);
        let value = idiom::pack(f, *main, *num);
        table.push((text.clone(), value));
        let mut seen: Vec<char> = Vec::new();
        for c in idiom::han_chars(text) {
            if !seen.contains(&c) {
                seen.push(c);
                index.push((idiom::char_key(c, text), value));
            }
        }
    }
    (table, index)
}

/// 讀 OpenCC 字典檔（`鍵<Tab>值 值…`），每個鍵只取第一個值。
fn read_opencc(dir: &str, name: &str) -> Result<Vec<(String, Vec<String>)>> {
    let path = format!("{dir}/{name}");
    let mut v = Vec::new();
    for (i, line) in read_text(&path)?.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, vals) = line.split_once('\t').ok_or_else(|| format!("{path} 第 {} 行格式錯誤：{line}", i + 1))?;
        let vals: Vec<String> = vals.split(' ').filter(|x| !x.is_empty()).map(str::to_string).collect();
        if k.is_empty() || vals.is_empty() {
            return Err(format!("{path} 第 {} 行格式錯誤：{line}", i + 1));
        }
        v.push((k.to_string(), vals));
    }
    Ok(v)
}

/// 單字從 BMP 轉到 BMP 以外（例如「勣→𪟝」）：多數字型顯示不出來，不轉。
fn tofu_risk(from: &str, to: &str) -> bool {
    from.chars().count() == 1 && from.chars().all(|c| (c as u32) <= 0xFFFF) && to.chars().any(|c| (c as u32) > 0xFFFF)
}

/// OpenCC 字典 → `層級<Tab>繁<Tab>簡`。
fn opencc_rows(dir: &str) -> Result<Vec<(char, String, String)>> {
    let mut rows: Vec<(char, String, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |rows: &mut Vec<(char, String, String)>, tag: char, from: &str, to: &str| {
        if seen.insert((tag, from.to_string())) {
            rows.push((tag, from.to_string(), to.to_string()));
        }
    };
    // 第一階段：台灣字形 → 標準字形（詞、單字）。
    for (k, v) in read_opencc(dir, "TWVariantsRevPhrases.txt")? {
        add(&mut rows, t2s::TAG_VARIANT, &k, &v[0]);
    }
    for (std_form, tw_forms) in read_opencc(dir, "TWVariants.txt")? {
        for tw in tw_forms {
            if tw != std_form {
                add(&mut rows, t2s::TAG_VARIANT, &tw, &std_form);
            }
        }
    }
    // 第一階段（選項）：台灣用詞 → 大陸用詞。
    for (k, v) in read_opencc(dir, "TWPhrasesRev.txt")? {
        add(&mut rows, t2s::TAG_TW_PHRASE, &k, &v[0]);
    }
    // 第二階段：繁 → 簡。詞保留原樣的也要收（例如「乾隆→乾隆」擋住逐字轉）；單字原樣的不必收。
    for (k, v) in read_opencc(dir, "TSPhrases.txt")? {
        add(&mut rows, t2s::TAG_TS, &k, &v[0]);
    }
    for (k, v) in read_opencc(dir, "TSCharacters.txt")? {
        if v[0] != k && !tofu_risk(&k, &v[0]) {
            add(&mut rows, t2s::TAG_TS, &k, &v[0]);
        }
    }
    Ok(rows)
}

fn import_opencc(pos: &[String], opts: &HashMap<String, String>) -> Result<()> {
    let dir = pos.first().ok_or_else(usage)?;
    let out = opts.get("o").ok_or_else(usage)?;
    let rows = opencc_rows(dir)?;
    let mut s = String::new();
    s.push_str("# 方倉輸入法打繁出簡轉換表：層級<Tab>繁<Tab>簡\n");
    s.push_str("# 層級：v 台灣字形→標準字形、p 台灣用詞→大陸用詞（選項）、s 繁→簡（見 core/src/t2s.rs）\n");
    s.push_str("# 由 tools/dictc import-opencc 從 OpenCC 字典產生，來源與授權見 data/LICENSES.md\n");
    for (t, a, b) in &rows {
        s.push_str(&format!("{t}\t{a}\t{b}\n"));
    }
    fs::write(out, s).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    for t in [t2s::TAG_VARIANT, t2s::TAG_TW_PHRASE, t2s::TAG_TS] {
        eprintln!("{t}：{} 筆", rows.iter().filter(|r| r.0 == t).count());
    }
    eprintln!("已寫入 {out}");
    Ok(())
}

/// 讀 `層級<Tab>繁<Tab>簡`。
fn read_t2s(path: &str) -> Result<Vec<(char, String, String)>> {
    let mut v = Vec::new();
    for (i, line) in read_text(path)?.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || format!("{path} 第 {} 行格式錯誤：{line}", i + 1);
        let f: Vec<&str> = line.split('\t').collect();
        let tag = match f.first().map(|t| t.chars().collect::<Vec<_>>()) {
            Some(t) if t.len() == 1 && [t2s::TAG_VARIANT, t2s::TAG_TW_PHRASE, t2s::TAG_TS].contains(&t[0]) => t[0],
            _ => return Err(bad()),
        };
        if f.len() != 3 || f[1].is_empty() || f[2].is_empty() || f[1].chars().count() > t2s::MAX_KEY_CHARS {
            return Err(bad());
        }
        v.push((tag, f[1].to_string(), f[2].to_string()));
    }
    Ok(v)
}

/// 轉換表的文字表條目；另加簡體專用字（轉換結果裡、本身不是繁體字、字頻為 0 的字）。
fn t2s_table(rows: &[(char, String, String)], lexicon: &[(String, u32)]) -> Vec<(String, u32)> {
    let mut v: Vec<(String, u32)> = rows.iter().map(|(t, a, b)| (t2s::key(*t, a, b), 0)).collect();
    let used: std::collections::HashSet<&str> =
        lexicon.iter().filter(|(_, f)| *f > 0).map(|(t, _)| t.as_str()).collect();
    let trad: std::collections::HashSet<&str> =
        rows.iter().filter(|r| r.0 == t2s::TAG_TS).map(|r| r.1.as_str()).collect();
    let mut simp: Vec<(&str, &str)> = rows
        .iter()
        .filter(|(t, a, b)| *t == t2s::TAG_TS && a.chars().count() == 1 && b.chars().count() == 1 && a != b)
        .filter(|(_, _, b)| !trad.contains(b.as_str()) && !used.contains(b.as_str()))
        .map(|(_, a, b)| (b.as_str(), a.as_str()))
        .collect();
    simp.sort();
    simp.dedup_by(|x, y| x.0 == y.0);
    v.extend(simp.into_iter().map(|(b, a)| (t2s::key(t2s::TAG_SIMPLIFIED, b, a), 0)));
    v
}

fn build(opts: &HashMap<String, String>) -> Result<()> {
    let out = opts.get("o").ok_or_else(usage)?;
    let mut words = match opts.get("words") {
        Some(p) => read_words(p)?,
        None => Vec::new(),
    };
    let idioms = match opts.get("idioms") {
        Some(p) => read_idioms(p)?,
        None => Vec::new(),
    };
    // 成語的排序值用原本詞表的詞頻；全為漢字的成語併入詞表（沒有詞頻的算 1），
    // 讓構詞碼打得出、自動挑字認得，也能記住使用者選過哪些成語。
    let (idiom_table, idiom_index) = idiom_tables(&idioms, &words);
    if !words.is_empty() {
        let known: std::collections::HashSet<String> = words.iter().map(|(w, _)| w.clone()).collect();
        let before = words.len();
        for (text, _, _) in &idioms {
            if text.chars().all(is_han) && !known.contains(text) {
                words.push((text.clone(), 1));
            }
        }
        if words.len() > before {
            eprintln!("成語併入詞表：{} 個", words.len() - before);
        }
    }
    let stems = match opts.get("stem") {
        Some(p) => read_stems(p)?,
        None => Vec::new(),
    };
    // 手動補充的單字碼：碼表來源沒收的字（例如成語用到的罕用字），三代、五代都加。
    let extra = match opts.get("extra") {
        Some(p) => read_tsv(p)?,
        None => Vec::new(),
    };
    let mut tables = Vec::new();
    let mut lexicon: Vec<(String, u32)> = Vec::new();
    for (name, id) in [("cangjie3", TableId::Cangjie3), ("cangjie5", TableId::Cangjie5)] {
        let Some(p) = opts.get(name) else { continue };
        let mut chars = read_tsv(p)?;
        let add: Vec<SourceEntry> = extra
            .iter()
            .filter(|e| !chars.iter().any(|c| c.text == e.text && c.code == e.code))
            .cloned()
            .collect();
        chars.extend(add);
        // 構詞碼表是依五代碼編的：三代只套用三五代碼相同的字。
        let stem_entries: Vec<SourceEntry> = stems
            .iter()
            .filter(|(_, ch, code)| {
                id == TableId::Cangjie5 || chars.iter().any(|e| e.text == *ch && e.code == *code)
            })
            .map(|(stem, ch, _)| SourceEntry { code: stem.clone(), text: ch.clone(), freq: 0 })
            .collect();
        // 簡易（速成）：首碼加尾碼。
        let quick = quick_chars(&chars);
        // 同一個字在兩套碼表都有時，寫入時只留頻率最高的一筆。
        lexicon.extend(chars.iter().map(|e| (e.text.clone(), e.freq)));
        if !words.is_empty() {
            for (table, src) in [(id, &chars), (quick_table(id), &quick)] {
                let mut cc = CharCodes::from_entries(table, src);
                if table == id {
                    cc.set_stems(stem_entries.iter().map(|e| (e.code.as_str(), e.text.as_str())));
                }
                let (wt, skipped) = cc.word_tables(&words);
                if skipped > 0 && table == id {
                    eprintln!("{name}：{skipped} 個詞有字查不到碼，略過");
                }
                tables.extend(wt);
            }
        }
        tables.push((quick_table(id), quick));
        tables.push((id, chars));
        if !stem_entries.is_empty() {
            let st = if id == TableId::Cangjie5 { TableId::Stem5 } else { TableId::Stem3 };
            tables.push((st, stem_entries));
        }
    }
    if tables.is_empty() {
        return Err(usage());
    }
    lexicon.extend(words.iter().cloned());
    let zhuyin = match opts.get("zhuyin") {
        Some(p) => read_zhuyin(p)?,
        None => Vec::new(),
    };
    let zhuyin_len = zhuyin.len();
    let mut texts = vec![
        (fcd::LEXICON_ID, lexicon),
        (fcd::ZHUYIN_ID, zhuyin),
        (fcd::IDIOM_ID, idiom_table),
        (fcd::IDIOM_CHAR_ID, idiom_index),
    ];
    if let Some(p) = opts.get("symbols") {
        texts.extend(symbols::read_tsv(p)?);
    }
    if let Some(p) = opts.get("t2s") {
        let rows = read_t2s(p)?;
        let table = t2s_table(&rows, &texts[0].1);
        texts.push((fcd::T2S_ID, table));
    }
    let bytes = fcd::write_ext(&tables, &texts, 0).map_err(|e| format!("編譯失敗：{e}"))?;
    // 寫出前先用讀取端驗證一次。
    let dict = Dict::from_bytes(&bytes).map_err(|e| format!("編譯結果驗證失敗：{e}"))?;
    fs::write(out, &bytes).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    for id in dict.table_ids() {
        eprintln!("{id:?}：{} 筆", dict.entry_count(id));
    }
    eprintln!("字詞頻率表：{} 筆", dict.lexicon_len());
    if zhuyin_len > 0 {
        eprintln!("注音表：{} 筆", dict.text_entries(fcd::ZHUYIN_ID).len());
    }
    if !idioms.is_empty() {
        eprintln!(
            "成語表：{} 筆、字索引 {} 筆",
            dict.text_entries(fcd::IDIOM_ID).len(),
            dict.text_entries(fcd::IDIOM_CHAR_ID).len()
        );
    }
    if opts.contains_key("t2s") {
        let n = |tag: char| dict.text_entries(fcd::T2S_ID).iter().filter(|(k, _)| k.starts_with(tag)).count();
        eprintln!(
            "打繁出簡：字形 {}、大陸用語 {}、繁簡 {}、簡體專用字 {}",
            n(t2s::TAG_VARIANT),
            n(t2s::TAG_TW_PHRASE),
            n(t2s::TAG_TS),
            n(t2s::TAG_SIMPLIFIED)
        );
    }
    if opts.contains_key("symbols") {
        use fangcang_core::symbols as sym;
        eprintln!(
            "符號表：分類 {}、清單 {}、中文名 {}、英文名 {}、變體 {}",
            dict.text_entries(sym::CAT_ID).len(),
            dict.text_entries(sym::LIST_ID).len(),
            dict.text_entries(sym::ZH_ID).len(),
            dict.text_entries(sym::EN_ID).len(),
            dict.text_entries(sym::VAR_ID).len()
        );
    }
    eprintln!("已寫入 {out}（{} bytes）", bytes.len());
    Ok(())
}

fn lookup(pos: &[String], opts: &HashMap<String, String>) -> Result<()> {
    let (path, code) = match pos {
        [p, c] => (p, c),
        _ => return Err(usage()),
    };
    let bytes = fs::read(path).map_err(|e| format!("讀取 {path} 失敗：{e}"))?;
    let dict = Dict::from_bytes(&bytes).map_err(|e| format!("{path}：{e}"))?;
    let table = match opts.get("table").map(String::as_str) {
        None | Some("3") => TableId::Cangjie3,
        Some("5") => TableId::Cangjie5,
        Some("w1") => TableId::Words3R1,
        Some("w2") => TableId::Words3R2,
        Some("w51") => TableId::Words5R1,
        Some("w52") => TableId::Words5R2,
        Some("q") => TableId::Quick3,
        Some("q5") => TableId::Quick5,
        Some("qw") => TableId::QuickWords3,
        Some("qw5") => TableId::QuickWords5,
        Some("s3") | Some("s5") => {
            // 構詞碼表：以字查構詞碼。
            let st = if opts.get("table").map(String::as_str) == Some("s3") { TableId::Stem3 } else { TableId::Stem5 };
            for c in dict.codes_of(st, code) {
                println!("{c}");
            }
            return Ok(());
        }
        Some(t) => return Err(format!("未知的碼表 {t}")),
    };
    let cands = dict.lookup(table, code);
    if cands.is_empty() {
        println!("（{code} 查無此碼）");
    }
    for (i, c) in cands.iter().enumerate() {
        println!("{}\t{}\t{}", i + 1, c.text, c.freq);
    }
    Ok(())
}

fn simulate(pos: &[String]) -> Result<()> {
    use fangcang_core::{Engine, Key, KeyInput};
    let (path, codes) = match pos {
        [p, c] => (p, c),
        _ => return Err(usage()),
    };
    let bytes = fs::read(path).map_err(|e| format!("讀取 {path} 失敗：{e}"))?;
    let dict = Dict::from_bytes(&bytes).map_err(|e| format!("{path}：{e}"))?;
    let mut e = Engine::new(std::sync::Arc::new(dict));
    for code in codes.split_whitespace() {
        for c in code.chars() {
            e.process_key(&KeyInput::ch(c));
        }
        let first = e.candidates().first().map(|c| c.text.clone()).unwrap_or_default();
        let list: Vec<String> = e.candidates().iter().take(9).map(|c| c.text.clone()).collect();
        println!("{code}	候選 {}", list.join(" "));
        e.process_key(&KeyInput::plain(Key::Space));
        let assoc: Vec<_> = if e.is_association() {
            e.candidates().iter().map(|c| c.text.as_str()).collect()
        } else {
            Vec::new()
        };
        println!("{code}	首選 {first}	組字區 {}	聯想 {}", e.preedit(), assoc.join(" "));
    }
    Ok(())
}

/// 打繁出簡：轉換一串文字，檢查轉換表用。
fn convert_text(pos: &[String], opts: &HashMap<String, String>) -> Result<()> {
    let (path, text) = match pos {
        [p, t] => (p, t),
        _ => return Err(usage()),
    };
    let bytes = fs::read(path).map_err(|e| format!("讀取 {path} 失敗：{e}"))?;
    let dict = Dict::from_bytes(&bytes).map_err(|e| format!("{path}：{e}"))?;
    let tw = opts.get("tw").is_some_and(|v| v != "0");
    println!("{}", t2s::convert_str(&dict, text, tw));
    if let Some(c) = t2s::first_simplified(&dict, text) {
        println!("（含簡體專用字：{c}）");
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.split_first() {
        Some((cmd, rest)) => parse_args(rest).and_then(|(pos, opts)| match cmd.as_str() {
            "import-ibus" => import_ibus(&pos, &opts),
            "import-rime" => import_rime(&pos, &opts),
            "import-rime-stem" => import_rime_stem(&pos, &opts),
            "import-words" => import_words(&opts),
            "import-zhuyin" => import_zhuyin(&pos, &opts),
            "import-symbols" => symbols::import(&opts),
            "import-opencc" => import_opencc(&pos, &opts),
            "build" => build(&opts),
            "lookup" => lookup(&pos, &opts),
            "type" => simulate(&pos),
            "t2s" => convert_text(&pos, &opts),
            _ => Err(usage()),
        }),
        None => Err(usage()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ibus_table_section_only() {
        let t = "NAME = x\nBEGIN_TABLE\na\t日\t950\n,\t，\t950\nhqi\t我\t1\nABC\tx\t1\nEND_TABLE\nb\t月\t1\n";
        assert_eq!(
            parse_ibus(t),
            vec![("a".to_string(), "日".to_string()), ("hqi".to_string(), "我".to_string())]
        );
    }

    #[test]
    fn selects_han_words_with_frequency() {
        let mut f = HashMap::new();
        for (w, n) in [("台灣", 24111), ("中", 9), ("ABC", 5), ("台北", 0), ("電腦", 4748), ("台・北", 3)] {
            f.insert(w.to_string(), n);
        }
        assert_eq!(select_words(&f), [("台灣", 24111), ("電腦", 4748)]);
    }

    #[test]
    fn computes_word_codes_from_char_table() {
        let se = |c: &str, t: &str| SourceEntry { code: c.into(), text: t.into(), freq: 1 };
        let chars = [se("hqi", "我"), se("oan", "們"), se("mbwu", "電"), se("bvvw", "腦")];
        let words = [("我們".to_string(), 10), ("電腦".to_string(), 5), ("電車".to_string(), 1)];
        let (tables, skipped) = CharCodes::from_entries(TableId::Cangjie3, &chars).word_tables(&words);
        let ids: Vec<TableId> = tables.iter().map(|(t, _)| *t).collect();
        assert_eq!(ids, [TableId::Words3R1, TableId::Words3R2]);
        let (r1, r2) = (&tables[0].1, &tables[1].1);
        let codes = |v: &[SourceEntry]| v.iter().map(|e| (e.code.clone(), e.text.clone())).collect::<Vec<_>>();
        assert_eq!(codes(&r1), [("hion".into(), "我們".into()), ("mubw".into(), "電腦".into())]);
        assert_eq!(codes(&r2), [("hioan".into(), "我們".into()), ("mubvw".into(), "電腦".into())]);
        assert_eq!(skipped, 1);
    }

    #[test]
    fn parses_rime_body_only() {
        let t = "# x\n---\nname: a\ncolumns:\n  - text\n...\n\n日\ta\n# c\n周\tbgr\tb'gr\n";
        assert_eq!(parse_rime(t), [vec!["日", "a"], vec!["周", "bgr", "b'gr"]]);
        assert!(is_stem("b'gr"));
        assert!(!is_stem("'gr"));
        assert!(!is_stem("hn'mn'i"));
    }

    #[test]
    fn code_validation() {
        assert!(is_code("abcde"));
        assert!(!is_code(""));
        assert!(!is_code("abcdefg"));
        assert!(!is_code("a,"));
    }

    #[test]
    fn imports_zhuyin_with_ranks() {
        let base = "ㄝ ㄝ e , big5\n行 ㄏㄤˋ hang4 c;4 big5\n行 ㄒㄧㄥˊ xing2 vu/6 big5\n重 ㄓㄨㄥˋ zhong4 5j/4 big5\n\
                    重 ㄔㄨㄥˊ chong2 tj/6 big5\n行 ㄒㄧㄥˊ xing2 vu/6 utf8\nab ㄚ a 8 big5\n";
        let freq: HashMap<String, u32> = [("重要".to_string(), 50), ("重新".to_string(), 20)].into();
        let usage = reading_usage("重要 ㄓㄨㄥˋ ㄧㄠˋ\n重新 ㄔㄨㄥˊ ㄒㄧㄣ\n壞行 ㄏㄨㄞˋ\n", &freq);
        assert_eq!(usage.get(&("重".to_string(), "ㄓㄨㄥˋ".to_string())), Some(&50));
        let mut ranks: HashMap<(String, String), u32> = HashMap::new();
        ranks.insert(("行".into(), "ㄒㄧㄥˊ".into()), zhuyin_rank(3, 0));
        for (k, n) in &usage {
            ranks.insert(k.clone(), zhuyin_rank(0, *n));
        }
        let rows = parse_zhuyin(base, &ranks);
        assert_eq!(
            rows,
            [
                ("行".to_string(), "ㄏㄤˋ".to_string(), 0),
                ("行".to_string(), "ㄒㄧㄥˊ".to_string(), 300_000_000),
                ("重".to_string(), "ㄓㄨㄥˋ".to_string(), 50),
                ("重".to_string(), "ㄔㄨㄥˊ".to_string(), 20),
            ]
        );
        assert!(is_zhuyin("ㄇㄧㄥˊ") && is_zhuyin("˙ㄉㄜ") && !is_zhuyin("ming") && !is_zhuyin(""));
    }
}
