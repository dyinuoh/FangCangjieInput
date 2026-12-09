// SPDX-License-Identifier: GPL-3.0-or-later
//! 組字狀態機。
//!
//! M2：組字區（preedit）、重碼自動挑字、簡碼打詞、聯想詞。詳細規則見
//! docs/design/選詞系統設計-v0.1.md。
//!
//! 中文模式、組字區開啟（預設）：
//! - a–z 輸入倉頡碼（最多 5 碼，可含 `*`、`?` 萬用字元），組字區在游標處顯示字根。
//! - 候選分三層：單字全碼、詞碼完全符合（簡碼打詞）、三碼以上的前綴補全（最多 3 個）。
//! - 空白放入反白的候選、數字鍵放入本頁第幾個；放入的字先留在組字區（底線），
//!   引擎每放一個字就重新挑選附近的重碼字（例如「自」之後的 su 自動改成「己」）。
//!   手動選的字（數字鍵、移動反白後空白、改字）鎖定，不再自動改。
//! - 沒在打碼時：←→ 移動組字區游標、↓ 開啟游標所在字的候選改字、
//!   Backspace／Delete 刪游標前／後的字、Enter 送出全部、Esc 清空。
//! - 標點也進組字區，但會切斷詞（不跨標點挑字）。組字區超過 20 字時，最前面的字自動送出。
//! - 放入字或送出後，候選窗列出聯想詞，以 Shift+數字選取；按其他鍵聯想自動消失。
//!
//! 組字區關閉時，選字即送出（M1 的打法），聯想詞照常顯示。
//!
//! M3 使用者學習（見 [`crate::learn`]）：
//! - 手動選字（不是直接用空白或 1 選首選）讓該字詞加分，並記為該碼的「上次選擇」，下次排第一。
//! - 學過的詞不受「單字全碼優先」限制，和單字一起依分數排。
//! - 逐字連打 2～4 個字（中間沒有標點、刪除、移動游標或超過 3 秒停頓），14 天內第二次出現就造成新詞。
//! - 聯想詞先列使用者接續紀錄與使用者詞，再列詞庫的詞。
//! - 學到的東西寫成學習記錄（[`Engine::take_journal`]），由文字服務寫檔、方倉助手合併。
//!   學習關閉或私密欄位（密碼）時什麼都不學、不記。
//!
//! 碼表（M3 之後）：倉頡三代（預設）、五代，或三五代並用（主碼表的字先、輔碼表的字補在後面，
//! 詞碼只用主碼表算）。簡易（速成）模式下，單字碼是主碼表的首碼加尾碼，
//! 詞是連打各字的簡易碼（最多 6 碼）。選取文字或組字區有字時，[`Engine::add_word`] 可手動加詞。
//!
//! 其他規則同 M1：沒在組字時標點輸出中文標點、`` ` `` 開啟符號選單；
//! Shift+空白切換全半形；Ctrl、Alt 組合鍵一律放行；英文模式全部放行（全形時輸出全形）。
//! 中英切換（單按 Shift）由文字服務偵測，呼叫 [`Engine::set_mode`]。

use std::collections::HashMap;
use std::sync::Arc;

use crate::fcd::{Dict, TableId, MAX_CODE_LEN};
use crate::learn::{self, AddWord, Event, UserData, RUN_GAP_MS, USAGE_WEIGHT};
use crate::punct;
use crate::radicals;
use crate::wordcode::Rule;

#[path = "sympanel.rs"]
mod sympanel;
pub use sympanel::RenderCheck;
use sympanel::{SymAction, SymbolState};

/// 倉頡碼（含萬用字元）的最大長度。
pub const MAX_INPUT_LEN: usize = 5;
/// 每頁候選數。
pub const PAGE_SIZE: usize = 9;
/// 萬用字元查詢最多列出幾個字。
pub const MAX_WILDCARD_RESULTS: usize = 450;
/// 組字區最多幾個字，超過時最前面的字自動送出。
pub const MAX_PREEDIT_CHARS: usize = 20;
/// 前綴補全最多列幾個詞。
const MAX_COMPLETIONS: usize = 3;
/// 前綴補全最多列幾個單字（碼還沒打完的字）。
const MAX_CHAR_COMPLETIONS: usize = 3;
/// 自動挑字時每段最多考慮幾個候選。
const MAX_OPTIONS: usize = 6;
/// 自動挑字只調整插入點往前幾段。
const ADJUST_WINDOW: usize = 4;
/// 一個詞最多跨幾段。
const MAX_GROUP: usize = 4;
/// 聯想詞最多幾個。
const MAX_ASSOC: usize = 9;
/// 自動挑字時，單獨成段的候選每往後一名扣的分數（讓首選在沒有詞可組時維持首選）。
const RANK_PENALTY: f64 = 1.0;

/// 組字區每個 UTF-16 單位的顯示屬性。
pub const ATTR_INPUT: u8 = 0;
pub const ATTR_CONVERTED: u8 = 1;
pub const ATTR_TARGET: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// 可列印的 ASCII 字元（0x21–0x7E），已套用 Shift 與 Caps Lock。
    Char(char),
    Space,
    Backspace,
    Delete,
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
    Tab,
    /// 其他任何鍵（F 鍵…）。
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
    /// Shift 加上一個字元鍵（例如 Shift+1 是 `!`）。
    pub fn shifted(c: char) -> Self {
        KeyInput { key: Key::Char(c), shift: true, ctrl: false, alt: false }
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

/// 碼表組合。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tables {
    /// 倉頡三代（預設）。
    Cangjie3,
    /// 倉頡五代。
    Cangjie5,
    /// 三代為主、五代為輔。
    Main3Aux5,
    /// 五代為主、三代為輔。
    Main5Aux3,
}

/// 使用者可調的選項。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// 組字區：選字先留在組字區，Enter 才送出。關閉時選字即送出。
    pub preedit: bool,
    /// 選字、送出後顯示聯想詞。
    pub association: bool,
    /// 簡碼打詞的構詞規則。
    pub word_rule: Rule,
    /// 單字全碼優先：完整單字碼的字排在詞之前。
    pub char_first: bool,
    /// 從使用者的選擇學習。
    pub learning: bool,
    /// 碼表組合。
    pub tables: Tables,
    /// 簡易（速成）：單字碼為主碼表的首碼加尾碼。
    pub quick: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            preedit: true,
            association: true,
            word_rule: Rule::FirstLast4,
            char_first: true,
            learning: true,
            tables: Tables::Cangjie3,
            quick: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateKind {
    /// 單字全碼。
    Char,
    /// 詞碼完全符合的詞。
    Word,
    /// 詞碼以輸入開頭的詞（前綴補全）。
    Completion,
    /// 符號表裡的符號；freq 欄放符號旗標（[`crate::symbols::FLAG_EMOJI`]…）。
    Symbol,
    /// 聯想詞。
    Association,
    /// 符號表的分類清單或區塊清單中的一項（選了就切過去）。
    Category,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateItem {
    pub text: String,
    /// 打出這個字（詞）的碼；符號與聯想為空字串。
    pub code: String,
    pub kind: CandidateKind,
    pub freq: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    /// 沒有開啟任何清單。
    Closed,
    /// 目前倉頡碼的候選。
    Code,
    /// 符號選單。
    Symbols,
    /// 改組字區第 n 段的字。
    Segment(usize),
    /// 聯想詞。
    Assoc,
}

/// 組字區的一段：一次選字放入的字或詞，或一個標點。
#[derive(Clone, Debug)]
struct Segment {
    text: String,
    /// 打出這段的碼；標點、符號、聯想為空。
    code: String,
    /// 自動挑字可選的字詞（文字、頻率），依候選順序；只有一個時不參與挑字。
    options: Vec<(String, u32)>,
    /// 使用者手動選的，不再自動改。
    locked: bool,
    /// 標點：切斷詞，挑字不跨過它。
    breaker: bool,
    /// 逐字打的單一漢字（連打造詞用）。
    single: bool,
    /// 緊接在前一個逐字打的字之後放入（沒有停頓、刪除或移動游標）。
    chain: bool,
}

impl Segment {
    fn fixed(text: String, breaker: bool) -> Self {
        Segment {
            options: vec![(text.clone(), 0)],
            text,
            code: String::new(),
            locked: true,
            breaker,
            single: false,
            chain: false,
        }
    }
}

fn system_clock() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// 一個按鍵造成的動作。先決定、再執行，讓 test_key 不必改變狀態。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    PassThrough,
    Ignore,
    ToggleFullWidth,
    AppendCode(char),
    PopCode,
    ClearCode,
    ClearAll,
    /// 把打到一半的碼當英文放入，並送出全部。
    CommitRawCode,
    CommitAll,
    /// 選第 n 個候選（絕對位置）；是否算手動選；之後再放入的標點。
    Choose(usize, bool, Option<String>),
    /// 輸出文字（標點、全形字元）：有組字區時放進組字區，否則直接送出。
    Output(String),
    MoveHighlight(isize),
    MovePage(isize),
    HighlightTo(usize),
    OpenSymbols,
    /// 符號表裡的動作。
    Sym(SymAction),
    ClosePanel,
    CursorMove(isize),
    CursorTo(usize),
    DeleteBefore,
    DeleteAfter,
    EditSegment,
    PickAssoc(usize),
}

pub struct Engine {
    dict: Arc<Dict>,
    /// 主碼表（倉頡三代或五代）。
    table: TableId,
    /// 輔碼表（三五代並用時）。
    aux: Option<TableId>,
    mode: Mode,
    opts: Options,
    code: String,
    segments: Vec<Segment>,
    /// 組字區游標：插入點在第幾段之前。
    cursor: usize,
    candidates: Vec<CandidateItem>,
    highlight: usize,
    panel: Panel,
    commit: String,
    /// 最後送出的中文（最多兩字），組字區空的時候拿來找聯想詞。
    last_commit: String,
    user: UserData,
    clock: Box<dyn Fn() -> u64>,
    /// 還沒交給文字服務的學習記錄（每筆一行）。
    journal: String,
    /// 私密欄位（密碼）：不學習。
    private: bool,
    /// 連打造詞：上一個放入的段是不是逐字打的字、什麼時候、之後是否刪除或移動過游標。
    last_single: bool,
    last_insert_ms: u64,
    chain_broken: bool,
    /// 已送出、還在累積的連打字串（組字區關閉時跨多次送出）。
    run: String,
    /// 符號表。
    sym: SymbolState,
}

fn is_wildcard(c: char) -> bool {
    c == '*' || c == '?'
}

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// Shift+數字列的字元（美式鍵盤）對應第幾個聯想詞。
fn assoc_index(k: &KeyInput) -> Option<usize> {
    if !k.shift {
        return None;
    }
    match k.key {
        Key::Char(c) => "!@#$%^&*(".chars().position(|x| x == c),
        _ => None,
    }
}

/// 一段文字最後的連續漢字，最多 n 個。
fn han_tail(s: &str, n: usize) -> String {
    let tail: Vec<char> = s.chars().rev().take_while(|&c| is_han(c)).take(n).collect();
    tail.into_iter().rev().collect()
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
            aux: None,
            mode: Mode::default(),
            opts: Options::default(),
            code: String::new(),
            segments: Vec::new(),
            cursor: 0,
            candidates: Vec::new(),
            highlight: 0,
            panel: Panel::Closed,
            commit: String::new(),
            last_commit: String::new(),
            user: UserData::default(),
            clock: Box::new(system_clock),
            journal: String::new(),
            private: false,
            last_single: false,
            last_insert_ms: 0,
            chain_broken: false,
            run: String::new(),
            sym: SymbolState::default(),
        }
    }

    // ---- 使用者學習 ----

    /// 換上使用者詞庫快照（user.snap）；None 表示沒有。
    pub fn set_user_dict(&mut self, snap: Option<Arc<Dict>>) {
        self.user.set_snapshot(snap);
        if self.panel == Panel::Code {
            self.refresh_candidates();
        }
    }

    /// 私密欄位（例如密碼）：不學習、不寫學習記錄。
    pub fn set_private(&mut self, private: bool) {
        if private {
            self.run.clear();
        }
        self.private = private;
    }

    /// 換掉時鐘（Unix 毫秒），測試用。
    pub fn set_clock(&mut self, clock: Box<dyn Fn() -> u64>) {
        self.clock = clock;
    }

    /// 取走累積的學習記錄（UTF-8，每筆一行）。
    pub fn take_journal(&mut self) -> String {
        std::mem::take(&mut self.journal)
    }

    /// 目前累積、還沒取走的學習記錄。
    pub fn journal(&self) -> &str {
        &self.journal
    }

    fn learning(&self) -> bool {
        self.opts.learning && !self.private
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }

    fn record(&mut self, ev: Option<Event>) {
        if let Some(e) = ev {
            self.journal.push_str(&e.to_line());
        }
    }

    fn learn_pick(&mut self, code: &str, text: &str) {
        if self.learning() {
            let now = self.now();
            let ev = self.user.pick(self.char_table(), code, text, now);
            self.record(ev);
        }
    }

    fn learn_follow(&mut self, prev: &str, next: &str) {
        if self.learning() && !prev.is_empty() {
            let now = self.now();
            let ev = self.user.follow(prev, next, now);
            self.record(ev);
        }
    }

    /// 結束累積中的連打字串，長度合適就交給學習。
    fn finish_run(&mut self) {
        let run = std::mem::take(&mut self.run);
        if self.learning() && (learn::MIN_RUN..=learn::MAX_RUN).contains(&run.chars().count()) {
            let now = self.now();
            let dict = Arc::clone(&self.dict);
            let ev = self.user.run(&dict, &run, now);
            self.record(ev);
        }
    }

    /// 刪除、移動游標等：下一個放入的字不算接續。
    fn break_chain(&mut self) {
        self.chain_broken = true;
        if self.segments.is_empty() {
            self.finish_run();
        }
    }

    /// 放入了不是逐字打的東西（標點、詞、聯想詞）。
    fn not_single(&mut self) {
        self.last_single = false;
        if self.segments.is_empty() {
            self.finish_run();
        }
    }

    /// 游標前（或最後送出的）最後一個漢字，作為接續紀錄的「前」。
    fn prev_han(&self) -> String {
        if self.segments.is_empty() {
            han_tail(&self.last_commit, 1)
        } else {
            let before: String = self.segments[..self.cursor.min(self.segments.len())].iter().map(|s| s.text.as_str()).collect();
            han_tail(&before, 1)
        }
    }

    pub fn table(&self) -> TableId {
        self.table
    }

    /// 切換主碼表（不用輔碼表）；詞庫沒有這套碼表時回傳 false 並維持原設定。
    pub fn set_table(&mut self, table: TableId) -> bool {
        if !matches!(table, TableId::Cangjie3 | TableId::Cangjie5) || !self.dict.has_table(table) {
            return false;
        }
        self.table = table;
        self.aux = None;
        self.refresh_candidates();
        true
    }

    /// 輔碼表（三五代並用時）。
    pub fn aux_table(&self) -> Option<TableId> {
        self.aux
    }

    /// 依選項定主、輔碼表；詞庫沒有五代碼表時只用三代。
    fn apply_tables(&mut self) {
        let has5 = self.dict.has_table(TableId::Cangjie5);
        let has3 = self.dict.has_table(TableId::Cangjie3);
        let (main, aux) = match self.opts.tables {
            Tables::Cangjie3 => (TableId::Cangjie3, None),
            Tables::Cangjie5 => (TableId::Cangjie5, None),
            Tables::Main3Aux5 => (TableId::Cangjie3, Some(TableId::Cangjie5)),
            Tables::Main5Aux3 => (TableId::Cangjie5, Some(TableId::Cangjie3)),
        };
        let usable = |t: TableId| if t == TableId::Cangjie5 { has5 } else { has3 };
        if usable(main) {
            self.table = main;
            self.aux = aux.filter(|&a| usable(a));
        } else {
            self.table = if has3 { TableId::Cangjie3 } else { self.table };
            self.aux = None;
        }
    }

    /// 查單字的碼表：簡易模式時是主碼表的簡易版本。
    fn char_table(&self) -> TableId {
        let q = learn::quick_table(self.table);
        if self.opts.quick && self.dict.has_table(q) {
            q
        } else {
            self.table
        }
    }

    fn quick_active(&self) -> bool {
        self.char_table() != self.table
    }

    /// 輸入碼的長度上限：倉頡 5 碼、簡易 6 碼（連打詞的簡易碼）。
    fn max_input(&self) -> usize {
        if self.quick_active() {
            MAX_CODE_LEN
        } else {
            MAX_INPUT_LEN
        }
    }

    /// 組字區裡已選好的字（不含打到一半的碼）。
    pub fn chosen_text(&self) -> String {
        self.segments.iter().map(|s| s.text.as_str()).collect()
    }

    /// 手動加詞（Ctrl+Alt+=）：text 為 None 時取組字區裡已選好的字。
    /// 加入後在這個程式裡立刻可以用詞碼打出，並寫一筆學習記錄給方倉助手。
    pub fn add_word(&mut self, text: Option<&str>) -> AddWord {
        if self.private {
            return AddWord::Private;
        }
        let word = match text {
            Some(t) => t.trim().to_string(),
            None => self.chosen_text(),
        };
        let now = self.now();
        let dict = Arc::clone(&self.dict);
        let (r, ev) = self.user.add_manual(&dict, &word, now);
        self.record(ev);
        if self.panel == Panel::Code {
            self.refresh_candidates();
        }
        r
    }

    pub fn options(&self) -> Options {
        self.opts
    }

    /// 改選項。關掉組字區時，組字區裡的字立即送出。
    pub fn set_options(&mut self, opts: Options) {
        let tables_changed = opts.tables != self.opts.tables || opts.quick != self.opts.quick;
        self.opts = opts;
        if tables_changed {
            self.apply_tables();
            // 換碼表時打到一半的碼作廢（不同碼表的碼不通用）。
            self.code.clear();
            if self.panel == Panel::Code {
                self.close_panel();
            }
        }
        if !opts.association && self.panel == Panel::Assoc {
            self.close_panel();
        }
        if self.panel == Panel::Code {
            self.refresh_candidates();
        }
        self.finish();
    }

    /// 詞碼表：依主碼表與構詞規則。
    fn words_table(&self) -> TableId {
        learn::words_table(self.char_table(), self.opts.word_rule)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// 設定中英與全半形。切到英文時，組字區的字與打到一半的碼（當英文）送出。
    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode.chinese && !mode.chinese {
            if !self.code.is_empty() {
                let raw = std::mem::take(&mut self.code);
                self.insert(Segment::fixed(raw, true));
            }
            self.commit_segments();
            self.finish_run();
            self.close_panel();
        }
        self.mode = mode;
    }

    /// 組字區有內容（打到一半的碼、放入的字、或開著符號選單）。
    pub fn is_composing(&self) -> bool {
        !self.code.is_empty() || !self.segments.is_empty() || self.panel == Panel::Symbols
    }

    /// 目前輸入的倉頡碼（ASCII 小寫與萬用字元）。
    pub fn code(&self) -> &str {
        &self.code
    }

    /// 游標處正在打的部分：字根；符號選單開啟時為「符」。
    fn input_display(&self) -> String {
        if self.panel == Panel::Symbols && self.code.is_empty() {
            self.symbol_input_display()
        } else {
            radicals::to_radicals(&self.code)
        }
    }

    /// 組字區要顯示的文字：游標前的字、正在打的字根、游標後的字。
    pub fn preedit(&self) -> String {
        let mut s = String::new();
        for seg in &self.segments[..self.cursor] {
            s.push_str(&seg.text);
        }
        s.push_str(&self.input_display());
        for seg in &self.segments[self.cursor..] {
            s.push_str(&seg.text);
        }
        s
    }

    /// 組字區中游標的位置（UTF-16 單位）：在正在打的字根之後。
    pub fn preedit_caret(&self) -> usize {
        let before: usize = self.segments[..self.cursor].iter().map(|s| s.text.encode_utf16().count()).sum();
        before + self.input_display().encode_utf16().count()
    }

    /// 組字區每個 UTF-16 單位的顯示屬性（ATTR_*），長度與 [`Engine::preedit`] 相同。
    pub fn preedit_attrs(&self) -> Vec<u8> {
        let mut v = Vec::new();
        let seg_attr = |i: usize| if self.panel == Panel::Segment(i) { ATTR_TARGET } else { ATTR_CONVERTED };
        for (i, seg) in self.segments[..self.cursor].iter().enumerate() {
            v.extend(std::iter::repeat(seg_attr(i)).take(seg.text.encode_utf16().count()));
        }
        v.extend(std::iter::repeat(ATTR_INPUT).take(self.input_display().encode_utf16().count()));
        for (i, seg) in self.segments.iter().enumerate().skip(self.cursor) {
            v.extend(std::iter::repeat(seg_attr(i)).take(seg.text.encode_utf16().count()));
        }
        v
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

    /// 目前顯示的是聯想詞（以 Shift+數字選取）。
    pub fn is_association(&self) -> bool {
        self.panel == Panel::Assoc && !self.candidates.is_empty()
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

    /// 候選的提示文字：字詞的倉頡字根（例如「竹手戈」）；聯想詞提示選取方式。
    pub fn candidate_comment(&self, index: usize) -> String {
        match self.candidates().get(index) {
            Some(c) if c.kind == CandidateKind::Association => "聯想詞：Shift＋數字".to_string(),
            Some(c) if self.panel == Panel::Symbols => self.symbol_comment(c),
            // 簡易模式：單字顯示完整倉頡碼的字根，方便學全碼。
            Some(c) if self.quick_active() && c.kind == CandidateKind::Char => {
                let full = self.dict.codes_of(self.table, &c.text);
                full.first().map_or_else(|| radicals::to_radicals(&c.code), |f| radicals::to_radicals(f))
            }
            Some(c) => radicals::to_radicals(&c.code),
            None => String::new(),
        }
    }

    /// 清掉一切（不送出）。模式與選項不變。
    pub fn reset(&mut self) {
        self.code.clear();
        self.segments.clear();
        self.cursor = 0;
        self.commit.clear();
        self.last_commit.clear();
        self.run.clear();
        self.last_single = false;
        self.close_panel();
    }

    /// 送出組字區已選好的字（不含打到一半的碼），清掉其餘狀態。
    /// 焦點切換、應用程式結束組字時用，避免使用者選好的字消失。
    pub fn flush(&mut self) {
        self.code.clear();
        self.close_panel();
        self.commit_segments();
        self.finish_run();
        self.last_single = false;
        self.last_commit.clear();
    }

    /// 以滑鼠或 UILess 介面選定第 index 個候選。成功回傳 true。
    pub fn select_candidate(&mut self, index: usize) -> bool {
        if index >= self.candidates().len() {
            return false;
        }
        let action = if self.panel == Panel::Assoc { Action::PickAssoc(index) } else { Action::Choose(index, true, None) };
        self.apply(action);
        true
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

    // ---- 候選 ----

    fn close_panel(&mut self) {
        if self.panel == Panel::Symbols {
            self.reset_symbols();
        }
        self.panel = Panel::Closed;
        self.candidates.clear();
        self.highlight = 0;
    }

    /// 一個碼的候選：單字全碼、詞碼完全符合、前綴補全三層（萬用字元時只有前兩層）。
    fn code_candidates(&self, code: &str) -> Vec<CandidateItem> {
        let wt = self.words_table();
        let ct = self.char_table();
        // 輔碼表（三五代並用、非簡易時）的字補在主碼表的字後面。
        let aux = self.aux.filter(|_| !self.quick_active());
        let item = |text: &str, code: String, kind, freq| CandidateItem { text: text.to_string(), code, kind, freq };
        let mut out: Vec<CandidateItem> = Vec::new();
        if code.chars().any(is_wildcard) {
            for m in self.dict.search(ct, code, MAX_WILDCARD_RESULTS) {
                out.push(item(m.text, m.code, CandidateKind::Char, m.freq));
            }
            if let Some(a) = aux {
                for m in self.dict.search(a, code, MAX_WILDCARD_RESULTS) {
                    if out.len() < MAX_WILDCARD_RESULTS && !out.iter().any(|c| c.text == m.text) {
                        out.push(item(m.text, m.code, CandidateKind::Char, m.freq));
                    }
                }
            }
            for m in self.dict.search(wt, code, PAGE_SIZE * 5) {
                if !out.iter().any(|c| c.text == m.text) {
                    out.push(item(m.text, m.code, CandidateKind::Word, m.freq));
                }
            }
            return out;
        }
        let chars: Vec<CandidateItem> = self
            .dict
            .lookup(ct, code)
            .into_iter()
            .map(|c| item(c.text, code.to_string(), CandidateKind::Char, c.freq))
            .collect();
        let mut aux_texts: Vec<String> = Vec::new();
        let words: Vec<CandidateItem> = self
            .dict
            .lookup(wt, code)
            .into_iter()
            .map(|c| item(c.text, code.to_string(), CandidateKind::Word, c.freq))
            .collect();
        out.extend(chars);
        if let Some(a) = aux {
            for c in self.dict.lookup(a, code) {
                if !out.iter().any(|x| x.text == c.text) {
                    aux_texts.push(c.text.to_string());
                    out.push(item(c.text, code.to_string(), CandidateKind::Char, c.freq));
                }
            }
        }
        for w in words {
            if !out.iter().any(|c| c.text == w.text) {
                out.push(w);
            }
        }
        for (text, freq) in self.user.words_for_code(wt, code) {
            if !out.iter().any(|c| c.text == text) {
                out.push(item(&text, code.to_string(), CandidateKind::Word, freq));
            }
        }
        // 單字補全：碼還沒打完的常用字（例如 hooo → 從 hoooo）。和沒學過的詞同一層依頻率排，
        // 所以常用字排在罕用的全碼詞前面，但一定在完整碼的字後面；候選旁會註明完整字根。
        if code.len() >= 3 && code.len() < MAX_INPUT_LEN && !self.quick_active() {
            let mut n = 0;
            for m in self.dict.search(ct, &format!("{code}*"), PAGE_SIZE * 4) {
                if n >= MAX_CHAR_COMPLETIONS || m.freq == 0 {
                    break;
                }
                if m.code != code && !out.iter().any(|c| c.text == m.text) {
                    out.push(item(m.text, m.code, CandidateKind::Completion, m.freq));
                    n += 1;
                }
            }
        }
        // 排序：分數 = ln(頻率) + 學習加成。「單字全碼優先」時沒學過的詞排在字後面；
        // 輔碼表的字（沒學過時）排在主碼表的字後面。
        let now = self.now();
        let mut keyed: Vec<(u8, f64, CandidateItem)> = out
            .into_iter()
            .map(|c| {
                let u = self.user.usage(&c.text, now);
                let learned = u >= 0.05;
                let tier = if c.kind == CandidateKind::Completion {
                    2
                } else if learned {
                    0
                } else if aux_texts.contains(&c.text) {
                    1
                } else if self.opts.char_first && c.kind == CandidateKind::Word {
                    2
                } else {
                    0
                };
                (tier, (c.freq as f64 + 1.0).ln() + USAGE_WEIGHT * u, c)
            })
            .collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
        out = keyed.into_iter().map(|(_, _, c)| c).collect();
        // 這個碼上次選的字排第一。
        if let Some(t) = self.user.last_choice(ct, code) {
            if let Some(pos) = out.iter().position(|c| c.text == t) {
                let c = out.remove(pos);
                out.insert(0, c);
            }
        }
        if code.len() >= 3 {
            let mut n = 0;
            for m in self.dict.search(wt, &format!("{code}*"), PAGE_SIZE * 4) {
                if n >= MAX_COMPLETIONS {
                    break;
                }
                if m.code != code && !out.iter().any(|c| c.text == m.text) {
                    out.push(item(m.text, m.code, CandidateKind::Completion, m.freq));
                    n += 1;
                }
            }
        }
        out
    }

    fn refresh_candidates(&mut self) {
        if self.panel != Panel::Code && self.panel != Panel::Closed {
            return;
        }
        self.highlight = 0;
        if self.code.is_empty() {
            self.candidates.clear();
            self.panel = Panel::Closed;
            return;
        }
        self.candidates = self.code_candidates(&self.code);
        self.panel = if self.candidates.is_empty() { Panel::Closed } else { Panel::Code };
    }

    /// 聯想詞：游標前（或最後送出）的一兩個漢字開頭的詞，取剩下的部分。
    fn open_association(&mut self) {
        self.close_panel();
        if !self.opts.association || !self.code.is_empty() {
            return;
        }
        let source = if self.segments.is_empty() {
            self.last_commit.clone()
        } else {
            self.segments[..self.cursor].iter().map(|s| s.text.as_str()).collect::<String>()
        };
        let tail = han_tail(&source, 2);
        if tail.is_empty() {
            return;
        }
        let mut items: Vec<CandidateItem> = Vec::new();
        let mut prefixes = vec![tail.clone()];
        if tail.chars().count() == 2 {
            prefixes.push(tail.chars().skip(1).collect());
        }
        // 使用者的接續紀錄與使用者詞先列。
        let now = self.now();
        let mut user_items: Vec<String> =
            self.user.follows(&han_tail(&tail, 1), now).into_iter().map(|(t, _)| t).collect();
        for p in &prefixes {
            user_items.extend(self.user.continuations(p));
        }
        for t in user_items {
            if items.len() < MAX_ASSOC && t.chars().all(is_han) && !items.iter().any(|x| x.text == t) {
                items.push(CandidateItem { text: t, code: String::new(), kind: CandidateKind::Association, freq: 0 });
            }
        }
        for p in prefixes {
            for c in self.dict.continuations(&p, MAX_ASSOC) {
                if items.len() < MAX_ASSOC && c.text.chars().all(is_han) && !items.iter().any(|x| x.text == c.text) {
                    items.push(CandidateItem {
                        text: c.text.to_string(),
                        code: String::new(),
                        kind: CandidateKind::Association,
                        freq: c.freq,
                    });
                }
            }
        }
        if !items.is_empty() {
            self.candidates = items;
            self.panel = Panel::Assoc;
        }
    }

    // ---- 組字區 ----

    fn preedit_chars(&self) -> usize {
        self.segments.iter().map(|s| s.text.chars().count()).sum()
    }

    fn insert(&mut self, seg: Segment) -> usize {
        let at = self.cursor.min(self.segments.len());
        self.segments.insert(at, seg);
        self.cursor = at + 1;
        at
    }

    fn push_commit(&mut self, s: &str) {
        self.commit.push_str(s);
        let tail = han_tail(s, 2);
        if tail.chars().count() == 2 || !s.chars().last().is_some_and(is_han) {
            self.last_commit = tail;
        } else {
            // 只送出一個漢字：接在前一次送出的最後一字之後。
            let prev = han_tail(&self.last_commit, 1);
            self.last_commit = prev + &tail;
        }
    }

    fn commit_segments(&mut self) {
        let text: String = self.segments.iter().map(|s| s.text.as_str()).collect();
        let segs = std::mem::take(&mut self.segments);
        self.cursor = 0;
        // 連打造詞：逐字打、彼此接續的字連成一串。組字區開著時，送出就是一串的結尾；
        // 關著時每個字各自送出，串接到下一次送出。
        for seg in &segs {
            if seg.single && seg.chain && !self.run.is_empty() {
                self.run.push_str(&seg.text);
            } else {
                self.finish_run();
                if seg.single {
                    self.run = seg.text.clone();
                }
            }
        }
        if self.opts.preedit && !segs.is_empty() {
            self.finish_run();
        }
        if !text.is_empty() {
            self.push_commit(&text);
        }
    }

    /// 組字區超過上限時，最前面的字送出。
    fn enforce_limit(&mut self) {
        while self.preedit_chars() > MAX_PREEDIT_CHARS && self.segments.len() > 1 && self.cursor > 0 {
            let seg = self.segments.remove(0);
            self.cursor -= 1;
            if let Panel::Segment(i) = self.panel {
                self.panel = if i == 0 { Panel::Closed } else { Panel::Segment(i - 1) };
            }
            self.push_commit(&seg.text);
        }
    }

    /// 組字區關閉時：放入的字立即送出。
    fn finish(&mut self) {
        if !self.opts.preedit && self.code.is_empty() && !matches!(self.panel, Panel::Segment(_)) {
            self.commit_segments();
        }
    }

    /// 重新挑選第 `at` 段附近（往前 ADJUST_WINDOW 段內）沒有鎖定的重碼字。
    ///
    /// 窮舉各段候選的組合（每段最多 MAX_OPTIONS 個、最多 ADJUST_WINDOW 段），每個組合以
    /// 動態規劃找出最好的切詞：連續幾段的字能拼成詞庫裡的詞時用詞頻計分，否則各段單獨計分。
    fn auto_select(&mut self, at: usize) {
        if at >= self.segments.len() {
            return;
        }
        // 不跨標點。
        let mut rs = at;
        while rs > 0 && !self.segments[rs - 1].breaker {
            rs -= 1;
        }
        let mut re = at + 1;
        while re < self.segments.len() && !self.segments[re].breaker {
            re += 1;
        }
        if self.segments[at].breaker {
            return;
        }
        let lo = rs.max((at + 1).saturating_sub(ADJUST_WINDOW));
        let vars: Vec<usize> =
            (lo..=at).filter(|&i| !self.segments[i].locked && self.segments[i].options.len() > 1).collect();
        if vars.is_empty() {
            return;
        }
        // 計分範圍：變動的段，左右各加一段固定的上下文。
        let a = lo.saturating_sub(1).max(rs);
        let b = (at + 2).min(re);

        let total = self.dict.total_freq().max(1) as f64;
        let lnp = |f: u32| ((f as f64 + 0.5) / total).ln();
        let now = self.now();
        let mut memo: HashMap<String, Option<(u32, f64)>> = HashMap::new();
        let dict = Arc::clone(&self.dict);
        let user = &self.user;
        // 字詞的頻率（系統詞庫或使用者詞）與含學習加成的分數。
        let mut word = |s: &str| {
            *memo.entry(s.to_string()).or_insert_with(|| {
                dict.word_freq(s).or_else(|| user.word_freq(s)).map(|f| (f, lnp(f) + USAGE_WEIGHT * user.usage(s, now)))
            })
        };

        let counts: Vec<usize> = vars.iter().map(|&i| self.segments[i].options.len().min(MAX_OPTIONS)).collect();
        let mut choice = vec![0usize; vars.len()];
        let mut best: Option<(f64, Vec<usize>)> = None;
        loop {
            // 這個組合下計分範圍內各段的文字與單獨成段的分數。
            let mut texts: Vec<&str> = Vec::with_capacity(b - a);
            let mut single: Vec<f64> = Vec::with_capacity(b - a);
            for i in a..b {
                let seg = &self.segments[i];
                match vars.iter().position(|&v| v == i) {
                    Some(vi) => {
                        let r = choice[vi];
                        texts.push(&seg.options[r].0);
                        single.push(lnp(seg.options[0].1) - RANK_PENALTY * r as f64);
                    }
                    None => {
                        texts.push(&seg.text);
                        let f = seg.options.iter().find(|o| o.0 == seg.text).map_or(0, |o| o.1);
                        single.push(lnp(f.max(word(&seg.text).map_or(0, |w| w.0))));
                    }
                }
            }
            let n = texts.len();
            let mut dp = vec![f64::NEG_INFINITY; n + 1];
            dp[0] = 0.0;
            for j in 1..=n {
                dp[j] = dp[j - 1] + single[j - 1];
                for g in 2..=MAX_GROUP.min(j) {
                    let w: String = texts[j - g..j].concat();
                    if let Some((_, score)) = word(&w) {
                        dp[j] = dp[j].max(dp[j - g] + score);
                    }
                }
            }
            let score = dp[n];
            if best.as_ref().is_none_or(|(s, _)| score > *s + 1e-9) {
                best = Some((score, choice.clone()));
            }
            // 下一個組合。
            let mut k = 0;
            while k < choice.len() {
                choice[k] += 1;
                if choice[k] < counts[k] {
                    break;
                }
                choice[k] = 0;
                k += 1;
            }
            if k == choice.len() {
                break;
            }
        }
        if let Some((_, c)) = best {
            for (vi, &i) in vars.iter().enumerate() {
                self.segments[i].text = self.segments[i].options[c[vi]].0.clone();
            }
        }
    }

    /// 碼的候選中可參與自動挑字的部分（不含前綴補全）。
    fn segment_options(cands: &[CandidateItem]) -> Vec<(String, u32)> {
        cands
            .iter()
            .filter(|c| matches!(c.kind, CandidateKind::Char | CandidateKind::Word))
            .take(MAX_OPTIONS)
            .map(|c| (c.text.clone(), c.freq))
            .collect()
    }

    // ---- 按鍵 ----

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
        if self.panel == Panel::Assoc {
            if let Some(i) = assoc_index(k) {
                let (start, len) = self.page();
                return if i < len { Action::PickAssoc(start + i) } else { Action::Ignore };
            }
            if k.key == Key::Escape {
                return Action::ClosePanel;
            }
        }
        match self.panel {
            Panel::Symbols => self.decide_symbols(k),
            Panel::Segment(_) => self.decide_list(k),
            _ if !self.code.is_empty() => self.decide_code(k),
            _ if !self.segments.is_empty() => self.decide_preedit(k),
            _ => self.decide_idle(k),
        }
    }

    /// 符號選單或改字清單開著。
    fn decide_list(&self, k: &KeyInput) -> Action {
        let (start, len) = self.page();
        match k.key {
            Key::Char(c @ '1'..='9') => {
                let i = (c as usize) - ('1' as usize);
                if i < len {
                    Action::Choose(start + i, true, None)
                } else {
                    Action::Ignore
                }
            }
            Key::Char('-') => Action::MovePage(-1),
            Key::Char('=') => Action::MovePage(1),
            // 改字時直接打碼：關掉清單，開始打新的字。
            Key::Char(c) if c.is_ascii_lowercase() => Action::AppendCode(c),
            Key::Char(_) => Action::Ignore,
            Key::Space | Key::Enter => Action::Choose(self.highlight, true, None),
            Key::Escape | Key::Backspace => Action::ClosePanel,
            Key::Up | Key::Left => Action::MoveHighlight(-1),
            Key::Down | Key::Right => Action::MoveHighlight(1),
            Key::PageUp => Action::MovePage(-1),
            Key::PageDown => Action::MovePage(1),
            Key::Home => Action::HighlightTo(0),
            Key::End => Action::HighlightTo(self.candidates.len().saturating_sub(1)),
            _ => Action::Ignore,
        }
    }

    /// 正在打碼。
    fn decide_code(&self, k: &KeyInput) -> Action {
        let has_cands = self.panel == Panel::Code && !self.candidates.is_empty();
        let n = self.candidates().len();
        let (page_start, page_len) = self.page();
        let manual = self.highlight != 0;
        match k.key {
            Key::Char(c @ '1'..='9') if has_cands => {
                let i = (c as usize) - ('1' as usize);
                if i < page_len {
                    Action::Choose(page_start + i, true, None)
                } else {
                    Action::Ignore
                }
            }
            Key::Char(c) if c.is_ascii_lowercase() || is_wildcard(c) => {
                if self.code.len() < self.max_input() {
                    Action::AppendCode(c)
                } else {
                    Action::Ignore
                }
            }
            Key::Char('-') if has_cands => Action::MovePage(-1),
            Key::Char('=') if has_cands => Action::MovePage(1),
            Key::Char(c) if has_cands && !c.is_ascii_alphanumeric() => {
                // 頂字：放入反白的字，再放入標點。
                let p = punct::chinese_punct(c).map_or_else(|| punct::to_full_width(c).to_string(), str::to_string);
                Action::Choose(self.highlight, manual, Some(p))
            }
            Key::Char(_) => Action::Ignore,
            Key::Space if has_cands => Action::Choose(self.highlight, manual, None),
            Key::Space => Action::Ignore,
            Key::Enter => Action::CommitRawCode,
            Key::Backspace => Action::PopCode,
            Key::Escape => Action::ClearCode,
            Key::Up | Key::Left if has_cands => Action::MoveHighlight(-1),
            Key::Down | Key::Right if has_cands => Action::MoveHighlight(1),
            Key::PageUp if has_cands => Action::MovePage(-1),
            Key::PageDown if has_cands => Action::MovePage(1),
            Key::Home if has_cands => Action::HighlightTo(0),
            Key::End if has_cands => Action::HighlightTo(n - 1),
            _ => Action::Ignore,
        }
    }

    /// 組字區有字、沒在打碼。
    fn decide_preedit(&self, k: &KeyInput) -> Action {
        match k.key {
            Key::Char(c) if c.is_ascii_lowercase() => Action::AppendCode(c),
            Key::Char('`') => Action::OpenSymbols,
            Key::Char(c) => Action::Output(self.idle_output(c).unwrap_or_else(|| c.to_string())),
            Key::Space if self.mode.full_width => Action::Output("\u{3000}".into()),
            Key::Space => Action::Ignore,
            Key::Enter => Action::CommitAll,
            Key::Escape => Action::ClearAll,
            Key::Backspace => Action::DeleteBefore,
            Key::Delete => Action::DeleteAfter,
            Key::Left => Action::CursorMove(-1),
            Key::Right => Action::CursorMove(1),
            Key::Home => Action::CursorTo(0),
            Key::End => Action::CursorTo(self.segments.len()),
            Key::Down => Action::EditSegment,
            _ => Action::Ignore,
        }
    }

    /// 什麼都沒有（可能開著聯想詞）。
    fn decide_idle(&self, k: &KeyInput) -> Action {
        match k.key {
            Key::Char(c) if c.is_ascii_lowercase() => Action::AppendCode(c),
            Key::Char('`') => Action::OpenSymbols,
            Key::Char(c) => self.idle_output(c).map_or(Action::PassThrough, Action::Output),
            Key::Space if self.mode.full_width => Action::Output("\u{3000}".into()),
            _ => Action::PassThrough,
        }
    }

    fn apply(&mut self, action: Action) {
        // 聯想詞在任何其他動作之前消失。
        if self.panel == Panel::Assoc && !matches!(action, Action::PickAssoc(_) | Action::Ignore) {
            self.close_panel();
        }
        let n = self.candidates().len();
        match action {
            Action::PassThrough | Action::Ignore => {}
            Action::ToggleFullWidth => self.mode.full_width = !self.mode.full_width,
            Action::AppendCode(c) => {
                if matches!(self.panel, Panel::Segment(_)) {
                    self.close_panel();
                }
                self.code.push(c);
                self.refresh_candidates();
            }
            Action::PopCode => {
                self.code.pop();
                self.refresh_candidates();
            }
            Action::ClearCode => {
                self.code.clear();
                self.close_panel();
            }
            Action::ClearAll => {
                self.code.clear();
                self.segments.clear();
                self.cursor = 0;
                self.close_panel();
                self.run.clear();
                self.break_chain();
            }
            Action::CommitRawCode => {
                let raw = std::mem::take(&mut self.code);
                self.close_panel();
                self.not_single();
                self.insert(Segment::fixed(raw, true));
                self.commit_segments();
            }
            Action::CommitAll => {
                self.close_panel();
                self.commit_segments();
                self.open_association();
            }
            Action::Choose(i, manual, then) => self.choose(i, manual, then),
            Action::Output(s) => {
                self.not_single();
                if self.opts.preedit && !self.segments.is_empty() {
                    self.insert(Segment::fixed(s, true));
                    self.enforce_limit();
                } else {
                    self.push_commit(&s);
                }
            }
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
            Action::OpenSymbols => self.open_symbols(),
            Action::Sym(a) => self.apply_symbols(a),
            Action::ClosePanel => self.close_panel(),
            Action::CursorMove(d) => {
                self.cursor = (self.cursor as isize + d).clamp(0, self.segments.len() as isize) as usize;
                self.break_chain();
            }
            Action::CursorTo(i) => {
                self.cursor = i.min(self.segments.len());
                self.break_chain();
            }
            Action::DeleteBefore => {
                self.break_chain();
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.segments.remove(self.cursor);
                    if self.cursor > 0 {
                        self.auto_select(self.cursor - 1);
                    }
                }
            }
            Action::DeleteAfter => {
                self.break_chain();
                if self.cursor < self.segments.len() {
                    self.segments.remove(self.cursor);
                    if self.cursor > 0 {
                        self.auto_select(self.cursor - 1);
                    }
                }
            }
            Action::EditSegment => {
                if self.segments.is_empty() {
                    return;
                }
                let i = self.cursor.min(self.segments.len() - 1);
                let seg = &self.segments[i];
                if seg.code.is_empty() {
                    return;
                }
                let cands = self.code_candidates(&seg.code.clone());
                if cands.is_empty() {
                    return;
                }
                self.highlight = cands.iter().position(|c| c.text == self.segments[i].text).unwrap_or(0);
                self.candidates = cands;
                self.panel = Panel::Segment(i);
            }
            Action::PickAssoc(i) => {
                let Some(text) = self.candidates.get(i).map(|c| c.text.clone()) else { return };
                self.close_panel();
                let prev = self.prev_han();
                self.learn_follow(&prev, &text);
                self.not_single();
                if self.opts.preedit && !self.segments.is_empty() {
                    self.insert(Segment::fixed(text, false));
                    self.enforce_limit();
                } else {
                    self.push_commit(&text);
                }
                self.open_association();
            }
        }
        self.finish();
    }

    fn choose(&mut self, i: usize, manual: bool, then: Option<String>) {
        let Some(cand) = self.candidates.get(i).cloned() else { return };
        match self.panel {
            Panel::Segment(s) => {
                self.close_panel();
                let mut learned = None;
                if let Some(seg) = self.segments.get_mut(s) {
                    if seg.text != cand.text {
                        learned = Some((seg.code.clone(), cand.text.clone()));
                    }
                    seg.text = cand.text;
                    seg.locked = true;
                }
                if let Some((code, text)) = learned {
                    self.learn_pick(&code, &text);
                }
                // 改了一個字，後面的字可能因此組成詞。
                if s + 1 < self.segments.len() {
                    self.auto_select((s + 1 + ADJUST_WINDOW - 1).min(self.segments.len() - 1));
                }
            }
            Panel::Symbols => {
                let Some(text) = self.pick_symbol_item(&cand) else { return };
                let cand = CandidateItem { text, ..cand };
                self.close_panel();
                self.not_single();
                if self.opts.preedit && !self.segments.is_empty() {
                    self.insert(Segment::fixed(cand.text, true));
                    self.enforce_limit();
                } else {
                    self.push_commit(&cand.text);
                }
            }
            _ => {
                let code = std::mem::take(&mut self.code);
                let cands = std::mem::take(&mut self.candidates);
                self.close_panel();
                let auto = !manual && matches!(cand.kind, CandidateKind::Char | CandidateKind::Word);
                let options = if auto { Self::segment_options(&cands) } else { vec![(cand.text.clone(), cand.freq)] };
                // 手動選了不是第一個的候選才學（直接選首選不加分，避免首選自我強化）。
                if manual && i > 0 {
                    let prev = self.prev_han();
                    self.learn_pick(&cand.code, &cand.text);
                    self.learn_follow(&prev, &cand.text);
                }
                let now = self.now();
                let single =
                    cand.kind == CandidateKind::Char && cand.text.chars().count() == 1 && cand.text.chars().all(is_han);
                let chain = single
                    && self.last_single
                    && !self.chain_broken
                    && self.cursor >= self.segments.len()
                    && now.saturating_sub(self.last_insert_ms) <= RUN_GAP_MS;
                if !single {
                    self.not_single();
                }
                self.last_single = single;
                self.last_insert_ms = now;
                self.chain_broken = false;
                let at = self.insert(Segment { text: cand.text, code, options, locked: !auto, breaker: false, single, chain });
                self.auto_select(at);
                if let Some(p) = &then {
                    self.last_single = false;
                    self.insert(Segment::fixed(p.clone(), true));
                }
                self.enforce_limit();
                self.finish();
                if then.is_none() {
                    self.open_association();
                }
            }
        }
    }

    /// 這個鍵是否要由輸入法處理（不改變狀態，對應 TSF 的 OnTestKeyDown）。
    pub fn test_key(&self, k: &KeyInput) -> bool {
        self.decide(k) != Action::PassThrough
    }

    /// 處理按鍵；回傳是否吃掉這個鍵。送出的文字可由 [`Engine::commit_text`] 取得。
    /// 放行的鍵也可能讓聯想詞消失（呼叫端應據此更新候選視窗）。
    pub fn process_key(&mut self, k: &KeyInput) -> bool {
        let action = self.decide(k);
        if action == Action::PassThrough {
            if self.panel == Panel::Assoc {
                self.close_panel();
            }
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

    /// M1 的打法：沒有組字區、沒有聯想。
    fn engine() -> Engine {
        let mut e = Engine::new(Arc::new(sample_dict()));
        e.set_options(Options { preedit: false, association: false, ..Options::default() });
        e
    }

    /// 預設選項（組字區、聯想）。
    fn m2() -> Engine {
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

    /// 有聯想詞時按 Esc 關掉（不動組字區）。
    fn close_assoc(e: &mut Engine) {
        if e.is_association() {
            assert!(key(e, Key::Escape));
        }
        assert!(!e.is_association());
    }

    /// 清空組字區。
    fn clear(e: &mut Engine) {
        close_assoc(e);
        key(e, Key::Escape);
        assert!(!e.is_composing());
    }

    fn texts(e: &Engine) -> Vec<&str> {
        e.candidates().iter().map(|c| c.text.as_str()).collect()
    }

    // ---- M1 打法 ----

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
        assert_eq!(texts(&e), ["們", "今", "什", "午", "侯", "今天"]);
        assert_eq!(e.candidate_comment(0), "人日弓");
        assert_eq!(e.candidates()[5].kind, CandidateKind::Word);
        type_str(&mut e, "3");
        assert_eq!(take(&mut e), "什");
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
        // 符號表中字母是搜尋，不會開始組字；Esc 先清掉搜尋、再關閉。
        assert!(e.process_key(&KeyInput::ch('a')));
        assert_eq!(e.code(), "");
        assert_eq!(e.preedit(), "符日");
        key(&mut e, Key::Escape);
        assert!(e.is_composing());
        assert_eq!(e.preedit(), "符");
        key(&mut e, Key::Escape);
        assert!(!e.is_composing());
        e.process_key(&KeyInput::ch('`'));
        key(&mut e, Key::Backspace);
        assert!(!e.is_composing());
        // 剛選過的「。」排到最前面。
        e.process_key(&KeyInput::ch('`'));
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "。");
        assert_eq!(e.recent_symbols(), ["。"]);
    }

    fn sym_engine() -> Engine {
        use crate::symbols as sym;
        let mut texts = sym::tests::sample_texts();
        for (id, v) in texts.iter_mut() {
            if *id == sym::ZH_ID {
                v.push((sym::name_key("🀄", "紅中", &["麻將", "中"]), 0));
            }
            if *id == sym::LIST_ID {
                v.push((sym::list_key(0x100, 1, "🀄"), 0));
            }
        }
        let mut e = Engine::new(Arc::new(crate::fcd::tests::sample_dict_ext(texts)));
        e.set_options(Options { preedit: false, association: false, ..Options::default() });
        e
    }

    fn shift(k: Key) -> KeyInput {
        KeyInput { key: k, shift: true, ctrl: false, alt: false }
    }

    #[test]
    fn symbol_tabs_and_blocks() {
        let mut e = sym_engine();
        e.process_key(&KeyInput::ch('`'));
        let (tabs, i) = e.symbol_header().unwrap();
        assert_eq!(tabs, ["最近使用", "標點", "幾何與圖形", "笑臉與情感", "人物與身體", "所有符號"]);
        assert_eq!(i, 0);
        assert!(key(&mut e, Key::Tab));
        assert_eq!(e.symbol_header().unwrap().1, 1);
        assert_eq!(texts(&e), ["，", "、", "……"]);
        assert_eq!(e.candidate_comment(0), "全形逗號");
        // Shift+Tab 兩次：循環到最後的「所有符號」，列出區塊。
        e.process_key(&shift(Key::Tab));
        e.process_key(&shift(Key::Tab));
        assert_eq!(e.symbol_header().unwrap().1, 5);
        assert_eq!(texts(&e), ["雜項符號"]);
        assert_eq!(e.candidates()[0].kind, CandidateKind::Category);
        key(&mut e, Key::Enter);
        assert_eq!(e.symbol_header().unwrap().0, ["所有符號：雜項符號"]);
        assert_eq!(texts(&e), ["☃", "🀄"]);
        assert_eq!(e.candidate_comment(0), "snowman", "沒有中文名稱時用英文");
        key(&mut e, Key::Backspace);
        assert_eq!(texts(&e), ["雜項符號"]);
        key(&mut e, Key::Escape);
        assert!(!e.is_composing());
        assert_eq!(take(&mut e), "");
    }

    #[test]
    fn symbol_category_list() {
        let mut e = sym_engine();
        e.process_key(&KeyInput::ch('`'));
        e.process_key(&KeyInput::ch('`'));
        assert_eq!(e.symbol_header().unwrap().0, ["全部分類"]);
        assert_eq!(e.candidates().len(), 6);
        e.process_key(&KeyInput::ch('3'));
        assert_eq!(e.symbol_header().unwrap().1, 2);
        assert_eq!(texts(&e), ["♥", "○"]);
        e.process_key(&KeyInput::ch('2'));
        assert_eq!(take(&mut e), "○");
    }

    #[test]
    fn symbol_search_by_cangjie_and_english() {
        let mut e = sym_engine();
        e.process_key(&KeyInput::ch('`'));
        // l → 中 → 名稱或關鍵字有「中」的符號。
        e.process_key(&KeyInput::ch('l'));
        assert_eq!(e.preedit(), "符中");
        assert_eq!(texts(&e), ["🀄"]);
        assert_eq!(e.symbol_header().unwrap().0, ["搜尋"]);
        key(&mut e, Key::Backspace);
        assert_eq!(e.preedit(), "符");
        assert_eq!(e.symbol_header().unwrap().0.len(), 6);
        // 英文搜尋。
        e.process_key(&KeyInput::ch('\''));
        type_str(&mut e, "heart");
        assert_eq!(e.preedit(), "符'heart");
        assert_eq!(texts(&e), ["♥", "❤️"]);
        assert!(key(&mut e, Key::Space));
        type_str(&mut e, "red");
        assert_eq!(texts(&e), ["❤️"]);
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "❤️");
        // 用過的排前面。
        e.process_key(&KeyInput::ch('`'));
        e.process_key(&KeyInput::ch('\''));
        type_str(&mut e, "heart");
        assert_eq!(texts(&e), ["❤️", "♥"]);
    }

    #[test]
    fn symbol_code_point_input() {
        let mut e = sym_engine();
        e.process_key(&KeyInput::ch('`'));
        assert!(e.process_key(&KeyInput::shifted('U')));
        type_str(&mut e, "2603");
        assert_eq!(e.preedit(), "符U+2603");
        assert_eq!(texts(&e), ["☃"]);
        assert_eq!(e.candidate_comment(0), "U+2603 snowman");
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "☃");
        // 不是有效碼位時沒有候選；字母 g 以後不是十六進位，不吃。
        e.process_key(&KeyInput::ch('`'));
        e.process_key(&KeyInput::shifted('U'));
        type_str(&mut e, "d800");
        assert!(e.candidates().is_empty());
        assert!(e.process_key(&KeyInput::ch('g')));
        assert_eq!(e.preedit(), "符U+D800");
    }

    #[test]
    fn skin_tone_preference_and_recent_journal() {
        let mut e = sym_engine();
        let open_emoji_tab = |e: &mut Engine| {
            e.process_key(&KeyInput::ch('`'));
            for _ in 0..4 {
                key(e, Key::Tab);
            }
        };
        open_emoji_tab(&mut e);
        key(&mut e, Key::Right);
        e.process_key(&KeyInput::ch('3'));
        assert_eq!(take(&mut e), "👍🏼");
        assert_eq!(journal_kinds(&mut e), ["s 👍🏼", "t 2"]);
        assert_eq!(e.skin_tone(), 2);
        // 之後分類裡直接列偏好膚色，→ 仍展開全部變體。
        open_emoji_tab(&mut e);
        assert_eq!(texts(&e), ["👍🏼"]);
        assert_eq!(e.candidate_comment(0), "讚　→ 膚色");
        key(&mut e, Key::Right);
        assert_eq!(texts(&e), ["👍", "👍🏻", "👍🏼", "👍🏽"]);
        // 在變體裡選黃色的基本形：回到預設膚色。
        e.process_key(&KeyInput::ch('1'));
        assert_eq!(take(&mut e), "👍");
        assert_eq!(journal_kinds(&mut e), ["s 👍", "t 0"]);
        assert_eq!(e.recent_symbols(), ["👍", "👍🏼"]);
        // 最近使用：變體也能展開。
        e.process_key(&KeyInput::ch('`'));
        assert_eq!(&texts(&e)[..2], ["👍", "👍🏼"]);
        key(&mut e, Key::Right);
        key(&mut e, Key::Right);
        assert_eq!(texts(&e), ["👍", "👍🏻", "👍🏼", "👍🏽"]);
        key(&mut e, Key::Escape);
        key(&mut e, Key::Escape);
        // 密碼欄位：不記。
        e.set_private(true);
        e.process_key(&KeyInput::ch('`'));
        e.process_key(&KeyInput::ch('3'));
        assert!(e.take_journal().is_empty());
        assert_eq!(e.recent_symbols(), ["👍", "👍🏼"]);
    }

    #[test]
    fn symbols_from_the_helper_panel() {
        let mut e = sym_engine();
        // 符號表開著時：收起來、送出、記成最近使用。
        e.process_key(&KeyInput::ch('`'));
        assert!(e.insert_symbol("☃"));
        assert_eq!(take(&mut e), "☃");
        assert!(!e.is_composing());
        assert_eq!(journal_kinds(&mut e), ["s ☃"]);
        assert_eq!(e.recent_symbols(), ["☃"]);
        // 不合格的字串不收。
        assert!(!e.insert_symbol(""));
        assert!(!e.insert_symbol("a\u{7}"));
        // 開著組字區且裡面有字：放進組字區。
        e.set_options(Options { preedit: true, association: false, ..Options::default() });
        type_str(&mut e, "hqi");
        e.process_key(&KeyInput::plain(Key::Space));
        assert!(e.insert_symbol("♥"));
        assert_eq!(take(&mut e), "");
        e.process_key(&KeyInput::plain(Key::Enter));
        assert_eq!(take(&mut e), "我♥");
    }

    #[test]
    fn emoji_variants() {
        let mut e = sym_engine();
        e.process_key(&KeyInput::ch('`'));
        for _ in 0..4 {
            key(&mut e, Key::Tab);
        }
        assert_eq!(texts(&e), ["👍"]);
        assert_eq!(e.candidate_comment(0), "讚　→ 膚色");
        key(&mut e, Key::Right);
        assert_eq!(texts(&e), ["👍", "👍🏻", "👍🏼", "👍🏽"]);
        assert_eq!(e.symbol_header().unwrap().0, ["👍 的變體"]);
        assert_eq!(e.candidate_comment(0), "讚");
        key(&mut e, Key::Left);
        assert_eq!(texts(&e), ["👍"]);
        key(&mut e, Key::Right);
        e.process_key(&KeyInput::ch('3'));
        assert_eq!(take(&mut e), "👍🏼");
    }

    #[test]
    fn newer_emoji_hidden_when_font_is_old() {
        let mut e = sym_engine();
        // 字型畫得出 0.6 版的探測字、畫不出 1.0 版的：1.0 版的膚色變體不列。
        e.set_render_check(Some(Box::new(|s: &str| s != "😀")));
        e.process_key(&KeyInput::ch('`'));
        for _ in 0..4 {
            key(&mut e, Key::Tab);
        }
        key(&mut e, Key::Right);
        assert_eq!(texts(&e), ["👍"]);
    }

    #[test]
    fn unrenderable_symbols_are_hidden() {
        let mut e = sym_engine();
        e.set_render_check(Some(Box::new(|s: &str| s != "○" && s != "☃" && s != "🀄")));
        e.process_key(&KeyInput::ch('`'));
        key(&mut e, Key::Tab);
        key(&mut e, Key::Tab);
        assert_eq!(texts(&e), ["♥"]);
        // 整個區塊都畫不出來：「所有符號」裡不列這個區塊。
        for _ in 0..3 {
            key(&mut e, Key::Tab);
        }
        assert!(e.candidates().is_empty());
        // 碼位輸入照列，頁尾提示。
        e.process_key(&KeyInput::shifted('U'));
        type_str(&mut e, "25cb");
        assert_eq!(texts(&e), ["○"]);
        assert!(e.candidate_comment(0).ends_with("（系統字型無法顯示）"));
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
        for k in [Key::Space, Key::Backspace, Key::Escape, Key::Enter, Key::Up, Key::Other, Key::Delete] {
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
        for mut e in [engine(), m2()] {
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
                KeyInput::ch('h'),
                KeyInput::ch('q'),
                KeyInput::ch('i'),
                KeyInput::plain(Key::Space),
                KeyInput::shifted('!'),
                KeyInput::plain(Key::Left),
                KeyInput::plain(Key::Down),
                KeyInput::plain(Key::Escape),
                KeyInput::plain(Key::Delete),
                KeyInput::plain(Key::Enter),
            ];
            for k in keys {
                let snap = |e: &Engine| (e.preedit(), e.commit_text().to_string(), e.highlight(), e.candidates().len());
                let before = snap(&e);
                let t = e.test_key(&k);
                assert_eq!(before, snap(&e));
                assert_eq!(t, e.process_key(&k), "{k:?}");
            }
        }
    }

    #[test]
    fn reset_clears_everything_but_mode() {
        let mut e = m2();
        e.set_mode(Mode { chinese: true, full_width: true });
        type_str(&mut e, "hqi");
        key(&mut e, Key::Space);
        type_str(&mut e, "su");
        e.reset();
        assert!(!e.is_composing());
        assert!(!e.candidates_visible());
        assert_eq!(e.commit_text(), "");
        assert_eq!(e.preedit(), "");
        assert!(e.mode().full_width);
    }

    #[test]
    fn switch_table() {
        let mut e = engine();
        assert!(e.set_table(TableId::Cangjie5));
        type_str(&mut e, "su");
        assert!(!e.candidates_visible());
        assert!(!e.set_table(TableId::Words3R1));
    }

    // ---- M2：組字區 ----

    #[test]
    fn preedit_holds_text_until_enter() {
        let mut e = m2();
        type_str(&mut e, "hqi");
        key(&mut e, Key::Space);
        assert_eq!(e.commit_text(), "");
        assert_eq!(e.preedit(), "我");
        assert!(e.is_composing());
        type_str(&mut e, "oan");
        assert_eq!(e.preedit(), "我人日弓");
        assert_eq!(e.preedit_caret(), 4);
        assert_eq!(e.preedit_attrs(), [ATTR_CONVERTED, ATTR_INPUT, ATTR_INPUT, ATTR_INPUT]);
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "我們");
        assert!(key(&mut e, Key::Enter));
        assert_eq!(take(&mut e), "我們");
        assert!(!e.is_composing());
    }

    #[test]
    fn auto_select_fixes_homophone_by_word() {
        let mut e = m2();
        type_str(&mut e, "hbu");
        key(&mut e, Key::Space);
        type_str(&mut e, "su");
        // 單獨打 su 的首選是「已」，但「自己」是詞。
        assert_eq!(texts(&e)[0], "已");
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "自己");
        // 下午：oj 單獨是「什」。
        clear(&mut e);
        type_str(&mut e, "mf");
        key(&mut e, Key::Space);
        type_str(&mut e, "oj");
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "下午");
        // 沒有詞可組時維持首選。
        clear(&mut e);
        type_str(&mut e, "hqi");
        key(&mut e, Key::Space);
        type_str(&mut e, "su");
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "我已");
    }

    #[test]
    fn manual_choice_is_locked() {
        let mut e = m2();
        type_str(&mut e, "su");
        e.process_key(&KeyInput::ch('1')); // 數字鍵選的「已」鎖定
        type_str(&mut e, "hbu");
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "已自");
        clear(&mut e);
        type_str(&mut e, "hbu");
        key(&mut e, Key::Space);
        type_str(&mut e, "su");
        e.process_key(&KeyInput::ch('1'));
        assert_eq!(e.preedit(), "自已");
    }

    #[test]
    fn punctuation_breaks_words() {
        let mut e = m2();
        type_str(&mut e, "hbu");
        key(&mut e, Key::Space);
        e.process_key(&KeyInput::ch(','));
        type_str(&mut e, "su");
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "自，已");
        // 頂字也進組字區。
        type_str(&mut e, "hqi");
        e.process_key(&KeyInput::ch('.'));
        assert_eq!(e.preedit(), "自，已我。");
        assert_eq!(e.commit_text(), "");
    }

    #[test]
    fn word_codes_and_tiers() {
        let mut e = m2();
        // onmk：單字全碼「侯」優先，詞「今天」其次。
        type_str(&mut e, "onmk");
        assert_eq!(texts(&e), ["侯", "今天"]);
        assert_eq!(e.candidates()[1].kind, CandidateKind::Word);
        e.process_key(&KeyInput::ch('2'));
        assert_eq!(e.preedit(), "今天");
        key(&mut e, Key::Escape);
        // 關閉單字全碼優先：依頻率。
        e.set_options(Options { char_first: false, ..Options::default() });
        type_str(&mut e, "onmk");
        assert_eq!(texts(&e), ["今天", "侯"]);
        key(&mut e, Key::Escape);
        // 簡碼打詞：llyk = 中文。
        e.set_options(Options::default());
        type_str(&mut e, "llyk");
        assert_eq!(texts(&e), ["中文"]);
        key(&mut e, Key::Escape);
        // 前綴補全：三碼以上。
        type_str(&mut e, "hio");
        assert_eq!(texts(&e), ["我們"]);
        assert_eq!(e.candidates()[0].kind, CandidateKind::Completion);
        assert_eq!(e.candidate_comment(0), "竹戈人弓");
        key(&mut e, Key::Escape);
        // 單字補全：碼還沒打完的字也列出，旁邊註明完整字根（egcr → 灣 egcrf）。
        type_str(&mut e, "egcr");
        assert_eq!(texts(&e), ["灣"]);
        assert_eq!(e.candidates()[0].kind, CandidateKind::Completion);
        assert_eq!(e.candidate_comment(0), "水土金口火");
        key(&mut e, Key::Escape);
        // 常用字的補全排在罕用的全碼詞前面：hooo → 從（hoooo）、製作人。
        type_str(&mut e, "hooo");
        assert_eq!(texts(&e), ["從", "製作人"]);
        assert_eq!(e.candidate_comment(0), "竹人人人人");
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "從");
        clear(&mut e);
        // 打滿五碼就沒有單字補全。
        type_str(&mut e, "hoooo");
        assert_eq!(texts(&e), ["從"]);
        assert_eq!(e.candidates()[0].kind, CandidateKind::Char);
        clear(&mut e);
        type_str(&mut e, "hi");
        assert!(!e.candidates_visible());
        // 規則二。
        key(&mut e, Key::Escape);
        e.set_options(Options { word_rule: Rule::Rime5, ..Options::default() });
        type_str(&mut e, "mubvw");
        assert_eq!(texts(&e), ["電腦"]);
    }

    #[test]
    fn cursor_editing() {
        let mut e = m2();
        for code in ["hqi", "oan", "l"] {
            type_str(&mut e, code);
            key(&mut e, Key::Space);
        }
        assert_eq!(e.preedit(), "我們中");
        close_assoc(&mut e);
        key(&mut e, Key::Left);
        assert_eq!(e.preedit_caret(), 2);
        // 在游標處插入。
        type_str(&mut e, "yk");
        assert_eq!(e.preedit(), "我們卜大中");
        assert_eq!(e.preedit_caret(), 4);
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "我們文中");
        close_assoc(&mut e);
        // Backspace 刪游標前、Delete 刪游標後。
        key(&mut e, Key::Backspace);
        assert_eq!(e.preedit(), "我們中");
        key(&mut e, Key::Delete);
        assert_eq!(e.preedit(), "我們");
        key(&mut e, Key::Home);
        assert_eq!(e.preedit_caret(), 0);
        key(&mut e, Key::Delete);
        assert_eq!(e.preedit(), "們");
        key(&mut e, Key::End);
        key(&mut e, Key::Backspace);
        assert!(!e.is_composing());
        // 什麼都沒有時 Backspace 放行。
        assert!(!key(&mut e, Key::Backspace));
    }

    #[test]
    fn edit_segment_with_down_arrow() {
        let mut e = m2();
        type_str(&mut e, "hqi");
        key(&mut e, Key::Space);
        type_str(&mut e, "su");
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "我已");
        close_assoc(&mut e);
        key(&mut e, Key::Left);
        assert!(key(&mut e, Key::Down));
        assert_eq!(texts(&e), ["已", "己", "巳"]);
        assert_eq!(e.highlight(), 0);
        assert_eq!(e.preedit_attrs(), [ATTR_CONVERTED, ATTR_TARGET]);
        e.process_key(&KeyInput::ch('2'));
        assert_eq!(e.preedit(), "我己");
        assert!(!e.candidates_visible());
        // 標點段不能改。
        e.process_key(&KeyInput::ch(','));
        key(&mut e, Key::Left);
        key(&mut e, Key::Down);
        assert!(!e.candidates_visible() || e.is_association());
        // 改字時直接打碼：關掉清單，開始打字。
        key(&mut e, Key::Home);
        key(&mut e, Key::Down);
        type_str(&mut e, "l");
        assert_eq!(e.code(), "l");
        assert_eq!(texts(&e), ["中"]);
    }

    #[test]
    fn preedit_overflow_commits_front() {
        let mut e = m2();
        e.set_options(Options { association: false, ..Options::default() });
        for _ in 0..MAX_PREEDIT_CHARS {
            type_str(&mut e, "hqi");
            key(&mut e, Key::Space);
        }
        assert_eq!(e.commit_text(), "");
        type_str(&mut e, "llyk");
        key(&mut e, Key::Space);
        assert_eq!(take(&mut e), "我我");
        assert_eq!(e.preedit().chars().count(), MAX_PREEDIT_CHARS);
    }

    #[test]
    fn flush_keeps_chosen_text_and_drops_code() {
        let mut e = m2();
        type_str(&mut e, "hqi");
        key(&mut e, Key::Space);
        type_str(&mut e, "oa");
        e.flush();
        assert_eq!(take(&mut e), "我");
        assert!(!e.is_composing());
        // 切到英文：已選的字加上打到一半的碼。
        type_str(&mut e, "hqi");
        key(&mut e, Key::Space);
        type_str(&mut e, "oa");
        e.set_mode(Mode { chinese: false, full_width: false });
        assert_eq!(take(&mut e), "我oa");
    }

    #[test]
    fn digits_and_letters_go_into_preedit() {
        let mut e = m2();
        type_str(&mut e, "hqi");
        key(&mut e, Key::Space);
        assert!(e.process_key(&KeyInput::ch('3')));
        assert!(e.process_key(&KeyInput::ch('A')));
        assert_eq!(e.preedit(), "我3A");
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "我3A");
    }

    // ---- M2：聯想 ----

    #[test]
    fn association_after_choice() {
        let mut e = m2();
        type_str(&mut e, "ir");
        key(&mut e, Key::Space);
        assert!(e.is_association());
        assert_eq!(texts(&e), ["灣", "北", "北市"]);
        assert_eq!(e.candidate_comment(0), "聯想詞：Shift＋數字");
        // Shift+2 選「北」。
        assert!(e.process_key(&KeyInput::shifted('@')));
        assert_eq!(e.preedit(), "台北");
        assert!(e.is_association());
        assert_eq!(texts(&e), ["市"]);
        // 打下一個碼，聯想消失。
        type_str(&mut e, "l");
        assert!(!e.is_association());
        assert_eq!(texts(&e), ["中"]);
        key(&mut e, Key::Escape);
        // Esc 只關聯想，組字區保留。
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "台北");
        // 送出後也有聯想。
        assert_eq!(texts(&e), ["市"]);
    }

    #[test]
    fn association_without_preedit_and_passthrough_closes_it() {
        let mut e = m2();
        e.set_options(Options { preedit: false, ..Options::default() });
        type_str(&mut e, "ir");
        key(&mut e, Key::Space);
        assert_eq!(take(&mut e), "台");
        assert!(e.is_association());
        // Shift+1 選「灣」，直接送出。
        e.process_key(&KeyInput::shifted('!'));
        assert_eq!(take(&mut e), "灣");
        // 「台灣」之後沒有聯想。
        assert!(!e.candidates_visible());
        type_str(&mut e, "ir");
        key(&mut e, Key::Space);
        take(&mut e);
        assert!(e.is_association());
        // 放行的鍵（數字）讓聯想消失。
        assert!(!e.process_key(&KeyInput::ch('5')));
        assert!(!e.candidates_visible());
        // 頁上沒有的 Shift+數字吃掉、不動作。
        type_str(&mut e, "ir");
        key(&mut e, Key::Space);
        take(&mut e);
        assert!(e.process_key(&KeyInput::shifted('(')));
        assert_eq!(e.commit_text(), "");
        assert!(e.is_association());
        // 關掉聯想。
        e.set_options(Options { preedit: false, association: false, ..Options::default() });
        assert!(!e.candidates_visible());
    }

    #[test]
    fn association_after_enter_and_punctuation() {
        let mut e = m2();
        type_str(&mut e, "mbwu");
        key(&mut e, Key::Space);
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "電");
        assert_eq!(texts(&e), ["影", "腦"]);
        // 標點之後沒有聯想。
        key(&mut e, Key::Escape);
        type_str(&mut e, "mbwu");
        e.process_key(&KeyInput::ch(','));
        assert!(!e.candidates_visible());
    }

    #[test]
    fn han_tail_helper() {
        assert_eq!(han_tail("abc台灣", 2), "台灣");
        assert_eq!(han_tail("台灣大", 2), "灣大");
        assert_eq!(han_tail("台，", 2), "");
        assert_eq!(han_tail("", 2), "");
    }

    // ---- M3 使用者學習 ----

    use std::cell::Cell;
    use std::rc::Rc;

    /// 預設選項、時鐘可控（Unix 毫秒）。
    fn learner() -> (Engine, Rc<Cell<u64>>) {
        let mut e = m2();
        let t = Rc::new(Cell::new(1_700_000_000_000u64));
        let tc = Rc::clone(&t);
        e.set_clock(Box::new(move || tc.get()));
        (e, t)
    }

    fn tick(t: &Cell<u64>, ms: u64) {
        t.set(t.get() + ms);
    }

    fn journal_kinds(e: &mut Engine) -> Vec<String> {
        e.take_journal()
            .lines()
            .map(|l| {
                let ev = Event::parse(l).expect(l);
                match ev {
                    Event::Pick { code, text, .. } => format!("p {code} {text}"),
                    Event::Follow { prev, next, .. } => format!("f {prev} {next}"),
                    Event::Run { text, .. } => format!("r {text}"),
                    Event::Word { text, .. } => format!("w {text}"),
                    Event::Symbol { text, .. } => format!("s {text}"),
                    Event::SkinTone { tone, .. } => format!("t {tone}"),
                }
            })
            .collect()
    }

    #[test]
    fn manual_pick_becomes_first_next_time() {
        let (mut e, _t) = learner();
        type_str(&mut e, "su");
        assert_eq!(texts(&e), ["已", "己", "巳"]);
        type_str(&mut e, "2");
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "己");
        assert_eq!(journal_kinds(&mut e), ["p su 己"]);
        close_assoc(&mut e);
        type_str(&mut e, "su");
        assert_eq!(texts(&e), ["己", "已", "巳"]);
        // 直接以空白選首選：不學。
        key(&mut e, Key::Space);
        key(&mut e, Key::Enter);
        assert_eq!(take(&mut e), "己");
        assert!(e.take_journal().is_empty());
    }

    #[test]
    fn moving_highlight_then_space_counts_as_manual() {
        let (mut e, _t) = learner();
        type_str(&mut e, "hbu");
        key(&mut e, Key::Space);
        close_assoc(&mut e);
        type_str(&mut e, "su");
        key(&mut e, Key::Down);
        key(&mut e, Key::Down);
        key(&mut e, Key::Space);
        // 「巳」手動選，鎖定，不被自動挑字改成「己」。
        assert_eq!(e.preedit(), "自巳");
        assert_eq!(journal_kinds(&mut e), ["p su 巳", "f 自 巳"]);
    }

    #[test]
    fn editing_a_segment_is_learned() {
        let (mut e, _t) = learner();
        type_str(&mut e, "su");
        key(&mut e, Key::Space);
        close_assoc(&mut e);
        key(&mut e, Key::Left);
        key(&mut e, Key::Down);
        key(&mut e, Key::Down);
        key(&mut e, Key::Space);
        assert_eq!(e.preedit(), "己");
        assert_eq!(journal_kinds(&mut e), ["p su 己"]);
    }

    #[test]
    fn learned_word_beats_char_first() {
        let (mut e, _t) = learner();
        type_str(&mut e, "onmk");
        assert_eq!(texts(&e), ["侯", "今天"]);
        type_str(&mut e, "2");
        clear(&mut e);
        e.take_journal();
        type_str(&mut e, "onmk");
        assert_eq!(texts(&e)[0], "今天");
    }

    /// 逐字打 中（l）天（mk）後送出。
    fn type_zhong_tian(e: &mut Engine, t: &Cell<u64>, gap_ms: u64) {
        type_str(e, "l");
        key(e, Key::Space);
        close_assoc(e);
        tick(t, gap_ms);
        type_str(e, "mk");
        key(e, Key::Space);
        close_assoc(e);
        key(e, Key::Enter);
        take(e);
        close_assoc(e);
    }

    #[test]
    fn typing_the_same_chars_twice_makes_a_word() {
        let (mut e, t) = learner();
        type_zhong_tian(&mut e, &t, 500);
        assert_eq!(journal_kinds(&mut e), ["r 中天"]);
        type_str(&mut e, "llmk");
        assert!(!texts(&e).contains(&"中天"));
        clear(&mut e);
        tick(&t, 60_000);
        type_zhong_tian(&mut e, &t, 500);
        assert_eq!(journal_kinds(&mut e), ["r 中天"]);
        type_str(&mut e, "llmk");
        assert_eq!(texts(&e), ["中天"]);
        clear(&mut e);
        // 新詞可以用來自動挑字與聯想。
        type_str(&mut e, "l");
        key(&mut e, Key::Space);
        assert!(texts(&e).contains(&"天"));
    }

    #[test]
    fn pauses_and_edits_break_a_run() {
        let (mut e, t) = learner();
        // 停頓超過 3 秒。
        type_zhong_tian(&mut e, &t, 3_500);
        assert!(e.take_journal().is_empty());
        // 中間移動游標。
        type_str(&mut e, "l");
        key(&mut e, Key::Space);
        close_assoc(&mut e);
        key(&mut e, Key::Left);
        key(&mut e, Key::Right);
        type_str(&mut e, "mk");
        key(&mut e, Key::Space);
        close_assoc(&mut e);
        key(&mut e, Key::Enter);
        assert!(e.take_journal().is_empty());
        close_assoc(&mut e);
        // 五個字以上不學；已經是詞的也不學。
        for c in ["l", "mk", "l", "mk", "l"] {
            type_str(&mut e, c);
            key(&mut e, Key::Space);
            close_assoc(&mut e);
        }
        key(&mut e, Key::Enter);
        close_assoc(&mut e);
        for c in ["l", "yk"] {
            type_str(&mut e, c);
            key(&mut e, Key::Space);
            close_assoc(&mut e);
        }
        key(&mut e, Key::Enter);
        assert!(e.take_journal().is_empty());
    }

    #[test]
    fn runs_span_commits_when_preedit_is_off() {
        let (mut e, t) = learner();
        e.set_options(Options { preedit: false, ..Options::default() });
        for c in ["l", "mk"] {
            type_str(&mut e, c);
            key(&mut e, Key::Space);
            close_assoc(&mut e);
            tick(&t, 200);
        }
        assert_eq!(take(&mut e), "中天");
        // 還在累積，標點才結束這一串。
        assert!(e.take_journal().is_empty());
        e.process_key(&KeyInput::ch(','));
        assert_eq!(journal_kinds(&mut e), ["r 中天"]);
    }

    #[test]
    fn association_learns_follow_records() {
        let (mut e, _t) = learner();
        type_str(&mut e, "ir");
        key(&mut e, Key::Space);
        assert_eq!(texts(&e)[..2], ["灣", "北"]);
        e.process_key(&KeyInput::shifted('@'));
        assert_eq!(e.preedit(), "台北");
        assert_eq!(journal_kinds(&mut e), ["f 台 北"]);
        clear(&mut e);
        type_str(&mut e, "ir");
        key(&mut e, Key::Space);
        assert_eq!(texts(&e)[..2], ["北", "灣"]);
    }

    #[test]
    fn nothing_is_learned_when_off_or_private() {
        for private in [false, true] {
            let (mut e, _t) = learner();
            if private {
                e.set_private(true);
            } else {
                e.set_options(Options { learning: false, ..Options::default() });
            }
            type_str(&mut e, "su2");
            key(&mut e, Key::Enter);
            take(&mut e);
            close_assoc(&mut e);
            type_zhong_tian(&mut e, &_t, 100);
            type_zhong_tian(&mut e, &_t, 100);
            assert!(e.take_journal().is_empty());
            type_str(&mut e, "su");
            assert_eq!(texts(&e)[0], "已");
            clear(&mut e);
            type_str(&mut e, "llmk");
            assert!(texts(&e).is_empty());
        }
    }

    #[test]
    fn snapshot_supplies_learned_data() {
        use crate::fcd::{write_ext, SourceEntry, FOLLOW_ID, FOLLOW_SEP, LEXICON_ID, USAGE_ID};
        let (mut e, t) = learner();
        let se = |c: &str, w: &str, f| SourceEntry { code: c.into(), text: w.into(), freq: f };
        let snap = write_ext(
            &[(TableId::Words3R1, vec![se("llmk", "中天", 1000)]), (TableId::LastChoice3, vec![se("su", "巳", 0)])],
            &[
                (LEXICON_ID, vec![("中天".into(), 1000)]),
                (USAGE_ID, vec![("巳".into(), 1000)]),
                (FOLLOW_ID, vec![(format!("台{FOLLOW_SEP}中"), 5000)]),
            ],
            (t.get() / 1000) as u32,
        )
        .unwrap();
        e.set_user_dict(Some(Arc::new(Dict::from_bytes(&snap).unwrap())));
        type_str(&mut e, "llmk");
        assert_eq!(texts(&e), ["中天"]);
        clear(&mut e);
        type_str(&mut e, "su");
        assert_eq!(texts(&e)[0], "巳");
        clear(&mut e);
        type_str(&mut e, "ir");
        key(&mut e, Key::Space);
        assert_eq!(texts(&e)[0], "中");
        clear(&mut e);
        e.set_user_dict(None);
        type_str(&mut e, "llmk");
        assert!(texts(&e).is_empty());
    }

    // ---- 碼表組合、簡易、手動加詞 ----

    fn with_opts(e: &mut Engine, f: impl FnOnce(&mut Options)) {
        let mut o = e.options();
        f(&mut o);
        e.set_options(o);
    }

    #[test]
    fn quick_mode_uses_first_and_last_codes() {
        let mut e = m2();
        type_str(&mut e, "hi");
        assert!(texts(&e).is_empty(), "倉頡模式沒有 hi");
        clear(&mut e);
        with_opts(&mut e, |o| o.quick = true);
        type_str(&mut e, "hi");
        assert_eq!(texts(&e), ["我"]);
        assert_eq!(e.candidate_comment(0), "竹手戈", "提示完整倉頡碼");
        clear(&mut e);
        type_str(&mut e, "lyk");
        assert_eq!(texts(&e), ["中文"], "簡易詞碼：l + yk");
        clear(&mut e);
        type_str(&mut e, "su");
        assert_eq!(texts(&e), ["已", "己", "巳"]);
        clear(&mut e);
        // 最多 6 碼。
        type_str(&mut e, "abcdefg");
        assert_eq!(e.code(), "abcdef");
        clear(&mut e);
        // 自動挑字在簡易模式一樣有效：自 = hu。
        type_str(&mut e, "hu");
        key(&mut e, Key::Space);
        type_str(&mut e, "su");
        key(&mut e, Key::Space);
        close_assoc(&mut e);
        assert_eq!(e.preedit(), "自己");
    }

    #[test]
    fn table_combinations() {
        let mut e = m2();
        with_opts(&mut e, |o| o.tables = Tables::Cangjie5);
        assert_eq!(e.table(), TableId::Cangjie5);
        type_str(&mut e, "su");
        assert!(texts(&e).is_empty());
        clear(&mut e);
        type_str(&mut e, "bbb");
        assert_eq!(texts(&e), ["骨"]);
        clear(&mut e);

        with_opts(&mut e, |o| o.tables = Tables::Main3Aux5);
        assert_eq!((e.table(), e.aux_table()), (TableId::Cangjie3, Some(TableId::Cangjie5)));
        type_str(&mut e, "su");
        assert_eq!(texts(&e), ["已", "己", "巳"]);
        clear(&mut e);
        type_str(&mut e, "bbb");
        assert_eq!(texts(&e), ["骨"], "輔碼表補上五代才有的碼");
        clear(&mut e);
        type_str(&mut e, "l");
        assert_eq!(texts(&e), ["中"], "兩套碼表相同的字只列一次");
        clear(&mut e);

        with_opts(&mut e, |o| o.tables = Tables::Main5Aux3);
        type_str(&mut e, "su");
        assert_eq!(texts(&e), ["已", "己", "巳"], "五代沒有的碼由三代補上");
        clear(&mut e);
        type_str(&mut e, "sv");
        assert_eq!(texts(&e), ["己"]);
        clear(&mut e);
        // 詞碼只用主碼表（五代沒有詞碼表）。
        type_str(&mut e, "llyk");
        assert!(!texts(&e).contains(&"中文"));
    }

    #[test]
    fn missing_cangjie5_falls_back_to_cangjie3() {
        use crate::fcd::{write, SourceEntry};
        let d = write(&[(TableId::Cangjie3, vec![SourceEntry { code: "su".into(), text: "已".into(), freq: 1 }])], &[])
            .unwrap();
        let mut e = Engine::new(Arc::new(Dict::from_bytes(&d).unwrap()));
        e.set_options(Options { tables: Tables::Main5Aux3, quick: true, ..Options::default() });
        assert_eq!((e.table(), e.aux_table()), (TableId::Cangjie3, None));
        type_str(&mut e, "su");
        assert_eq!(texts(&e), ["已"], "沒有簡易碼表時用倉頡碼");
    }

    #[test]
    fn quick_picks_are_learned_separately() {
        let (mut e, _t) = learner();
        with_opts(&mut e, |o| o.quick = true);
        type_str(&mut e, "su");
        key(&mut e, Key::Char('3'));
        assert!(e.journal().contains("\tp\t13\tsu\t巳\n"), "{}", e.journal());
        clear(&mut e);
        type_str(&mut e, "su");
        assert_eq!(texts(&e)[0], "巳");
        clear(&mut e);
        with_opts(&mut e, |o| o.quick = false);
        type_str(&mut e, "su");
        assert_eq!(texts(&e)[0], "已", "倉頡的上次選擇另外記");
    }

    #[test]
    fn manual_add_word() {
        let (mut e, _t) = learner();
        type_str(&mut e, "l");
        key(&mut e, Key::Space);
        type_str(&mut e, "mk");
        key(&mut e, Key::Space);
        close_assoc(&mut e);
        assert_eq!(e.add_word(None), AddWord::Added);
        assert!(e.journal().contains("\tw\t中天\n"));
        clear(&mut e);
        type_str(&mut e, "llmk");
        assert_eq!(texts(&e), ["中天"]);
        clear(&mut e);
        with_opts(&mut e, |o| o.quick = true);
        type_str(&mut e, "lmk");
        assert_eq!(texts(&e), ["中天"], "簡易詞碼也有");
        clear(&mut e);
        assert_eq!(e.add_word(Some("中文")), AddWord::Exists);
        assert_eq!(e.add_word(Some("中")), AddWord::Invalid);
        assert_eq!(e.add_word(Some("中a")), AddWord::Invalid);
        e.set_private(true);
        assert_eq!(e.add_word(Some("天中")), AddWord::Private);
    }
}
