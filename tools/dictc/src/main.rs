// SPDX-License-Identifier: GPL-3.0-or-later
//! dictc：方倉詞庫編譯工具。
//!
//! ```text
//! dictc import-ibus <ibus 碼表.txt> [--freq phrase.occ] -o data/cangjie3.tsv
//!     把 ibus-table 格式的倉頡碼表轉成 `碼<Tab>字<Tab>頻率`；
//!     頻率取自小麥注音 phrase.occ 的單字次數，查不到為 0。
//! dictc import-words --freq phrase.occ -o data/words.tsv
//!     從小麥注音 phrase.occ 取出兩字以上、全為漢字且次數大於 0 的詞，寫成 `詞<Tab>頻率`。
//! dictc build --cangjie3 data/cangjie3.tsv [--cangjie5 data/cangjie5.tsv] [--words data/words.tsv] -o system.fcd
//!     把碼表與詞表編成 system.fcd：單字碼表、依兩種構詞規則算出的詞碼表、字詞頻率表。
//! dictc lookup <system.fcd> <碼> [--table 3|5|w1|w2]
//!     查碼，檢查編譯結果用。
//! dictc type <system.fcd> "<碼> <碼> …"
//!     模擬在組字區逐段打碼、按空白，印出組字區與聯想詞，檢查自動挑字用。
//! ```

use std::collections::HashMap;
use std::fs;
use std::process::ExitCode;

use fangcang_core::fcd::{self, SourceEntry, TableId};
use fangcang_core::wordcode::{word_code, Rule};
use fangcang_core::Dict;

type Result<T> = std::result::Result<T, String>;

fn usage() -> String {
    "用法：\n  dictc import-ibus <ibus 碼表.txt> [--freq phrase.occ] -o <輸出.tsv>\n  \
     dictc import-words --freq phrase.occ -o <words.tsv>\n  \
     dictc build --cangjie3 <cangjie3.tsv> [--cangjie5 <cangjie5.tsv>] [--words <words.tsv>] -o <system.fcd>\n  \
     dictc lookup <system.fcd> <碼> [--table 3|5|w1|w2]
       dictc type <system.fcd> \"<碼> <碼> …\""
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

fn read_text(path: &str) -> Result<String> {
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

/// 每個字最多取幾個碼、每個詞最多產生幾組詞碼（多碼字的組合）。
const MAX_CODES_PER_CHAR: usize = 2;
const MAX_CODES_PER_WORD: usize = 4;

/// 依單字碼表算出每個詞的詞碼。有字查不到碼的詞略過，回傳略過的數量。
fn word_tables(
    chars: &[SourceEntry],
    words: &[(String, u32)],
) -> (Vec<SourceEntry>, Vec<SourceEntry>, usize) {
    // 每個字的碼：頻率高（即該字最常用的寫法）、碼短的先。
    let mut codes: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in chars {
        codes.entry(e.text.as_str()).or_default().push(e.code.as_str());
    }
    for v in codes.values_mut() {
        v.sort_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
        v.dedup();
        v.truncate(MAX_CODES_PER_CHAR);
    }
    let (mut r1, mut r2, mut skipped) = (Vec::new(), Vec::new(), 0);
    let mut buf = [0u8; 4];
    'word: for (w, f) in words {
        let mut combos: Vec<Vec<&str>> = vec![Vec::new()];
        for c in w.chars() {
            let Some(cs) = codes.get(&*c.encode_utf8(&mut buf)) else {
                skipped += 1;
                continue 'word;
            };
            let mut next = Vec::new();
            for combo in &combos {
                for &code in cs {
                    if next.len() < MAX_CODES_PER_WORD {
                        let mut v = combo.clone();
                        v.push(code);
                        next.push(v);
                    }
                }
            }
            combos = next;
        }
        for combo in &combos {
            for (rule, out) in [(Rule::FirstLast4, &mut r1), (Rule::Rime5, &mut r2)] {
                if let Some(code) = word_code(combo, rule) {
                    out.push(SourceEntry { code, text: w.clone(), freq: *f });
                }
            }
        }
    }
    (r1, r2, skipped)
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

fn build(opts: &HashMap<String, String>) -> Result<()> {
    let out = opts.get("o").ok_or_else(usage)?;
    let words = match opts.get("words") {
        Some(p) => read_words(p)?,
        None => Vec::new(),
    };
    let mut tables = Vec::new();
    let mut lexicon: Vec<(String, u32)> = Vec::new();
    for (name, id, w1, w2) in [
        ("cangjie3", TableId::Cangjie3, TableId::Words3R1, TableId::Words3R2),
        ("cangjie5", TableId::Cangjie5, TableId::Words5R1, TableId::Words5R2),
    ] {
        let Some(p) = opts.get(name) else { continue };
        let chars = read_tsv(p)?;
        lexicon.extend(chars.iter().map(|e| (e.text.clone(), e.freq)));
        if !words.is_empty() {
            let (r1, r2, skipped) = word_tables(&chars, &words);
            if skipped > 0 {
                eprintln!("{name}：{skipped} 個詞有字查不到碼，略過");
            }
            tables.push((w1, r1));
            tables.push((w2, r2));
        }
        tables.push((id, chars));
    }
    if tables.is_empty() {
        return Err(usage());
    }
    lexicon.extend(words.iter().cloned());
    let bytes = fcd::write(&tables, &lexicon).map_err(|e| format!("編譯失敗：{e}"))?;
    // 寫出前先用讀取端驗證一次。
    let dict = Dict::from_bytes(&bytes).map_err(|e| format!("編譯結果驗證失敗：{e}"))?;
    fs::write(out, &bytes).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    for id in dict.table_ids() {
        eprintln!("{id:?}：{} 筆", dict.entry_count(id));
    }
    eprintln!("字詞頻率表：{} 筆", dict.lexicon_len());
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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.split_first() {
        Some((cmd, rest)) => parse_args(rest).and_then(|(pos, opts)| match cmd.as_str() {
            "import-ibus" => import_ibus(&pos, &opts),
            "import-words" => import_words(&opts),
            "build" => build(&opts),
            "lookup" => lookup(&pos, &opts),
            "type" => simulate(&pos),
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
        let (r1, r2, skipped) = word_tables(&chars, &words);
        let codes = |v: &[SourceEntry]| v.iter().map(|e| (e.code.clone(), e.text.clone())).collect::<Vec<_>>();
        assert_eq!(codes(&r1), [("hion".into(), "我們".into()), ("mubw".into(), "電腦".into())]);
        assert_eq!(codes(&r2), [("hioan".into(), "我們".into()), ("mubvw".into(), "電腦".into())]);
        assert_eq!(skipped, 1);
    }

    #[test]
    fn code_validation() {
        assert!(is_code("abcde"));
        assert!(!is_code(""));
        assert!(!is_code("abcdefg"));
        assert!(!is_code("a,"));
    }
}
