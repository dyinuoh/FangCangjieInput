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

use crate::engine::{Engine, Key, KeyInput};
use crate::fcd::{Dict, TableId};

/// 改變任何函式簽名或結構時遞增。
pub const FC_ABI_VERSION: u32 = 1;

pub const FC_KEY_LETTER: u32 = 1;
pub const FC_KEY_SPACE: u32 = 2;
pub const FC_KEY_BACKSPACE: u32 = 3;
pub const FC_KEY_ESCAPE: u32 = 4;
pub const FC_KEY_ENTER: u32 = 5;
pub const FC_KEY_OTHER: u32 = 6;

pub const FC_MOD_SHIFT: u32 = 1;
pub const FC_MOD_CTRL: u32 = 2;
pub const FC_MOD_ALT: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FcKey {
    /// FC_KEY_*。
    pub kind: u32,
    /// kind 為 FC_KEY_LETTER 時的字母（'a'–'z'，大寫會轉小寫）。
    pub letter: u32,
    /// FC_MOD_* 的組合。
    pub modifiers: u32,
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
        FC_KEY_LETTER => match u8::try_from(k.letter) {
            Ok(c) if c.is_ascii_alphabetic() => Key::Letter(c.to_ascii_lowercase()),
            _ => Key::Other,
        },
        FC_KEY_SPACE => Key::Space,
        FC_KEY_BACKSPACE => Key::Backspace,
        FC_KEY_ESCAPE => Key::Escape,
        FC_KEY_ENTER => Key::Enter,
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

/// 組字區文字（字根）。
///
/// # Safety
/// `engine` 須為有效指標或 NULL；`buf` 須可寫 `cap` 個 u16，或為 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_preedit(engine: *const FcEngine, buf: *mut u16, cap: usize) -> usize {
    guard(0, || engine.as_ref().map_or(0, |e| write_utf16(&e.0.preedit(), buf, cap)))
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

/// 目前碼的候選數。
///
/// # Safety
/// `engine` 須為有效指標或 NULL。
#[no_mangle]
pub unsafe extern "C" fn fc_engine_candidate_count(engine: *const FcEngine) -> usize {
    guard(0, || engine.as_ref().map_or(0, |e| e.0.candidates().len()))
}

/// 第 index 個候選（從 0 起算）；超出範圍回傳 0。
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
            .and_then(|e| e.0.candidates().get(index).map(|s| write_utf16(s, buf, cap)))
            .unwrap_or(0)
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

    fn key(kind: u32, letter: char, modifiers: u32) -> FcKey {
        FcKey { kind, letter: letter as u32, modifiers }
    }

    #[test]
    fn full_flow_through_c_abi() {
        let bytes = write(&[(TableId::Cangjie3, vec![se("hqi", "我", 9), se("a", "日", 9)])]).unwrap();
        unsafe {
            assert_eq!(fc_abi_version(), FC_ABI_VERSION);
            let d = fc_dict_open(bytes.as_ptr(), bytes.len());
            assert!(!d.is_null());
            let e = fc_engine_new(d);
            assert!(!e.is_null());
            // 引擎持有自己的參考，先釋放詞庫也沒關係。
            fc_dict_release(d);

            for c in ['H', 'q', 'i'] {
                let k = key(FC_KEY_LETTER, c, 0);
                assert_eq!(fc_engine_test_key(e, &k), 1);
                assert_eq!(fc_engine_process_key(e, &k), 1);
            }
            assert_eq!(fc_engine_is_composing(e), 1);
            assert_eq!(read(|b, c| fc_engine_preedit(e, b, c)), "竹手戈");
            assert_eq!(fc_engine_candidate_count(e), 1);
            assert_eq!(read(|b, c| fc_engine_candidate(e, 0, b, c)), "我");
            assert_eq!(fc_engine_candidate(e, 5, std::ptr::null_mut(), 0), 0);

            assert_eq!(fc_engine_process_key(e, &key(FC_KEY_SPACE, '\0', 0)), 1);
            assert_eq!(read(|b, c| fc_engine_commit(e, b, c)), "我");
            fc_engine_clear_commit(e);
            assert_eq!(fc_engine_commit(e, std::ptr::null_mut(), 0), 0);
            assert_eq!(fc_engine_is_composing(e), 0);

            // Ctrl 組合鍵放行。
            assert_eq!(fc_engine_process_key(e, &key(FC_KEY_LETTER, 'c', FC_MOD_CTRL)), 0);

            // 緩衝區太小時只寫 cap 個單位，回傳完整長度。
            fc_engine_process_key(e, &key(FC_KEY_LETTER, 'a', 0));
            fc_engine_process_key(e, &key(FC_KEY_LETTER, 'b', 0));
            let mut one = [0u16; 1];
            assert_eq!(fc_engine_preedit(e, one.as_mut_ptr(), 1), 2);
            assert_eq!(one[0], '日' as u16);
            fc_engine_reset(e);
            assert_eq!(fc_engine_is_composing(e), 0);

            assert_eq!(fc_engine_set_table(e, 2), 0);
            assert_eq!(fc_engine_set_table(e, 1), 1);
            fc_engine_free(e);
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
            let k = key(FC_KEY_LETTER, 'a', 0);
            assert_eq!(fc_engine_test_key(std::ptr::null(), &k), 0);
            assert_eq!(fc_engine_process_key(std::ptr::null_mut(), &k), 0);
            assert_eq!(fc_engine_preedit(std::ptr::null(), std::ptr::null_mut(), 0), 0);
            assert_eq!(fc_engine_candidate_count(std::ptr::null()), 0);
            assert_eq!(fc_engine_set_table(std::ptr::null_mut(), 1), 0);
            // 非字母的 letter 值當作 Other。
            assert!(matches!(to_key_input(&key(FC_KEY_LETTER, '1', 0)).key, Key::Other));
            assert!(matches!(to_key_input(&FcKey { kind: FC_KEY_LETTER, letter: 0x1_0000, modifiers: 0 }).key, Key::Other));
        }
    }
}
