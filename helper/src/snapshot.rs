// SPDX-License-Identifier: GPL-3.0-or-later
//! 由 user.db 產生 user.snap（與 system.fcd 同格式，見 fangcang_core::fcd）。

use std::collections::HashMap;

use fangcang_core::fcd::{
    write_ext, SourceEntry, FOLLOW_ID, FOLLOW_SEP, LEXICON_ID, RECENT_SYMBOLS_ID, RUNS_ID, SYMBOL_PREFS_ID, USAGE_ID,
};
use fangcang_core::derive::CharCodes;
use fangcang_core::learn::{decay, last_choice_table, CHAR_TABLES, RUN_WINDOW_SECS};
use fangcang_core::{Dict, TableId};

use crate::store::{Result, Store};

/// 每個「前」字最多留幾個接續。
const MAX_FOLLOWS_PER_PREV: usize = 30;
/// 分數低於這個值不放進快照（值以 ×1000 的整數存）。
const MIN_SCORE: f64 = 0.05;

fn scaled(score: f64) -> u32 {
    (score * 1000.0).round().clamp(0.0, u32::MAX as f64) as u32
}

/// 產生快照位元組。`now` 是 Unix 秒，寫進檔頭的 stamp。
pub fn build(store: &Store, system: &Dict, now: u64) -> Result<Vec<u8>> {
    let words = store.words()?;
    let mut tables: Vec<(TableId, Vec<SourceEntry>)> = Vec::new();

    // 使用者詞的詞碼：每套單字碼表（三代、五代、簡易），倉頡碼表兩種構詞規則。
    for table in CHAR_TABLES {
        if !system.has_table(table) {
            continue;
        }
        let codes = CharCodes::from_dict(system, table);
        let pairs: Vec<(String, u32)> = words.iter().map(|w| (w.text.clone(), w.freq)).collect();
        tables.extend(codes.word_tables(&pairs).0);
    }

    // 上次選擇：學習記錄的碼表代號（3、5、13、15）各自一張表。
    let mut last: HashMap<TableId, Vec<SourceEntry>> = HashMap::new();
    for (tbl, code, text) in store.last_choice_rows()? {
        last.entry(last_choice_table(tbl as u8)).or_default().push(SourceEntry { code, text, freq: 0 });
    }
    let mut last: Vec<(TableId, Vec<SourceEntry>)> = last.into_iter().collect();
    last.sort_by_key(|(t, _)| *t);
    tables.extend(last);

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

    let recent: Vec<(String, u32)> = store
        .recent_symbol_rows()?
        .into_iter()
        .map(|(t, used)| (t, used.min(u32::MAX as u64) as u32))
        .collect();
    let prefs = store.symbol_pref_rows()?;

    write_ext(
        &tables,
        &[
            (LEXICON_ID, lexicon),
            (USAGE_ID, usage),
            (FOLLOW_ID, follow),
            (RUNS_ID, runs),
            (RECENT_SYMBOLS_ID, recent),
            (SYMBOL_PREFS_ID, prefs),
        ],
        now.min(u32::MAX as u64) as u32,
    )
    .map_err(|e| format!("產生快照失敗：{e}"))
}
