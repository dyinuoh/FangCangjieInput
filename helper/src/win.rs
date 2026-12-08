// SPDX-License-Identifier: GPL-3.0-or-later
//! Win32 小工具。

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// 以 0 結尾的 UTF-16 字串。
pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 以 0 結尾的 UTF-16 緩衝區轉回字串。
pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Unix 秒 → 當地時間。
pub fn local_time(secs: u64) -> SYSTEMTIME {
    // FILETIME 從 1601 年起算，單位 100 奈秒。
    let ft100 = (secs + 11_644_473_600) * 10_000_000;
    let ft = FILETIME { dwLowDateTime: ft100 as u32, dwHighDateTime: (ft100 >> 32) as u32 };
    // SAFETY: 結構都在堆疊上。
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        FileTimeToSystemTime(&ft, &mut utc);
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return utc;
        }
        local
    }
}

pub fn format_date(secs: u64) -> String {
    let t = local_time(secs);
    format!("{}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

pub fn format_clock(secs: u64) -> String {
    let t = local_time(secs);
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}
