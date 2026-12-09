// SPDX-License-Identifier: GPL-3.0-or-later
//! 符號表（按 `` ` `` 開啟）：分類分頁、分類清單、所有符號（依區塊）、emoji 變體、搜尋與碼位輸入。
//! 詳細規則見 docs/design/符號表規劃-v0.2.md。
//!
//! 這是 [`super`]（引擎）的子模組，直接操作引擎的狀態。
//!
//! - 開啟時停在「最近使用」：最近選過的符號，後接原本的常用符號（[`punct::SYMBOLS`]）。
//! - Tab／Shift+Tab 換分類；再按一次 `` ` `` 列出所有分類，數字鍵跳過去。
//! - 小寫字母以倉頡碼打關鍵字的字，列出名稱或關鍵字含那個字的符號；Tab 確定這個字、再打下一個字（交集）。
//! - `'` 開始英文搜尋；Shift+U 開始碼位輸入（`U2603` → ☃）。
//! - emoji 有膚色或方向變體時，→ 展開變體，← 回去。
//! - 系統字型畫不出來的符號一律不列（由文字服務提供檢查函式，見 [`Engine::set_render_check`]）。

use std::collections::HashMap;

use super::{Action, CandidateItem, CandidateKind, Engine, Key, KeyInput, Panel, Segment};
use crate::fcd::Dict;
use crate::punct;
use crate::radicals;
use crate::symbols::{self as sym, FLAG_EMOJI, FLAG_VARIANTS, KIND_BLOCK};

/// 最近使用最多記幾個。
/// 搜尋結果最多列幾個。
const MAX_SEARCH_RESULTS: usize = 450;
/// 倉頡碼搜尋時，一個碼最多試幾個字。
const SEARCH_CHAR_TRIES: usize = 3;

/// 文字服務提供的檢查：這段文字系統字型畫不畫得出來。
pub type RenderCheck = Box<dyn Fn(&str) -> bool>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TabKind {
    Recent,
    Category(u16),
    AllSymbols,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tab {
    pub name: String,
    pub kind: TabKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum View {
    /// 目前分頁的內容（「所有符號」分頁是區塊清單）。
    Tab,
    /// 所有分類的清單。
    CategoryList,
    /// 「所有符號」中的一個區塊。
    Block(u16, String),
    /// 一個 emoji 的變體；回去時回到原本的畫面、反白原本的位置。
    Variants(String, usize, Box<View>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Search {
    None,
    /// 倉頡碼搜尋：已確定的關鍵字與正在打的碼。
    Zh { terms: Vec<String>, code: String },
    /// 英文搜尋。
    En(String),
    /// 碼位輸入（十六進位）。
    CodePoint(String),
}

/// 符號表裡的動作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SymAction {
    NextTab(isize),
    ToggleCategoryList,
    Back,
    SearchPush(char),
    SearchPop,
    SearchClear,
    StartEnglish,
    StartCodePoint,
    ConfirmTerm,
    OpenVariants,
}

#[derive(Default)]
pub(crate) struct SymbolState {
    pub tabs: Vec<Tab>,
    pub tab: usize,
    pub view: Option<View>,
    pub search: Option<Search>,
    /// 膚色、方向變體 → 基本形（第一次開啟符號表時從詞庫建立）。
    pub bases: HashMap<String, String>,
    pub render_check: Option<RenderCheck>,
    pub render_cache: HashMap<String, bool>,
    /// 符號 → 旗標（第一次開啟符號表時從詞庫建立）。
    pub flags: HashMap<String, u32>,
    /// 系統 emoji 字型支援到的 emoji 版本×10（第一次用到時以探測字判斷）。
    pub emoji_max: Option<u32>,
}

impl SymbolState {
    fn view(&self) -> &View {
        self.view.as_ref().unwrap_or(&View::Tab)
    }

    fn search(&self) -> &Search {
        self.search.as_ref().unwrap_or(&Search::None)
    }

    fn searching(&self) -> bool {
        !matches!(self.search(), Search::None)
    }
}

/// 分頁：最近使用、各精選與 emoji 分類、所有符號。
fn build_tabs(dict: &Dict) -> Vec<Tab> {
    let mut tabs = vec![Tab { name: "最近使用".into(), kind: TabKind::Recent }];
    let cats = sym::categories(dict);
    for c in cats.iter().filter(|c| c.kind != KIND_BLOCK) {
        tabs.push(Tab { name: c.name.to_string(), kind: TabKind::Category(c.id) });
    }
    if cats.iter().any(|c| c.kind == KIND_BLOCK) {
        tabs.push(Tab { name: "所有符號".into(), kind: TabKind::AllSymbols });
    }
    tabs
}

/// 序列裡的膚色：所有膚色修飾字（U+1F3FB–1F3FF）都相同時回傳 1–5；沒有或不一致時回傳 None。
fn skin_tone_of(s: &str) -> Option<u8> {
    let mut tone = None;
    for c in s.chars() {
        if ('\u{1F3FB}'..='\u{1F3FF}').contains(&c) {
            let t = (c as u32 - 0x1F3FA) as u8;
            if tone.is_some_and(|x| x != t) {
                return None;
            }
            tone = Some(t);
        }
    }
    tone
}

fn symbol_item(text: &str, flags: u32) -> CandidateItem {
    CandidateItem { text: text.to_string(), code: String::new(), kind: CandidateKind::Symbol, freq: flags }
}

/// 分類清單與區塊清單的項目：code 放分頁序號或區塊代號（十六進位）。
fn category_item(name: &str, code: String) -> CandidateItem {
    CandidateItem { text: name.to_string(), code, kind: CandidateKind::Category, freq: 0 }
}

impl Engine {
    /// 設定字型檢查：回傳 false 的符號不列出。沒設定時全部列出（測試、無字型資訊時）。
    pub fn set_render_check(&mut self, check: Option<RenderCheck>) {
        self.sym.render_check = check;
        self.sym.render_cache.clear();
        self.sym.emoji_max = None;
    }

    /// 最近使用的符號（新的在前）：這個程式用過的，加上使用者快照裡其他程式用過的。
    pub fn recent_symbols(&self) -> Vec<String> {
        self.user.recent_symbols()
    }

    /// 偏好膚色：0 是預設的黃色，1–5 由淺到深。
    pub fn skin_tone(&self) -> u8 {
        self.user.skin_tone()
    }

    /// 列表裡的一個符號：有膚色變體的 emoji 換成偏好膚色。
    /// 換過的與本身就是變體的，code 記著基本形，按 → 仍可展開全部變體。
    fn sym_item(&self, s: &str) -> CandidateItem {
        let f = self.sym_flags(s);
        if let Some(base) = self.sym.bases.get(s) {
            let mut c = symbol_item(s, f | FLAG_VARIANTS);
            c.code = base.clone();
            return c;
        }
        let tone = self.user.skin_tone();
        if f & FLAG_VARIANTS != 0 && tone > 0 {
            if let Some(t) = self.toned(s, tone) {
                let mut c = symbol_item(&t, self.sym_flags(&t) | FLAG_VARIANTS);
                c.code = s.to_string();
                return c;
            }
        }
        symbol_item(s, f)
    }

    /// 基本形的某個膚色版本：所有膚色修飾字都是這個膚色的第一個變體（雙人 emoji 取兩人同膚色）。
    fn toned(&self, base: &str, tone: u8) -> Option<String> {
        sym::variants(&self.dict, base).into_iter().map(|(v, _)| v).find(|v| skin_tone_of(v) == Some(tone)).map(str::to_string)
    }

    fn sym_flags(&self, s: &str) -> u32 {
        self.sym.flags.get(s).copied().unwrap_or(0)
    }

    fn renderable(&mut self, s: &str) -> bool {
        let Some(check) = &self.sym.render_check else { return true };
        if let Some(&ok) = self.sym.render_cache.get(s) {
            return ok;
        }
        let ok = check(s);
        self.sym.render_cache.insert(s.to_string(), ok);
        ok
    }

    /// 系統 emoji 字型支援到的版本：各版本的探測字依序檢查，第一個畫不出來的版本之前為止。
    fn emoji_max(&mut self) -> u32 {
        if let Some(v) = self.sym.emoji_max {
            return v;
        }
        let mut max = 255;
        if self.sym.render_check.is_some() {
            let probes: Vec<(u32, String)> =
                sym::probes(&self.dict).into_iter().map(|(v, s)| (v, s.to_string())).collect();
            for (v, s) in probes {
                if !self.renderable(&s) {
                    max = v.saturating_sub(1);
                    break;
                }
            }
        }
        self.sym.emoji_max = Some(max);
        max
    }

    /// 符號畫不畫得出來：emoji 先看版本，再交給文字服務的字型檢查。
    fn renderable_item(&mut self, s: &str, flags: u32) -> bool {
        if flags & FLAG_EMOJI != 0 && sym::emoji_version(flags) > self.emoji_max() {
            return false;
        }
        // 國旗（兩個區域指示符）：Windows 的 emoji 字型只畫得出兩個字母，視為畫不出來。
        if s.chars().filter(|c| ('\u{1F1E6}'..='\u{1F1FF}').contains(c)).count() >= 2 {
            return false;
        }
        self.renderable(s)
    }

    fn filter_renderable(&mut self, items: Vec<CandidateItem>) -> Vec<CandidateItem> {
        items.into_iter().filter(|c| c.kind != CandidateKind::Symbol || self.renderable_item(&c.text, c.freq)).collect()
    }

    /// 符號表標頭：分頁名稱（以 Tab 分隔）與目前分頁；不在分頁畫面時是一個標題。
    pub fn symbol_header(&self) -> Option<(Vec<String>, usize)> {
        if self.panel != Panel::Symbols {
            return None;
        }
        let title = |s: String| Some((vec![s], 0));
        match (self.sym.search(), self.sym.view()) {
            (Search::Zh { .. }, _) | (Search::En(_), _) => title("搜尋".into()),
            (Search::CodePoint(_), _) => title("碼位".into()),
            (Search::None, View::CategoryList) => title("全部分類".into()),
            (Search::None, View::Block(_, name)) => title(format!("所有符號：{name}")),
            (Search::None, View::Variants(base, _, _)) => title(format!("{base} 的變體")),
            (Search::None, View::Tab) => Some((self.sym.tabs.iter().map(|t| t.name.clone()).collect(), self.sym.tab)),
        }
    }

    /// 開啟符號表，停在「最近使用」。
    pub(super) fn open_symbols(&mut self) {
        if self.sym.tabs.is_empty() {
            self.sym.tabs = build_tabs(&self.dict);
            for (k, f) in self.dict.text_entries(sym::LIST_ID) {
                if let Some(s) = k.get(7..) {
                    self.sym.flags.insert(s.to_string(), f);
                }
            }
            // 變體表的鍵是「基本形 Tab 序號（兩位十六進位）變體」。
            for (k, f) in self.dict.text_entries(sym::VAR_ID) {
                if let Some((base, rest)) = k.split_once('\t') {
                    if let Some(v) = rest.get(2..) {
                        self.sym.flags.entry(v.to_string()).or_insert(f);
                        self.sym.bases.insert(v.to_string(), base.to_string());
                    }
                }
            }
        }
        self.sym.tab = 0;
        self.sym.view = Some(View::Tab);
        self.sym.search = None;
        self.panel = Panel::Symbols;
        self.refresh_symbols(0);
    }

    pub(super) fn reset_symbols(&mut self) {
        self.sym.view = None;
        self.sym.search = None;
    }

    /// 符號表目前的游標處文字（組字區顯示）。
    pub(super) fn symbol_input_display(&self) -> String {
        match self.sym.search() {
            Search::None => "符".to_string(),
            Search::Zh { terms, code } => {
                let mut s = String::from("符");
                for t in terms {
                    s.push_str(t);
                }
                match self.search_char(code) {
                    Some(c) => s.push_str(&c),
                    None => s.push_str(&radicals::to_radicals(code)),
                }
                s
            }
            Search::En(q) => format!("符'{q}"),
            Search::CodePoint(h) => format!("符U+{}", h.to_uppercase()),
        }
    }

    /// 倉頡碼對應、搜尋得到結果的第一個字（最多試前幾個字）；都沒結果時用第一個字。
    fn search_char(&self, code: &str) -> Option<String> {
        if code.is_empty() {
            return None;
        }
        let chars: Vec<String> = self
            .code_candidates(code)
            .into_iter()
            .filter(|c| c.kind == CandidateKind::Char && c.text.chars().count() == 1)
            .take(SEARCH_CHAR_TRIES)
            .map(|c| c.text)
            .collect();
        let first = chars.first().cloned();
        chars.into_iter().find(|c| !sym::search_zh(&self.dict, &[c.as_str()]).is_empty()).or(first)
    }

    fn tab_items(&mut self) -> Vec<CandidateItem> {
        let Some(tab) = self.sym.tabs.get(self.sym.tab).cloned() else { return Vec::new() };
        match tab.kind {
            TabKind::Recent => {
                let mut v: Vec<String> = self.user.recent_symbols();
                for s in punct::SYMBOLS {
                    if !v.iter().any(|x| x == s) {
                        v.push(s.to_string());
                    }
                }
                v.iter().map(|s| self.sym_item(s)).collect()
            }
            TabKind::Category(id) => {
                sym::category_symbols(&self.dict, id).into_iter().map(|(s, _)| self.sym_item(s)).collect()
            }
            TabKind::AllSymbols => {
                let blocks: Vec<(u16, String)> = sym::categories(&self.dict)
                    .into_iter()
                    .filter(|c| c.kind == KIND_BLOCK)
                    .map(|c| (c.id, c.name.to_string()))
                    .collect();
                let mut out = Vec::new();
                for (id, name) in blocks {
                    let syms: Vec<(String, u32)> =
                        sym::category_symbols(&self.dict, id).into_iter().map(|(s, f)| (s.to_string(), f)).collect();
                    // 整個區塊都畫不出來就不列。
                    if syms.iter().any(|(s, f)| self.renderable_item(s, *f)) {
                        out.push(category_item(&name, format!("{id:03x}")));
                    }
                }
                out
            }
        }
    }

    fn search_items(&mut self) -> Vec<CandidateItem> {
        let results: Vec<String> = match self.sym.search().clone() {
            Search::None => return Vec::new(),
            Search::Zh { terms, code } => {
                let mut t = terms;
                if let Some(c) = self.search_char(&code) {
                    t.push(c);
                }
                let refs: Vec<&str> = t.iter().map(String::as_str).collect();
                sym::search_zh(&self.dict, &refs).into_iter().map(str::to_string).collect()
            }
            Search::En(q) => sym::search_en(&self.dict, &q).into_iter().map(str::to_string).collect(),
            Search::CodePoint(h) => {
                // 碼位輸入是明確的要求：畫不出來也列出，頁尾提示。
                let Some(c) = sym::from_code_point(&h) else { return Vec::new() };
                let s = c.to_string();
                let f = self.sym_flags(&s);
                let ok = self.renderable_item(&s, f);
                self.sym.render_cache.insert(s.clone(), ok);
                return vec![symbol_item(&s, f)];
            }
        };
        // 最近用過的排前面。
        let mut v: Vec<CandidateItem> = Vec::new();
        let recent = self.user.recent_symbols();
        let mut rest: Vec<CandidateItem> = Vec::new();
        for s in results {
            let item = self.sym_item(&s);
            if recent.contains(&item.text) {
                v.push(item);
            } else {
                rest.push(item);
            }
        }
        v.sort_by_key(|c| recent.iter().position(|r| *r == c.text));
        v.extend(rest);
        let mut out = Vec::new();
        for c in v {
            if self.renderable_item(&c.text, c.freq) {
                out.push(c);
                if out.len() >= MAX_SEARCH_RESULTS {
                    break;
                }
            }
        }
        out
    }

    /// 依目前的分頁、畫面與搜尋重建候選；反白移到 `highlight`（超出時到最後一個）。
    pub(super) fn refresh_symbols(&mut self, highlight: usize) {
        let items = if self.sym.searching() {
            self.search_items()
        } else {
            match self.sym.view().clone() {
                View::Tab => {
                    let v = self.tab_items();
                    self.filter_renderable(v)
                }
                View::CategoryList => {
                    self.sym.tabs.iter().enumerate().map(|(i, t)| category_item(&t.name, i.to_string())).collect()
                }
                View::Block(id, _) => {
                    let v = sym::category_symbols(&self.dict, id).into_iter().map(|(s, _)| self.sym_item(s)).collect();
                    self.filter_renderable(v)
                }
                View::Variants(base, _, _) => {
                    let mut v = vec![symbol_item(&base, self.sym_flags(&base) & !FLAG_VARIANTS)];
                    v.extend(sym::variants(&self.dict, &base).into_iter().map(|(s, f)| symbol_item(s, f)));
                    self.filter_renderable(v)
                }
            }
        };
        self.candidates = items;
        self.highlight = highlight.min(self.candidates.len().saturating_sub(1));
    }

    /// 符號表開著時的按鍵。
    pub(super) fn decide_symbols(&self, k: &KeyInput) -> Action {
        let (start, len) = self.page();
        let n = self.candidates.len();
        let search = self.sym.search();
        let view = self.sym.view();
        let choose_digit = |c: char| {
            let i = (c as usize) - ('1' as usize);
            if i < len {
                Action::Choose(start + i, true, None)
            } else {
                Action::Ignore
            }
        };
        let sa = Action::Sym;
        match (k.key, search) {
            // 碼位輸入：0–9、a–f 是十六進位數字。
            (Key::Char(c), Search::CodePoint(h)) if c.is_ascii_hexdigit() => {
                if h.len() < 6 {
                    sa(SymAction::SearchPush(c.to_ascii_lowercase()))
                } else {
                    Action::Ignore
                }
            }
            // 英文搜尋：字母、空白（多個字取交集）。
            (Key::Char(c), Search::En(_)) if c.is_ascii_alphabetic() || c == '-' || c == '+' => {
                sa(SymAction::SearchPush(c.to_ascii_lowercase()))
            }
            (Key::Space, Search::En(q)) if !q.is_empty() && !q.ends_with(' ') => sa(SymAction::SearchPush(' ')),
            (Key::Char(c @ '1'..='9'), _) => choose_digit(c),
            (Key::Char(c), Search::None | Search::Zh { .. }) if c.is_ascii_lowercase() => {
                let code_len = match search {
                    Search::Zh { code, .. } => code.len(),
                    _ => 0,
                };
                if code_len < self.max_input() {
                    sa(SymAction::SearchPush(c))
                } else {
                    Action::Ignore
                }
            }
            (Key::Char('\''), Search::None) => sa(SymAction::StartEnglish),
            (Key::Char('U'), Search::None) if k.shift => sa(SymAction::StartCodePoint),
            (Key::Char('`'), _) => sa(SymAction::ToggleCategoryList),
            (Key::Char('-'), _) => Action::MovePage(-1),
            (Key::Char('='), _) => Action::MovePage(1),
            (Key::Char(_), _) => Action::Ignore,
            (Key::Tab, Search::Zh { code, .. }) => {
                if self.search_char(code).is_some() {
                    sa(SymAction::ConfirmTerm)
                } else {
                    Action::Ignore
                }
            }
            (Key::Tab, Search::None) if *view == View::Tab => sa(SymAction::NextTab(if k.shift { -1 } else { 1 })),
            (Key::Tab, _) => Action::Ignore,
            (Key::Space | Key::Enter, _) if n > 0 => Action::Choose(self.highlight, true, None),
            (Key::Space | Key::Enter, _) => Action::Ignore,
            (Key::Escape, Search::None) if *view == View::Tab => Action::ClosePanel,
            (Key::Escape, Search::None) => sa(SymAction::Back),
            (Key::Escape, _) => sa(SymAction::SearchClear),
            (Key::Backspace, Search::None) if *view == View::Tab => Action::ClosePanel,
            (Key::Backspace, Search::None) => sa(SymAction::Back),
            (Key::Backspace, _) => sa(SymAction::SearchPop),
            (Key::Right, Search::None) if self.highlight_has_variants() => sa(SymAction::OpenVariants),
            (Key::Left, Search::None) if matches!(view, View::Variants(..)) => sa(SymAction::Back),
            (Key::Up | Key::Left, _) => Action::MoveHighlight(-1),
            (Key::Down | Key::Right, _) => Action::MoveHighlight(1),
            (Key::PageUp, _) => Action::MovePage(-1),
            (Key::PageDown, _) => Action::MovePage(1),
            (Key::Home, _) => Action::HighlightTo(0),
            (Key::End, _) => Action::HighlightTo(n.saturating_sub(1)),
            _ => Action::Ignore,
        }
    }

    fn highlight_has_variants(&self) -> bool {
        !matches!(self.sym.view(), View::Variants(..))
            && self
                .candidates
                .get(self.highlight)
                .is_some_and(|c| c.kind == CandidateKind::Symbol && c.freq & FLAG_VARIANTS != 0)
    }

    pub(super) fn apply_symbols(&mut self, a: SymAction) {
        match a {
            SymAction::NextTab(d) => {
                let n = self.sym.tabs.len() as isize;
                if n > 0 {
                    self.sym.tab = (self.sym.tab as isize + d).rem_euclid(n) as usize;
                }
                self.refresh_symbols(0);
            }
            SymAction::ToggleCategoryList => {
                self.sym.search = None;
                if *self.sym.view() == View::CategoryList {
                    self.sym.view = Some(View::Tab);
                    self.refresh_symbols(0);
                } else {
                    self.sym.view = Some(View::CategoryList);
                    let at = self.sym.tab;
                    self.refresh_symbols(at);
                }
            }
            SymAction::Back => match self.sym.view().clone() {
                View::Variants(_, back, prev) => {
                    self.sym.view = Some(*prev);
                    self.refresh_symbols(back);
                }
                View::Block(id, _) => {
                    self.sym.view = Some(View::Tab);
                    self.refresh_symbols(0);
                    let at = self.candidates.iter().position(|c| c.code == format!("{id:03x}")).unwrap_or(0);
                    self.highlight = at;
                }
                _ => {
                    self.sym.view = Some(View::Tab);
                    self.refresh_symbols(0);
                }
            },
            SymAction::SearchPush(c) => {
                let s = match self.sym.search.take().unwrap_or(Search::None) {
                    Search::None => Search::Zh { terms: Vec::new(), code: c.to_string() },
                    Search::Zh { terms, mut code } => {
                        code.push(c);
                        Search::Zh { terms, code }
                    }
                    Search::En(mut q) => {
                        q.push(c);
                        Search::En(q)
                    }
                    Search::CodePoint(mut h) => {
                        h.push(c);
                        Search::CodePoint(h)
                    }
                };
                self.sym.search = Some(s);
                self.refresh_symbols(0);
            }
            SymAction::SearchPop => {
                let s = match self.sym.search.take().unwrap_or(Search::None) {
                    Search::Zh { mut terms, mut code } => {
                        if code.pop().is_none() {
                            terms.pop();
                        }
                        if terms.is_empty() && code.is_empty() {
                            Search::None
                        } else {
                            Search::Zh { terms, code }
                        }
                    }
                    Search::En(mut q) => {
                        if q.pop().is_none() {
                            Search::None
                        } else {
                            Search::En(q)
                        }
                    }
                    Search::CodePoint(mut h) => {
                        if h.pop().is_none() {
                            Search::None
                        } else {
                            Search::CodePoint(h)
                        }
                    }
                    Search::None => Search::None,
                };
                self.sym.search = Some(s);
                self.refresh_symbols(0);
            }
            SymAction::SearchClear => {
                self.sym.search = None;
                self.refresh_symbols(0);
            }
            SymAction::StartEnglish => {
                self.sym.search = Some(Search::En(String::new()));
                self.refresh_symbols(0);
            }
            SymAction::StartCodePoint => {
                self.sym.search = Some(Search::CodePoint(String::new()));
                self.refresh_symbols(0);
            }
            SymAction::ConfirmTerm => {
                if let Some(Search::Zh { mut terms, code }) = self.sym.search.take() {
                    if let Some(c) = self.search_char(&code) {
                        terms.push(c);
                    }
                    self.sym.search = Some(Search::Zh { terms, code: String::new() });
                }
                self.refresh_symbols(0);
            }
            SymAction::OpenVariants => {
                if let Some(c) = self.candidates.get(self.highlight) {
                    let base = if c.code.is_empty() { c.text.clone() } else { c.code.clone() };
                    let prev = Box::new(self.sym.view().clone());
                    self.sym.view = Some(View::Variants(base, self.highlight, prev));
                    self.refresh_symbols(0);
                }
            }
        }
    }

    /// 選了符號表裡的一項。回傳要送出的符號；選的是分類或區塊時切過去、回傳 None。
    pub(super) fn pick_symbol_item(&mut self, cand: &CandidateItem) -> Option<String> {
        if cand.kind != CandidateKind::Category {
            self.remember_symbol(&cand.text);
            return Some(cand.text.clone());
        }
        match self.sym.view().clone() {
            View::CategoryList => {
                self.sym.tab = cand.code.parse().unwrap_or(0).min(self.sym.tabs.len().saturating_sub(1));
                self.sym.view = Some(View::Tab);
                self.refresh_symbols(0);
            }
            _ => {
                if let Ok(id) = u16::from_str_radix(&cand.code, 16) {
                    self.sym.view = Some(View::Block(id, cand.text.clone()));
                    self.refresh_symbols(0);
                }
            }
        }
        None
    }

    /// 記住選了的符號（密碼欄位不記）。選了有膚色的變體就記成偏好膚色；
    /// 在變體清單裡選了黃色的基本形則回到預設。
    /// 方倉助手的符號面板送來的符號：記成最近使用，像在符號表裡選了它一樣送出
    /// （開著組字區且裡面有字時放進組字區）。符號表開著的話收起來。不合格的字串回傳 false。
    pub fn insert_symbol(&mut self, s: &str) -> bool {
        if !crate::learn::symbol_ok(s) {
            return false;
        }
        self.remember_symbol(s);
        if self.panel == Panel::Symbols {
            self.close_panel();
        }
        self.not_single();
        if self.opts.preedit && !self.segments.is_empty() {
            self.insert(Segment::fixed(s.to_string(), true));
            self.enforce_limit();
        } else {
            self.push_commit(s);
        }
        true
    }

    fn remember_symbol(&mut self, s: &str) {
        if self.private {
            return;
        }
        let now = self.now();
        let ev = self.user.use_symbol(s, now);
        self.record(ev);
        let tone = match self.sym.view() {
            View::Variants(base, ..) if base == s => Some(0),
            _ => skin_tone_of(s),
        };
        if let Some(t) = tone {
            let ev = self.user.set_skin_tone(t, now);
            self.record(ev);
        }
    }

    /// 符號候選的提示：名稱；有變體時加上「→ 變體」；碼位輸入畫不出來時提示。
    pub(super) fn symbol_comment(&self, c: &CandidateItem) -> String {
        if c.kind == CandidateKind::Category {
            return String::new();
        }
        // 變體沒有自己的名稱時用基本形的（code 記著基本形）。
        let mut s = sym::display_name(&self.dict, &c.text)
            .or_else(|| sym::display_name(&self.dict, &c.code))
            .unwrap_or("")
            .to_string();
        if c.freq & FLAG_VARIANTS != 0 && !matches!(self.sym.view(), View::Variants(..)) {
            s.push_str("　→ 膚色");
        }
        if matches!(self.sym.search(), Search::CodePoint(_)) {
            let cp = c.text.chars().next().map_or(0, |ch| ch as u32);
            let mut head = format!("U+{cp:04X}");
            if !s.is_empty() {
                head.push(' ');
                head.push_str(&s);
            }
            s = head;
            if self.sym.render_cache.get(&c.text) == Some(&false) {
                s.push_str("（系統字型無法顯示）");
            }
        }
        s
    }
}
