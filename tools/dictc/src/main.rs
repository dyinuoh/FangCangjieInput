// SPDX-License-Identifier: GPL-3.0-or-later
//! dictc：方倉詞庫編譯工具。
//!
//! ```text
//! dictc import-ibus <ibus 碼表.txt> [--freq phrase.occ] -o data/cangjie3.tsv
//!     把 ibus-table 格式的倉頡碼表轉成 `碼<Tab>字<Tab>頻率`；
//!     頻率取自小麥注音 phrase.occ 的單字次數，查不到為 0。
//! dictc build --cangjie3 data/cangjie3.tsv [--cangjie5 data/cangjie5.tsv] -o system.fcd
//!     把碼表文字檔編成 system.fcd。
//! dictc lookup <system.fcd> <碼> [--table 3|5]
//!     查碼，檢查編譯結果用。
//! ```

use std::collections::HashMap;
use std::fs;
use std::process::ExitCode;

use fangcang_core::fcd::{self, SourceEntry, TableId};
use fangcang_core::Dict;

type Result<T> = std::result::Result<T, String>;

fn usage() -> String {
    "用法：\n  dictc import-ibus <ibus 碼表.txt> [--freq phrase.occ] -o <輸出.tsv>\n  \
     dictc build --cangjie3 <cangjie3.tsv> [--cangjie5 <cangjie5.tsv>] -o <system.fcd>\n  \
     dictc lookup <system.fcd> <碼> [--table 3|5]"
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
    let mut tables = Vec::new();
    for (name, id) in [("cangjie3", TableId::Cangjie3), ("cangjie5", TableId::Cangjie5)] {
        if let Some(p) = opts.get(name) {
            tables.push((id, read_tsv(p)?));
        }
    }
    if tables.is_empty() {
        return Err(usage());
    }
    let bytes = fcd::write(&tables).map_err(|e| format!("編譯失敗：{e}"))?;
    // 寫出前先用讀取端驗證一次。
    let dict = Dict::from_bytes(&bytes).map_err(|e| format!("編譯結果驗證失敗：{e}"))?;
    fs::write(out, &bytes).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    for id in dict.table_ids() {
        eprintln!("{id:?}：{} 筆", dict.entry_count(id));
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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.split_first() {
        Some((cmd, rest)) => parse_args(rest).and_then(|(pos, opts)| match cmd.as_str() {
            "import-ibus" => import_ibus(&pos, &opts),
            "build" => build(&opts),
            "lookup" => lookup(&pos, &opts),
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
    fn code_validation() {
        assert!(is_code("abcde"));
        assert!(!is_code(""));
        assert!(!is_code("abcdefg"));
        assert!(!is_code("a,"));
    }
}
