// SPDX-License-Identifier: GPL-3.0-or-later
//! 由 user.db 產生 user.snap（與 system.fcd 同格式，見 fangcang_core::fcd）。

use std::collections::HashMap;

use fangcang_core::fcd::{write_ext, SourceEntry, FOLLOW_ID, FOLLOW_SEP, LEXICON_ID, RUNS_ID, USAGE_ID};
use fangcang_core::learn::{decay, words_table, RUN_WINDOW_SECS};
use fangcang_core::wordcode::{word_code, Rule};
use fangcang_core::{Dict, TableId};

use crate::store::{Result, Store};

/// 每個「前」字最多留幾個接續。
const MAX_FOLLOWS_PER_PREV: usize = 30;
/// 分數低於這個值不放進快照（值以 ×1000 的整數存）。
const MIN_SCORE: f64 = 0.05;
/// 一個詞最多取幾種碼的組合（多碼字）。
const MAX_COMBOS: usize = 8;

/// 單字碼表的反查：字 → 碼。
fn char_codes(system: &Dict, table: TableId) -> HashMap<String, Vec<String>> {
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    for (code, text, _) in system.entries(table) {
        if text.chars().count() == 1 {
            m.entry(text.to_string()).or_default().push(code);
        }
    }
    m
}

fn word_codes(map: &HashMap<String, Vec<String>>, word: &str) -> Vec<(Rule, String)> {
    let mut combos: Vec<Vec<&str>> = vec![Vec::new()];
    for c in word.chars() {
        let Some(codes) = map.get(c.to_string().as_str()) else { return Vec::new() };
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
        for rule in [Rule::FirstLast4, Rule::Rime5] {
            if let Some(code) = word_code(combo, rule) {
                if !out.contains(&(rule, code.clone())) {
                    out.push((rule, code));
                }
            }
        }
    }
    out
}

fn scaled(score: f64) -> u32 {
    (score * 1000.0).round().clamp(0.0, u32::MAX as f64) as u32
}

/// 產生快照位元組。`now` 是 Unix 秒，寫進檔頭的 stamp。
pub fn build(store: &Store, system: &Dict, now: u64) -> Result<Vec<u8>> {
    let words = store.words()?;
    let mut tables: Vec<(TableId, Vec<SourceEntry>)> = Vec::new();

    // 使用者詞的詞碼：每套單字碼表、兩種構詞規則。
    for table in [TableId::Cangjie3, TableId::Cangjie5] {
        if !system.has_table(table) {
            continue;
        }
        let map = char_codes(system, table);
        let mut r1 = Vec::new();
        let mut r2 = Vec::new();
        for w in &words {
            for (rule, code) in word_codes(&map, &w.text) {
                let e = SourceEntry { code, text: w.text.clone(), freq: w.freq };
                if words_table(table, rule) == words_table(table, Rule::FirstLast4) {
                    r1.push(e);
                } else {
                    r2.push(e);
                }
            }
        }
        if !r1.is_empty() {
            tables.push((words_table(table, Rule::FirstLast4), r1));
        }
        if !r2.is_empty() {
            tables.push((words_table(table, Rule::Rime5), r2));
        }
    }

    // 上次選擇。
    let mut last3 = Vec::new();
    let mut last5 = Vec::new();
    for (tbl, code, text) in store.last_choice_rows()? {
        let e = SourceEntry { code, text, freq: 0 };
        if tbl == 5 {
            last5.push(e);
        } else {
            last3.push(e);
        }
    }
    if !last3.is_empty() {
        tables.push((TableId::LastChoice3, last3));
    }
    if !last5.is_empty() {
        tables.push((TableId::LastChoice5, last5));
    }

    let lexicon: Vec<(String, u32)> = words.iter().map(|w| (w.text.clone(), w.freq)).collect();

    let usage: Vec<(String, u32)> = store
        .usage_rows()?
        .into_iter()
        .filter_map(|(t, s, at)| {
            let v = decay(s, at, now);
            (v >= MIN_SCORE).then(|| (t, scaled(v)))
        })
        .collect();

    let mut by_prev: HashMap<String, Vec<(String, f64)>> = HashMap::new();
    for (prev, next, s, at) in store.follow_rows()? {
        let v = decay(s, at, now);
        if v >= MIN_SCORE {
            by_prev.entry(prev).or_default().push((next, v));
        }
    }
    let mut follow: Vec<(String, u32)> = Vec::new();
    for (prev, mut v) in by_prev {
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.truncate(MAX_FOLLOWS_PER_PREV);
        follow.extend(v.into_iter().map(|(next, s)| (format!("{prev}{FOLLOW_SEP}{next}"), scaled(s))));
    }

    let runs: Vec<(String, u32)> = store
        .run_rows()?
        .into_iter()
        .filter(|(_, last)| now.saturating_sub(*last) <= RUN_WINDOW_SECS)
        .map(|(t, last)| (t, last.min(u32::MAX as u64) as u32))
        .collect();

    write_ext(
        &tables,
        &[(LEXICON_ID, lexicon), (USAGE_ID, usage), (FOLLOW_ID, follow), (RUNS_ID, runs)],
        now.min(u32::MAX as u64) as u32,
    )
    .map_err(|e| format!("產生快照失敗：{e}"))
}
