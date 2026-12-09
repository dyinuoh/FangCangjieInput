// SPDX-License-Identifier: GPL-3.0-or-later
//! 符號面板與輸入法的連線。
//!
//! 輸入法在某個程式裡要開符號面板時，連上發音管道、送 `panel` 訊息，並且不關這條連線：
//! 方倉助手把它留下來（[`attach`]），之後使用者在面板上點的符號從這裡送回去（[`insert`]），
//! 由那個程式裡的輸入法用 TSF 正規送出。同一時間只連一個程式；新的程式來連時，舊的連線關掉。

use std::sync::Mutex;

use fangcang_helper::panel_msg::{self, SymState};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Storage::FileSystem::WriteFile;
use windows_sys::Win32::System::Pipes::{DisconnectNamedPipe, GetNamedPipeClientProcessId};

/// 連著的輸入法：管道實例（以整數存，才能放進 static）與它所在的程式。
struct Link {
    pipe: usize,
    pid: u32,
}

impl Drop for Link {
    fn drop(&mut self) {
        // SAFETY: 管道實例由本模組持有。
        unsafe {
            DisconnectNamedPipe(self.pipe as HANDLE);
            CloseHandle(self.pipe as HANDLE);
        }
    }
}

/// 面板要顯示的東西：文字游標位置、輸入法的符號表狀態。
#[derive(Clone, Debug, Default)]
pub struct Shared {
    pub rect: [i32; 4],
    pub state: Option<SymState>,
    /// 每次有新的連線就加一（面板用來知道要不要重新定位）。
    pub generation: u64,
}

static LINK: Mutex<Option<Link>> = Mutex::new(None);
static SHARED: Mutex<Shared> = Mutex::new(Shared { rect: [0; 4], state: None, generation: 0 });

/// 留下這條連線（取代舊的），請主視窗開面板。`pipe` 的所有權交給本模組。
pub fn attach(pipe: HANDLE, rect: [i32; 4]) {
    let mut pid = 0u32;
    // SAFETY: 有效的管道實例。
    unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) };
    *LINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(Link { pipe: pipe as usize, pid });
    {
        let mut s = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        s.rect = rect;
        s.state = None;
        s.generation += 1;
    }
    crate::ui::request_panel();
}

/// 輸入法的符號表狀態變了（使用者在原程式打搜尋）。
pub fn set_state(state: Option<SymState>) {
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).state = state;
    crate::ui::request_panel_refresh();
}

pub fn shared() -> Shared {
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// 連著的輸入法所在的程式；沒有連線時回傳 None。
pub fn client_pid() -> Option<u32> {
    LINK.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|l| l.pid)
}

/// 關掉連線（面板關了）。
pub fn detach() {
    *LINK.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// 把符號送給連著的輸入法。沒有連線、或那個程式已經關了時回傳 false（連線一併丟掉）。
pub fn insert(symbol: &str) -> bool {
    let Some(line) = panel_msg::insert_line(symbol) else { return false };
    let mut link = LINK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(l) = link.as_ref() else { return false };
    let mut n = 0u32;
    // SAFETY: 有效的管道實例與緩衝區。訊息很短，放得進管道的緩衝區，不必等輸入法讀走。
    let ok = unsafe {
        WriteFile(l.pipe as HANDLE, line.as_ptr(), line.len() as u32, &mut n, std::ptr::null_mut()) != 0
    };
    if !ok || n as usize != line.len() {
        *link = None;
        return false;
    }
    true
}
