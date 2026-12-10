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
/// 成語快打功能（開著時，打字中連按兩下逗號鍵進出成語快打模式）。
pub const IDIOM: (&str, u32) = ("Idiom", 0);
/// 成語快打只用一個字比對時只找成語開頭（預設比對任何位置）。
pub const IDIOM_PREFIX_ONLY: (&str, u32) = ("IdiomPrefixOnly", 0);
/// 打繁出簡（輸入法工作列「中／英」右鍵選單也會切換這個值）。
pub const SIMPLIFIED: (&str, u32) = ("Simplified", 0);
/// 格式轉換功能（開著時，打字中連按兩下句點鍵進出格式轉換模式）。
pub const CONVERT: (&str, u32) = ("Convert", 0);
/// 格式轉換列出的類別（位元：1 數字、2 日期、4 時間、8 計算、16 電話、32 進位制、64 單位換算）。
pub const CONVERT_KINDS: (&str, u32) = ("ConvertKinds", 127);
/// 格式轉換的日期民國年排在西元前面。
pub const CONVERT_ROC_FIRST: (&str, u32) = ("ConvertRocFirst", 1);
/// 打繁出簡時台灣用詞也換成大陸用詞。
pub const SIMPLIFIED_TW_PHRASES: (&str, u32) = ("SimplifiedTwPhrases", 1);
/// 打繁出簡時候選提示標出繁體原字。
pub const SIMPLIFIED_SHOW_TRAD: (&str, u32) = ("SimplifiedShowTrad", 1);
/// 中英切換鍵：0 = 單按 Shift；1 = 單按 Caps Lock（Shift＋Caps Lock 為大寫鎖定）。
pub const TOGGLE_KEY: (&str, u32) = ("ToggleKey", 0);
/// 中文模式 Ctrl＋符號鍵送出中文標點或全形符號（Ctrl+, →，、Ctrl+Shift+8 →＊）。
pub const CTRL_PUNCT: (&str, u32) = ("CtrlPunct", 1);

// ---- 發音（文字服務讀前幾個決定何時送出；方倉助手讀其餘的決定怎麼唸）----
/// 發音總開關（快捷鍵也會切換這個值）。
pub const SPEECH: (&str, u32) = ("Speech", 0);
pub const SPEAK_ON_COMMIT: (&str, u32) = ("SpeakOnCommit", 1);
pub const SPEAK_ON_SELECT: (&str, u32) = ("SpeakOnSelect", 0);
pub const SPEAK_ON_BROWSE: (&str, u32) = ("SpeakOnBrowse", 0);
pub const SPEAK_MODE: (&str, u32) = ("SpeakMode", 1);
pub const SPEAK_RADICALS: (&str, u32) = ("SpeakRadicals", 0);
pub const SPEAK_ZHUYIN: (&str, u32) = ("SpeakZhuyin", 0);
/// 螢幕閱讀器（朗讀程式、NVDA）執行時暫停方倉的發音。
pub const SPEECH_PAUSE_WITH_READER: (&str, u32) = ("SpeechPauseWithReader", 1);
/// 0 = 不使用；1 = Ctrl+Alt+'；2 = Ctrl+Alt+;；3 = Ctrl+Alt+/；4 = Ctrl+Shift+F12。
pub const SPEECH_HOTKEY: (&str, u32) = ("SpeechHotkey", 1);
/// 語速（%），50–300。
pub const SPEECH_RATE: (&str, u32) = ("SpeechRate", 100);
/// 音量，0–100。
pub const SPEECH_VOLUME: (&str, u32) = ("SpeechVolume", 80);
/// 語音 ID（REG_SZ）；空白 = 第一個中文（台灣）語音。
pub const SPEECH_VOICE: &str = "SpeechVoice";

/// 讓商店程式（AppContainer）裡的輸入法也讀得到選項：授權 ALL APPLICATION PACKAGES（S-1-15-2-1）
/// 讀取 HKCU\Software\FangCang（子機碼繼承）。沒有這一步，商店程式裡的方倉只會用預設選項。
/// 只給讀取：商店程式不能改方倉的設定。
pub fn grant_app_containers_read() -> bool {
    use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSidToSidW, GetSecurityInfo, SetEntriesInAclW, SetSecurityInfo, EXPLICIT_ACCESS_W, GRANT_ACCESS,
        SE_REGISTRY_KEY, TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, HKEY, KEY_READ, REG_OPTION_NON_VOLATILE,
    };
    let key = w(KEY);
    let sid_str = w("S-1-15-2-1");
    // SAFETY: 標準的「讀 DACL、加一筆、寫回」；所有配置的記憶體都以 LocalFree 釋放。
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | 0x0002_0000 | 0x0004_0000, // READ_CONTROL | WRITE_DAC
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let mut sid: PSID = std::ptr::null_mut();
        let mut old: *mut ACL = std::ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let mut new: *mut ACL = std::ptr::null_mut();
        let mut ok = ConvertStringSidToSidW(sid_str.as_ptr(), &mut sid) != 0
            && GetSecurityInfo(
                hkey as _,
                SE_REGISTRY_KEY,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut old,
                std::ptr::null_mut(),
                &mut sd,
            ) == ERROR_SUCCESS;
        if ok {
            let ea = EXPLICIT_ACCESS_W {
                grfAccessPermissions: KEY_READ,
                grfAccessMode: GRANT_ACCESS,
                grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                Trustee: TRUSTEE_W {
                    TrusteeForm: TRUSTEE_IS_SID,
                    TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                    ptstrName: sid as *mut u16,
                    ..std::mem::zeroed()
                },
            };
            ok = SetEntriesInAclW(1, &ea, old, &mut new) == ERROR_SUCCESS
                && SetSecurityInfo(
                    hkey as _,
                    SE_REGISTRY_KEY,
                    DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    new,
                    std::ptr::null(),
                ) == ERROR_SUCCESS;
        }
        for p in [new as *mut core::ffi::c_void, sd, sid] {
            if !p.is_null() {
                LocalFree(p);
            }
        }
        RegCloseKey(hkey);
        ok
    }
}

pub fn get_string(name: &str) -> String {
    let (key, name) = (w(KEY), w(name));
    let mut buf = vec![0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: 緩衝區大小以位元組傳入。
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if r != ERROR_SUCCESS {
        return String::new();
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

pub fn set_string(name: &str, value: &str) -> bool {
    let (key, name, v) = (w(KEY), w(name), w(value));
    // SAFETY: 有效字串；長度以位元組計，含結尾 0。
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32)
            == ERROR_SUCCESS
    }
}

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
