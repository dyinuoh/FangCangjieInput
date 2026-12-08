// SPDX-License-Identifier: GPL-3.0-or-later
//! 合併各行程的學習記錄（journal\*.log）到 user.db，再產生 user.snap。
//!
//! 每個記錄檔先改名成 `*.merging`（之後寫入的事件會進新的檔案），讀完、在同一個交易裡
//! 套用並記下檔名，再刪除。處理到一半當掉時，下次看到已記下的 `*.merging` 直接刪除，
//! 不會重複計分。

use std::fs;
use std::path::{Path, PathBuf};

use fangcang_core::learn::Event;
use fangcang_core::Dict;

use crate::snapshot;
use crate::store::{Result, Store};

/// 使用者資料夾裡的檔案位置。
#[derive(Clone, Debug)]
pub struct Paths {
    pub dir: PathBuf,
}

impl Paths {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Paths { dir: dir.into() }
    }
    pub fn db(&self) -> PathBuf {
        self.dir.join("user.db")
    }
    pub fn snap(&self) -> PathBuf {
        self.dir.join("user.snap")
    }
    pub fn journal(&self) -> PathBuf {
        self.dir.join("journal")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// 處理了幾個記錄檔。
    pub files: usize,
    /// 套用了幾筆事件。
    pub events: usize,
    /// 格式不對而略過的行數。
    pub bad_lines: usize,
    /// 是否寫了新的 user.snap。
    pub wrote_snapshot: bool,
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// 建立使用者資料夾與 journal 子資料夾。
pub fn ensure_dirs(paths: &Paths) -> Result<()> {
    fs::create_dir_all(paths.journal()).map_err(|e| format!("無法建立 {}：{e}", paths.journal().display()))
}

/// 合併所有記錄檔。有新事件、`force` 或還沒有快照時寫出新的 user.snap。
pub fn merge(paths: &Paths, store: &mut Store, system: &Dict, force: bool) -> Result<MergeReport> {
    ensure_dirs(paths)?;
    // 快照的時間取在改名之前：之後才發生的事件，各行程會保留在記憶體裡直到下一次合併。
    let stamp = now_secs();
    let jdir = paths.journal();
    let mut report = MergeReport::default();

    let entries: Vec<PathBuf> = fs::read_dir(&jdir)
        .map_err(|e| format!("無法讀取 {}：{e}", jdir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    let mut work: Vec<PathBuf> = Vec::new();
    for (i, p) in entries.iter().enumerate() {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.ends_with(".merging") {
            work.push(p.clone());
        } else if name.ends_with(".log") {
            let target = jdir.join(format!("{name}.{stamp}-{i}.merging"));
            // 改名失敗（例如正被寫入）就等下一次。
            if fs::rename(p, &target).is_ok() {
                work.push(target);
            }
        }
    }

    for file in work {
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        if store.was_merged(&name)? {
            let _ = fs::remove_file(&file);
            continue;
        }
        let bytes = match fs::read(&file) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut events = Vec::new();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            match Event::parse(line) {
                Some(e) => events.push(e),
                None => report.bad_lines += 1,
            }
        }
        store.transaction(|s| {
            for e in &events {
                s.apply(e, system)?;
            }
            s.mark_merged(&name, stamp)
        })?;
        let _ = fs::remove_file(&file);
        report.files += 1;
        report.events += events.len();
    }

    if report.events > 0 || force || !paths.snap().exists() {
        store.transaction(|s| s.prune(stamp))?;
        write_snapshot(paths, store, system, stamp)?;
        report.wrote_snapshot = true;
    }
    Ok(report)
}

/// 產生 user.snap：先寫暫存檔再換掉，讀取端不會看到寫到一半的檔案。
pub fn write_snapshot(paths: &Paths, store: &Store, system: &Dict, stamp: u64) -> Result<()> {
    let bytes = snapshot::build(store, system, stamp)?;
    let tmp = paths.dir.join("user.snap.tmp");
    fs::write(&tmp, &bytes).map_err(|e| format!("無法寫入 {}：{e}", tmp.display()))?;
    fs::rename(&tmp, paths.snap()).map_err(|e| format!("無法更新 user.snap：{e}"))
}

/// 清除全部學習資料：user.db 的內容、還沒合併的記錄檔與快照。
pub fn clear_all(paths: &Paths, store: &mut Store, system: &Dict) -> Result<()> {
    store.transaction(|s| s.clear_all())?;
    if let Ok(rd) = fs::read_dir(paths.journal()) {
        for e in rd.flatten() {
            let _ = fs::remove_file(e.path());
        }
    }
    write_snapshot(paths, store, system, now_secs())
}

/// 讀系統詞庫（system.fcd）。
pub fn load_system(path: &Path) -> Result<Dict> {
    let bytes = fs::read(path).map_err(|e| format!("無法讀取系統詞庫 {}：{e}", path.display()))?;
    Dict::from_bytes(&bytes).map_err(|e| format!("系統詞庫 {} 無效：{e}", path.display()))
}
