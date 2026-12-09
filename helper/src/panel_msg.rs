// SPDX-License-Identifier: GPL-3.0-or-later
//! 符號面板與輸入法之間的訊息（走發音的具名管道，格式同 [`crate::speech_text`]：`版本<Tab>種類<Tab>內容`）。
//!
//! 輸入法 → 方倉助手：
//! - `panel`：開符號面板，內容是文字游標的螢幕位置 `左 上 右 下`（實體像素）。這條連線不關，
//!   之後方倉助手從這條連線把使用者點的符號送回去。
//! - `symstate`：輸入法的符號表狀態（使用者在原程式打的搜尋），內容是 `標題␟符號␟符號…`；
//!   空字串表示符號表關了。
//!
//! 方倉助手 → 輸入法（在 `panel` 那條連線上）：
//! - `insert`：送出這個符號。

use crate::speech_text::PROTOCOL_VERSION;

/// `symstate` 內容的分隔字元（U+001F）。
pub const STATE_SEP: char = '\u{1f}';
/// 一次送回的符號最多幾個字元（最長的 emoji 序列約 10 個）。
pub const MAX_SYMBOL_CHARS: usize = 16;

/// 解析 `panel` 的游標位置。
pub fn parse_rect(s: &str) -> Option<[i32; 4]> {
    let v: Vec<i32> = s.split(' ').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let r: [i32; 4] = v.try_into().ok()?;
    (r[0] <= r[2] && r[1] <= r[3]).then_some(r)
}

/// 輸入法的符號表狀態：標題與符號；符號表關了時是 None。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymState {
    pub title: String,
    pub items: Vec<String>,
}

pub fn parse_state(s: &str) -> Option<SymState> {
    if s.is_empty() {
        return None;
    }
    let mut f = s.split(STATE_SEP);
    let title = f.next().unwrap_or("").to_string();
    let items = f.filter(|x| symbol_ok(x)).map(str::to_string).collect();
    Some(SymState { title, items })
}

/// 可以送回輸入法的符號：不是空的、沒有控制字元、不太長。
pub fn symbol_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_SYMBOL_CHARS && !s.chars().any(char::is_control)
}

/// 送回輸入法的 `insert` 訊息；符號不合格時回傳 None。
pub fn insert_line(symbol: &str) -> Option<String> {
    symbol_ok(symbol).then(|| format!("{PROTOCOL_VERSION}\tinsert\t{symbol}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        assert_eq!(parse_rect("10 20 30 40"), Some([10, 20, 30, 40]));
        assert_eq!(parse_rect("-10 -20 -5 -1"), Some([-10, -20, -5, -1]));
        for bad in ["", "1 2 3", "1 2 3 4 5", "a b c d", "30 20 10 40"] {
            assert_eq!(parse_rect(bad), None, "{bad}");
        }
        assert_eq!(parse_state(""), None);
        assert_eq!(
            parse_state("搜尋\u{1f}♥\u{1f}\u{1f}❤️"),
            Some(SymState { title: "搜尋".into(), items: vec!["♥".into(), "❤️".into()] })
        );
        assert_eq!(insert_line("☃").as_deref(), Some("1\tinsert\t☃\n"));
        assert_eq!(insert_line("a\nb"), None);
        assert_eq!(insert_line(""), None);
    }
}
