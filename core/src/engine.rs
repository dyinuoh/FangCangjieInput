// SPDX-License-Identifier: GPL-3.0-or-later
//! 組字狀態機（M0：單字、首選直出）。
//!
//! 規則：
//! - 中文模式下 a–z 進入組字，最多 5 碼；組字區顯示字根（如「日月」）。
//! - 空白鍵：送出目前碼的首選字；查無此碼時保留組字，讓使用者修正。
//! - Backspace 刪一碼、Esc 清空、Enter 把打到一半的碼當英文字母送出。
//! - 組字中按其他鍵一律吃掉（不讓字元插進組字區中間）；沒在組字時不攔。
//! - Ctrl 或 Alt 組合鍵永遠放行，讓快捷鍵照常運作。
//!
//! 候選視窗、重碼選字、萬用字元、中英切換屬於 M1。

use std::sync::Arc;

use crate::fcd::{Dict, TableId};
use crate::radicals;

/// 倉頡單字碼的最大長度。
pub const MAX_INPUT_LEN: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// 字母鍵，值為 ASCII 小寫 a–z。
    Letter(u8),
    Space,
    Backspace,
    Escape,
    Enter,
    /// 其他任何鍵（標點、方向鍵、Tab…）。
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl KeyInput {
    pub fn plain(key: Key) -> Self {
        KeyInput { key, shift: false, ctrl: false, alt: false }
    }
}

/// 一個按鍵對組字狀態造成的變化。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    /// 不處理，交還給應用程式。
    PassThrough,
    /// 吃掉，狀態不變。
    Ignore,
    Append(u8),
    Pop,
    Clear,
    CommitFirst,
    CommitRaw,
}

pub struct Engine {
    dict: Arc<Dict>,
    table: TableId,
    code: String,
    commit: String,
}

impl Engine {
    pub fn new(dict: Arc<Dict>) -> Self {
        let table = if dict.has_table(TableId::Cangjie3) {
            TableId::Cangjie3
        } else {
            dict.table_ids().first().copied().unwrap_or(TableId::Cangjie3)
        };
        Engine { dict, table, code: String::new(), commit: String::new() }
    }

    pub fn table(&self) -> TableId {
        self.table
    }

    /// 切換主碼表；詞庫沒有這套碼表時回傳 false 並維持原設定。
    pub fn set_table(&mut self, table: TableId) -> bool {
        if self.dict.has_table(table) {
            self.table = table;
            true
        } else {
            false
        }
    }

    pub fn is_composing(&self) -> bool {
        !self.code.is_empty()
    }

    /// 目前輸入的倉頡碼（ASCII 小寫）。
    pub fn code(&self) -> &str {
        &self.code
    }

    /// 組字區要顯示的文字：字根。
    pub fn preedit(&self) -> String {
        radicals::to_radicals(&self.code)
    }

    /// 待送出的文字；取走後由呼叫端呼叫 [`Engine::clear_commit`]。
    pub fn commit_text(&self) -> &str {
        &self.commit
    }

    pub fn clear_commit(&mut self) {
        self.commit.clear();
    }

    /// 目前碼的候選字，依頻率排序。
    pub fn candidates(&self) -> Vec<&str> {
        if self.code.is_empty() {
            return Vec::new();
        }
        self.dict.lookup(self.table, &self.code).into_iter().map(|c| c.text).collect()
    }

    /// 清掉組字與待送出文字（焦點切換、組字被應用程式終止時呼叫）。
    pub fn reset(&mut self) {
        self.code.clear();
        self.commit.clear();
    }

    fn decide(&self, k: &KeyInput) -> Action {
        if k.ctrl || k.alt {
            return Action::PassThrough;
        }
        let composing = self.is_composing();
        match k.key {
            Key::Letter(c) if c.is_ascii_lowercase() && !k.shift => {
                if self.code.len() < MAX_INPUT_LEN {
                    Action::Append(c)
                } else {
                    Action::Ignore
                }
            }
            _ if !composing => Action::PassThrough,
            Key::Space => {
                if self.candidates().is_empty() {
                    Action::Ignore
                } else {
                    Action::CommitFirst
                }
            }
            Key::Backspace => Action::Pop,
            Key::Escape => Action::Clear,
            Key::Enter => Action::CommitRaw,
            Key::Letter(_) | Key::Other => Action::Ignore,
        }
    }

    /// 這個鍵是否要由輸入法處理（不改變狀態，對應 TSF 的 OnTestKeyDown）。
    pub fn test_key(&self, k: &KeyInput) -> bool {
        self.decide(k) != Action::PassThrough
    }

    /// 處理按鍵；回傳是否吃掉這個鍵。送出的文字可由 [`Engine::commit_text`] 取得。
    pub fn process_key(&mut self, k: &KeyInput) -> bool {
        match self.decide(k) {
            Action::PassThrough => return false,
            Action::Ignore => {}
            Action::Append(c) => self.code.push(c as char),
            Action::Pop => {
                self.code.pop();
            }
            Action::Clear => self.code.clear(),
            Action::CommitFirst => {
                if let Some(first) = self.candidates().first().map(|s| s.to_string()) {
                    self.commit.push_str(&first);
                    self.code.clear();
                }
            }
            Action::CommitRaw => {
                let raw = std::mem::take(&mut self.code);
                self.commit.push_str(&raw);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fcd::tests::sample_dict;

    fn engine() -> Engine {
        Engine::new(Arc::new(sample_dict()))
    }

    fn letter(c: char) -> KeyInput {
        KeyInput::plain(Key::Letter(c as u8))
    }

    fn type_str(e: &mut Engine, s: &str) {
        for c in s.chars() {
            assert!(e.process_key(&letter(c)));
        }
    }

    #[test]
    fn types_a_character() {
        let mut e = engine();
        assert_eq!(e.table(), TableId::Cangjie3);
        type_str(&mut e, "hqi");
        assert!(e.is_composing());
        assert_eq!(e.preedit(), "竹手戈");
        assert_eq!(e.candidates(), ["我"]);
        assert!(e.process_key(&KeyInput::plain(Key::Space)));
        assert_eq!(e.commit_text(), "我");
        assert!(!e.is_composing());
        e.clear_commit();
        assert_eq!(e.commit_text(), "");
    }

    #[test]
    fn first_candidate_by_frequency() {
        let mut e = engine();
        type_str(&mut e, "su");
        e.process_key(&KeyInput::plain(Key::Space));
        assert_eq!(e.commit_text(), "已");
    }

    #[test]
    fn space_without_match_keeps_code() {
        let mut e = engine();
        type_str(&mut e, "zz");
        assert!(e.process_key(&KeyInput::plain(Key::Space)));
        assert_eq!(e.commit_text(), "");
        assert_eq!(e.code(), "zz");
    }

    #[test]
    fn backspace_escape_enter() {
        let mut e = engine();
        type_str(&mut e, "hq");
        assert!(e.process_key(&KeyInput::plain(Key::Backspace)));
        assert_eq!(e.code(), "h");
        assert!(e.process_key(&KeyInput::plain(Key::Escape)));
        assert!(!e.is_composing());
        type_str(&mut e, "abc");
        assert!(e.process_key(&KeyInput::plain(Key::Enter)));
        assert_eq!(e.commit_text(), "abc");
        assert!(!e.is_composing());
    }

    #[test]
    fn passes_keys_through_when_idle() {
        let e = engine();
        for k in [Key::Space, Key::Backspace, Key::Escape, Key::Enter, Key::Other] {
            assert!(!e.test_key(&KeyInput::plain(k)), "{k:?}");
        }
        let mut shift_a = letter('a');
        shift_a.shift = true;
        assert!(!e.test_key(&shift_a));
    }

    #[test]
    fn ctrl_and_alt_always_pass() {
        let mut e = engine();
        type_str(&mut e, "a");
        let mut k = letter('c');
        k.ctrl = true;
        assert!(!e.test_key(&k));
        assert!(!e.process_key(&k));
        k.ctrl = false;
        k.alt = true;
        assert!(!e.process_key(&k));
        assert_eq!(e.code(), "a");
    }

    #[test]
    fn max_five_codes_and_other_keys_eaten_while_composing() {
        let mut e = engine();
        type_str(&mut e, "abcde");
        assert!(e.process_key(&letter('f')));
        assert_eq!(e.code(), "abcde");
        assert!(e.process_key(&KeyInput::plain(Key::Other)));
        let mut shift_a = letter('a');
        shift_a.shift = true;
        assert!(e.process_key(&shift_a));
        assert_eq!(e.code(), "abcde");
    }

    #[test]
    fn test_key_matches_process_key_and_has_no_side_effects() {
        let mut e = engine();
        let keys = [
            letter('h'),
            KeyInput::plain(Key::Other),
            letter('q'),
            KeyInput::plain(Key::Backspace),
            letter('q'),
            letter('i'),
            KeyInput::plain(Key::Space),
            KeyInput::plain(Key::Space),
            KeyInput::plain(Key::Enter),
        ];
        for k in keys {
            let before = (e.code().to_string(), e.commit_text().to_string());
            let t = e.test_key(&k);
            assert_eq!(before, (e.code().to_string(), e.commit_text().to_string()));
            assert_eq!(t, e.process_key(&k), "{k:?}");
        }
        assert_eq!(e.commit_text(), "我");
    }

    #[test]
    fn reset_clears_everything() {
        let mut e = engine();
        type_str(&mut e, "hqi");
        e.process_key(&KeyInput::plain(Key::Space));
        type_str(&mut e, "a");
        e.reset();
        assert!(!e.is_composing());
        assert_eq!(e.commit_text(), "");
    }

    #[test]
    fn switch_table() {
        let mut e = engine();
        assert!(e.set_table(TableId::Cangjie5));
        type_str(&mut e, "su");
        assert!(e.candidates().is_empty());
    }
}
