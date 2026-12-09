// SPDX-License-Identifier: GPL-3.0-or-later
//! 安裝程式呼叫的設定步驟（以目前使用者身分執行）：
//! - `--setup [--add-tip]`：開機啟動方倉助手、建立使用者資料夾並授權商店程式；
//!   加 `--add-tip` 時把方倉加入目前使用者的輸入法清單。
//! - `--cleanup`：取消開機啟動、從目前使用者的輸入法清單移除方倉（使用者資料保留）。

use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use crate::settings;
use crate::win::w;

/// 語言 0404（中文（台灣））:{CLSID}{設定檔 GUID}，與 tip/src/Globals.h 相同。
const TIP_ID: &str = "0404:{12EAA442-CE24-4757-8E2A-37F5AAAD9481}{9B13E31A-A13E-4D9D-8579-BC5A2F69568F}";
const ILOT_UNINSTALL: u32 = 0x0000_0001;

/// 呼叫 input.dll 的 InstallLayoutOrTip（文件化的「加入／移除鍵盤」API）。
fn install_layout_or_tip(flags: u32) -> bool {
    type Func = unsafe extern "system" fn(*const u16, u32) -> i32;
    let dll = w("input.dll");
    // SAFETY: 以有效字串載入系統 DLL；函式簽章依 Microsoft 文件；用完釋放。
    unsafe {
        let h = LoadLibraryW(dll.as_ptr());
        if h.is_null() {
            return false;
        }
        let ok = match GetProcAddress(h, c"InstallLayoutOrTip".as_ptr().cast()) {
            Some(p) => {
                let f: Func = std::mem::transmute(p);
                let id = w(TIP_ID);
                f(id.as_ptr(), flags) != 0
            }
            None => false,
        };
        FreeLibrary(h);
        ok
    }
}

pub fn setup(add_tip: bool, user_dir: &std::path::Path) -> i32 {
    let mut code = 0;
    if std::fs::create_dir_all(user_dir).is_ok() {
        crate::grant_app_containers(user_dir);
    }
    if !settings::set_autostart(true) {
        eprintln!("無法設定開機啟動");
        code = 1;
    }
    if add_tip && !install_layout_or_tip(0) {
        eprintln!("無法把方倉加入輸入法清單");
        code = 1;
    }
    code
}

pub fn cleanup() -> i32 {
    let mut code = 0;
    if !settings::set_autostart(false) {
        code = 1;
    }
    if !install_layout_or_tip(ILOT_UNINSTALL) {
        code = 1;
    }
    code
}
