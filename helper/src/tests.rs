// SPDX-License-Identifier: GPL-3.0-or-later
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use fangcang_core::engine::Key;
use fangcang_core::fcd::{write, SourceEntry};
use fangcang_core::learn::{Event, USER_WORD_FREQ};
use fangcang_core::{Dict, Engine, KeyInput, TableId};

use crate::merge::{self, Paths};
use crate::store::Store;

fn se(code: &str, text: &str, freq: u32) -> SourceEntry {
    SourceEntry { code: code.into(), text: text.into(), freq }
}

fn system() -> Dict {
    let c3 = vec![se("l", "中", 80888), se("mk", "天", 41410), se("su", "已", 9000), se("su", "己", 6000), se("yk", "文", 30000)];
    let lex: Vec<(String, u32)> =
        c3.iter().map(|e| (e.text.clone(), e.freq)).chain([("中文".to_string(), 1960)]).collect();
    Dict::from_bytes(&write(&[(TableId::Cangjie3, c3), (TableId::Words3R1, vec![se("llyk", "中文", 1960)])], &lex).unwrap())
        .unwrap()
}

/// 每個測試一個暫存資料夾。
fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fangcang-helper-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("journal")).unwrap();
    d
}

fn line(e: Event) -> String {
    e.to_line()
}

/// 兩天前（Unix 毫秒）：分數衰減要以現在為準。
fn t0() -> u64 {
    (merge::now_secs() - 2 * 86400) * 1000
}

fn texts(e: &Engine) -> Vec<String> {
    e.candidates().iter().map(|c| c.text.clone()).collect()
}

fn type_str(e: &mut Engine, s: &str) {
    for c in s.chars() {
        e.process_key(&KeyInput::ch(c));
    }
}

#[test]
fn merges_journals_into_a_snapshot_the_engine_uses() {
    let dir = temp_dir("merge");
    let paths = Paths::new(&dir);
    let sys = system();
    // 兩個行程各寫一個記錄檔：連打「中天」兩次、在 su 選了「己」、台→中 的接續。
    fs::write(
        dir.join("journal").join("100.log"),
        line(Event::Run { ms: t0(), text: "中天".into() })
            + &line(Event::Pick { ms: t0() + 1, table: 3, code: "su".into(), text: "己".into() })
            + "garbage line\n",
    )
    .unwrap();
    fs::write(
        dir.join("journal").join("200.log"),
        line(Event::Run { ms: t0() + 86_400_000, text: "中天".into() })
            + &line(Event::Follow { ms: t0() + 2, prev: "天".into(), next: "中".into() }),
    )
    .unwrap();

    let mut store = Store::open(&paths.db()).unwrap();
    let r = merge::merge(&paths, &mut store, &sys, false).unwrap();
    assert_eq!((r.files, r.events, r.bad_lines, r.wrote_snapshot), (2, 4, 1, true));
    assert!(fs::read_dir(paths.journal()).unwrap().next().is_none(), "記錄檔合併後刪除");
    let words = store.words().unwrap();
    assert_eq!(words.len(), 1);
    assert_eq!((words[0].text.as_str(), words[0].freq, words[0].source.as_str()), ("中天", USER_WORD_FREQ, "auto"));

    // 沒有新記錄時不重寫快照。
    let r = merge::merge(&paths, &mut store, &sys, false).unwrap();
    assert!(!r.wrote_snapshot);

    // 新的引擎載入快照：詞碼、上次選擇、接續都生效。
    let snap = Dict::from_bytes(&fs::read(paths.snap()).unwrap()).unwrap();
    let mut e = Engine::new(Arc::new(system()));
    e.set_user_dict(Some(Arc::new(snap)));
    type_str(&mut e, "llmk");
    assert_eq!(texts(&e), ["中天"]);
    e.process_key(&KeyInput::plain(Key::Escape));
    type_str(&mut e, "su");
    assert_eq!(texts(&e)[0], "己");
    e.process_key(&KeyInput::plain(Key::Escape));
    type_str(&mut e, "mk");
    e.process_key(&KeyInput::plain(Key::Space));
    assert_eq!(texts(&e)[0], "中");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn interrupted_merge_is_not_applied_twice() {
    let dir = temp_dir("crash");
    let paths = Paths::new(&dir);
    let sys = system();
    let mut store = Store::open(&paths.db()).unwrap();
    let name = "100.log.1-0.merging";
    fs::write(dir.join("journal").join(name), line(Event::Run { ms: t0(), text: "天中".into() })).unwrap();
    // 假裝上次已經套用並記下這個檔名、但還沒刪檔就當掉了。
    store.transaction(|s| s.mark_merged(name, t0() / 1000)).unwrap();
    let r = merge::merge(&paths, &mut store, &sys, false).unwrap();
    assert_eq!(r.events, 0);
    assert!(!dir.join("journal").join(name).exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn deleted_words_are_not_relearned() {
    let sys = system();
    let mut store = Store::open_in_memory().unwrap();
    let run = |s: &mut Store, ms| s.transaction(|s| s.apply(&Event::Run { ms, text: "中天".into() }, &sys)).unwrap();
    run(&mut store, t0());
    run(&mut store, t0() + 1000);
    assert_eq!(store.words().unwrap().len(), 1);
    store.delete_word("中天").unwrap();
    assert!(store.words().unwrap().is_empty());
    run(&mut store, t0() + 2000);
    run(&mut store, t0() + 3000);
    assert!(store.words().unwrap().is_empty());
    // 手動加回來就恢復。
    store.put_word("中天", 5000, "manual", t0() / 1000).unwrap();
    assert_eq!(store.words().unwrap()[0].freq, 5000);
    // 已經是系統詞的不學；超過 14 天的第二次不算。
    run(&mut store, t0());
    store.transaction(|s| s.apply(&Event::Run { ms: t0(), text: "天文".into() }, &sys)).unwrap();
    store.transaction(|s| s.apply(&Event::Run { ms: t0() + 15 * 86_400_000, text: "天文".into() }, &sys)).unwrap();
    assert_eq!(store.words().unwrap().len(), 1);
    store.transaction(|s| s.apply(&Event::Run { ms: t0(), text: "中文".into() }, &sys)).unwrap();
    store.transaction(|s| s.apply(&Event::Run { ms: t0(), text: "中文".into() }, &sys)).unwrap();
    assert_eq!(store.words().unwrap().len(), 1);
}

#[test]
fn import_export_and_clear() {
    let dir = temp_dir("io");
    let paths = Paths::new(&dir);
    let sys = system();
    let mut store = Store::open(&paths.db()).unwrap();
    let (ok, skipped) = store.import_words("\u{feff}# 註解\n方倉\t3000\n天中\nabc\t1\n中\t5\n", t0() / 1000).unwrap();
    assert_eq!((ok, skipped), (2, 2));
    let out = store.export_words().unwrap();
    assert!(out.contains("方倉\t3000\n") && out.contains(&format!("天中\t{USER_WORD_FREQ}\n")));
    assert!(store.put_word("x", 1, "manual", 0).is_err());

    store.transaction(|s| s.apply(&Event::Pick { ms: t0(), table: 3, code: "su".into(), text: "己".into() }, &sys)).unwrap();
    fs::write(dir.join("journal").join("1.log"), "x").unwrap();
    merge::clear_all(&paths, &mut store, &sys).unwrap();
    assert!(store.words().unwrap().is_empty());
    assert_eq!(store.counts().unwrap(), (0, 0, 0));
    assert!(fs::read_dir(paths.journal()).unwrap().next().is_none());
    let snap = Dict::from_bytes(&fs::read(paths.snap()).unwrap()).unwrap();
    assert!(snap.lookup(TableId::LastChoice3, "su").is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scores_from_different_processes_add_up_in_time_order() {
    let sys = system();
    let mut store = Store::open_in_memory().unwrap();
    // 先套用較新的事件，再套用較舊的：結果一樣是兩分（換算到較新的時間）。
    for ms in [t0() + 1000, t0()] {
        store.transaction(|s| s.apply(&Event::Pick { ms, table: 3, code: "su".into(), text: "巳".into() }, &sys)).unwrap();
    }
    let rows = store.usage_rows().unwrap();
    assert_eq!(rows.len(), 1);
    assert!((rows[0].1 - 2.0).abs() < 1e-3);
    // 上次選擇以時間較新的為準。
    store.transaction(|s| s.apply(&Event::Pick { ms: t0() - 5000, table: 3, code: "su".into(), text: "已".into() }, &sys)).unwrap();
    assert_eq!(store.last_choice_rows().unwrap(), [(3, "su".to_string(), "巳".to_string())]);
    // 很久以前的分數整理時刪掉。
    store.transaction(|s| s.prune(t0() / 1000 + 400 * 86400)).unwrap();
    assert!(store.usage_rows().unwrap().is_empty());
}

#[test]
fn manual_words_and_quick_choices_reach_the_snapshot() {
    // 系統詞庫加上簡易碼表。
    let c3 = vec![se("l", "中", 80888), se("mk", "天", 41410), se("su", "已", 9000), se("su", "己", 6000)];
    let q3 = fangcang_core::derive::quick_chars(&c3);
    let lex: Vec<(String, u32)> = c3.iter().map(|e| (e.text.clone(), e.freq)).collect();
    let sys = Dict::from_bytes(&write(&[(TableId::Cangjie3, c3), (TableId::Quick3, q3)], &lex).unwrap()).unwrap();
    let mut store = Store::open_in_memory().unwrap();
    store
        .transaction(|s| {
            s.apply(&Event::Word { ms: t0(), text: "天中".into() }, &sys)?;
            s.apply(&Event::Pick { ms: t0(), table: 13, code: "su".into(), text: "己".into() }, &sys)
        })
        .unwrap();
    let words = store.words().unwrap();
    assert_eq!((words[0].text.as_str(), words[0].source.as_str()), ("天中", "manual"));
    // 已有的詞再手動加一次：不改權重、取消刪除。
    store.put_word("天中", 5000, "manual", 0).unwrap();
    store.delete_word("天中").unwrap();
    store.transaction(|s| s.apply(&Event::Word { ms: t0(), text: "天中".into() }, &sys)).unwrap();
    assert_eq!(store.words().unwrap()[0].freq, 5000);

    let snap = Dict::from_bytes(&crate::snapshot::build(&store, &sys, t0() / 1000).unwrap()).unwrap();
    let texts = |t, c| snap.lookup(t, c).iter().map(|x| x.text.to_string()).collect::<Vec<_>>();
    assert_eq!(texts(TableId::Words3R1, "mkll"), ["天中"]);
    assert_eq!(texts(TableId::QuickWords3, "mkl"), ["天中"]);
    assert_eq!(texts(TableId::LastChoiceQ3, "su"), ["己"]);
    assert!(texts(TableId::LastChoice3, "su").is_empty());
}

#[test]
fn recent_symbols_and_skin_tone_reach_the_snapshot() {
    let dir = temp_dir("symbols");
    let paths = Paths::new(&dir);
    let sys = system();
    // 兩個程式：一個用了 ○、♥（後來又換回黃色膚色），另一個較早換成膚色 3。
    fs::write(
        dir.join("journal").join("100.log"),
        line(Event::Symbol { ms: t0(), text: "○".into() })
            + &line(Event::Symbol { ms: t0() + 2000, text: "♥".into() })
            + &line(Event::SkinTone { ms: t0() + 3000, tone: 0 }),
    )
    .unwrap();
    fs::write(
        dir.join("journal").join("200.log"),
        line(Event::Symbol { ms: t0() + 1000, text: "○".into() })
            + &line(Event::Symbol { ms: t0() + 4000, text: "☃".into() })
            + &line(Event::SkinTone { ms: t0() + 1000, tone: 3 }),
    )
    .unwrap();
    let mut store = Store::open(&paths.db()).unwrap();
    merge::merge(&paths, &mut store, &sys, false).unwrap();
    let rows: Vec<String> = store.recent_symbol_rows().unwrap().into_iter().map(|(t, _)| t).collect();
    assert_eq!(rows, ["☃", "♥", "○"]);
    assert_eq!(store.symbol_pref("tone").unwrap(), Some(0));

    let snap = Dict::from_bytes(&fs::read(paths.snap()).unwrap()).unwrap();
    let mut e = Engine::new(Arc::new(system()));
    e.set_user_dict(Some(Arc::new(snap)));
    assert_eq!(e.recent_symbols(), ["☃", "♥", "○"]);
    assert_eq!(e.skin_tone(), 0);

    // 設定頁改預設膚色、清除最近使用。
    store.transaction(|s| {
        s.set_symbol_pref("tone", 2, merge::now_secs())?;
        s.clear_recent_symbols()
    })
    .unwrap();
    merge::write_snapshot(&paths, &store, &sys, merge::now_secs()).unwrap();
    let snap = Dict::from_bytes(&fs::read(paths.snap()).unwrap()).unwrap();
    e.set_user_dict(Some(Arc::new(snap)));
    assert!(e.recent_symbols().is_empty());
    assert_eq!(e.skin_tone(), 2);
    let _ = fs::remove_dir_all(&dir);
}
