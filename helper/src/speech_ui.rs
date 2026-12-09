// SPDX-License-Identifier: GPL-3.0-or-later
//! 「發音設定」視窗：打字時發音的開關、時機、學習說明、語音、語速、音量與試聽。
//! 每個選項一改就寫進登錄（HKCU\Software\FangCang）：方倉助手唸的方式立刻生效，
//! 輸入法那邊在切換到其他程式、再切回來時生效。

use std::cell::RefCell;
use std::ptr::{null, null_mut};

use fangcang_helper::speech_text::Kind;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetSysColorBrush, SetBkMode, COLOR_WINDOW, FW_NORMAL, HBRUSH, HDC, HFONT, TRANSPARENT};
use windows_sys::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::settings::{self, SPEAK_MODE, SPEAK_ON_BROWSE, SPEAK_ON_COMMIT, SPEAK_ON_SELECT, SPEAK_RADICALS, SPEAK_ZHUYIN, SPEECH, SPEECH_HOTKEY, SPEECH_PAUSE_WITH_READER, SPEECH_RATE, SPEECH_VOLUME};
use crate::speech;
use crate::win::w;

const CLASS: &str = "FangCangSpeechWnd";

const ID_ENABLE: i32 = 301;
const ID_HOTKEY_LABEL: i32 = 302;
const ID_HOTKEY: i32 = 303;
const ID_WHEN_LABEL: i32 = 304;
const ID_COMMIT: i32 = 305;
const ID_SELECT: i32 = 306;
const ID_BROWSE: i32 = 307;
const ID_MODE: i32 = 308;
const ID_LEARN_LABEL: i32 = 309;
const ID_RADICALS: i32 = 310;
const ID_ZHUYIN: i32 = 311;
const ID_READER: i32 = 312;
const ID_VOICE_LABEL: i32 = 313;
const ID_VOICE: i32 = 314;
const ID_RATE_LABEL: i32 = 315;
const ID_RATE: i32 = 316;
const ID_VOLUME_LABEL: i32 = 317;
const ID_VOLUME: i32 = 318;
const ID_TEST: i32 = 319;
const ID_OPEN_SETTINGS: i32 = 320;
const ID_STATUS: i32 = 321;
const ID_CLOSE: i32 = 322;

/// 快捷鍵選單，順序對應登錄值 1、2、3、4、0。
const HOTKEYS: [(&str, u32); 5] = [
    ("Ctrl+Alt+'（單引號）", 1),
    ("Ctrl+Alt+;（分號）", 2),
    ("Ctrl+Alt+/（斜線）", 3),
    ("Ctrl+Shift+F12", 4),
    ("不使用快捷鍵", 0),
];
const RATES: [(&str, u32); 6] = [("慢", 70), ("稍慢", 85), ("正常", 100), ("稍快", 130), ("快", 160), ("很快", 200)];
const VOLUMES: [(&str, u32); 5] = [("20%", 20), ("40%", 40), ("60%", 60), ("80%", 80), ("100%", 100)];

/// 依登錄值選最接近的選項。
fn nearest(options: &[(&str, u32)], value: u32) -> usize {
    options
        .iter()
        .enumerate()
        .min_by_key(|(_, (_, v))| v.abs_diff(value))
        .map_or(0, |(i, _)| i)
}

struct State {
    hwnd: HWND,
    font: HFONT,
    /// 語音清單中每一項的語音 ID（第 0 項是「自動」，ID 為空字串）。
    voice_ids: Vec<String>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn item(hwnd: HWND, id: i32) -> HWND {
    // SAFETY: hwnd 有效。
    unsafe { GetDlgItem(hwnd, id) }
}

fn send(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: 一般的視窗訊息。
    unsafe { SendMessageW(h, msg, wp, lp) }
}

fn hinstance() -> windows_sys::Win32::Foundation::HINSTANCE {
    // SAFETY: 取本模組。
    unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null()) }
}

fn create_child(parent: HWND, class: &str, text: &str, style: u32, id: i32) -> HWND {
    let (c, t) = (w(class), w(text));
    // SAFETY: 參數有效；位置在 layout() 裡設定。
    unsafe {
        CreateWindowExW(0, c.as_ptr(), t.as_ptr(), WS_CHILD | WS_VISIBLE | style, 0, 0, 0, 0, parent, id as isize as HMENU, hinstance(), null())
    }
}

fn add_items(combo: HWND, items: impl IntoIterator<Item = String>) {
    for s in items {
        let t = w(&s);
        send(combo, CB_ADDSTRING, 0, t.as_ptr() as LPARAM);
    }
}

/// 中文（台灣）語音的名稱與 ID。WinRT 要在自己初始化過的執行緒上呼叫，所以開一條短暫的執行緒查。
fn installed_voices() -> Vec<(String, String)> {
    std::thread::spawn(|| {
        // SAFETY: 這條執行緒自己的 WinRT 初始化。
        let _ = unsafe { windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED) };
        speech::voices().iter().map(|v| (speech::voice_name(v), speech::voice_id(v))).collect()
    })
    .join()
    .unwrap_or_default()
}

fn create_controls(hwnd: HWND) -> Vec<String> {
    let check = (BS_AUTOCHECKBOX as u32) | WS_TABSTOP;
    let button = (BS_PUSHBUTTON as u32) | WS_TABSTOP;
    let dropdown = (CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL;
    create_child(hwnd, "BUTTON", "打字時發音", check, ID_ENABLE);
    create_child(hwnd, "STATIC", "開關發音的快捷鍵：", 0, ID_HOTKEY_LABEL);
    let combo = create_child(hwnd, "COMBOBOX", "", dropdown, ID_HOTKEY);
    add_items(combo, HOTKEYS.iter().map(|(s, _)| s.to_string()));
    create_child(hwnd, "STATIC", "什麼時候唸：", 0, ID_WHEN_LABEL);
    create_child(hwnd, "BUTTON", "送出文字時（唸整段送出的字）", check, ID_COMMIT);
    create_child(hwnd, "BUTTON", "組字區中選字時", check, ID_SELECT);
    create_child(hwnd, "BUTTON", "移動候選游標時", check, ID_BROWSE);
    create_child(hwnd, "BUTTON", "切換中英文時（唸「中文」「英文」）", check, ID_MODE);
    create_child(hwnd, "STATIC", "學習（只在選字、移動候選時唸）：", 0, ID_LEARN_LABEL);
    create_child(hwnd, "BUTTON", "唸倉頡字根（例如「明，日月」）", check, ID_RADICALS);
    create_child(hwnd, "BUTTON", "唸注音（多音字唸出常用的讀音）", check, ID_ZHUYIN);
    create_child(hwnd, "BUTTON", "螢幕閱讀器（朗讀程式、NVDA）執行時暫停", check, ID_READER);
    create_child(hwnd, "STATIC", "語音：", 0, ID_VOICE_LABEL);
    let voice_combo = create_child(hwnd, "COMBOBOX", "", dropdown, ID_VOICE);
    let voices = installed_voices();
    let mut ids = vec![String::new()];
    add_items(voice_combo, std::iter::once("自動（第一個中文（台灣）語音）".to_string()));
    for (name, id) in &voices {
        add_items(voice_combo, std::iter::once(name.clone()));
        ids.push(id.clone());
    }
    create_child(hwnd, "STATIC", "語速：", 0, ID_RATE_LABEL);
    let combo = create_child(hwnd, "COMBOBOX", "", dropdown, ID_RATE);
    add_items(combo, RATES.iter().map(|(s, _)| s.to_string()));
    create_child(hwnd, "STATIC", "音量：", 0, ID_VOLUME_LABEL);
    let combo = create_child(hwnd, "COMBOBOX", "", dropdown, ID_VOLUME);
    add_items(combo, VOLUMES.iter().map(|(s, _)| s.to_string()));
    create_child(hwnd, "BUTTON", "試聽", button, ID_TEST);
    create_child(hwnd, "BUTTON", "開啟 Windows 語音設定", button, ID_OPEN_SETTINGS);
    let status = if voices.is_empty() {
        "找不到中文（台灣）語音，所以不會發音。請在 Windows「設定 > 時間與語言 > 語音」安裝中文（台灣）的語音套件。"
    } else {
        "發音由方倉助手負責：方倉助手沒有在執行時不會發音。密碼欄位一律不唸。輸入法的選項在切換到其他程式、再切回來時生效。"
    };
    create_child(hwnd, "STATIC", status, 0, ID_STATUS);
    create_child(hwnd, "BUTTON", "關閉", button, ID_CLOSE);
    ids
}

fn load_values(hwnd: HWND, voice_ids: &[String]) {
    let check = |id, on: bool| {
        send(item(hwnd, id), BM_SETCHECK, if on { BST_CHECKED as usize } else { BST_UNCHECKED as usize }, 0);
    };
    check(ID_ENABLE, settings::get(SPEECH) != 0);
    check(ID_COMMIT, settings::get(SPEAK_ON_COMMIT) != 0);
    check(ID_SELECT, settings::get(SPEAK_ON_SELECT) != 0);
    check(ID_BROWSE, settings::get(SPEAK_ON_BROWSE) != 0);
    check(ID_MODE, settings::get(SPEAK_MODE) != 0);
    check(ID_RADICALS, settings::get(SPEAK_RADICALS) != 0);
    check(ID_ZHUYIN, settings::get(SPEAK_ZHUYIN) != 0);
    check(ID_READER, settings::get(SPEECH_PAUSE_WITH_READER) != 0);
    let hotkey = settings::get(SPEECH_HOTKEY);
    let hk = HOTKEYS.iter().position(|(_, v)| *v == hotkey).unwrap_or(0);
    send(item(hwnd, ID_HOTKEY), CB_SETCURSEL, hk, 0);
    send(item(hwnd, ID_RATE), CB_SETCURSEL, nearest(&RATES, settings::get(SPEECH_RATE)), 0);
    send(item(hwnd, ID_VOLUME), CB_SETCURSEL, nearest(&VOLUMES, settings::get(SPEECH_VOLUME)), 0);
    let voice = settings::get_string(settings::SPEECH_VOICE);
    let vi = voice_ids.iter().position(|id| *id == voice).unwrap_or(0);
    send(item(hwnd, ID_VOICE), CB_SETCURSEL, vi, 0);
    enable_details(hwnd);
}

/// 總開關關閉時，其他選項變灰（快捷鍵與語音仍可設定）。
fn enable_details(hwnd: HWND) {
    let on = send(item(hwnd, ID_ENABLE), BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
    for id in [ID_COMMIT, ID_SELECT, ID_BROWSE, ID_MODE, ID_RADICALS, ID_ZHUYIN, ID_READER] {
        // SAFETY: 子視窗有效。
        unsafe { EnableWindow(item(hwnd, id), on as i32) };
    }
}

fn layout(hwnd: HWND) {
    // SAFETY: hwnd 有效。
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let px = |v: i32| v * dpi / 96;
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: 同上。
    unsafe { GetClientRect(hwnd, &mut rc) };
    let cw = rc.right;
    let font = crate::ui::make_font(dpi, FW_NORMAL as i32);
    STATE.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            if !s.font.is_null() {
                // SAFETY: 之前建立的字型。
                unsafe { DeleteObject(s.font) };
            }
            s.font = font;
        }
    });
    let place = |id: i32, x: i32, y: i32, width: i32, height: i32| {
        let h = item(hwnd, id);
        send(h, WM_SETFONT, font as WPARAM, 0);
        // SAFETY: 子視窗有效。
        unsafe { MoveWindow(h, x, y, width, height, 1) };
    };
    let m = px(16);
    let row = px(26);
    let indent = m + px(20);
    let label_w = px(150);
    let combo_w = (cw - m - label_w - m).min(px(300));
    let mut y = m;
    place(ID_ENABLE, m, y, cw - 2 * m, row);
    y += row + px(4);
    place(ID_HOTKEY_LABEL, m, y + px(4), label_w, row);
    place(ID_HOTKEY, m + label_w, y, combo_w, px(200));
    y += row + px(12);
    place(ID_WHEN_LABEL, m, y, cw - 2 * m, row);
    y += row;
    for id in [ID_COMMIT, ID_SELECT, ID_BROWSE, ID_MODE] {
        place(id, indent, y, cw - indent - m, row);
        y += row;
    }
    y += px(8);
    place(ID_LEARN_LABEL, m, y, cw - 2 * m, row);
    y += row;
    for id in [ID_RADICALS, ID_ZHUYIN] {
        place(id, indent, y, cw - indent - m, row);
        y += row;
    }
    y += px(8);
    place(ID_READER, m, y, cw - 2 * m, row);
    y += row + px(12);
    for (label, combo) in [(ID_VOICE_LABEL, ID_VOICE), (ID_RATE_LABEL, ID_RATE), (ID_VOLUME_LABEL, ID_VOLUME)] {
        place(label, m, y + px(4), label_w, row);
        place(combo, m + label_w, y, combo_w, px(200));
        y += row + px(6);
    }
    y += px(6);
    place(ID_TEST, m, y, px(90), row + 2);
    place(ID_OPEN_SETTINGS, m + px(100), y, px(200), row + 2);
    y += row + px(14);
    place(ID_STATUS, m, y, cw - 2 * m, px(64));
    let close_w = px(90);
    place(ID_CLOSE, cw - m - close_w, rc.bottom - m - row - 2, close_w, row + 2);
}

fn checked(hwnd: HWND, id: i32) -> u32 {
    u32::from(send(item(hwnd, id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize)
}

fn selected(hwnd: HWND, id: i32) -> usize {
    usize::try_from(send(item(hwnd, id), CB_GETCURSEL, 0, 0)).unwrap_or(0)
}

fn on_command(hwnd: HWND, id: i32, code: u32) {
    let ok = match id {
        ID_ENABLE if code == BN_CLICKED => {
            enable_details(hwnd);
            settings::set(SPEECH, checked(hwnd, id))
        }
        ID_COMMIT if code == BN_CLICKED => settings::set(SPEAK_ON_COMMIT, checked(hwnd, id)),
        ID_SELECT if code == BN_CLICKED => settings::set(SPEAK_ON_SELECT, checked(hwnd, id)),
        ID_BROWSE if code == BN_CLICKED => settings::set(SPEAK_ON_BROWSE, checked(hwnd, id)),
        ID_MODE if code == BN_CLICKED => settings::set(SPEAK_MODE, checked(hwnd, id)),
        ID_RADICALS if code == BN_CLICKED => settings::set(SPEAK_RADICALS, checked(hwnd, id)),
        ID_ZHUYIN if code == BN_CLICKED => settings::set(SPEAK_ZHUYIN, checked(hwnd, id)),
        ID_READER if code == BN_CLICKED => settings::set(SPEECH_PAUSE_WITH_READER, checked(hwnd, id)),
        ID_HOTKEY if code == CBN_SELCHANGE => {
            settings::set(SPEECH_HOTKEY, HOTKEYS.get(selected(hwnd, id)).map_or(1, |(_, v)| *v))
        }
        ID_RATE if code == CBN_SELCHANGE => settings::set(SPEECH_RATE, RATES.get(selected(hwnd, id)).map_or(100, |(_, v)| *v)),
        ID_VOLUME if code == CBN_SELCHANGE => {
            settings::set(SPEECH_VOLUME, VOLUMES.get(selected(hwnd, id)).map_or(80, |(_, v)| *v))
        }
        ID_VOICE if code == CBN_SELCHANGE => {
            let i = selected(hwnd, id);
            let voice = STATE.with(|s| s.borrow().as_ref().and_then(|s| s.voice_ids.get(i).cloned())).unwrap_or_default();
            settings::set_string(settings::SPEECH_VOICE, &voice)
        }
        ID_TEST if code == BN_CLICKED => {
            // 有開學習說明就唸一個單字示範，否則唸一句話。
            if settings::get(SPEAK_RADICALS) != 0 || settings::get(SPEAK_ZHUYIN) != 0 {
                speech::say(Kind::Browse, "明");
            } else {
                speech::say(Kind::Commit, "這是方倉輸入法的發音");
            }
            true
        }
        ID_OPEN_SETTINGS if code == BN_CLICKED => {
            let (verb, target) = (w("open"), w("ms-settings:speech"));
            // SAFETY: 有效字串。
            unsafe { ShellExecuteW(hwnd, verb.as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL) };
            true
        }
        ID_CLOSE if code == BN_CLICKED => {
            // SAFETY: hwnd 有效。
            unsafe { DestroyWindow(hwnd) };
            true
        }
        _ => true,
    };
    if !ok {
        let (text, title) = (w("無法儲存設定。"), w("方倉助手"));
        // SAFETY: 有效字串。
        unsafe { MessageBoxW(hwnd, text.as_ptr(), title.as_ptr(), MB_ICONWARNING) };
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let ids = create_controls(hwnd);
            STATE.with(|s| *s.borrow_mut() = Some(State { hwnd, font: null_mut(), voice_ids: ids.clone() }));
            layout(hwnd);
            load_values(hwnd, &ids);
            0
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            layout(hwnd);
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            SetBkMode(wp as HDC, TRANSPARENT as i32);
            GetSysColorBrush(COLOR_WINDOW) as LRESULT
        }
        WM_COMMAND => {
            on_command(hwnd, (wp & 0xffff) as i32, ((wp >> 16) & 0xffff) as u32);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            STATE.with(|s| {
                if let Some(s) = s.borrow_mut().take() {
                    if !s.font.is_null() {
                        DeleteObject(s.font);
                    }
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 這個視窗的對話框按鍵處理（Tab 切換控制項）要交給主訊息迴圈。
pub fn window() -> Option<HWND> {
    STATE.with(|s| s.borrow().as_ref().map(|s| s.hwnd))
}

/// 開啟（或叫出已開啟的）發音設定視窗。
pub fn show(owner: HWND) {
    if let Some(h) = window() {
        // SAFETY: 視窗還在。
        unsafe {
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
        }
        return;
    }
    let class = w(CLASS);
    // SAFETY: 註冊視窗類別（重複註冊會失敗，無妨）並建立視窗。
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
            lpszClassName: class.as_ptr(),
            hIcon: SendMessageW(owner, WM_GETICON, ICON_SMALL as usize, 0) as HICON,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let dpi = GetDpiForWindow(owner).max(96) as i32;
        let mut pt = POINT { x: CW_USEDEFAULT, y: CW_USEDEFAULT };
        let mut orc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if GetWindowRect(owner, &mut orc) != 0 {
            pt = POINT { x: orc.left + 40 * dpi / 96, y: orc.top + 40 * dpi / 96 };
        }
        let title = w("發音設定 - 方倉助手");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            pt.x,
            pt.y,
            520 * dpi / 96,
            610 * dpi / 96,
            owner,
            null_mut(),
            hinstance(),
            null(),
        );
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_SHOW);
        }
    }
}
