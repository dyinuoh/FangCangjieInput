// SPDX-License-Identifier: GPL-3.0-or-later
//! 使用者選項：HKCU\Software\FangCang 下的 DWORD 值，文字服務在取得焦點時重新讀取。
//! 開機啟動：HKCU\Software\Microsoft\Windows\CurrentVersion\Run 的 FangCang 值。

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ,
};

use crate::win::w;

const KEY: &str = "Software\\FangCang";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "FangCang";

/// 選項與預設值（與引擎的預設相同）。
pub const PREEDIT: (&str, u32) = ("Preedit", 1);
pub const ASSOCIATION: (&str, u32) = ("Association", 1);
pub const CHAR_FIRST: (&str, u32) = ("CharFirst", 1);
pub const LEARNING: (&str, u32) = ("Learning", 1);
/// 1 = 首尾四碼、2 = RIME 五碼構詞。
pub const WORD_RULE: (&str, u32) = ("WordRule", 1);
/// 碼表：1 = 三代、2 = 五代、3 = 三代主五代輔、4 = 五代主三代輔。
pub const TABLES: (&str, u32) = ("Tables", 1);
/// 1 = 簡易（速成）。
pub const QUICK: (&str, u32) = ("Quick", 0);

pub fn get(opt: (&str, u32)) -> u32 {
    let mut v: u32 = 0;
    let mut size = 4u32;
    let (key, name) = (w(KEY), w(opt.0));
    // SAFETY: 參數都是有效的以 0 結尾字串與緩衝區。
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut v as *mut u32).cast(),
            &mut size,
        )
    };
    if r == ERROR_SUCCESS {
        v
    } else {
        opt.1
    }
}

pub fn set(opt: (&str, u32), value: u32) -> bool {
    let (key, name) = (w(KEY), w(opt.0));
    // SAFETY: 同上。
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_DWORD, (&value as *const u32).cast(), 4)
            == ERROR_SUCCESS
    }
}

/// 是否設定了開機啟動。
pub fn autostart() -> bool {
    let (key, name) = (w(RUN_KEY), w(RUN_VALUE));
    let mut size = 0u32;
    // SAFETY: 只查詢大小。
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        ) == ERROR_SUCCESS
    }
}

/// 開機時以 `--background`（只放在通知區域）啟動。
pub fn set_autostart(on: bool) -> bool {
    let (key, name) = (w(RUN_KEY), w(RUN_VALUE));
    if !on {
        // SAFETY: 有效字串。
        let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        return r == ERROR_SUCCESS || !autostart();
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let cmd = w(&format!("\"{}\" --background", exe.display()));
    // SAFETY: 有效字串；長度以位元組計，含結尾 0。
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            cmd.as_ptr().cast(),
            (cmd.len() * 2) as u32,
        ) == ERROR_SUCCESS
    }
}
