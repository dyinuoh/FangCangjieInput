// SPDX-License-Identifier: GPL-3.0-or-later
//! C ABI，給 TSF 文字服務 DLL 使用。宣告見 core/include/fangcang_core.h。
//!
//! 規則：
//! - 每個函式都以 `catch_unwind` 包住，panic 絕不穿過 FFI 邊界；
//!   發生 panic 時回傳「沒事發生」的預設值（0、NULL、不吃鍵）。
//! - 字串一律以 UTF-16 輸出：回傳完整長度（UTF-16 單位數，不含結尾 0），
//!   最多寫入 `cap` 個單位，不寫結尾 0。呼叫端可先以 cap = 0 取得長度。
//! - 所有指標參數可為 NULL，NULL 時視為無效操作。

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use crate::engine::{Engine, Key, KeyInput, Mode, Options, SpecialMode, Tables, PAGE_SIZE};
use crate::learn::AddWord;
use crate::wordcode::Rule;
use crate::fcd::{Dict, TableId};

/// 改變任何函式簽名或結構時遞增。
pub const FC_ABI_VERSION: u32 = 10;

pub const FC_KEY_CHAR: u32 = 1;
pub const FC_KEY_SPACE: u32 = 2;
pub const FC_KEY_BACKSPACE: u32 = 3;
pub const FC_KEY_ESCAPE: u32 = 4;
pub const FC_KEY_ENTER: u32 = 5;
pub const FC_KEY_OTHER: u32 = 6;
pub const FC_KEY_UP: u32 = 7;
pub const FC_KEY_DOWN: u32 = 8;
pub const FC_KEY_LEFT: u32 = 9;
pub const FC_KEY_RIGHT: u32 = 10;
pub const FC_KEY_PAGEUP: u32 = 11;
pub const FC_KEY_PAGEDOWN: u32 = 12;
pub const FC_KEY_HOME: u32 = 13;
pub const FC_KEY_END: u32 = 14;
pub const FC_KEY_DELETE: u32 = 15;
pub const FC_KEY_TAB: u32 = 16;

pub const FC_MOD_SHIFT: u32 = 1;
pub const FC_MOD_CTRL: u32 = 2;
pub const FC_MOD_ALT: u32 = 4;

pub const FC_MODE_CHINESE: u32 = 1;
pub const FC_MODE_FULLWIDTH: u32 = 2;

/// fc_engine_set_option 的選項代號。
pub const FC_OPT_PREEDIT: u32 = 1;
pub const FC_OPT_ASSOCIATION: u32 = 2;
/// 1 = 首尾四碼、2 = RIME 五碼構詞。
pub const FC_OPT_WORD_RULE: u32 = 3;
pub const FC_OPT_CHAR_FIRST: u32 = 4;
/// 從使用者的選擇學習：1 = 開（預設）。
pub const FC_OPT_LEARNING: u32 = 5;
/// 碼表組合：1 = 三代（預設）、2 = 五代、3 = 三代主五代輔、4 = 五代主三代輔。
pub const FC_OPT_TABLES: u32 = 6;
/// 簡易（速成）：1 = 開。
pub const FC_OPT_QUICK: u32 = 7;
/// 成語快打：1 = 開（預設關）。
pub const FC_OPT_IDIOM: u32 = 8;
/// 成語快打只用一個字比對時只找開頭：1 = 開（預設關，比對任何位置）。
pub const FC_OPT_IDIOM_PREFIX_ONLY: u32 = 9;
/// 打繁出簡：1 = 開（預設關）。組字區、候選與送出的字轉成簡體。
pub const FC_OPT_SIMPLIFIED: u32 = 10;
/// 打繁出簡時台灣用詞也換成大陸用詞：1 = 開（預設開）。
pub const FC_OPT_TW_PHRASES: u32 = 11;
/// 打繁出簡時候選提示標出繁體原字：1 = 開（預設開）。
pub const FC_OPT_SHOW_TRAD: u32 = 12;
/// 中文模式 Ctrl＋符號鍵送出中文標點：1 = 開（預設開）。
pub const FC_OPT_CTRL_PUNCT: u32 = 13;
/// 格式轉換：1 = 可以連按兩下句點進入（預設關）。
pub const FC_OPT_CONVERT: u32 = 14;
/// 格式轉換要列出的類別（KIND_* 的組合，預設 127 全部）。
pub const FC_OPT_CONVERT_KINDS: u32 = 15;
/// 格式轉換的日期，民國年排前面：1 = 是（預設）。
pub const FC_OPT_CONVERT_ROC_FIRST: u32 = 16;

/// 特殊模式（fc_engine_special_mode、fc_engine_toggle_special）。
pub const FC_SPECIAL_NONE: u32 = 0;
pub const FC_SPECIAL_CONVERT: u32 = 1;
pub const FC_SPECIAL_IDIOM: u32 = 2;

/// fc_engine_add_word 的結果。
pub const FC_ADD_WORD_INVALID: i32 = 0;
pub const FC_ADD_WORD_ADDED: i32 = 1;
pub const FC_ADD_WORD_EXISTS: i32 = 2;
pub const FC_ADD_WORD_PRIVATE: i32 = 3;
pub const FC_ADD_WORD_SIMPLIFIED: i32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FcKey {
    /// FC_KEY_*。
    pub kind: u32,
    /// kind 為 FC_KEY_CHAR 時的 ASCII 字元（0x21–0x7E，已套用 Shift 與 Caps Lock）。
    pub ch: u32,
    /// FC_MOD_* 的組合。
    pub modifiers: u32,
}

/// 候選清單目前的分頁狀態。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FcPageInfo {
    /// 候選總數；0 表示不該顯示候選視窗。
    pub total: u32,
    /// 本頁第一個候選的絕對位置。
    pub page_start: u32,
    /// 本頁候選數。
    pub page_len: u32,
    /// 反白候選的絕對位置。
    pub highlight: u32,
    /// 每頁候選數上限。
    pub page_size: u32,
}

/// 不透明型別：共用的系統詞庫（內部為 `Arc<Dict>`）。
pub struct FcDict(Arc<Dict>);

/// 不透明型別：一個組字引擎（每個文字服務實例一個）。
pub struct FcEngine(Engine);

fn guard<T>(default: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(default)
}

fn to_key_input(k: &FcKey) -> KeyInput {
    let key = match k.kind {
        FC_KEY_CHAR => match char::from_u32(k.ch) {
            Some(c) if ('!'..='~').contains(&c) => Key::Char(c),
            _ => Key::Other,
        },
        FC_KEY_SPACE => Key::Space,
        FC_KEY_BACKSPACE => Key::Backspace,
        FC_KEY_ESCAPE => Key::Escape,
        FC_KEY_ENTER => Key::Enter,
        FC_KEY_UP => Key::Up,
        FC_KEY_DOWN => Key::Down,
        FC_KEY_LEFT => Key::Left,
        FC_KEY_RIGHT => Key::Right,
        FC_KEY_PAGEUP => Key::PageUp,
        FC_KEY_PAGEDOWN => Key::PageDown,
        FC_KEY_HOME => Key::Home,
        FC_KEY_END => Key::End,
        FC_KEY_DELETE => Key::Delete,
        FC_KEY_TAB => Key::Tab,
        _ => Key::Other,
    };
    KeyInput {
        key,
        shift: k.modifiers & FC_MOD_SHIFT != 0,
        ctrl: k.modifiers & FC_MOD_CTRL != 0,
        alt: k.modifiers & FC_MOD_ALT != 0,
    }
}

fn write_utf16(s: &str, buf: *mut u16, cap: usize) -> usize {
    let units: Vec<u16> = s.encode_utf16().collect();
    if !buf.is_null() && cap > 0 {
        let n = units.len().min(cap);
        // SAFETY: 呼叫端保證 buf 指向至少 cap 個 u16。
        unsafe { std::ptr::copy_nonoverlapping(units.as_ptr(), buf, n) };
    }
    units.len()
}

#[no_mangle]
pub extern "C" fn fc_abi_version() -> u32 {
    FC_ABI_VERSION
}

/// 從記憶體載入 system.fcd（內部會複製一份）。失敗回傳 NULL。
///
/// # Safety
/// `data` 須指向至少 `len` 個可讀位元組。
#[no_mangle]
pub unsafe extern "C" fn fc_dict_open(data: *const u8, len: usize) -> *mut FcDict {
    guard(std::ptr::null_mut(), || {
        if data.is_null() {
            return std::ptr::null_mut();
        }
        let bytes = std::slice::from_raw_parts(data, len);
        match Dict::from_bytes(bytes) {
            Ok(d) => Box::into_raw(Box::new(FcDict(Arc::new(d)))),
            Err(_) => std::ptr::null_mut(),
        }
    })
}

/// 從記憶體載入 system.fcd，不複製：直接查詢呼叫端的記憶體（例如記憶體對映的檔案），
/// 讓各行程共用同一份實體記憶體。失敗回傳 NULL。
///
/// # Safety
/// `data` 須指向至少 `len` 個可讀位元組，且在這個詞庫與所有以它建立的引擎都釋放之前，
/// 這塊記憶體必須保持有效、內容不變。
#[no_mangle]
pub unsafe extern "C" fn fc_dict_open_static(data: *const u8, len: usize) -> *mut FcDict {
    guard(std::ptr::null_mut(), || {
        if data.is_null() {
            return std::ptr::null_mut();
        }
        let bytes: &'static [u8] = std::slice::from_raw_parts(data, len);
        match Dict::from_static(bytes) {
            Ok(d) => Box::into_raw(Box::new(FcDict(Arc::new(d)))),
            Err(_) => std::ptr::null_mut(),
        }
    })
}

/// 釋放詞庫控制代碼。以它建立的引擎仍可繼續使用（引擎自己持有參考）。
///
/// # Safety
/// `dict` 須為 `fc_dict_open` 的回傳值或 NULL，且只能釋放一次。
#[no_mangle]
pub unsafe extern "C" fn fc_dict_release(dict: *mut FcDict) {
    guard((), || {
        if !dict.is_null() {
            drop(Box::from_raw(dict));
        }
    })
}

/// # Safety
/// `dict` 須為有效的 FcDict 指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_new(dict: *const FcDict) -> *mut FcEngine {
    guard(std::ptr::null_mut(), || match dict.as_ref() {
        Some(d) => Box::into_raw(Box::new(FcEngine(Engine::new(Arc::clone(&d.0))))),
        None => std::ptr::null_mut(),
    })
}

/// # Safety
/// `engine` 須為 `fc_engine_new` 的回傳值或 NULL，且只能釋放一次。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_free(engine: *mut FcEngine) {
    guard((), || {
        if !engine.is_null() {
            drop(Box::from_raw(engine));
        }
    })
}

/// 切換主碼表（1 = 倉頡三代、2 = 倉頡五代）。成功回傳 1。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_set_table(engine: *mut FcEngine, table: u32) -> i32 {
    guard(0, || match (engine.as_mut(), TableId::from_u32(table)) {
        (Some(e), Some(t)) => e.0.set_table(t) as i32,
        _ => 0,
    })
}

/// 目前模式（FC_MODE_* 的組合）。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_get_mode(engine: *const FcEngine) -> u32 {
    guard(0, || {
        engine.as_ref().map_or(0, |e| {
            let m = e.0.mode();
            (if m.chinese { FC_MODE_CHINESE } else { 0 }) | (if m.full_width { FC_MODE_FULLWIDTH } else { 0 })
        })
    })
}

/// 設定模式。從中文切到英文時，打到一半的碼會當英文放進待送出文字。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_set_mode(engine: *mut FcEngine, mode: u32) {
    guard((), || {
        if let Some(e) = engine.as_mut() {
            e.0.set_mode(Mode {
                chinese: mode & FC_MODE_CHINESE != 0,
                full_width: mode & FC_MODE_FULLWIDTH != 0,
            });
        }
    })
}

/// 設定選項（FC_OPT_*）。成功回傳 1。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_set_option(engine: *mut FcEngine, option: u32, value: u32) -> i32 {
    guard(0, || {
        let Some(e) = engine.as_mut() else { return 0 };
        let mut o: Options = e.0.options();
        match option {
            FC_OPT_PREEDIT => o.preedit = value != 0,
            FC_OPT_ASSOCIATION => o.association = value != 0,
            FC_OPT_WORD_RULE => {
                o.word_rule = match value {
                    1 => Rule::FirstLast4,
                    2 => Rule::Rime5,
                    _ => return 0,
                }
            }
            FC_OPT_CHAR_FIRST => o.char_first = value != 0,
            FC_OPT_LEARNING => o.learning = value != 0,
            FC_OPT_TABLES => {
                o.tables = match value {
                    1 => Tables::Cangjie3,
                    2 => Tables::Cangjie5,
                    3 => Tables::Main3Aux5,
                    4 => Tables::Main5Aux3,
                    _ => return 0,
                }
            }
            FC_OPT_QUICK => o.quick = value != 0,
            FC_OPT_IDIOM => o.idiom = value != 0,
            FC_OPT_IDIOM_PREFIX_ONLY => o.idiom_prefix_only = value != 0,
            FC_OPT_SIMPLIFIED => o.simplified = value != 0,
            FC_OPT_TW_PHRASES => o.tw_phrases = value != 0,
            FC_OPT_SHOW_TRAD => o.show_traditional = value != 0,
            FC_OPT_CTRL_PUNCT => o.ctrl_punct = value != 0,
            FC_OPT_CONVERT => o.convert = value != 0,
            FC_OPT_CONVERT_KINDS => o.convert_kinds = value & crate::convert::KIND_ALL,
            FC_OPT_CONVERT_ROC_FIRST => o.convert_roc_first = value != 0,
            _ => return 0,
        }
        e.0.set_options(o);
        1
    })
}

/// 讀選項（FC_OPT_*）目前的值；未知的選項或 NULL 回傳 0。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_get_option(engine: *const FcEngine, option: u32) -> u32 {
    guard(0, || {
        let Some(e) = engine.as_ref() else { return 0 };
        let o = e.0.options();
        match option {
            FC_OPT_PREEDIT => o.preedit as u32,
            FC_OPT_ASSOCIATION => o.association as u32,
            FC_OPT_WORD_RULE => match o.word_rule {
                Rule::FirstLast4 => 1,
                Rule::Rime5 => 2,
            },
            FC_OPT_CHAR_FIRST => o.char_first as u32,
            FC_OPT_LEARNING => o.learning as u32,
            FC_OPT_TABLES => match o.tables {
                Tables::Cangjie3 => 1,
                Tables::Cangjie5 => 2,
                Tables::Main3Aux5 => 3,
                Tables::Main5Aux3 => 4,
            },
            FC_OPT_QUICK => o.quick as u32,
            FC_OPT_IDIOM => o.idiom as u32,
            FC_OPT_IDIOM_PREFIX_ONLY => o.idiom_prefix_only as u32,
            FC_OPT_SIMPLIFIED => o.simplified as u32,
            FC_OPT_TW_PHRASES => o.tw_phrases as u32,
            FC_OPT_SHOW_TRAD => o.show_traditional as u32,
            FC_OPT_CTRL_PUNCT => o.ctrl_punct as u32,
            FC_OPT_CONVERT => o.convert as u32,
            FC_OPT_CONVERT_KINDS => o.convert_kinds,
            FC_OPT_CONVERT_ROC_FIRST => o.convert_roc_first as u32,
            _ => 0,
        }
    })
}

/// 是否要吃這個鍵（不改變狀態）。1 = 吃。
///
/// # Safety
/// 指標須有效或為 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_test_key(engine: *const FcEngine, key: *const FcKey) -> i32 {
    guard(0, || match (engine.as_ref(), key.as_ref()) {
        (Some(e), Some(k)) => e.0.test_key(&to_key_input(k)) as i32,
        _ => 0,
    })
}

/// 處理按鍵。1 = 吃掉。之後以 fc_engine_preedit / fc_engine_commit 讀取結果。
///
/// # Safety
/// 指標須有效或為 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_process_key(engine: *mut FcEngine, key: *const FcKey) -> i32 {
    guard(0, || match (engine.as_mut(), key.as_ref()) {
        (Some(e), Some(k)) => e.0.process_key(&to_key_input(k)) as i32,
        _ => 0,
    })
}

/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_reset(engine: *mut FcEngine) {
    guard((), || {
        if let Some(e) = engine.as_mut() {
            e.0.reset();
        }
    })
}

/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_is_composing(engine: *const FcEngine) -> i32 {
    guard(0, || engine.as_ref().map_or(0, |e| e.0.is_composing() as i32))
}

/// 送出組字區已選好的字（不含打到一半的碼），其餘清掉。之後以 fc_engine_commit 讀取。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_flush(engine: *mut FcEngine) {
    guard((), || {
        if let Some(e) = engine.as_mut() {
            e.0.flush();
        }
    })
}

/// 換上使用者詞庫快照（user.snap，以 fc_dict_open 載入）；NULL 表示沒有。
/// 引擎持有自己的參考，呼叫後可立即 fc_dict_release。
///
/// # Safety
/// 指標須有效或為 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_set_user_dict(engine: *mut FcEngine, dict: *const FcDict) {
    guard((), || {
        if let Some(e) = engine.as_mut() {
            e.0.set_user_dict(dict.as_ref().map(|d| Arc::clone(&d.0)));
        }
    })
}

/// 私密欄位（例如密碼）：1 = 不學習、不寫學習記錄。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_set_private(engine: *mut FcEngine, private: i32) {
    guard((), || {
        if let Some(e) = engine.as_mut() {
            e.0.set_private(private != 0);
        }
    })
}

/// 手動加詞（Ctrl+Alt+=）：`text` 為 UTF-16（`len` 個單位）；NULL 或 len = 0 時取組字區裡已選好的字。
/// 回傳 FC_ADD_WORD_*。
///
/// # Safety
/// `text` 須指向至少 `len` 個 u16，或為 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_add_word(engine: *mut FcEngine, text: *const u16, len: usize) -> i32 {
    guard(FC_ADD_WORD_INVALID, || {
        let Some(e) = engine.as_mut() else { return FC_ADD_WORD_INVALID };
        let owned = if text.is_null() || len == 0 {
            None
        } else {
            // SAFETY: 呼叫端保證 text 指向 len 個 u16。
            match String::from_utf16(std::slice::from_raw_parts(text, len)) {
                Ok(s) => Some(s),
                Err(_) => return FC_ADD_WORD_INVALID,
            }
        };
        match e.0.add_word(owned.as_deref()) {
            AddWord::Added => FC_ADD_WORD_ADDED,
            AddWord::Exists => FC_ADD_WORD_EXISTS,
            AddWord::Invalid => FC_ADD_WORD_INVALID,
            AddWord::Private => FC_ADD_WORD_PRIVATE,
            AddWord::Simplified => FC_ADD_WORD_SIMPLIFIED,
        }
    })
}

/// 取走累積的學習記錄（UTF-8，每筆一行，以換行結尾）。回傳位元組數。
/// `cap` 小於全長時不寫入也不取走（呼叫端可先以 cap = 0 取得長度）；否則寫入並清空。
///
/// # Safety
/// `buf` 須指向至少 `cap` 個位元組，或為 NULL（此時 cap 須為 0）。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_take_journal(engine: *mut FcEngine, buf: *mut u8, cap: usize) -> usize {
    guard(0, || {
        let Some(e) = engine.as_mut() else { return 0 };
        let n = e.0.journal().len();
        if n == 0 || buf.is_null() || cap < n {
            return n;
        }
        let j = e.0.take_journal();
        // SAFETY: 呼叫端保證 buf 指向至少 cap 個位元組，cap >= n。
        std::ptr::copy_nonoverlapping(j.as_ptr(), buf, n);
        n
    })
}

/// 組字區中游標的位置（UTF-16 單位）。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_preedit_caret(engine: *const FcEngine) -> usize {
    guard(0, || engine.as_ref().map_or(0, |e| e.0.preedit_caret()))
}

/// 組字區每個 UTF-16 單位的顯示屬性（0 = 輸入中、1 = 已選的字、2 = 正在改的字）。
/// 回傳完整長度，最多寫入 cap 個。
///
/// # Safety
/// `engine` 須為有效指標或 NULL；`buf` 須可寫 `cap` 個位元組，或為 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_preedit_attrs(engine: *const FcEngine, buf: *mut u8, cap: usize) -> usize {
    guard(0, || {
        let Some(e) = engine.as_ref() else { return 0 };
        let v = e.0.preedit_attrs();
        if !buf.is_null() && cap > 0 {
            std::ptr::copy_nonoverlapping(v.as_ptr(), buf, v.len().min(cap));
        }
        v.len()
    })
}

/// 目前的候選是聯想詞（以 Shift+數字選取）時回傳 1。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_is_association(engine: *const FcEngine) -> i32 {
    guard(0, || engine.as_ref().map_or(0, |e| e.0.is_association() as i32))
}

/// 有「，」（「。」）在等第二下（連按兩下進入成語快打或格式轉換）時回傳 1：呼叫端約 0.5 秒後呼叫 [`fc_engine_tick`]。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_comma_pending(engine: *const FcEngine) -> i32 {
    guard(0, || engine.as_ref().map_or(0, |e| e.0.comma_pending() as i32))
}

/// 時間到了：送出還在等第二下逗號的「，」。組字區或送出文字有變時回傳 1。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_tick(engine: *mut FcEngine) -> i32 {
    guard(0, || engine.as_mut().map_or(0, |e| e.0.tick() as i32))
}

fn special_code(m: SpecialMode) -> u32 {
    match m {
        SpecialMode::None => FC_SPECIAL_NONE,
        SpecialMode::Convert => FC_SPECIAL_CONVERT,
        SpecialMode::Idiom => FC_SPECIAL_IDIOM,
    }
}

/// 目前的特殊模式（FC_SPECIAL_*）。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_special_mode(engine: *const FcEngine) -> u32 {
    guard(FC_SPECIAL_NONE, || engine.as_ref().map_or(FC_SPECIAL_NONE, |e| special_code(e.0.special_mode())))
}

/// 進入或離開模式（右鍵選單用）：已在這個模式就離開，否則進入。狀態有變時回傳 1。
/// 進入時組字區的字放進待送出文字。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_toggle_special(engine: *mut FcEngine, mode: u32) -> i32 {
    guard(0, || {
        let Some(e) = engine.as_mut() else { return 0 };
        let m = match mode {
            FC_SPECIAL_CONVERT => SpecialMode::Convert,
            FC_SPECIAL_IDIOM => SpecialMode::Idiom,
            _ => SpecialMode::None,
        };
        e.0.toggle_special(m) as i32
    })
}

/// 取走進出模式的事件：0 = 沒有；否則 FC_SPECIAL_* 乘 2，進入時再加 1
/// （3 = 進入格式轉換、2 = 離開格式轉換、5 = 進入成語快打、4 = 離開成語快打）。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_take_mode_event(engine: *mut FcEngine) -> u32 {
    guard(0, || {
        engine
            .as_mut()
            .and_then(|e| e.0.take_mode_event())
            .map_or(0, |ev| special_code(ev.mode) * 2 + u32::from(ev.entered))
    })
}

/// 模式的標題（候選窗最上面一行）；不在模式中為空字串。
///
/// # Safety
/// `engine` 須為有效指標或 NULL；`buf` 須可寫 `cap` 個 u16，或為 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_mode_header(engine: *const FcEngine, buf: *mut u16, cap: usize) -> usize {
    guard(0, || engine.as_ref().map_or(0, |e| write_utf16(&e.0.mode_header().unwrap_or_default(), buf, cap)))
}

/// 模式中沒有候選時的提示（例如「打一兩個字找成語」）；沒有時為空字串。
///
/// # Safety
/// 同 fc_engine_mode_header。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_mode_hint(engine: *const FcEngine, buf: *mut u16, cap: usize) -> usize {
    guard(0, || engine.as_ref().map_or(0, |e| write_utf16(&e.0.mode_hint(), buf, cap)))
}

/// 本地時間與 UTC 的差（分鐘，台灣是 480），格式轉換的「今天」「現在」用。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_set_utc_offset(engine: *mut FcEngine, minutes: i32) {
    guard((), || {
        if let Some(e) = engine.as_mut() {
            e.0.set_utc_offset(minutes);
        }
    })
}

/// 組字區文字（已選的字與游標處的字根）。
///
/// # Safety
/// `engine` 須為有效指標或 NULL；`buf` 須可寫 `cap` 個 u16，或為 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_preedit(engine: *const FcEngine, buf: *mut u16, cap: usize) -> usize {
    guard(0, || engine.as_ref().map_or(0, |e| write_utf16(&e.0.preedit(), buf, cap)))
}

/// 組字區裡已選好的字（不含打到一半的碼），手動加詞用。
///
/// # Safety
/// 同 fc_engine_preedit。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_chosen_text(engine: *const FcEngine, buf: *mut u16, cap: usize) -> usize {
    guard(0, || engine.as_ref().map_or(0, |e| write_utf16(&e.0.chosen_text(), buf, cap)))
}

/// 待送出的文字。讀完後呼叫 fc_engine_clear_commit。
///
/// # Safety
/// 同 fc_engine_preedit。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_commit(engine: *const FcEngine, buf: *mut u16, cap: usize) -> usize {
    guard(0, || engine.as_ref().map_or(0, |e| write_utf16(e.0.commit_text(), buf, cap)))
}

/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_clear_commit(engine: *mut FcEngine) {
    guard((), || {
        if let Some(e) = engine.as_mut() {
            e.0.clear_commit();
        }
    })
}

/// 候選清單的分頁狀態；total 為 0 表示不該顯示候選視窗。
///
/// # Safety
/// `engine` 須為有效指標或 NULL；`out` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_page_info(engine: *const FcEngine, out: *mut FcPageInfo) {
    guard((), || {
        let Some(out) = out.as_mut() else { return };
        *out = FcPageInfo { page_size: PAGE_SIZE as u32, ..FcPageInfo::default() };
        if let Some(e) = engine.as_ref() {
            if e.0.candidates_visible() {
                let (start, len) = e.0.page();
                out.total = e.0.candidates().len() as u32;
                out.page_start = start as u32;
                out.page_len = len as u32;
                out.highlight = e.0.highlight() as u32;
            }
        }
    })
}

/// 第 index 個候選（絕對位置，從 0 起算）；超出範圍回傳 0。打繁出簡時是轉換後的簡體。
///
/// # Safety
/// 同 fc_engine_preedit。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_candidate(
    engine: *const FcEngine,
    index: usize,
    buf: *mut u16,
    cap: usize,
) -> usize {
    guard(0, || {
        engine
            .as_ref()
            .and_then(|e| e.0.candidate_text(index).map(|t| write_utf16(&t, buf, cap)))
            .unwrap_or(0)
    })
}

/// 第 index 個候選的提示（倉頡字根）；符號沒有提示，回傳 0。
///
/// # Safety
/// 同 fc_engine_preedit。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_candidate_comment(
    engine: *const FcEngine,
    index: usize,
    buf: *mut u16,
    cap: usize,
) -> usize {
    guard(0, || engine.as_ref().map_or(0, |e| write_utf16(&e.0.candidate_comment(index), buf, cap)))
}

/// 送出第 index 個候選（滑鼠點選或 UILess 介面）。成功回傳 1。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_select_candidate(engine: *mut FcEngine, index: usize) -> i32 {
    guard(0, || engine.as_mut().map_or(0, |e| e.0.select_candidate(index) as i32))
}

/// 把反白移到第 index 個候選（UILess 介面）。成功回傳 1。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_set_highlight(engine: *mut FcEngine, index: usize) -> i32 {
    guard(0, || engine.as_mut().map_or(0, |e| e.0.set_highlight(index) as i32))
}

/// 符號表標頭：分頁名稱以 Tab 分隔（不在分頁畫面時是一個標題）；符號表沒開時為空字串。
///
/// # Safety
/// 同 fc_engine_preedit。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_symbol_header(engine: *const FcEngine, buf: *mut u16, cap: usize) -> usize {
    guard(0, || {
        let Some(e) = engine.as_ref() else { return 0 };
        let s = e.0.symbol_header().map(|(v, _)| v.join("\t")).unwrap_or_default();
        write_utf16(&s, buf, cap)
    })
}

/// 符號表標頭中目前的分頁；符號表沒開時為 -1。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_symbol_tab(engine: *const FcEngine) -> i32 {
    guard(-1, || engine.as_ref().and_then(|e| e.0.symbol_header()).map_or(-1, |(_, i)| i as i32))
}

/// 字型檢查：這段文字（UTF-16，len 個單位）系統字型畫得出來時回傳非 0。
pub type FcRenderCheck = Option<unsafe extern "C" fn(ctx: *mut std::ffi::c_void, text: *const u16, len: usize) -> i32>;

/// 設定字型檢查；符號表不列出檢查不通過的符號。check 為 NULL 時全部列出。
///
/// # Safety
/// `check` 與 `ctx` 須在引擎釋放或改設之前保持有效；檢查會在處理按鍵的執行緒上呼叫。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_set_render_check(engine: *mut FcEngine, check: FcRenderCheck, ctx: *mut std::ffi::c_void) {
    guard((), || {
        let Some(e) = engine.as_mut() else { return };
        let Some(f) = check else {
            e.0.set_render_check(None);
            return;
        };
        e.0.set_render_check(Some(Box::new(move |s: &str| {
            let u: Vec<u16> = s.encode_utf16().collect();
            // SAFETY: 呼叫端保證 f 與 ctx 有效。
            unsafe { f(ctx, u.as_ptr(), u.len()) != 0 }
        })));
    })
}

/// 方倉助手的符號面板送來的符號（UTF-16，len 個單位）：記成最近使用並送出。成功時回傳 1。
///
/// # Safety
/// `engine` 須為有效指標或 NULL；`text` 須指向至少 `len` 個 u16。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_insert_symbol(engine: *mut FcEngine, text: *const u16, len: usize) -> i32 {
    guard(0, || {
        let Some(e) = engine.as_mut() else { return 0 };
        if text.is_null() || len == 0 {
            return 0;
        }
        // SAFETY: 呼叫端保證 text 指向 len 個 u16。
        let Ok(s) = String::from_utf16(std::slice::from_raw_parts(text, len)) else { return 0 };
        i32::from(e.0.insert_symbol(&s))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fcd::{tests::se, write};

    fn read(f: impl Fn(*mut u16, usize) -> usize) -> String {
        let n = f(std::ptr::null_mut(), 0);
        let mut v = vec![0u16; n];
        assert_eq!(f(v.as_mut_ptr(), v.len()), n);
        String::from_utf16(&v).unwrap()
    }

    fn key(kind: u32, ch: char, modifiers: u32) -> FcKey {
        FcKey { kind, ch: ch as u32, modifiers }
    }

    fn page(e: *const FcEngine) -> FcPageInfo {
        let mut p = FcPageInfo::default();
        unsafe { fc_engine_page_info(e, &mut p) };
        p
    }

    #[test]
    fn full_flow_through_c_abi() {
        let bytes = write(
            &[(TableId::Cangjie3, vec![se("hqi", "我", 9), se("a", "日", 9), se("su", "已", 9), se("su", "己", 5)])],
            &[("我".into(), 9), ("我們".into(), 5)],
        )
        .unwrap();
        unsafe {
            assert_eq!(fc_abi_version(), FC_ABI_VERSION);
            let d = fc_dict_open(bytes.as_ptr(), bytes.len());
            assert!(!d.is_null());
            let e = fc_engine_new(d);
            assert!(!e.is_null());
            // 引擎持有自己的參考，先釋放詞庫也沒關係。
            fc_dict_release(d);
            // 這個測試不管學習（學習另外測）。
            assert_eq!(fc_engine_set_option(e, FC_OPT_LEARNING, 0), 1);
            // 這段測試 M1 的打法：選字即送出、沒有聯想。
            assert_eq!(fc_engine_set_option(e, FC_OPT_PREEDIT, 0), 1);
            assert_eq!(fc_engine_set_option(e, FC_OPT_ASSOCIATION, 0), 1);
            assert_eq!(fc_engine_set_option(e, FC_OPT_WORD_RULE, 9), 0);
            assert_eq!(fc_engine_set_option(e, 99, 1), 0);

            assert_eq!(fc_engine_get_mode(e), FC_MODE_CHINESE);
            for c in ['h', 'q', 'i'] {
                let k = key(FC_KEY_CHAR, c, 0);
                assert_eq!(fc_engine_test_key(e, &k), 1);
                assert_eq!(fc_engine_process_key(e, &k), 1);
            }
            assert_eq!(fc_engine_is_composing(e), 1);
            assert_eq!(read(|b, c| fc_engine_preedit(e, b, c)), "竹手戈");
            assert_eq!(
                page(e),
                FcPageInfo { total: 1, page_start: 0, page_len: 1, highlight: 0, page_size: 9 }
            );
            assert_eq!(read(|b, c| fc_engine_candidate(e, 0, b, c)), "我");
            assert_eq!(read(|b, c| fc_engine_candidate_comment(e, 0, b, c)), "竹手戈");
            assert_eq!(fc_engine_candidate(e, 5, std::ptr::null_mut(), 0), 0);

            assert_eq!(fc_engine_process_key(e, &key(FC_KEY_SPACE, '\0', 0)), 1);
            assert_eq!(read(|b, c| fc_engine_commit(e, b, c)), "我");
            fc_engine_clear_commit(e);
            assert_eq!(fc_engine_commit(e, std::ptr::null_mut(), 0), 0);
            assert_eq!(fc_engine_is_composing(e), 0);
            assert_eq!(page(e).total, 0);

            // 選字、反白。
            fc_engine_process_key(e, &key(FC_KEY_CHAR, 's', 0));
            fc_engine_process_key(e, &key(FC_KEY_CHAR, 'u', 0));
            fc_engine_process_key(e, &key(FC_KEY_DOWN, '\0', 0));
            assert_eq!(page(e).highlight, 1);
            assert_eq!(fc_engine_set_highlight(e, 0), 1);
            assert_eq!(fc_engine_set_highlight(e, 7), 0);
            assert_eq!(fc_engine_select_candidate(e, 1), 1);
            assert_eq!(read(|b, c| fc_engine_commit(e, b, c)), "己");
            fc_engine_clear_commit(e);

            // Ctrl 組合鍵放行。
            assert_eq!(fc_engine_process_key(e, &key(FC_KEY_CHAR, 'c', FC_MOD_CTRL)), 0);
            // Shift+空白切換全形。
            assert_eq!(fc_engine_process_key(e, &key(FC_KEY_SPACE, '\0', FC_MOD_SHIFT)), 1);
            assert_eq!(fc_engine_get_mode(e), FC_MODE_CHINESE | FC_MODE_FULLWIDTH);
            fc_engine_set_mode(e, 0);
            assert_eq!(fc_engine_get_mode(e), 0);
            assert_eq!(fc_engine_test_key(e, &key(FC_KEY_CHAR, 'a', 0)), 0);
            fc_engine_set_mode(e, FC_MODE_CHINESE);

            // 緩衝區太小時只寫 cap 個單位，回傳完整長度。
            fc_engine_process_key(e, &key(FC_KEY_CHAR, 'a', 0));
            fc_engine_process_key(e, &key(FC_KEY_CHAR, 'b', 0));
            let mut one = [0u16; 1];
            assert_eq!(fc_engine_preedit(e, one.as_mut_ptr(), 1), 2);
            assert_eq!(one[0], '日' as u16);
            fc_engine_reset(e);
            assert_eq!(fc_engine_is_composing(e), 0);

            assert_eq!(fc_engine_set_table(e, 2), 0);
            assert_eq!(fc_engine_set_table(e, 1), 1);

            // 組字區與聯想。
            fc_engine_set_option(e, FC_OPT_PREEDIT, 1);
            fc_engine_set_option(e, FC_OPT_ASSOCIATION, 1);
            for k in [key(FC_KEY_CHAR, 'h', 0), key(FC_KEY_CHAR, 'q', 0), key(FC_KEY_CHAR, 'i', 0), key(FC_KEY_SPACE, '\0', 0)] {
                fc_engine_process_key(e, &k);
            }
            assert_eq!(fc_engine_commit(e, std::ptr::null_mut(), 0), 0);
            assert_eq!(fc_engine_is_association(e), 1);
            assert_eq!(read(|b, c| fc_engine_candidate(e, 0, b, c)), "們");
            fc_engine_process_key(e, &key(FC_KEY_CHAR, 'a', 0));
            assert_eq!(fc_engine_is_association(e), 0);
            assert_eq!(read(|b, c| fc_engine_preedit(e, b, c)), "我日");
            assert_eq!(fc_engine_preedit_caret(e), 2);
            let mut attrs = [9u8; 4];
            assert_eq!(fc_engine_preedit_attrs(e, attrs.as_mut_ptr(), attrs.len()), 2);
            assert_eq!(attrs[..2], [1, 0]);
            fc_engine_flush(e);
            assert_eq!(read(|b, c| fc_engine_commit(e, b, c)), "我");
            fc_engine_clear_commit(e);
            assert_eq!(fc_engine_is_composing(e), 0);
            fc_engine_free(e);

            // 不複製的載入。
            let d = fc_dict_open_static(bytes.as_ptr(), bytes.len());
            assert!(!d.is_null());
            let e = fc_engine_new(d);
            fc_engine_process_key(e, &key(FC_KEY_CHAR, 'a', 0));
            assert_eq!(page(e).total, 1);
            fc_engine_free(e);
            fc_dict_release(d);
        }
    }

    #[test]
    fn learning_through_c_abi() {
        let bytes = write(&[(TableId::Cangjie3, vec![se("su", "已", 9), se("su", "己", 5)])], &[]).unwrap();
        unsafe {
            let d = fc_dict_open(bytes.as_ptr(), bytes.len());
            let e = fc_engine_new(d);
            fc_engine_set_option(e, FC_OPT_PREEDIT, 0);
            let pick_second = |e: *mut FcEngine| {
                for k in [key(FC_KEY_CHAR, 's', 0), key(FC_KEY_CHAR, 'u', 0), key(FC_KEY_CHAR, '2', 0)] {
                    fc_engine_process_key(e, &k);
                }
                fc_engine_clear_commit(e);
            };
            pick_second(e);
            let n = fc_engine_take_journal(e, std::ptr::null_mut(), 0);
            assert!(n > 0);
            let mut small = vec![0u8; n - 1];
            assert_eq!(fc_engine_take_journal(e, small.as_mut_ptr(), small.len()), n);
            let mut buf = vec![0u8; n];
            assert_eq!(fc_engine_take_journal(e, buf.as_mut_ptr(), buf.len()), n);
            let line = String::from_utf8(buf).unwrap();
            assert!(line.ends_with("\tp\t3\tsu\t己\n"), "{line}");
            assert_eq!(fc_engine_take_journal(e, std::ptr::null_mut(), 0), 0);
            // 上次選擇：下次 su 的首選是「己」。
            fc_engine_process_key(e, &key(FC_KEY_CHAR, 's', 0));
            fc_engine_process_key(e, &key(FC_KEY_CHAR, 'u', 0));
            let mut one = [0u16; 1];
            fc_engine_candidate(e, 0, one.as_mut_ptr(), 1);
            assert_eq!(one[0], '己' as u16);
            fc_engine_reset(e);
            // 私密欄位不學。
            fc_engine_set_private(e, 1);
            pick_second(e);
            assert_eq!(fc_engine_take_journal(e, std::ptr::null_mut(), 0), 0);
            fc_engine_set_private(e, 0);
            // 手動加詞。
            let w: Vec<u16> = "中己".encode_utf16().collect();
            assert_eq!(fc_engine_add_word(e, w.as_ptr(), w.len()), FC_ADD_WORD_ADDED);
            assert_eq!(fc_engine_add_word(e, w.as_ptr(), w.len()), FC_ADD_WORD_EXISTS);
            assert_eq!(fc_engine_add_word(e, std::ptr::null(), 0), FC_ADD_WORD_INVALID, "組字區是空的");
            assert_eq!(fc_engine_add_word(std::ptr::null_mut(), w.as_ptr(), w.len()), FC_ADD_WORD_INVALID);
            assert_eq!(fc_engine_set_option(e, FC_OPT_TABLES, 3), 1);
            assert_eq!(fc_engine_set_option(e, FC_OPT_TABLES, 5), 0);
            assert_eq!(fc_engine_set_option(e, FC_OPT_QUICK, 1), 1);
            assert_eq!(fc_engine_set_option(e, FC_OPT_QUICK, 0), 1);
            assert_eq!(fc_engine_set_option(e, FC_OPT_IDIOM, 1), 1);
            assert_eq!(fc_engine_get_option(e, FC_OPT_IDIOM), 1);
            assert_eq!(fc_engine_get_option(e, FC_OPT_TABLES), 3);
            assert_eq!(fc_engine_get_option(e, 99), 0);
            assert_eq!(fc_engine_set_option(e, FC_OPT_IDIOM_PREFIX_ONLY, 1), 1);
            assert_eq!(fc_engine_set_option(e, FC_OPT_IDIOM, 0), 1);
            assert_eq!(fc_engine_comma_pending(e), 0);
            assert_eq!(fc_engine_tick(e), 0);
            assert_eq!(fc_engine_take_mode_event(e), 0);
            // 格式轉換模式：進入、打字、選第一個寫法送出並離開。
            assert_eq!(fc_engine_toggle_special(e, FC_SPECIAL_CONVERT), 0, "功能沒開不能進入");
            assert_eq!(fc_engine_set_option(e, FC_OPT_CONVERT, 1), 1);
            assert_eq!(fc_engine_get_option(e, FC_OPT_CONVERT_KINDS), 127);
            assert_eq!(fc_engine_set_option(e, FC_OPT_CONVERT_KINDS, 0xFFFF), 1);
            assert_eq!(fc_engine_get_option(e, FC_OPT_CONVERT_KINDS), 127);
            assert_eq!(fc_engine_get_option(e, FC_OPT_CONVERT_ROC_FIRST), 1);
            fc_engine_set_utc_offset(e, 480);
            assert_eq!(fc_engine_toggle_special(e, FC_SPECIAL_CONVERT), 1);
            assert_eq!(fc_engine_special_mode(e), FC_SPECIAL_CONVERT);
            assert_eq!(fc_engine_take_mode_event(e), 3);
            assert_eq!(read(|b, c| fc_engine_mode_header(e, b, c)), "格式轉換　Esc 離開");
            assert!(read(|b, c| fc_engine_mode_hint(e, b, c)).contains("t＝今天"));
            assert_eq!(fc_engine_is_composing(e), 1);
            for ch in "1234".chars() {
                assert_eq!(fc_engine_process_key(e, &key(FC_KEY_CHAR, ch, 0)), 1);
            }
            assert_eq!(read(|b, c| fc_engine_preedit(e, b, c)), "【數】1234");
            assert_eq!(read(|b, c| fc_engine_candidate(e, 0, b, c)), "1,234");
            assert_eq!(read(|b, c| fc_engine_candidate_comment(e, 0, b, c)), "數字");
            assert_eq!(fc_engine_process_key(e, &key(FC_KEY_SPACE, ' ', 0)), 1);
            assert_eq!(read(|b, c| fc_engine_commit(e, b, c)), "1,234");
            fc_engine_clear_commit(e);
            assert_eq!(fc_engine_special_mode(e), FC_SPECIAL_NONE);
            assert_eq!(fc_engine_take_mode_event(e), 2);
            assert_eq!(fc_engine_toggle_special(e, FC_SPECIAL_IDIOM), 0, "成語快打已關");
            // 換上快照（空的也可以）。
            let snap = write(&[(TableId::LastChoice3, vec![se("su", "已", 0)])], &[]).unwrap();
            let sd = fc_dict_open(snap.as_ptr(), snap.len());
            fc_engine_set_user_dict(e, sd);
            fc_dict_release(sd);
            fc_engine_free(e);
            fc_dict_release(d);
        }
    }

    #[test]
    fn null_and_garbage_are_harmless() {
        unsafe {
            assert!(fc_dict_open(std::ptr::null(), 10).is_null());
            let junk = [0u8; 64];
            assert!(fc_dict_open(junk.as_ptr(), junk.len()).is_null());
            assert!(fc_engine_new(std::ptr::null()).is_null());
            fc_dict_release(std::ptr::null_mut());
            fc_engine_free(std::ptr::null_mut());
            fc_engine_reset(std::ptr::null_mut());
            fc_engine_clear_commit(std::ptr::null_mut());
            fc_engine_set_mode(std::ptr::null_mut(), 3);
            fc_engine_page_info(std::ptr::null(), std::ptr::null_mut());
            assert_eq!(page(std::ptr::null()).total, 0);
            let k = key(FC_KEY_CHAR, 'a', 0);
            assert_eq!(fc_engine_test_key(std::ptr::null(), &k), 0);
            assert_eq!(fc_engine_process_key(std::ptr::null_mut(), &k), 0);
            assert_eq!(fc_engine_preedit(std::ptr::null(), std::ptr::null_mut(), 0), 0);
            assert_eq!(fc_engine_candidate_comment(std::ptr::null(), 0, std::ptr::null_mut(), 0), 0);
            assert_eq!(fc_engine_select_candidate(std::ptr::null_mut(), 0), 0);
            assert_eq!(fc_engine_get_mode(std::ptr::null()), 0);
            assert_eq!(fc_engine_set_table(std::ptr::null_mut(), 1), 0);
            assert!(fc_dict_open_static(std::ptr::null(), 0).is_null());
            assert_eq!(fc_engine_set_option(std::ptr::null_mut(), FC_OPT_PREEDIT, 1), 0);
            fc_engine_flush(std::ptr::null_mut());
            assert_eq!(fc_engine_comma_pending(std::ptr::null()), 0);
            assert_eq!(fc_engine_tick(std::ptr::null_mut()), 0);
            assert_eq!(fc_engine_take_mode_event(std::ptr::null_mut()), 0);
            assert_eq!(fc_engine_special_mode(std::ptr::null()), 0);
            assert_eq!(fc_engine_toggle_special(std::ptr::null_mut(), 1), 0);
            assert_eq!(fc_engine_mode_header(std::ptr::null(), std::ptr::null_mut(), 0), 0);
            assert_eq!(fc_engine_mode_hint(std::ptr::null(), std::ptr::null_mut(), 0), 0);
            fc_engine_set_utc_offset(std::ptr::null_mut(), 480);
            assert_eq!(fc_engine_preedit_caret(std::ptr::null()), 0);
            assert_eq!(fc_engine_preedit_attrs(std::ptr::null(), std::ptr::null_mut(), 0), 0);
            assert_eq!(fc_engine_is_association(std::ptr::null()), 0);
            fc_engine_set_user_dict(std::ptr::null_mut(), std::ptr::null());
            fc_engine_set_private(std::ptr::null_mut(), 1);
            assert_eq!(fc_engine_take_journal(std::ptr::null_mut(), std::ptr::null_mut(), 0), 0);
            // 非可列印 ASCII 的字元當作 Other。
            assert!(matches!(to_key_input(&key(FC_KEY_CHAR, ' ', 0)).key, Key::Other));
            assert!(matches!(to_key_input(&key(FC_KEY_CHAR, '我', 0)).key, Key::Other));
            assert!(matches!(to_key_input(&FcKey { kind: FC_KEY_CHAR, ch: 0xD800, modifiers: 0 }).key, Key::Other));
            assert!(matches!(to_key_input(&key(99, 'a', 0)).key, Key::Other));
        }
    }
}
