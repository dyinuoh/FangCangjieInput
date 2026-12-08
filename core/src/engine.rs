// SPDX-License-Identifier: GPL-3.0-or-later
//! 組字狀態機（M1：候選清單、選字、萬用字元、中英與全半形、標點）。
//!
//! 中文模式：
//! - a–z 進入組字（最多 5 碼），組字中可加 `*`、`?` 萬用字元；組字區顯示字根。
//! - 有候選時：數字 1–9 選本頁的字；空白送出反白的字；方向鍵移動反白；
//!   PageUp／PageDown、`-`／`=` 換頁；Home／End 到第一個或最後一個。
//! - 組字中按標點或其他可列印字元：先送出反白的字，再輸出那個字元（頂字）。
//! - Backspace 刪一碼、Esc 清空、Enter 把打到的碼當英文送出。
//! - 沒在組字時：標點輸出中文標點；`` ` `` 開啟符號選單；
//!   全形模式下數字、大寫字母、空白輸出全形，半形模式下放行。
//!
//! 英文模式：全形模式下可列印字元輸出全形，其餘全部放行。
//! Shift+空白在任何模式切換全半形；Ctrl、Alt 組合鍵一律放行。
//! 中英切換（單按 Shift）由文字服務偵測，呼叫 [`Engine::set_mode`]。

use std::sync::Arc;

use crate::fcd::{Dict, TableId};
use crate::punct;
use crate::radicals;

/// 倉頡碼（含萬用字元）的最大長度。
pub const MAX_INPUT_LEN: usize = 5;
/// 每頁候選數。
pub const PAGE_SIZE: usize = 9;
/// 萬用字元查詢最多列出幾個字。
pub const MAX_WILDCARD_RESULTS: usize = 450;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// 可列印的 ASCII 字元（0x21–0x7E），已套用 Shift 與 Caps Lock。
    Char(char),
    Space,
    Backspace,
    Escape,
    Enter,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    /// 其他任何鍵（Tab、Delete、F 鍵…）。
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
    pub fn ch(c: char) -> Self {
        Self::plain(Key::Char(c))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub chinese: bool,
    pub full_width: bool,
}

impl Default for Mode {
    fn default() -> Self {
        Mode { chinese: true, full_width: false }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateItem {
    pub text: String,
    /// 這個字的倉頡碼；符號選單的項目為空字串。
    pub code: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    /// 沒有開啟任何清單（可能正在組字，但目前的碼沒有對應的字）。
    Closed,
    /// 目前倉頡碼的候選字。
    Code,
    /// 符號選單。
    Symbols,
}

/// 一個按鍵造成的動作。先決定、再執行，讓 test_key 不必改變狀態。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    PassThrough,
    Ignore,
    ToggleFullWidth,
    AppendCode(char),
    PopCode,
    ClearAll,
    CommitRawCode,
    /// 送出第 n 個候選（絕對位置），之後再輸出可選的文字。
    CommitCandidate(usize, Option<String>),
    /// 直接輸出文字（標點、全形字元）。
    Output(String),
    MoveHighlight(isize),
    MovePage(isize),
    HighlightTo(usize),
    OpenSymbols,
}

pub struct Engine {
    dict: Arc<Dict>,
    table: TableId,
    mode: Mode,
    code: String,
    candidates: Vec<CandidateItem>,
    highlight: usize,
    panel: Panel,
    commit: String,
}

fn is_wildcard(c: char) -> bool {
    c == '*' || c == '?'
}

impl Engine {
    pub fn new(dict: Arc<Dict>) -> Self {
        let table = if dict.has_table(TableId::Cangjie3) {
            TableId::Cangjie3
        } else {
            dict.table_ids().first().copied().unwrap_or(TableId::Cangjie3)
        };
        Engine {
            dict,
            table,
            mode: Mode::default(),
            code: String::new(),
            candidates: Vec::new(),
            highlight: 0,
            panel: Panel::Closed,
            commit: String::new(),
        }
    }

    pub fn table(&self) -> TableId {
        self.table
    }

    /// 切換主碼表；詞庫沒有這套碼表時回傳 false 並維持原設定。
    pub fn set_table(&mut self, table: TableId) -> bool {
        if !self.dict.has_table(table) {
            return false;
        }
        self.table = table;
        self.refresh_candidates();
        true
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// 設定中英與全半形。切到英文時，打到一半的碼當英文送出。
    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode.chinese && !mode.chinese {
            if !self.code.is_empty() {
                let raw = std::mem::take(&mut self.code);
                self.commit.push_str(&raw);
            }
            self.close_panel();
        }
        self.mode = mode;
    }

    /// 正在組字或開著符號選單（文字服務據此決定是否維持組字區）。
    pub fn is_composing(&self) -> bool {
        !self.code.is_empty() || self.panel == Panel::Symbols
    }

    /// 目前輸入的倉頡碼（ASCII 小寫與萬用字元）。
    pub fn code(&self) -> &str {
        &self.code
    }

    /// 組字區要顯示的文字：字根；符號選單開啟時為「符」。
    pub fn preedit(&self) -> String {
        if self.panel == Panel::Symbols {
            "符".to_string()
        } else {
            radicals::to_radicals(&self.code)
        }
    }

    /// 待送出的文字；取走後由呼叫端呼叫 [`Engine::clear_commit`]。
    pub fn commit_text(&self) -> &str {
        &self.commit
    }

    pub fn clear_commit(&mut self) {
        self.commit.clear();
    }

    /// 候選清單是否該顯示。
    pub fn candidates_visible(&self) -> bool {
        self.panel != Panel::Closed && !self.candidates.is_empty()
    }

    /// 全部候選（不只目前這頁）。
    pub fn candidates(&self) -> &[CandidateItem] {
        if self.panel == Panel::Closed {
            &[]
        } else {
            &self.candidates
        }
    }

    /// 反白候選的絕對位置。
    pub fn highlight(&self) -> usize {
        self.highlight
    }

    /// 目前這頁的起點與長度。
    pub fn page(&self) -> (usize, usize) {
        let n = self.candidates().len();
        let start = self.highlight / PAGE_SIZE * PAGE_SIZE;
        (start.min(n), (n.saturating_sub(start)).min(PAGE_SIZE))
    }

    /// 候選的提示文字：該字的倉頡字根（例如「竹手戈」）。
    pub fn candidate_comment(&self, index: usize) -> String {
        self.candidates()
            .get(index)
            .map(|c| radicals::to_radicals(&c.code))
            .unwrap_or_default()
    }

    /// 清掉組字、清單與待送出文字（焦點切換、組字被應用程式終止時呼叫）。模式不變。
    pub fn reset(&mut self) {
        self.code.clear();
        self.commit.clear();
        self.close_panel();
    }

    /// 以滑鼠或 UILess 介面選定第 index 個候選。成功回傳 true。
    pub fn select_candidate(&mut self, index: usize) -> bool {
        if index < self.candidates().len() {
            self.apply(Action::CommitCandidate(index, None));
            true
        } else {
            false
        }
    }

    /// 移動反白到第 index 個候選（UILess 介面用）。
    pub fn set_highlight(&mut self, index: usize) -> bool {
        if index < self.candidates().len() {
            self.highlight = index;
            true
        } else {
            false
        }
    }

    fn close_panel(&mut self) {
        self.panel = Panel::Closed;
        self.candidates.clear();
        self.highlight = 0;
    }

    fn refresh_candidates(&mut self) {
        if self.panel == Panel::Symbols {
            return;
        }
        self.candidates.clear();
        self.highlight = 0;
        if self.code.is_empty() {
            self.panel = Panel::Closed;
            return;
        }
        if self.code.chars().any(is_wildcard) {
            self.candidates = self
                .dict
                .search(self.table, &self.code, MAX_WILDCARD_RESULTS)
                .into_iter()
                .map(|m| CandidateItem { text: m.text.to_string(), code: m.code })
                .collect();
        } else {
            self.candidates = self
                .dict
                .lookup(self.table, &self.code)
                .into_iter()
                .map(|c| CandidateItem { text: c.text.to_string(), code: self.code.clone() })
                .collect();
        }
        self.panel = if self.candidates.is_empty() { Panel::Closed } else { Panel::Code };
    }

    /// 不在組字時，一個可列印字元要輸出什麼；None 表示放行。
    fn idle_output(&self, c: char) -> Option<String> {
        if self.mode.chinese {
            if let Some(p) = punct::chinese_punct(c) {
                return Some(p.to_string());
            }
            if !c.is_ascii_alphanumeric() {
                // 其他標點在中文模式一律全形。
                return Some(punct::to_full_width(c).to_string());
            }
        }
        if self.mode.full_width {
            Some(punct::to_full_width(c).to_string())
        } else {
            None
        }
    }

    fn decide(&self, k: &KeyInput) -> Action {
        if k.ctrl || k.alt {
            return Action::PassThrough;
        }
        if k.key == Key::Space && k.shift {
            return Action::ToggleFullWidth;
        }
        if !self.mode.chinese {
            return match k.key {
                Key::Char(c) => self.idle_output(c).map_or(Action::PassThrough, Action::Output),
                Key::Space if self.mode.full_width => Action::Output("\u{3000}".into()),
                _ => Action::PassThrough,
            };
        }

        let composing = self.is_composing();
        let has_cands = self.candidates_visible();
        let n = self.candidates().len();

        if !composing {
            return match k.key {
                Key::Char(c) if c.is_ascii_lowercase() => Action::AppendCode(c),
                Key::Char('`') => Action::OpenSymbols,
                Key::Char(c) => self.idle_output(c).map_or(Action::PassThrough, Action::Output),
                Key::Space if self.mode.full_width => Action::Output("\u{3000}".into()),
                _ => Action::PassThrough,
            };
        }

        let symbols = self.panel == Panel::Symbols;
        let (page_start, page_len) = self.page();
        match k.key {
            Key::Char(c @ '1'..='9') if has_cands => {
                let i = (c as usize) - ('1' as usize);
                if i < page_len {
                    Action::CommitCandidate(page_start + i, None)
                } else {
                    Action::Ignore
                }
            }
            Key::Char(c) if !symbols && (c.is_ascii_lowercase() || is_wildcard(c)) => {
                if self.code.len() < MAX_INPUT_LEN {
                    Action::AppendCode(c)
                } else {
                    Action::Ignore
                }
            }
            Key::Char('-') if has_cands => Action::MovePage(-1),
            Key::Char('=') if has_cands => Action::MovePage(1),
            Key::Char(c) if has_cands && !symbols && !c.is_ascii_alphanumeric() => {
                // 頂字：送出反白的字，再輸出標點。
                Action::CommitCandidate(self.highlight, self.idle_output(c))
            }
            Key::Char(_) => Action::Ignore,
            Key::Space if has_cands => Action::CommitCandidate(self.highlight, None),
            Key::Space => Action::Ignore,
            Key::Enter if symbols && has_cands => Action::CommitCandidate(self.highlight, None),
            Key::Enter => Action::CommitRawCode,
            Key::Backspace if symbols => Action::ClearAll,
            Key::Backspace => Action::PopCode,
            Key::Escape => Action::ClearAll,
            Key::Up | Key::Left if has_cands => Action::MoveHighlight(-1),
            Key::Down | Key::Right if has_cands => Action::MoveHighlight(1),
            Key::PageUp if has_cands => Action::MovePage(-1),
            Key::PageDown if has_cands => Action::MovePage(1),
            Key::Home if has_cands => Action::HighlightTo(0),
            Key::End if has_cands => Action::HighlightTo(n - 1),
            _ => Action::Ignore,
        }
    }

    fn apply(&mut self, action: Action) {
        let n = self.candidates().len();
        match action {
            Action::PassThrough | Action::Ignore => {}
            Action::ToggleFullWidth => self.mode.full_width = !self.mode.full_width,
            Action::AppendCode(c) => {
                self.code.push(c);
                self.refresh_candidates();
            }
            Action::PopCode => {
                self.code.pop();
                self.refresh_candidates();
            }
            Action::ClearAll => {
                self.code.clear();
                self.close_panel();
            }
            Action::CommitRawCode => {
                let raw = std::mem::take(&mut self.code);
                self.commit.push_str(&raw);
                self.close_panel();
            }
            Action::CommitCandidate(i, then) => {
                if let Some(c) = self.candidates().get(i) {
                    let text = c.text.clone();
                    self.commit.push_str(&text);
                    self.code.clear();
                    self.close_panel();
                    if let Some(t) = then {
                        self.commit.push_str(&t);
                    }
                }
            }
            Action::Output(s) => self.commit.push_str(&s),
            Action::MoveHighlight(d) => {
                if n > 0 {
                    self.highlight = (self.highlight as isize + d).clamp(0, n as isize - 1) as usize;
                }
            }
            Action::MovePage(d) => {
                if n > 0 {
                    let pages = n.div_ceil(PAGE_SIZE) as isize;
                    let page = (self.highlight / PAGE_SIZE) as isize + d;
                    // 換頁循環：最後一頁再往後回到第一頁。
                    let page = page.rem_euclid(pages) as usize;
                    self.highlight = page * PAGE_SIZE;
                }
            }
            Action::HighlightTo(i) => {
                if i < n {
                    self.highlight = i;
                }
            }
            Action::OpenSymbols => {
                self.panel = Panel::Symbols;
                self.candidates = punct::SYMBOLS
                    .iter()
                    .map(|s| CandidateItem { text: s.to_string(), code: String::new() })
                    .collect();
                self.highlight = 0;
            }
        }
    }

    /// 這個鍵是否要由輸入法處理（不改變狀態，對應 TSF 的 OnTestKeyDown）。
    pub fn test_key(&self, k: &KeyInput) -> bool {
        self.decide(k) != Action::PassThrough
    }

    /// 處理按鍵；回傳是否吃掉這個鍵。送出的文字可由 [`Engine::commit_text`] 取得。
    pub fn process_key(&mut self, k: &KeyInput) -> bool {
        let action = self.decide(k);
        if action == Action::PassThrough {
            return false;
        }
        self.apply(action);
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

    fn type_str(e: &mut Engine, s: &str) {
        for c in s.chars() {
            assert!(e.process_key(&KeyInput::ch(c)), "{c}");
        }
    }

    fn key(e: &mut Engine, k: Key) -> bool {
        e.process_key(&KeyInput::plain(k))
    }

    fn take(e: &mut Engine) -> String {
        let s = e.commit_text().to_string();
        e.clear_commit();
        s
    }

    fn texts(e: &Engine) -> Vec<&str> {
        e.candidates().iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn types_a_character() {
        let mut e = engine();
        type_str(&mut e, "hqi");
        assert_eq!(e.preedit(), "竹手戈");
        assert!(e.candidates_visible());
        assert_eq!(texts(&e), ["我"]);
        assert_eq!(e.candidate_comment(0), "竹手戈");
        assert!(key(&mut e, Key::Space));
        assert_eq!(take(&mut e), "我");
        assert!(!e.is_composing());
        assert!(!e.candidates_visible());
    }

    #[test]
    fn candidates_update_while_typing() {
        let mut e = engine();
        type_str(&mut e, "s");
        assert!(!e.candidates_visible());
        type_str(&mut e, "u");
        assert_eq!(texts(&e), ["已", "己", "巳"]);
        type_str(&mut e, "x");
        assert!(!e.candidates_visible());
        key(&mut e, Key::Backspace);
        assert_eq!(texts(&e).len(), 3);
    }

    #[test]
    fn digit_selects_on_page() {
        let mut e = engine();
        type_str(&mut e, "su");
        assert!(e.process_key(&KeyInput::ch('2')));
        assert_eq!(take(&mut e), "己");
        type_str(&mut e, "su");
        // 本頁只有 3 個，按 5 不動作但吃掉。
        assert!(e.process_key(&KeyInput::ch('5')));
        assert_eq!(e.commit_text(), "");
        assert!(e.is_composing());
    }

    #[test]
    fn arrows_move_highlight_and_space_commits_it() {
        let mut e = engine();
        type_str(&mut e, "su");
        key(&mut e, Key::Down);
        key(&mut e, Key::Right);
        key(&mut e, Key::Right); // 已在最後，停住。
        assert_eq!(e.highlight(), 2);
        key(&mut e, Key::Up);
        assert_eq!(e.highlight(), 1);
        key(&mut e, Key::End);
        assert_eq!(e.highlight(), 2);
        key(&mut e, Key::Home);
        key(&mut e, Key::Right);
        key(&mut e, Key::Space);
        assert_eq!(take(&mut e), "己");
    }

    #[test]
    fn wildcard_lists_matches() {
        let mut e = engine();
        type_str(&mut e, "o*");
        assert_eq!(e.preedit(), "人*");
        assert_eq!(texts(&e), ["們", "什", "午"]);
        assert_eq!(e.candidate_comment(0), "人日弓");
        type_str(&mut e, "3");
        assert_eq!(take(&mut e), "午");
        type_str(&mut e, "h?i");
        assert_eq!(texts(&e), ["我"]);
    }

    #[test]
    fn wildcard_not_at_start() {
        let mut e = engine();
        // 沒在組字時 * 與 ? 是標點。
        assert!(e.process_key(&KeyInput::ch('?')));
        assert_eq!(take(&mut e), "？");
        assert!(e.process_key(&KeyInput::ch('*')));
        assert_eq!(take(&mut e), "＊");
    }

    #[test]
    fn paging() {
        let mut e = engine();
        e.process_key(&KeyInput::ch('`'));
        assert!(e.candidates_visible());
        assert_eq!(e.preedit(), "符");
        assert_eq!(e.page(), (0, 9));
        key(&mut e, Key::PageDown);
        assert_eq!(e.page().0, 9);
        e.process_key(&KeyInput::ch('='));
        assert_eq!(e.page().0, 18);
        e.process_key(&KeyInput::ch('-'));
        key(&mut e, Key::PageUp);
        assert_eq!(e.page().0, 0);
        // 第一頁再往前，循環到最後一頁。
        key(&mut e, Key::PageUp);
        let n = punct::SYMBOLS.len();
        assert_eq!(e.page().0, (n - 1) / PAGE_SIZE * PAGE_SIZE);
        // 跨頁移動反白。
        key(&mut e, Key::Home);
        for _ in 0..9 {
            key(&mut e, Key::Down);
        }
        assert_eq!(e.page().0, 9);
    }

    #[test]
    fn symbol_menu() {
        let mut e = engine();
        e.process_key(&KeyInput::ch('`'));
        e.process_key(&KeyInput::ch('3'));
        assert_eq!(take(&mut e), "。");
        assert!(!e.is_composing());
        e.process_key(&KeyInput::ch('`'));
        // 符號選單中字母不會開始組字。
        assert!(e.process_key(&KeyInput::ch('a')));
        assert_eq!(e.code(), "");
        key(&mut e, Key::Escape);
        assert!(!e.is_composing());
        e.process_key(&KeyInput::ch('`'));
        key(&mut e, Key::Backspace);
        assert!(!e.is_composing());
        e.process_key(&KeyInput::ch('`'));
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "，");
    }

    #[test]
    fn punctuation_commits_highlight_first() {
        let mut e = engine();
        type_str(&mut e, "hqi");
        assert!(e.process_key(&KeyInput::ch(',')));
        assert_eq!(take(&mut e), "我，");
        // 沒有候選時標點被吃掉、不輸出。
        type_str(&mut e, "zz");
        assert!(e.process_key(&KeyInput::ch(',')));
        assert_eq!(take(&mut e), "");
        assert_eq!(e.code(), "zz");
    }

    #[test]
    fn idle_chinese_punctuation_and_passthrough() {
        let mut e = engine();
        for (c, out) in [(',', "，"), ('.', "。"), ('[', "「"), ('^', "……"), ('@', "＠")] {
            assert!(e.process_key(&KeyInput::ch(c)));
            assert_eq!(take(&mut e), out);
        }
        // 半形模式：數字、大寫、空白放行。
        for k in [KeyInput::ch('1'), KeyInput::ch('A'), KeyInput::plain(Key::Space)] {
            assert!(!e.test_key(&k));
        }
        for k in [Key::Space, Key::Backspace, Key::Escape, Key::Enter, Key::Up, Key::Other] {
            assert!(!e.test_key(&KeyInput::plain(k)), "{k:?}");
        }
    }

    #[test]
    fn full_width_toggle() {
        let mut e = engine();
        let shift_space = KeyInput { key: Key::Space, shift: true, ctrl: false, alt: false };
        assert!(e.process_key(&shift_space));
        assert!(e.mode().full_width);
        e.process_key(&KeyInput::ch('A'));
        e.process_key(&KeyInput::ch('1'));
        key(&mut e, Key::Space);
        assert_eq!(take(&mut e), "Ａ１\u{3000}");
        // 組字中切換不影響組字。
        type_str(&mut e, "hq");
        e.process_key(&shift_space);
        assert!(!e.mode().full_width);
        assert_eq!(e.code(), "hq");
    }

    #[test]
    fn english_mode() {
        let mut e = engine();
        e.set_mode(Mode { chinese: false, full_width: false });
        for k in [KeyInput::ch('a'), KeyInput::ch(','), KeyInput::ch('`'), KeyInput::plain(Key::Space)] {
            assert!(!e.test_key(&k), "{k:?}");
        }
        e.set_mode(Mode { chinese: false, full_width: true });
        e.process_key(&KeyInput::ch('a'));
        e.process_key(&KeyInput::ch(','));
        assert_eq!(take(&mut e), "ａ，");
        assert!(!e.test_key(&KeyInput::plain(Key::Enter)));
    }

    #[test]
    fn switching_to_english_commits_raw_code() {
        let mut e = engine();
        type_str(&mut e, "hq");
        e.set_mode(Mode { chinese: false, full_width: false });
        assert_eq!(take(&mut e), "hq");
        assert!(!e.is_composing());
        e.set_mode(Mode::default());
        e.process_key(&KeyInput::ch('`'));
        e.set_mode(Mode { chinese: false, full_width: false });
        assert!(!e.is_composing());
        assert_eq!(take(&mut e), "");
    }

    #[test]
    fn backspace_escape_enter() {
        let mut e = engine();
        type_str(&mut e, "hq");
        key(&mut e, Key::Backspace);
        assert_eq!(e.code(), "h");
        key(&mut e, Key::Escape);
        assert!(!e.is_composing());
        type_str(&mut e, "abc");
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "abc");
    }

    #[test]
    fn uppercase_while_composing_is_ignored() {
        let mut e = engine();
        type_str(&mut e, "hq");
        assert!(e.process_key(&KeyInput::ch('A')));
        assert_eq!(e.code(), "hq");
    }

    #[test]
    fn ctrl_and_alt_always_pass() {
        let mut e = engine();
        type_str(&mut e, "a");
        let mut k = KeyInput::ch('c');
        k.ctrl = true;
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
        assert!(e.process_key(&KeyInput::ch('f')));
        assert_eq!(e.code(), "abcde");
        assert!(key(&mut e, Key::Other));
        assert!(key(&mut e, Key::Left));
        assert_eq!(e.code(), "abcde");
    }

    #[test]
    fn select_and_highlight_api() {
        let mut e = engine();
        type_str(&mut e, "su");
        assert!(e.set_highlight(2));
        assert!(!e.set_highlight(3));
        assert_eq!(e.highlight(), 2);
        assert!(!e.select_candidate(9));
        assert!(e.select_candidate(1));
        assert_eq!(take(&mut e), "己");
    }

    #[test]
    fn test_key_matches_process_key_and_has_no_side_effects() {
        let mut e = engine();
        let keys = [
            KeyInput::ch('h'),
            KeyInput::plain(Key::Other),
            KeyInput::ch('q'),
            KeyInput::plain(Key::Backspace),
            KeyInput::ch('q'),
            KeyInput::ch('i'),
            KeyInput::plain(Key::Down),
            KeyInput::ch(','),
            KeyInput::plain(Key::Space),
            KeyInput::ch('`'),
            KeyInput::plain(Key::PageDown),
            KeyInput::ch('1'),
            KeyInput::ch('1'),
            KeyInput::plain(Key::Enter),
        ];
        for k in keys {
            let before = (e.code().to_string(), e.commit_text().to_string(), e.highlight());
            let t = e.test_key(&k);
            assert_eq!(before, (e.code().to_string(), e.commit_text().to_string(), e.highlight()));
            assert_eq!(t, e.process_key(&k), "{k:?}");
        }
        assert_eq!(e.commit_text(), "我，「");
    }

    #[test]
    fn reset_clears_everything_but_mode() {
        let mut e = engine();
        e.set_mode(Mode { chinese: true, full_width: true });
        type_str(&mut e, "hqi");
        key(&mut e, Key::Space);
        type_str(&mut e, "su");
        e.reset();
        assert!(!e.is_composing());
        assert!(!e.candidates_visible());
        assert_eq!(e.commit_text(), "");
        assert!(e.mode().full_width);
    }

    #[test]
    fn switch_table() {
        let mut e = engine();
        assert!(e.set_table(TableId::Cangjie5));
        type_str(&mut e, "su");
        assert!(!e.candidates_visible());
    }
}
