// SPDX-License-Identifier: GPL-3.0-or-later
//! 方倉助手的視窗與通知區域圖示（純 Win32，不依賴其他執行環境）。

use std::cell::RefCell;
use std::sync::Arc;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use fangcang_core::learn::{MAX_SKIN_TONE, PREF_SKIN_TONE};
use fangcang_core::Dict;
use fangcang_helper::merge::{self, Paths};
use fangcang_helper::store::{Store, WordRow};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, GetSysColorBrush, SetBkMode, CLEARTYPE_QUALITY, COLOR_WINDOW, DEFAULT_CHARSET, FW_NORMAL,
    FW_SEMIBOLD, HBRUSH, HDC, HFONT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, BST_CHECKED, BST_UNCHECKED, ICC_LISTVIEW_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, LVCF_TEXT, LVCF_WIDTH,
    LVCOLUMNW, LVIF_TEXT, LVITEMW, LVM_DELETEALLITEMS, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW,
    LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMTEXTW, LVNI_SELECTED, LVN_ITEMCHANGED,
    LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT, LVS_REPORT, LVS_SHOWSELALWAYS, LVS_SINGLESEL, NMHDR,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::{
    ExtractIconExW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::win::{format_clock, format_date, from_wide, w};
use crate::{grant_app_containers, panel_ui, settings, speech, speech_ui, system_dict_path, user_dir, Args};

const CLASS: &str = "FangCangHelperWnd";
const WM_TRAY: u32 = WM_APP + 1;
/// 另一個實例（或輸入法的右鍵選單）要求顯示視窗；wParam 為 1 時開發音設定。
const WM_SHOW_MAIN: u32 = WM_APP + 2;
const WM_PANEL: u32 = WM_APP + 3;
const MERGE_TIMER: usize = 1;
const MERGE_INTERVAL_MS: u32 = 3 * 60 * 1000;

// 控制項代號。
const ID_PREEDIT: i32 = 101;
const ID_ASSOC: i32 = 102;
const ID_CHARFIRST: i32 = 103;
const ID_LEARNING: i32 = 104;
const ID_AUTOSTART: i32 = 105;
const ID_RULE: i32 = 106;
const ID_RULE_LABEL: i32 = 107;
const ID_OPTIONS_GROUP: i32 = 108;
const ID_TABLES_LABEL: i32 = 109;
const ID_TABLES: i32 = 110;
const ID_QUICK_LABEL: i32 = 111;
const ID_QUICK: i32 = 112;
const ID_SPEECH: i32 = 113;
const ID_TONE_LABEL: i32 = 114;
const ID_TONE: i32 = 115;
const ID_CLEAR_SYMBOLS: i32 = 116;
const ID_IDIOM: i32 = 117;
const ID_IDIOM_PREFIX: i32 = 118;
const ID_SIMPLIFIED: i32 = 119;
const ID_SIMPLIFIED_TW: i32 = 120;
const ID_SIMPLIFIED_TRAD: i32 = 121;
const ID_TOGGLE_LABEL: i32 = 122;
const ID_TOGGLE: i32 = 123;
const ID_CTRL_PUNCT: i32 = 124;
const ID_CONVERT: i32 = 125;
const ID_CONVERT_ROC: i32 = 126;
/// 格式轉換的類別勾選框：ID_CONVERT_KIND + i 對應 CONVERT_KIND_NAMES[i]（位元 1 << i）。
const ID_CONVERT_KIND: i32 = 130;
const CONVERT_KIND_NAMES: [&str; 7] = ["數字", "日期", "時間", "計算", "電話", "進位制", "單位"];
const ID_WORDS_GROUP: i32 = 200;
const ID_WORD_LABEL: i32 = 201;
const ID_WORD: i32 = 202;
const ID_FREQ_LABEL: i32 = 203;
const ID_FREQ: i32 = 204;
const ID_ADD: i32 = 205;
const ID_LIST: i32 = 206;
const ID_DELETE: i32 = 207;
const ID_IMPORT: i32 = 208;
const ID_EXPORT: i32 = 209;
const ID_CLEAR: i32 = 210;
const ID_MERGE: i32 = 211;
const ID_STATUS: i32 = 212;
const ID_HINT: i32 = 213;
// 通知區域選單。
const MENU_OPEN: usize = 1;
const MENU_MERGE: usize = 2;
const MENU_EXIT: usize = 3;
const MENU_SPEECH: usize = 4;
const MENU_SPEECH_SETTINGS: usize = 5;

struct App {
    hwnd: HWND,
    paths: Paths,
    system: Option<Arc<Dict>>,
    store: Option<Store>,
    /// 載入失敗的原因（顯示在狀態列）。
    error: Option<String>,
    words: Vec<WordRow>,
    font: HFONT,
    bold: HFONT,
    icon: HICON,
    tray_added: bool,
    last_merge: Option<(u64, usize)>,
    taskbar_created: u32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// 在短暫借用 App 的情況下做事。裡面不可以開對話框（會重入視窗程序）。
fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn hinstance() -> HINSTANCE {
    // SAFETY: 取本程式的模組代碼。
    unsafe { GetModuleHandleW(null()) }
}

fn item(hwnd: HWND, id: i32) -> HWND {
    // SAFETY: hwnd 是有效視窗或 NULL。
    unsafe { GetDlgItem(hwnd, id) }
}

fn send(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: 參數由呼叫端依訊息規格提供。
    unsafe { SendMessageW(h, msg, wp, lp) }
}

fn get_text(h: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: 緩衝區大小正確。
    unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) };
    from_wide(&buf)
}

fn set_text(h: HWND, s: &str) {
    let t = w(s);
    // SAFETY: 有效字串。
    unsafe { SetWindowTextW(h, t.as_ptr()) };
}

fn message_box(hwnd: HWND, text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let (t, c) = (w(text), w("方倉助手"));
    // SAFETY: 有效字串。
    unsafe { MessageBoxW(hwnd, t.as_ptr(), c.as_ptr(), flags) }
}

fn now() -> u64 {
    merge::now_secs()
}

impl App {
    fn load(args: &Args, hwnd: HWND) -> App {
        let paths = Paths::new(user_dir(args));
        let mut error = None;
        if let Err(e) = merge::ensure_dirs(&paths) {
            error = Some(e);
        }
        grant_app_containers(&paths.dir);
        let system = match merge::load_system(&system_dict_path(args)) {
            Ok(d) => Some(Arc::new(d)),
            Err(e) => {
                error.get_or_insert(e);
                None
            }
        };
        let store = match Store::open(&paths.db()) {
            Ok(s) => Some(s),
            Err(e) => {
                error.get_or_insert(e);
                None
            }
        };
        App {
            hwnd,
            paths,
            system,
            store,
            error,
            words: Vec::new(),
            font: null_mut(),
            bold: null_mut(),
            icon: load_icon(),
            tray_added: false,
            last_merge: None,
            // SAFETY: 有效字串。
            taskbar_created: unsafe { RegisterWindowMessageW(w("TaskbarCreated").as_ptr()) },
        }
    }

    /// 合併學習記錄；回傳是否有新東西。
    fn merge(&mut self, force: bool) -> Result<bool, String> {
        let (Some(store), Some(system)) = (self.store.as_mut(), self.system.as_ref()) else {
            return Err(self.error.clone().unwrap_or_default());
        };
        let r = merge::merge(&self.paths, store, system, force)?;
        self.last_merge = Some((now(), r.events));
        Ok(r.events > 0)
    }

    /// 改了 user.db 之後立即產生新快照。
    fn publish(&mut self) -> Result<(), String> {
        let (Some(store), Some(system)) = (self.store.as_ref(), self.system.as_ref()) else {
            return Err(self.error.clone().unwrap_or_default());
        };
        merge::write_snapshot(&self.paths, store, system, now())
    }

    fn refresh_words(&mut self) {
        self.words = self.store.as_ref().and_then(|s| s.words().ok()).unwrap_or_default();
        let list = item(self.hwnd, ID_LIST);
        send(list, LVM_DELETEALLITEMS, 0, 0);
        for (i, row) in self.words.iter().enumerate() {
            let source = match row.source.as_str() {
                "auto" => "自動學習",
                "manual" => "手動加入",
                "import" => "匯入",
                other => other,
            };
            let cols = [row.text.clone(), row.freq.to_string(), source.to_string(), format_date(row.created)];
            for (c, text) in cols.iter().enumerate() {
                let mut t = w(text);
                let mut it = LVITEMW {
                    mask: LVIF_TEXT,
                    iItem: i as i32,
                    iSubItem: c as i32,
                    pszText: t.as_mut_ptr(),
                    ..Default::default()
                };
                if c == 0 {
                    send(list, LVM_INSERTITEMW, 0, &mut it as *mut _ as LPARAM);
                } else {
                    send(list, LVM_SETITEMTEXTW, i, &mut it as *mut _ as LPARAM);
                }
            }
        }
        self.refresh_status();
    }

    fn refresh_status(&self) {
        let text = if let Some(e) = &self.error {
            format!("無法使用學習資料：{e}")
        } else {
            let (words, usage, follow) = self.store.as_ref().and_then(|s| s.counts().ok()).unwrap_or_default();
            let mut s = format!("使用者詞 {words} 個、選字紀錄 {usage} 筆、接續紀錄 {follow} 筆。");
            if let Some((at, n)) = self.last_merge {
                s.push_str(&format!("上次合併 {}（{n} 筆新記錄）。", format_clock(at)));
            }
            s
        };
        set_text(item(self.hwnd, ID_STATUS), &text);
    }

    fn selected(&self) -> Option<&WordRow> {
        let i = send(item(self.hwnd, ID_LIST), LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as LPARAM);
        usize::try_from(i).ok().and_then(|i| self.words.get(i))
    }

    fn load_options(&self) {
        let check = |id, on: bool| {
            send(item(self.hwnd, id), BM_SETCHECK, if on { BST_CHECKED as usize } else { BST_UNCHECKED as usize }, 0);
        };
        check(ID_PREEDIT, settings::get(settings::PREEDIT) != 0);
        check(ID_ASSOC, settings::get(settings::ASSOCIATION) != 0);
        check(ID_IDIOM, settings::get(settings::IDIOM) != 0);
        check(ID_IDIOM_PREFIX, settings::get(settings::IDIOM_PREFIX_ONLY) != 0);
        check(ID_SIMPLIFIED, settings::get(settings::SIMPLIFIED) != 0);
        check(ID_CONVERT, settings::get(settings::CONVERT) != 0);
        check(ID_CONVERT_ROC, settings::get(settings::CONVERT_ROC_FIRST) != 0);
        let kinds = settings::get(settings::CONVERT_KINDS);
        for i in 0..CONVERT_KIND_NAMES.len() {
            check(ID_CONVERT_KIND + i as i32, kinds & (1 << i) != 0);
        }
        check(ID_SIMPLIFIED_TW, settings::get(settings::SIMPLIFIED_TW_PHRASES) != 0);
        check(ID_SIMPLIFIED_TRAD, settings::get(settings::SIMPLIFIED_SHOW_TRAD) != 0);
        check(ID_CHARFIRST, settings::get(settings::CHAR_FIRST) != 0);
        check(ID_LEARNING, settings::get(settings::LEARNING) != 0);
        check(ID_CTRL_PUNCT, settings::get(settings::CTRL_PUNCT) != 0);
        check(ID_AUTOSTART, settings::autostart());
        let rule = if settings::get(settings::WORD_RULE) == 2 { 1 } else { 0 };
        send(item(self.hwnd, ID_RULE), CB_SETCURSEL, rule, 0);
        let tables = settings::get(settings::TABLES).clamp(1, 4) as usize - 1;
        send(item(self.hwnd, ID_TABLES), CB_SETCURSEL, tables, 0);
        let quick = usize::from(settings::get(settings::QUICK) != 0);
        send(item(self.hwnd, ID_QUICK), CB_SETCURSEL, quick, 0);
        let toggle = usize::from(settings::get(settings::TOGGLE_KEY) == 1);
        send(item(self.hwnd, ID_TOGGLE), CB_SETCURSEL, toggle, 0);
        let tone = self
            .store
            .as_ref()
            .and_then(|s| s.symbol_pref(PREF_SKIN_TONE).ok().flatten())
            .unwrap_or(0)
            .min(MAX_SKIN_TONE as u32) as usize;
        send(item(self.hwnd, ID_TONE), CB_SETCURSEL, tone, 0);
        // 詞庫沒有五代碼表時只能用三代。
        let has5 = self.system.as_ref().is_some_and(|d| d.has_table(fangcang_core::TableId::Cangjie5));
        // SAFETY: 子視窗有效。
        unsafe { EnableWindow(item(self.hwnd, ID_TABLES), has5 as i32) };
    }

    fn add_tray(&mut self) {
        let mut nid = tray_data(self.hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = self.icon;
        let tip = w("方倉助手");
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        // SAFETY: nid 已填好。
        self.tray_added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } != 0;
    }

    fn remove_tray(&mut self) {
        if self.tray_added {
            let nid = tray_data(self.hwnd);
            // SAFETY: 同一個圖示代號。
            unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            self.tray_added = false;
        }
    }
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

/// 通知區域與視窗用的圖示：取輸入法 DLL 裡的圖示，取不到就用系統預設。
fn load_icon() -> HICON {
    let dll = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("FangCang.dll")));
    if let Some(dll) = dll.filter(|p| p.exists()) {
        let path = w(&dll.display().to_string());
        let mut small: HICON = null_mut();
        // SAFETY: 取第一個圖示的小尺寸版本。
        if unsafe { ExtractIconExW(path.as_ptr(), 0, null_mut(), &mut small, 1) } > 0 && !small.is_null() {
            return small;
        }
    }
    // SAFETY: 系統圖示。
    unsafe { LoadIconW(null_mut(), IDI_APPLICATION) }
}

// ---- 版面 ----

struct Layout {
    dpi: i32,
}

impl Layout {
    fn px(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }
}

fn create_child(parent: HWND, class: &str, text: &str, style: u32, ex: u32, id: i32) -> HWND {
    let (c, t) = (w(class), w(text));
    // SAFETY: 參數有效；位置在 layout() 裡設定。
    unsafe {
        CreateWindowExW(
            ex,
            c.as_ptr(),
            t.as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            0,
            0,
            parent,
            id as isize as HMENU,
            hinstance(),
            null(),
        )
    }
}

fn create_controls(hwnd: HWND) {
    let group = BS_GROUPBOX as u32;
    let check = (BS_AUTOCHECKBOX as u32) | WS_TABSTOP;
    let button = (BS_PUSHBUTTON as u32) | WS_TABSTOP;
    create_child(hwnd, "BUTTON", "輸入選項", group, 0, ID_OPTIONS_GROUP);
    create_child(hwnd, "BUTTON", "組字區（選好的字先留在組字區，按 Enter 才送出）", check, 0, ID_PREEDIT);
    create_child(hwnd, "BUTTON", "選字後顯示聯想詞（Shift＋數字選取）", check, 0, ID_ASSOC);
    create_child(hwnd, "BUTTON", "成語快打：打字時連按兩下逗號鍵進入（或離開），打一兩個字找成語", check, 0, ID_IDIOM);
    create_child(hwnd, "BUTTON", "成語快打只打一個字時，只找以這個字開頭的成語", check, 0, ID_IDIOM_PREFIX);
    create_child(hwnd, "BUTTON", "格式轉換：打字時連按兩下句點鍵進入（或離開），打數字、日期、時間或算式列出各種格式", check, 0, ID_CONVERT);
    for (i, name) in CONVERT_KIND_NAMES.iter().enumerate() {
        create_child(hwnd, "BUTTON", name, check, 0, ID_CONVERT_KIND + i as i32);
    }
    create_child(hwnd, "BUTTON", "日期的民國年排在西元前面", check, 0, ID_CONVERT_ROC);
    create_child(hwnd, "BUTTON", "打繁出簡：用倉頡打繁體，送出簡體字（也可以從工作列「中／英」的右鍵選單開關）", check, 0, ID_SIMPLIFIED);
    create_child(hwnd, "BUTTON", "台灣用詞改為大陸用詞（軟體→软件、滑鼠→鼠标；可能改到一般用詞，例如程序→进程）", check, 0, ID_SIMPLIFIED_TW);
    create_child(hwnd, "BUTTON", "候選字旁標出繁體原字", check, 0, ID_SIMPLIFIED_TRAD);
    create_child(hwnd, "BUTTON", "單字全碼優先（完整單字碼的字排在詞前面）", check, 0, ID_CHARFIRST);
    create_child(hwnd, "BUTTON", "從我的選字學習（選字偏好、自動造詞、接續）", check, 0, ID_LEARNING);
    create_child(hwnd, "BUTTON", "Ctrl＋符號鍵打中文標點或全形符號（Ctrl+, →，  Ctrl+' →、  Ctrl+Shift+8 →＊，半形時也能用）", check, 0, ID_CTRL_PUNCT);
    create_child(hwnd, "BUTTON", "登入 Windows 時啟動方倉助手", check, 0, ID_AUTOSTART);
    let dropdown = (CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL;
    create_child(hwnd, "STATIC", "輸入方式：", 0, 0, ID_QUICK_LABEL);
    let combo = create_child(hwnd, "COMBOBOX", "", dropdown, 0, ID_QUICK);
    for s in ["倉頡（完整字碼）", "簡易／速成（首碼加尾碼，例如 我 = hi）"] {
        let t = w(s);
        send(combo, CB_ADDSTRING, 0, t.as_ptr() as LPARAM);
    }
    create_child(hwnd, "STATIC", "碼表：", 0, 0, ID_TABLES_LABEL);
    let combo = create_child(hwnd, "COMBOBOX", "", dropdown, 0, ID_TABLES);
    for s in ["倉頡三代", "倉頡五代", "三代為主、五代為輔", "五代為主、三代為輔"] {
        let t = w(s);
        send(combo, CB_ADDSTRING, 0, t.as_ptr() as LPARAM);
    }
    create_child(hwnd, "STATIC", "中英切換鍵：", 0, 0, ID_TOGGLE_LABEL);
    let combo = create_child(hwnd, "COMBOBOX", "", dropdown, 0, ID_TOGGLE);
    for s in ["單按 Shift", "單按 Caps Lock（Shift＋Caps Lock 為大寫鎖定）"] {
        let t = w(s);
        send(combo, CB_ADDSTRING, 0, t.as_ptr() as LPARAM);
    }
    create_child(hwnd, "STATIC", "簡碼打詞的構詞規則：", 0, 0, ID_RULE_LABEL);
    let combo = create_child(hwnd, "COMBOBOX", "", (CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL, 0, ID_RULE);
    for s in ["首尾四碼（例如 中文 = llyk）", "RIME 五碼構詞（例如 電腦 = mubvw）"] {
        let t = w(s);
        send(combo, CB_ADDSTRING, 0, t.as_ptr() as LPARAM);
    }
    create_child(hwnd, "STATIC", "符號表的預設膚色：", 0, 0, ID_TONE_LABEL);
    let combo = create_child(hwnd, "COMBOBOX", "", dropdown, 0, ID_TONE);
    for s in ["黃色（不指定膚色）", "淺膚色", "中淺膚色", "中等膚色", "中深膚色", "深膚色"] {
        let t = w(s);
        send(combo, CB_ADDSTRING, 0, t.as_ptr() as LPARAM);
    }
    create_child(hwnd, "BUTTON", "清除最近使用的符號", button, 0, ID_CLEAR_SYMBOLS);
    create_child(
        hwnd,
        "STATIC",
        "選項會在切換到其他程式、再切回來時生效。選取文字後按 Ctrl+Alt+= 可以加詞。",
        0,
        0,
        ID_HINT,
    );
    create_child(hwnd, "BUTTON", "發音設定…", button, 0, ID_SPEECH);

    create_child(hwnd, "BUTTON", "使用者詞", group, 0, ID_WORDS_GROUP);
    create_child(hwnd, "STATIC", "詞：", 0, 0, ID_WORD_LABEL);
    create_child(hwnd, "EDIT", "", (ES_AUTOHSCROLL as u32) | WS_TABSTOP, WS_EX_CLIENTEDGE, ID_WORD);
    create_child(hwnd, "STATIC", "權重：", 0, 0, ID_FREQ_LABEL);
    create_child(hwnd, "EDIT", "1000", (ES_AUTOHSCROLL as u32) | (ES_NUMBER as u32) | WS_TABSTOP, WS_EX_CLIENTEDGE, ID_FREQ);
    create_child(hwnd, "BUTTON", "加入／更新", button, 0, ID_ADD);
    let list = create_child(
        hwnd,
        "SysListView32",
        "",
        LVS_REPORT | LVS_SHOWSELALWAYS | LVS_SINGLESEL | WS_TABSTOP,
        WS_EX_CLIENTEDGE,
        ID_LIST,
    );
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as LPARAM);
    for (i, name) in ["詞", "權重", "來源", "加入日期"].iter().enumerate() {
        let mut t = w(name);
        let col = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: 100, pszText: t.as_mut_ptr(), ..Default::default() };
        send(list, LVM_INSERTCOLUMNW, i, &col as *const _ as LPARAM);
    }
    create_child(hwnd, "BUTTON", "刪除", button, 0, ID_DELETE);
    create_child(hwnd, "BUTTON", "匯入…", button, 0, ID_IMPORT);
    create_child(hwnd, "BUTTON", "匯出…", button, 0, ID_EXPORT);
    create_child(hwnd, "BUTTON", "清除全部學習資料…", button, 0, ID_CLEAR);
    create_child(hwnd, "STATIC", "", 0, 0, ID_STATUS);
    create_child(hwnd, "BUTTON", "立即合併", button, 0, ID_MERGE);
}

pub(crate) fn make_font(dpi: i32, weight: i32) -> HFONT {
    let face = w("Microsoft JhengHei UI");
    // SAFETY: 有效字型名稱。
    unsafe {
        CreateFontW(
            -(10 * dpi / 72),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            face.as_ptr(),
        )
    }
}

/// 依 DPI 重建字型並排版。
fn layout(hwnd: HWND) {
    // SAFETY: hwnd 有效。
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let l = Layout { dpi };
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: 同上。
    unsafe { GetClientRect(hwnd, &mut rc) };
    let (cw, ch) = (rc.right, rc.bottom);

    with_app(|a| {
        let (font, bold) = (make_font(dpi, FW_NORMAL as i32), make_font(dpi, FW_SEMIBOLD as i32));
        for old in [a.font, a.bold] {
            if !old.is_null() {
                // SAFETY: 之前建立的字型。
                unsafe { DeleteObject(old) };
            }
        }
        a.font = font;
        a.bold = bold;
    });
    let (font, bold) = with_app(|a| (a.font, a.bold)).unwrap_or((null_mut(), null_mut()));

    let m = l.px(12);
    let row = l.px(26);
    let gap = l.px(6);
    let place = |id: i32, x: i32, y: i32, width: i32, height: i32| {
        let h = item(hwnd, id);
        let f = if id == ID_OPTIONS_GROUP || id == ID_WORDS_GROUP { bold } else { font };
        send(h, WM_SETFONT, f as WPARAM, 0);
        // SAFETY: 子視窗有效。
        unsafe { MoveWindow(h, x, y, width, height, 1) };
    };

    // 選項群組。
    let inner = m + l.px(12);
    let mut y = m;
    let opt_h = l.px(22) + row * 14 + (row + l.px(4)) * 5 + l.px(30) + row + l.px(8) + gap;
    place(ID_OPTIONS_GROUP, m, y, cw - 2 * m, opt_h);
    y += l.px(22);
    for id in [
        ID_PREEDIT,
        ID_ASSOC,
        ID_IDIOM,
        ID_IDIOM_PREFIX,
        ID_CONVERT,
        ID_CONVERT_KIND,
        ID_CONVERT_ROC,
        ID_SIMPLIFIED,
        ID_SIMPLIFIED_TW,
        ID_SIMPLIFIED_TRAD,
        ID_CHARFIRST,
        ID_LEARNING,
        ID_CTRL_PUNCT,
        ID_AUTOSTART,
    ] {
        let indent = if matches!(id, ID_IDIOM_PREFIX | ID_CONVERT_KIND | ID_CONVERT_ROC | ID_SIMPLIFIED_TW | ID_SIMPLIFIED_TRAD) {
            l.px(18)
        } else {
            0
        };
        if id == ID_CONVERT_KIND {
            // 類別排成一列。
            let n = CONVERT_KIND_NAMES.len() as i32;
            let each = ((cw - 2 * inner - indent) / n).min(l.px(80));
            for i in 0..n {
                place(ID_CONVERT_KIND + i, inner + indent + each * i, y, each, row);
            }
        } else {
            place(id, inner + indent, y, cw - 2 * inner - indent, row);
        }
        y += row;
    }
    let label_w = l.px(150);
    for (label, combo) in [
        (ID_QUICK_LABEL, ID_QUICK),
        (ID_TABLES_LABEL, ID_TABLES),
        (ID_TOGGLE_LABEL, ID_TOGGLE),
        (ID_RULE_LABEL, ID_RULE),
    ] {
        place(label, inner, y + l.px(4), label_w, row);
        place(combo, inner + label_w, y, l.px(300).min(cw - inner * 2 - label_w), l.px(200));
        y += row + l.px(4);
    }
    place(ID_TONE_LABEL, inner, y + l.px(4), label_w, row);
    let tone_w = l.px(170).min(cw - inner * 2 - label_w);
    place(ID_TONE, inner + label_w, y, tone_w, l.px(200));
    place(ID_CLEAR_SYMBOLS, inner + label_w + tone_w + gap, y - 1, l.px(160), row + 2);
    y += row + l.px(4);
    place(ID_HINT, inner, y + l.px(2), cw - 2 * inner, row);
    y += row + l.px(4);
    place(ID_SPEECH, inner, y, l.px(130), row + 2);
    y = m + opt_h + gap;

    // 使用者詞群組：撐滿剩下的高度，狀態列在最下面。
    let status_h = l.px(30);
    let words_h = ch - y - status_h - m;
    place(ID_WORDS_GROUP, m, y, cw - 2 * m, words_h);
    let mut wy = y + l.px(24);
    let mut x = inner;
    place(ID_WORD_LABEL, x, wy + l.px(4), l.px(30), row);
    x += l.px(30);
    place(ID_WORD, x, wy, l.px(160), row);
    x += l.px(160) + gap * 2;
    place(ID_FREQ_LABEL, x, wy + l.px(4), l.px(46), row);
    x += l.px(46);
    place(ID_FREQ, x, wy, l.px(70), row);
    x += l.px(70) + gap * 2;
    place(ID_ADD, x, wy - 1, l.px(100), row + 2);
    wy += row + gap;
    let buttons_h = row + 2;
    let list_h = (y + words_h - l.px(12) - buttons_h - gap) - wy;
    place(ID_LIST, inner, wy, cw - 2 * inner, list_h.max(l.px(60)));
    let list = item(hwnd, ID_LIST);
    let list_w = cw - 2 * inner - l.px(24);
    for (i, frac) in [34, 16, 22, 28].iter().enumerate() {
        send(list, LVM_SETCOLUMNWIDTH, i, (list_w * frac / 100) as LPARAM);
    }
    wy += list_h.max(l.px(60)) + gap;
    let mut bx = inner;
    for (id, bw) in [(ID_DELETE, 80), (ID_IMPORT, 80), (ID_EXPORT, 80), (ID_CLEAR, 150)] {
        place(id, bx, wy, l.px(bw), buttons_h);
        bx += l.px(bw) + gap;
    }

    // 狀態列。
    let sy = ch - m - status_h + l.px(4);
    place(ID_STATUS, m, sy + l.px(4), cw - 2 * m - l.px(100) - gap, status_h);
    place(ID_MERGE, cw - m - l.px(100), sy, l.px(100), buttons_h);
}

// ---- 動作 ----

fn on_option(hwnd: HWND, id: i32) {
    let checked = send(item(hwnd, id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
    let ok = match id {
        ID_PREEDIT => settings::set(settings::PREEDIT, checked as u32),
        ID_ASSOC => settings::set(settings::ASSOCIATION, checked as u32),
        ID_IDIOM => settings::set(settings::IDIOM, checked as u32),
        ID_IDIOM_PREFIX => settings::set(settings::IDIOM_PREFIX_ONLY, checked as u32),
        ID_SIMPLIFIED => settings::set(settings::SIMPLIFIED, checked as u32),
        ID_CONVERT => settings::set(settings::CONVERT, checked as u32),
        ID_CONVERT_ROC => settings::set(settings::CONVERT_ROC_FIRST, checked as u32),
        k if (ID_CONVERT_KIND..ID_CONVERT_KIND + CONVERT_KIND_NAMES.len() as i32).contains(&k) => {
            let bit = 1u32 << (k - ID_CONVERT_KIND);
            let kinds = settings::get(settings::CONVERT_KINDS);
            settings::set(settings::CONVERT_KINDS, if checked { kinds | bit } else { kinds & !bit })
        }
        ID_SIMPLIFIED_TW => settings::set(settings::SIMPLIFIED_TW_PHRASES, checked as u32),
        ID_SIMPLIFIED_TRAD => settings::set(settings::SIMPLIFIED_SHOW_TRAD, checked as u32),
        ID_CHARFIRST => settings::set(settings::CHAR_FIRST, checked as u32),
        ID_LEARNING => settings::set(settings::LEARNING, checked as u32),
        ID_CTRL_PUNCT => settings::set(settings::CTRL_PUNCT, checked as u32),
        ID_AUTOSTART => settings::set_autostart(checked),
        ID_RULE => {
            let sel = send(item(hwnd, ID_RULE), CB_GETCURSEL, 0, 0);
            settings::set(settings::WORD_RULE, if sel == 1 { 2 } else { 1 })
        }
        ID_TABLES => {
            let sel = send(item(hwnd, ID_TABLES), CB_GETCURSEL, 0, 0);
            settings::set(settings::TABLES, (sel.clamp(0, 3) + 1) as u32)
        }
        ID_QUICK => {
            let sel = send(item(hwnd, ID_QUICK), CB_GETCURSEL, 0, 0);
            settings::set(settings::QUICK, u32::from(sel == 1))
        }
        ID_TOGGLE => {
            let sel = send(item(hwnd, ID_TOGGLE), CB_GETCURSEL, 0, 0);
            settings::set(settings::TOGGLE_KEY, u32::from(sel == 1))
        }
        _ => true,
    };
    if !ok {
        message_box(hwnd, "無法儲存設定。", MB_ICONWARNING);
        with_app(|a| a.load_options());
    }
}

fn on_add(hwnd: HWND) {
    let word = get_text(item(hwnd, ID_WORD));
    let freq = get_text(item(hwnd, ID_FREQ)).trim().parse::<u32>().unwrap_or(1000).max(1);
    let r = with_app(|a| -> Result<(), String> {
        let store = a.store.as_ref().ok_or_else(|| a.error.clone().unwrap_or_default())?;
        store.put_word(&word, freq, "manual", now())?;
        a.publish()?;
        a.refresh_words();
        Ok(())
    });
    match r {
        Some(Ok(())) => set_text(item(hwnd, ID_WORD), ""),
        Some(Err(e)) => {
            message_box(hwnd, &format!("無法加入：{e}"), MB_ICONWARNING);
        }
        None => {}
    }
}

fn on_delete(hwnd: HWND) {
    let r = with_app(|a| -> Result<(), String> {
        let Some(text) = a.selected().map(|w| w.text.clone()) else { return Ok(()) };
        let store = a.store.as_ref().ok_or_else(|| a.error.clone().unwrap_or_default())?;
        store.delete_word(&text)?;
        a.publish()?;
        a.refresh_words();
        Ok(())
    });
    if let Some(Err(e)) = r {
        message_box(hwnd, &format!("無法刪除：{e}"), MB_ICONWARNING);
    }
}

/// 開啟或儲存檔案對話框；取消時回傳 None。
fn file_dialog(hwnd: HWND, save: bool) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    if save {
        let name = w("方倉使用者詞.txt");
        buf[..name.len()].copy_from_slice(&name);
    }
    let filter: Vec<u16> = "文字檔 (*.txt;*.tsv)\0*.txt;*.tsv\0所有檔案\0*.*\0\0".encode_utf16().collect();
    let ext = w("txt");
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        lpstrDefExt: ext.as_ptr(),
        Flags: if save { OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST } else { OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST },
        ..Default::default()
    };
    // SAFETY: ofn 的緩衝區都有效。
    let ok = unsafe { if save { GetSaveFileNameW(&mut ofn) } else { GetOpenFileNameW(&mut ofn) } };
    (ok != 0).then(|| PathBuf::from(from_wide(&buf)))
}

fn on_import(hwnd: HWND) {
    let Some(path) = file_dialog(hwnd, false) else { return };
    let text = match std::fs::read(&path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => {
            message_box(hwnd, &format!("無法讀取檔案：{e}"), MB_ICONWARNING);
            return;
        }
    };
    let r = with_app(|a| -> Result<(usize, usize), String> {
        let store = a.store.as_ref().ok_or_else(|| a.error.clone().unwrap_or_default())?;
        let n = store.import_words(&text, now())?;
        a.publish()?;
        a.refresh_words();
        Ok(n)
    });
    match r {
        Some(Ok((ok, skipped))) => {
            let mut s = format!("匯入了 {ok} 個詞。");
            if skipped > 0 {
                s.push_str(&format!("{skipped} 行不是 2～8 個漢字，略過。"));
            }
            message_box(hwnd, &s, MB_ICONINFORMATION);
        }
        Some(Err(e)) => {
            message_box(hwnd, &format!("無法匯入：{e}"), MB_ICONWARNING);
        }
        None => {}
    }
}

fn on_export(hwnd: HWND) {
    let Some(text) = with_app(|a| a.store.as_ref().map(|s| s.export_words())).flatten() else { return };
    let text = match text {
        Ok(t) => t,
        Err(e) => {
            message_box(hwnd, &format!("無法匯出：{e}"), MB_ICONWARNING);
            return;
        }
    };
    let Some(path) = file_dialog(hwnd, true) else { return };
    // 加上 BOM，記事本等程式才會以 UTF-8 開啟。
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(text.as_bytes());
    if let Err(e) = std::fs::write(&path, bytes) {
        message_box(hwnd, &format!("無法寫入檔案：{e}"), MB_ICONWARNING);
    }
}

fn on_clear(hwnd: HWND) {
    let answer = message_box(
        hwnd,
        "要清除全部學習資料嗎？\n\n使用者詞、選字偏好、接續紀錄、最近使用的符號都會刪除，無法復原。\n已經開著的程式要重新開啟後才會完全忘記。",
        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
    );
    if answer != IDYES {
        return;
    }
    let r = with_app(|a| -> Result<(), String> {
        let (Some(store), Some(system)) = (a.store.as_mut(), a.system.as_ref()) else {
            return Err(a.error.clone().unwrap_or_default());
        };
        merge::clear_all(&a.paths, store, system)?;
        a.refresh_words();
        Ok(())
    });
    if let Some(Err(e)) = r {
        message_box(hwnd, &format!("無法清除：{e}"), MB_ICONWARNING);
    }
}

/// 改符號表的預設膚色：寫進 user.db、立即產生新快照。
fn on_tone(hwnd: HWND) {
    let sel = send(item(hwnd, ID_TONE), CB_GETCURSEL, 0, 0);
    let Ok(tone) = u32::try_from(sel) else { return };
    let r = with_app(|a| -> Result<(), String> {
        let Some(store) = a.store.as_mut() else { return Err(a.error.clone().unwrap_or_default()) };
        store.transaction(|s| s.set_symbol_pref(PREF_SKIN_TONE, tone.min(MAX_SKIN_TONE as u32), now()))?;
        a.publish()
    });
    if let Some(Err(e)) = r {
        message_box(hwnd, &format!("無法儲存：{e}"), MB_ICONWARNING);
    }
}

/// 清除最近使用的符號。先合併還沒合併的記錄，免得清掉後又被舊記錄加回來。
fn on_clear_symbols(hwnd: HWND) {
    let r = with_app(|a| -> Result<(), String> {
        a.merge(false)?;
        let Some(store) = a.store.as_mut() else { return Err(a.error.clone().unwrap_or_default()) };
        store.transaction(|s| s.clear_recent_symbols())?;
        a.publish()?;
        a.refresh_status();
        Ok(())
    });
    match r {
        Some(Err(e)) => {
            message_box(hwnd, &format!("無法清除：{e}"), MB_ICONWARNING);
        }
        Some(Ok(())) => {
            message_box(hwnd, "已清除最近使用的符號。", MB_ICONINFORMATION);
        }
        None => {}
    }
}

fn on_merge(hwnd: HWND, force: bool, show_errors: bool) {
    let r = with_app(|a| {
        let r = a.merge(force);
        if matches!(r, Ok(true)) || force {
            a.refresh_words();
        } else {
            a.refresh_status();
        }
        r
    });
    if let Some(Err(e)) = r {
        if show_errors {
            message_box(hwnd, &format!("無法合併學習記錄：{e}"), MB_ICONWARNING);
        }
    }
}

fn on_list_selection(hwnd: HWND) {
    if let Some((text, freq)) = with_app(|a| a.selected().map(|w| (w.text.clone(), w.freq))).flatten() {
        set_text(item(hwnd, ID_WORD), &text);
        set_text(item(hwnd, ID_FREQ), &freq.to_string());
    }
}

fn show_main(hwnd: HWND) {
    with_app(|a| {
        a.load_options();
        a.refresh_words();
    });
    // SAFETY: hwnd 有效。
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        ShowWindow(hwnd, SW_RESTORE);
        SetForegroundWindow(hwnd);
    }
}

fn tray_menu(hwnd: HWND) {
    // SAFETY: 建立、顯示、銷毀一個彈出選單。
    unsafe {
        let menu = CreatePopupMenu();
        let speech_on = settings::get(settings::SPEECH) != 0;
        for (id, text) in [
            (MENU_OPEN, "開啟方倉助手"),
            (MENU_SPEECH, "打字時發音"),
            (MENU_SPEECH_SETTINGS, "發音設定…"),
            (MENU_MERGE, "立即合併學習記錄"),
            (MENU_EXIT, "結束"),
        ] {
            let t = w(text);
            let flags = if id == MENU_SPEECH && speech_on { MF_STRING | MF_CHECKED } else { MF_STRING };
            AppendMenuW(menu, flags, id, t.as_ptr());
        }
        SetMenuDefaultItem(menu, MENU_OPEN as u32, 0);
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, null());
        DestroyMenu(menu);
        match cmd as usize {
            MENU_OPEN => show_main(hwnd),
            MENU_MERGE => on_merge(hwnd, true, true),
            MENU_SPEECH => {
                let on = !speech_on;
                settings::set(settings::SPEECH, u32::from(on));
                speech::say(fangcang_helper::speech_text::Kind::Toggle, if on { "發音開" } else { "發音關" });
            }
            MENU_SPEECH_SETTINGS => speech_ui::show(hwnd),
            MENU_EXIT => {
                DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            create_controls(hwnd);
            layout(hwnd);
            0
        }
        WM_SIZE | WM_DPICHANGED => {
            if msg == WM_DPICHANGED {
                let r = &*(lp as *const RECT);
                SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            layout(hwnd);
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            // 標籤、核取方塊、群組框用和視窗一樣的背景。
            SetBkMode(wp as HDC, TRANSPARENT as i32);
            GetSysColorBrush(COLOR_WINDOW) as LRESULT
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lp as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            info.ptMinTrackSize = POINT { x: 560 * dpi / 96, y: 940 * dpi / 96 };
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            let code = ((wp >> 16) & 0xffff) as u32;
            match id {
                ID_PREEDIT
                | ID_ASSOC
                | ID_IDIOM
                | ID_IDIOM_PREFIX
                | ID_CONVERT
                | ID_CONVERT_ROC
                | ID_SIMPLIFIED
                | ID_SIMPLIFIED_TW
                | ID_SIMPLIFIED_TRAD
                | ID_CHARFIRST
                | ID_LEARNING
                | ID_CTRL_PUNCT
                | ID_AUTOSTART
                    if code == BN_CLICKED =>
                {
                    on_option(hwnd, id)
                }
                k if code == BN_CLICKED
                    && (ID_CONVERT_KIND..ID_CONVERT_KIND + CONVERT_KIND_NAMES.len() as i32).contains(&k) =>
                {
                    on_option(hwnd, k)
                }
                ID_RULE | ID_TABLES | ID_QUICK | ID_TOGGLE if code == CBN_SELCHANGE => on_option(hwnd, id),
                ID_TONE if code == CBN_SELCHANGE => on_tone(hwnd),
                ID_CLEAR_SYMBOLS => on_clear_symbols(hwnd),
                ID_ADD => on_add(hwnd),
                ID_DELETE => on_delete(hwnd),
                ID_IMPORT => on_import(hwnd),
                ID_EXPORT => on_export(hwnd),
                ID_CLEAR => on_clear(hwnd),
                ID_MERGE => on_merge(hwnd, true, true),
                ID_SPEECH => speech_ui::show(hwnd),
                _ => {}
            }
            0
        }
        WM_NOTIFY => {
            let hdr = &*(lp as *const NMHDR);
            if hdr.idFrom == ID_LIST as usize && hdr.code == LVN_ITEMCHANGED {
                on_list_selection(hwnd);
            }
            0
        }
        WM_TIMER if wp == MERGE_TIMER => {
            on_merge(hwnd, false, false);
            0
        }
        WM_TRAY => {
            match (lp & 0xffff) as u32 {
                WM_LBUTTONDBLCLK | WM_LBUTTONUP => show_main(hwnd),
                WM_RBUTTONUP | WM_CONTEXTMENU => tray_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_PANEL => {
            if wp == 1 {
                panel_ui::refresh();
            } else {
                panel_ui::open();
            }
            0
        }
        WM_SHOW_MAIN => {
            if wp == 1 {
                speech_ui::show(hwnd);
            } else {
                show_main(hwnd);
            }
            0
        }
        WM_CLOSE => {
            // 關掉視窗只是收到通知區域；沒有通知區域圖示時才真的結束。
            let tray = with_app(|a| a.tray_added).unwrap_or(false);
            if tray {
                ShowWindow(hwnd, SW_HIDE);
            } else {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, MERGE_TIMER);
            with_app(|a| {
                a.remove_tray();
                for f in [a.font, a.bold] {
                    if !f.is_null() {
                        DeleteObject(f);
                    }
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => {
            if msg != 0 && with_app(|a| a.taskbar_created == msg).unwrap_or(false) {
                // 檔案總管重新啟動：重新放上通知區域圖示。
                with_app(|a| a.add_tray());
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}

/// 從其他執行緒請主視窗顯示自己（`speech` 為真時開發音設定）。
/// 符號面板用：系統詞庫。
pub(crate) fn system_dict() -> Option<Arc<Dict>> {
    with_app(|a| a.system.clone()).flatten()
}

/// 符號面板用：先合併學習記錄，再讀最近使用的符號與偏好膚色。
pub(crate) fn symbol_prefs() -> (Vec<String>, u8) {
    with_app(|a| {
        let _ = a.merge(false);
        let Some(store) = a.store.as_ref() else { return (Vec::new(), 0) };
        let recent = store.recent_symbol_rows().unwrap_or_default().into_iter().map(|(t, _)| t).collect();
        let tone = store.symbol_pref(PREF_SKIN_TONE).ok().flatten().unwrap_or(0).min(MAX_SKIN_TONE as u32) as u8;
        (recent, tone)
    })
    .unwrap_or_default()
}

/// 請主視窗開符號面板（管道執行緒呼叫）。
pub fn request_panel() {
    post_to_main(WM_PANEL, 0);
}

/// 請主視窗更新符號面板的內容（管道執行緒呼叫）。
pub fn request_panel_refresh() {
    post_to_main(WM_PANEL, 1);
}

fn post_to_main(msg: u32, wp: WPARAM) {
    let class = w(CLASS);
    // SAFETY: 找本程式的主視窗並投遞訊息，不等待。
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, msg, wp, 0);
        }
    }
}

pub fn request_show(speech: bool) {
    let class = w(CLASS);
    // SAFETY: 找本程式的主視窗並投遞訊息，不等待。
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, WM_SHOW_MAIN, speech as usize, 0);
        }
    }
}

pub fn run(args: Args) -> i32 {
    // SAFETY: 以下都是一般的 Win32 呼叫，參數都有效。
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = w(CLASS);

        // 只執行一份：已在執行時叫出原本的視窗。
        let mutex_name = w("Local\\FangCangHelper");
        let _mutex = CreateMutexW(null(), 0, mutex_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let other = FindWindowW(class.as_ptr(), null());
            if !other.is_null() && !args.background {
                PostMessageW(other, WM_SHOW_MAIN, args.speech_settings as usize, 0);
            }
            return 0;
        }

        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let icon = load_icon();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance(),
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        // 先準備好 App，視窗建立時（WM_CREATE）就能用。
        APP.with(|a| *a.borrow_mut() = Some(App::load(&args, null_mut())));
        let title = w("方倉助手");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            640,
            1040,
            null_mut(),
            null_mut(),
            hinstance(),
            null(),
        );
        if hwnd.is_null() {
            return 1;
        }
        // 依螢幕 DPI 放大視窗。
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        SetWindowPos(hwnd, null_mut(), 0, 0, 640 * dpi / 96, 800 * dpi / 96, SWP_NOMOVE | SWP_NOZORDER);
        with_app(|a| {
            a.hwnd = hwnd;
            a.add_tray();
            // 啟動時先合併一次（也會在第一次執行時產生空的快照）。
            let _ = a.merge(false);
            a.load_options();
            a.refresh_words();
        });
        let ok = with_app(|a| a.error.is_none()).unwrap_or(false);
        for id in [ID_ADD, ID_DELETE, ID_IMPORT, ID_EXPORT, ID_CLEAR, ID_MERGE] {
            EnableWindow(item(hwnd, id), ok as i32);
        }
        SetTimer(hwnd, MERGE_TIMER, MERGE_INTERVAL_MS, None);
        // 打字時發音：接收輸入法送來的文字（沒開發音時輸入法不會送）。
        speech::start(system_dict_path(&args));
        if args.speech_settings {
            speech_ui::show(hwnd);
        } else if !args.background {
            ShowWindow(hwnd, SW_SHOW);
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(hwnd, &msg) != 0 {
                continue;
            }
            if let Some(sw) = speech_ui::window() {
                if IsDialogMessageW(sw, &msg) != 0 {
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // 結束前再合併一次。
        with_app(|a| {
            let _ = a.merge(false);
        });
        0
    }
}
