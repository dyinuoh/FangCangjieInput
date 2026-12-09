// SPDX-License-Identifier: GPL-3.0-or-later
//! user.db：使用者詞庫（SQLite），只由方倉助手讀寫。
//!
//! 時間一律是 Unix 秒。分數（usage、follow）存的是「在 updated 時的值」，讀的時候再衰減。

use std::path::Path;

use fangcang_core::learn::{
    decay, learnable, Event, MAX_RECENT_SYMBOLS, PREF_SKIN_TONE, RUN_WINDOW_SECS, USER_WORD_FREQ,
};
use fangcang_core::Dict;
use rusqlite::{params, Connection, OptionalExtension};

pub type Result<T> = std::result::Result<T, String>;

fn err(e: rusqlite::Error) -> String {
    format!("user.db：{e}")
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS words(
    text TEXT PRIMARY KEY,
    freq INTEGER NOT NULL,
    source TEXT NOT NULL,          -- auto（連打造詞）、manual（手動加入）、import（匯入）
    created INTEGER NOT NULL,
    blocked INTEGER NOT NULL DEFAULT 0   -- 使用者刪掉的詞：不顯示、不再自動造
);
CREATE TABLE IF NOT EXISTS usage(text TEXT PRIMARY KEY, score REAL NOT NULL, updated INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS last_choice(
    tbl INTEGER NOT NULL, code TEXT NOT NULL, text TEXT NOT NULL, updated INTEGER NOT NULL,
    PRIMARY KEY(tbl, code)
);
CREATE TABLE IF NOT EXISTS follow(
    prev TEXT NOT NULL, next TEXT NOT NULL, score REAL NOT NULL, updated INTEGER NOT NULL,
    PRIMARY KEY(prev, next)
);
CREATE TABLE IF NOT EXISTS runs(text TEXT PRIMARY KEY, count INTEGER NOT NULL, last INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS merged(file TEXT PRIMARY KEY, at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS recent_symbols(text TEXT PRIMARY KEY, used INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS symbol_prefs(key TEXT PRIMARY KEY, value INTEGER NOT NULL, updated INTEGER NOT NULL);
";

/// 分數低於這個值的紀錄在整理時刪掉（約 30 天沒用、原本只有 1 分的紀錄要 200 天才會到這裡）。
const PRUNE_SCORE: f64 = 0.01;

/// 使用者詞清單的一列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordRow {
    pub text: String,
    pub freq: u32,
    pub source: String,
    pub created: u64,
}

pub struct Store {
    conn: Connection,
}

/// 把兩個分數換算到同一個時間點後相加。
fn add_score(old: Option<(f64, u64)>, add: f64, at: u64) -> (f64, u64) {
    match old {
        None => (add, at),
        Some((s, t)) if at >= t => (decay(s, t, at) + add, at),
        Some((s, t)) => (s + decay(add, at, t), t),
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let conn = Connection::open(path).map_err(err)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Store> {
        Self::init(Connection::open_in_memory().map_err(err)?)
    }

    fn init(conn: Connection) -> Result<Store> {
        conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(err)?;
        conn.execute_batch(SCHEMA).map_err(err)?;
        conn.execute("INSERT OR IGNORE INTO meta(key, value) VALUES('schema', '1')", []).map_err(err)?;
        Ok(Store { conn })
    }

    /// 在一個交易裡做一連串修改。
    pub fn transaction<T>(&mut self, f: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(err)?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT").map_err(err)?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    // ---- 合併學習事件 ----

    /// 套用一筆學習事件。`system` 用來判斷連打的字串是不是已經是詞。
    pub fn apply(&self, ev: &Event, system: &Dict) -> Result<()> {
        let at = ev.ms() / 1000;
        match ev {
            Event::Pick { table, code, text, .. } => {
                self.bump_usage(text, at)?;
                let newer: bool = self
                    .conn
                    .query_row(
                        "SELECT updated FROM last_choice WHERE tbl = ?1 AND code = ?2",
                        params![table, code],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()
                    .map_err(err)?
                    .is_none_or(|t| at as i64 >= t);
                if newer {
                    self.conn
                        .execute(
                            "INSERT OR REPLACE INTO last_choice(tbl, code, text, updated) VALUES(?1, ?2, ?3, ?4)",
                            params![table, code, text, at as i64],
                        )
                        .map_err(err)?;
                }
            }
            Event::Follow { prev, next, .. } => {
                let old = self
                    .conn
                    .query_row("SELECT score, updated FROM follow WHERE prev = ?1 AND next = ?2", params![prev, next], |r| {
                        Ok((r.get::<_, f64>(0)?, r.get::<_, i64>(1)? as u64))
                    })
                    .optional()
                    .map_err(err)?;
                let (s, t) = add_score(old, 1.0, at);
                self.conn
                    .execute(
                        "INSERT OR REPLACE INTO follow(prev, next, score, updated) VALUES(?1, ?2, ?3, ?4)",
                        params![prev, next, s, t as i64],
                    )
                    .map_err(err)?;
            }
            Event::Run { text, .. } => self.apply_run(text, at, system)?,
            Event::Word { text, .. } => self.apply_manual(text, at, system)?,
            Event::Symbol { text, .. } => {
                self.conn
                    .execute(
                        "INSERT INTO recent_symbols(text, used) VALUES(?1, ?2)
                         ON CONFLICT(text) DO UPDATE SET used = MAX(used, excluded.used)",
                        params![text, at as i64],
                    )
                    .map_err(err)?;
            }
            Event::SkinTone { tone, .. } => self.set_symbol_pref(PREF_SKIN_TONE, *tone as u32, at)?,
        }
        Ok(())
    }

    /// 設定符號偏好；比已記下的舊就不改（各程式的記錄檔合併順序不一定照時間）。
    pub fn set_symbol_pref(&self, key: &str, value: u32, at: u64) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO symbol_prefs(key, value, updated) VALUES(?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated = excluded.updated
                 WHERE excluded.updated >= symbol_prefs.updated",
                params![key, value, at as i64],
            )
            .map_err(err)?;
        Ok(())
    }

    pub fn symbol_pref(&self, key: &str) -> Result<Option<u32>> {
        self.conn
            .query_row("SELECT value FROM symbol_prefs WHERE key = ?1", params![key], |r| r.get::<_, i64>(0))
            .optional()
            .map(|v| v.map(|v| v.clamp(0, u32::MAX as i64) as u32))
            .map_err(err)
    }

    /// 清除最近使用的符號。
    pub fn clear_recent_symbols(&self) -> Result<()> {
        self.conn.execute("DELETE FROM recent_symbols", []).map_err(err)?;
        Ok(())
    }

    /// 最近使用的符號（新的在前，最多 [`MAX_RECENT_SYMBOLS`] 個）與最後使用的 Unix 秒。
    pub fn recent_symbol_rows(&self) -> Result<Vec<(String, u64)>> {
        let mut st = self
            .conn
            .prepare("SELECT text, used FROM recent_symbols ORDER BY used DESC, text LIMIT ?1")
            .map_err(err)?;
        let it = st
            .query_map(params![MAX_RECENT_SYMBOLS as i64], |r| Ok((r.get(0)?, r.get::<_, i64>(1)?.max(0) as u64)))
            .map_err(err)?;
        it.collect::<std::result::Result<_, _>>().map_err(err)
    }

    pub fn symbol_pref_rows(&self) -> Result<Vec<(String, u32)>> {
        let mut st = self.conn.prepare("SELECT key, value FROM symbol_prefs").map_err(err)?;
        let it = st
            .query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)?.clamp(0, u32::MAX as i64) as u32)))
            .map_err(err)?;
        it.collect::<std::result::Result<_, _>>().map_err(err)
    }

    /// 手動加詞（Ctrl+Alt+=）：系統詞略過；已有的使用者詞只取消「已刪除」，不改權重。
    fn apply_manual(&self, text: &str, at: u64, system: &Dict) -> Result<()> {
        if system.word_freq(text).is_some() {
            return Ok(());
        }
        self.conn
            .execute(
                "INSERT INTO words(text, freq, source, created, blocked) VALUES(?1, ?2, 'manual', ?3, 0)
                 ON CONFLICT(text) DO UPDATE SET blocked = 0",
                params![text, USER_WORD_FREQ, at as i64],
            )
            .map_err(err)?;
        self.conn.execute("DELETE FROM runs WHERE text = ?1", params![text]).map_err(err)?;
        Ok(())
    }

    fn bump_usage(&self, text: &str, at: u64) -> Result<()> {
        let old = self
            .conn
            .query_row("SELECT score, updated FROM usage WHERE text = ?1", params![text], |r| {
                Ok((r.get::<_, f64>(0)?, r.get::<_, i64>(1)? as u64))
            })
            .optional()
            .map_err(err)?;
        let (s, t) = add_score(old, 1.0, at);
        self.conn
            .execute("INSERT OR REPLACE INTO usage(text, score, updated) VALUES(?1, ?2, ?3)", params![text, s, t as i64])
            .map_err(err)?;
        Ok(())
    }

    fn apply_run(&self, text: &str, at: u64, system: &Dict) -> Result<()> {
        if system.word_freq(text).is_some() || self.word_exists_any(text)? {
            return Ok(());
        }
        let old: Option<(i64, i64)> = self
            .conn
            .query_row("SELECT count, last FROM runs WHERE text = ?1", params![text], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(err)?;
        let (count, last) = match old {
            Some((c, l)) if (at as i64 - l).unsigned_abs() <= RUN_WINDOW_SECS => (c + 1, l.max(at as i64)),
            _ => (1, at as i64),
        };
        if count >= 2 {
            self.conn.execute("DELETE FROM runs WHERE text = ?1", params![text]).map_err(err)?;
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO words(text, freq, source, created) VALUES(?1, ?2, 'auto', ?3)",
                    params![text, USER_WORD_FREQ, at as i64],
                )
                .map_err(err)?;
        } else {
            self.conn
                .execute("INSERT OR REPLACE INTO runs(text, count, last) VALUES(?1, ?2, ?3)", params![text, count, last])
                .map_err(err)?;
        }
        Ok(())
    }

    /// 刪掉衰減到幾乎為零的紀錄與過期的連打字串。
    pub fn prune(&self, now: u64) -> Result<()> {
        for (table, key) in [("usage", "text"), ("follow", "prev || char(31) || next")] {
            let rows: Vec<(String, f64, i64)> = {
                let mut st = self
                    .conn
                    .prepare(&format!("SELECT {key}, score, updated FROM {table}"))
                    .map_err(err)?;
                let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(err)?;
                it.collect::<std::result::Result<_, _>>().map_err(err)?
            };
            for (k, s, t) in rows {
                if decay(s, t as u64, now) < PRUNE_SCORE {
                    self.conn
                        .execute(&format!("DELETE FROM {table} WHERE {key} = ?1"), params![k])
                        .map_err(err)?;
                }
            }
        }
        self.conn
            .execute("DELETE FROM runs WHERE last < ?1", params![now as i64 - RUN_WINDOW_SECS as i64])
            .map_err(err)?;
        // 最近使用的符號只留最新的幾個。
        self.conn
            .execute(
                "DELETE FROM recent_symbols WHERE text NOT IN
                 (SELECT text FROM recent_symbols ORDER BY used DESC, text LIMIT ?1)",
                params![MAX_RECENT_SYMBOLS as i64],
            )
            .map_err(err)?;
        Ok(())
    }

    pub fn was_merged(&self, file: &str) -> Result<bool> {
        self.conn
            .query_row("SELECT 1 FROM merged WHERE file = ?1", params![file], |_| Ok(()))
            .optional()
            .map(|o| o.is_some())
            .map_err(err)
    }

    pub fn mark_merged(&self, file: &str, now: u64) -> Result<()> {
        self.conn
            .execute("INSERT OR REPLACE INTO merged(file, at) VALUES(?1, ?2)", params![file, now as i64])
            .map_err(err)?;
        // 只需要記得最近的檔名（處理到一半當掉的情況）。
        self.conn
            .execute("DELETE FROM merged WHERE at < ?1", params![now as i64 - 30 * 86400])
            .map_err(err)?;
        Ok(())
    }

    // ---- 使用者詞 ----

    fn word_exists_any(&self, text: &str) -> Result<bool> {
        self.conn
            .query_row("SELECT 1 FROM words WHERE text = ?1", params![text], |_| Ok(()))
            .optional()
            .map(|o| o.is_some())
            .map_err(err)
    }

    /// 沒被刪除的使用者詞，依文字排序。
    pub fn words(&self) -> Result<Vec<WordRow>> {
        let mut st = self
            .conn
            .prepare("SELECT text, freq, source, created FROM words WHERE blocked = 0 ORDER BY text")
            .map_err(err)?;
        let it = st
            .query_map([], |r| {
                Ok(WordRow {
                    text: r.get(0)?,
                    freq: r.get::<_, i64>(1)?.clamp(0, u32::MAX as i64) as u32,
                    source: r.get(2)?,
                    created: r.get::<_, i64>(3)?.max(0) as u64,
                })
            })
            .map_err(err)?;
        it.collect::<std::result::Result<_, _>>().map_err(err)
    }

    /// 加入或更新一個詞（手動或匯入）。只收 2～8 個漢字。
    pub fn put_word(&self, text: &str, freq: u32, source: &str, now: u64) -> Result<()> {
        let text = text.trim();
        if text.chars().count() < 2 || !learnable(text) {
            return Err(format!("「{text}」不是 2～8 個漢字"));
        }
        self.conn
            .execute(
                "INSERT INTO words(text, freq, source, created, blocked) VALUES(?1, ?2, ?3, ?4, 0)
                 ON CONFLICT(text) DO UPDATE SET freq = excluded.freq, blocked = 0",
                params![text, freq, source, now as i64],
            )
            .map_err(err)?;
        self.conn.execute("DELETE FROM runs WHERE text = ?1", params![text]).map_err(err)?;
        Ok(())
    }

    /// 刪除使用者詞：標記為已刪除，之後不再自動造回來。
    pub fn delete_word(&self, text: &str) -> Result<()> {
        self.conn.execute("UPDATE words SET blocked = 1 WHERE text = ?1", params![text]).map_err(err)?;
        Ok(())
    }

    /// 清除全部學習資料（使用者詞、加成、接續、上次選擇、連打紀錄、最近使用的符號）。
    pub fn clear_all(&self) -> Result<()> {
        self.conn
            .execute_batch("DELETE FROM words; DELETE FROM usage; DELETE FROM last_choice; DELETE FROM follow; DELETE FROM runs; DELETE FROM recent_symbols;")
            .map_err(err)
    }

    /// 匯出使用者詞：`詞<Tab>權重`，每行一個。
    pub fn export_words(&self) -> Result<String> {
        let mut s = String::from("# 方倉輸入法使用者詞：詞<Tab>權重\n");
        for w in self.words()? {
            s.push_str(&format!("{}\t{}\n", w.text, w.freq));
        }
        Ok(s)
    }

    /// 匯入 `詞<Tab>權重`（權重可省略）；回傳 (匯入筆數, 略過筆數)。
    pub fn import_words(&self, text: &str, now: u64) -> Result<(usize, usize)> {
        let (mut ok, mut skipped) = (0, 0);
        for line in text.lines() {
            let line = line.trim_start_matches('\u{feff}').trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut f = line.split('\t');
            let word = f.next().unwrap_or("").trim();
            let freq = f.next().and_then(|x| x.trim().parse::<u32>().ok()).unwrap_or(USER_WORD_FREQ);
            if self.put_word(word, freq, "import", now).is_ok() {
                ok += 1;
            } else {
                skipped += 1;
            }
        }
        Ok((ok, skipped))
    }

    // ---- 給快照用的讀取 ----

    pub fn usage_rows(&self) -> Result<Vec<(String, f64, u64)>> {
        self.rows3("SELECT text, score, updated FROM usage")
    }

    pub fn follow_rows(&self) -> Result<Vec<(String, String, f64, u64)>> {
        let mut st = self.conn.prepare("SELECT prev, next, score, updated FROM follow").map_err(err)?;
        let it = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)?.max(0) as u64)))
            .map_err(err)?;
        it.collect::<std::result::Result<_, _>>().map_err(err)
    }

    pub fn last_choice_rows(&self) -> Result<Vec<(u8, String, String)>> {
        let mut st = self.conn.prepare("SELECT tbl, code, text FROM last_choice").map_err(err)?;
        let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(err)?;
        it.collect::<std::result::Result<_, _>>().map_err(err)
    }

    pub fn run_rows(&self) -> Result<Vec<(String, u64)>> {
        let mut st = self.conn.prepare("SELECT text, last FROM runs").map_err(err)?;
        let it = st.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)?.max(0) as u64))).map_err(err)?;
        it.collect::<std::result::Result<_, _>>().map_err(err)
    }

    fn rows3(&self, sql: &str) -> Result<Vec<(String, f64, u64)>> {
        let mut st = self.conn.prepare(sql).map_err(err)?;
        let it = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)?.max(0) as u64)))
            .map_err(err)?;
        it.collect::<std::result::Result<_, _>>().map_err(err)
    }

    /// 學習資料的筆數（狀態列顯示用）：使用者詞、加成、接續。
    pub fn counts(&self) -> Result<(usize, usize, usize)> {
        let c = |sql: &str| -> Result<usize> {
            self.conn.query_row(sql, [], |r| r.get::<_, i64>(0)).map(|n| n as usize).map_err(err)
        };
        Ok((
            c("SELECT COUNT(*) FROM words WHERE blocked = 0")?,
            c("SELECT COUNT(*) FROM usage")?,
            c("SELECT COUNT(*) FROM follow")?,
        ))
    }
}
