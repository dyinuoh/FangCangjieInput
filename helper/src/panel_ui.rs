// SPDX-License-Identifier: GPL-3.0-or-later
//! 符號面板視窗：不搶焦點（跟 Win+. 一樣），左邊分類、右邊符號網格，滑鼠點選。
//!
//! - 點符號：經 [`crate::panel`] 送回開面板的那個程式裡的輸入法，由它以 TSF 正規送出。
//! - 右鍵點有變體的 emoji：網格換成它的全部變體（膚色、方向）。
//! - 使用者在原程式打搜尋時，輸入法把結果同步過來，顯示在「搜尋結果」。
//! - 焦點換到別的程式就收起來；面板本身沒有焦點，所以不接鍵盤（鍵盤使用者用候選視窗裡的符號表）。
//! - 以 Direct2D／DirectWrite 繪製，emoji 用彩色字型；系統字型畫不出來的符號不列（與候選視窗相同）。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use std::sync::Arc;

use fangcang_core::symbols::{self as sym, FLAG_EMOJI};
use fangcang_core::Dict;
use fangcang_helper::panel_model::{Cell, Model, Section};
use windows::core::{implement, w as wide, Result as WinResult};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_UNKNOWN, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory2, IDWriteFont, IDWriteFontCollection, IDWriteFontFallback,
    IDWriteNumberSubstitution, IDWriteTextAnalysisSource, IDWriteTextAnalysisSource_Impl, IDWriteTextFormat,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_READING_DIRECTION, DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromRect, ScreenToClient, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, HCF_HIGHCONTRASTON, HIGHCONTRASTW, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::win::w;
use crate::{panel, ui};

const CLASS: &str = "FangCangSymbolPanel";
const WM_MOUSELEAVE: u32 = 0x02A3;

// 版面（DIP，依 DPI 縮放）。
const PAD: f32 = 6.0;
const HEADER: f32 = 34.0;
const FOOTER: f32 = 30.0;
const CATS_W: f32 = 128.0;
const CAT_ROW: f32 = 26.0;
const CELL: f32 = 44.0;
const COLS: usize = 8;
const ROWS: usize = 8;
const BLOCK_ROW: f32 = 30.0;
const SYMBOL_SIZE: f32 = 24.0;
const TEXT_SIZE: f32 = 13.0;
const RADIUS: f32 = 4.0;
/// 最近使用最多記幾個（與輸入法相同）。
const MAX_RECENT: usize = fangcang_core::learn::MAX_RECENT_SYMBOLS;

// ---- 字型檢查：系統字型畫不出來的符號不列 ----

/// MapCharacters 需要的文字來源：只有一段文字。
#[implement(IDWriteTextAnalysisSource)]
struct Source {
    text: Vec<u16>,
    locale: Vec<u16>,
}

impl IDWriteTextAnalysisSource_Impl for Source_Impl {
    fn GetTextAtPosition(&self, pos: u32, text: *mut *mut u16, len: *mut u32) -> WinResult<()> {
        let p = pos as usize;
        // SAFETY: 輸出參數由 DirectWrite 提供；回傳的指標指向 self.text，在來源存活期間有效。
        unsafe {
            if p < self.text.len() {
                *text = self.text.as_ptr().add(p) as *mut u16;
                *len = (self.text.len() - p) as u32;
            } else {
                *text = null_mut();
                *len = 0;
            }
        }
        Ok(())
    }
    fn GetTextBeforePosition(&self, pos: u32, text: *mut *mut u16, len: *mut u32) -> WinResult<()> {
        let p = pos as usize;
        // SAFETY: 同上。
        unsafe {
            if p > 0 && p <= self.text.len() {
                *text = self.text.as_ptr() as *mut u16;
                *len = p as u32;
            } else {
                *text = null_mut();
                *len = 0;
            }
        }
        Ok(())
    }
    fn GetParagraphReadingDirection(&self) -> DWRITE_READING_DIRECTION {
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    }
    fn GetLocaleName(&self, pos: u32, len: *mut u32, locale: *mut *mut u16) -> WinResult<()> {
        // SAFETY: 輸出參數由 DirectWrite 提供。
        unsafe {
            *len = (self.text.len() as u32).saturating_sub(pos);
            *locale = self.locale.as_ptr() as *mut u16;
        }
        Ok(())
    }
    fn GetNumberSubstitution(
        &self,
        pos: u32,
        len: *mut u32,
        sub: windows::core::OutRef<IDWriteNumberSubstitution>,
    ) -> WinResult<()> {
        // SAFETY: 輸出參數由 DirectWrite 提供。
        unsafe { *len = (self.text.len() as u32).saturating_sub(pos) };
        sub.write(None)
    }
}

/// 不佔字形的控制字元（ZWJ、異體字選擇符、標籤字元等）：字型沒有也不影響顯示。
fn ignorable(cp: u32) -> bool {
    matches!(cp, 0x200C | 0x200D | 0x20E3 | 0xFE00..=0xFE0F | 0xE0020..=0xE007F | 0xE0100..=0xE01EF)
}

struct Fonts {
    fallback: IDWriteFontFallback,
    collection: IDWriteFontCollection,
}

impl Fonts {
    fn new(factory: &IDWriteFactory2) -> Option<Fonts> {
        // SAFETY: 標準的 DirectWrite 呼叫。
        unsafe {
            let fallback = factory.GetSystemFontFallback().ok()?;
            let mut collection = None;
            factory.GetSystemFontCollection(&mut collection, false).ok()?;
            Some(Fonts { fallback, collection: collection? })
        }
    }

    /// 候選字型（含系統後援字型）畫得出每一個字元時回傳 true；無法判斷時也回傳 true。
    fn renderable(&self, s: &str) -> bool {
        let text: Vec<u16> = s.encode_utf16().collect();
        let n = text.len() as u32;
        if n == 0 {
            return true;
        }
        let source: IDWriteTextAnalysisSource = Source { text: text.clone(), locale: w("zh-TW") }.into();
        let mut pos = 0u32;
        while pos < n {
            let mut mapped = 0u32;
            let mut font: Option<IDWriteFont> = None;
            let mut scale = 1.0f32;
            // SAFETY: 參數有效。
            let r = unsafe {
                self.fallback.MapCharacters(
                    &source,
                    pos,
                    n - pos,
                    &self.collection,
                    wide!("Microsoft JhengHei UI"),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    &mut mapped,
                    &mut font,
                    &mut scale,
                )
            };
            if r.is_err() {
                return true;
            }
            if mapped == 0 {
                return false;
            }
            let run = &text[pos as usize..(pos + mapped) as usize];
            for cp in char::decode_utf16(run.iter().copied()).filter_map(|c| c.ok()).map(|c| c as u32) {
                if ignorable(cp) {
                    continue;
                }
                // SAFETY: 有效的字型物件。
                let has = font.as_ref().is_some_and(|f| unsafe { f.HasCharacter(cp) }.is_ok_and(|b| b.as_bool()));
                if !has {
                    return false;
                }
            }
            pos += mapped;
        }
        true
    }
}

// ---- 外觀 ----

#[derive(Clone, Copy)]
struct Theme {
    background: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    secondary: D2D1_COLOR_F,
    hover: D2D1_COLOR_F,
    accent: D2D1_COLOR_F,
    accent_text: D2D1_COLOR_F,
    border: D2D1_COLOR_F,
}

fn rgb(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }
}

fn sys_color(i: windows_sys::Win32::Graphics::Gdi::SYS_COLOR_INDEX) -> D2D1_COLOR_F {
    // SAFETY: 標準查詢。
    let c = unsafe { windows_sys::Win32::Graphics::Gdi::GetSysColor(i) };
    rgb((c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8)
}

fn read_dword(path: &str, name: &str) -> Option<u32> {
    let (p, n) = (w(path), w(name));
    let mut v = 0u32;
    let mut size = 4u32;
    // SAFETY: 緩衝區有效。
    let ok = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, p.as_ptr(), n.as_ptr(), RRF_RT_REG_DWORD, null_mut(), (&mut v as *mut u32).cast(), &mut size)
    } == 0;
    ok.then_some(v)
}

fn load_theme() -> Theme {
    let mut hc = HIGHCONTRASTW { cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32, dwFlags: 0, lpszDefaultScheme: null_mut() };
    // SAFETY: 結構大小正確。
    let high = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, (&mut hc as *mut HIGHCONTRASTW).cast(), 0) } != 0
        && hc.dwFlags & HCF_HIGHCONTRASTON != 0;
    if high {
        use windows_sys::Win32::Graphics::Gdi::{COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT};
        let text = sys_color(COLOR_WINDOWTEXT);
        return Theme {
            background: sys_color(COLOR_WINDOW),
            text,
            secondary: text,
            hover: sys_color(COLOR_HIGHLIGHT),
            accent: sys_color(COLOR_HIGHLIGHT),
            accent_text: sys_color(COLOR_HIGHLIGHTTEXT),
            border: text,
        };
    }
    let light = read_dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme").unwrap_or(1) != 0;
    let (r, g, b) = read_dword(r"Software\Microsoft\Windows\DWM", "AccentColor")
        .map_or((0x00, 0x67, 0xC0), |a| ((a & 0xFF) as u8, ((a >> 8) & 0xFF) as u8, ((a >> 16) & 0xFF) as u8));
    let lum = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
    let accent_text = if lum > 150.0 { rgb(0, 0, 0) } else { rgb(255, 255, 255) };
    if light {
        Theme {
            background: rgb(0xF9, 0xF9, 0xF9),
            text: rgb(0x1A, 0x1A, 0x1A),
            secondary: rgb(0x5F, 0x5F, 0x5F),
            hover: rgb(0xE8, 0xE8, 0xE8),
            accent: rgb(r, g, b),
            accent_text,
            border: rgb(0xD0, 0xD0, 0xD0),
        }
    } else {
        Theme {
            background: rgb(0x2B, 0x2B, 0x2B),
            text: rgb(0xFF, 0xFF, 0xFF),
            secondary: rgb(0xC5, 0xC5, 0xC5),
            hover: rgb(0x3D, 0x3D, 0x3D),
            accent: rgb(r, g, b),
            accent_text,
            border: rgb(0x48, 0x48, 0x48),
        }
    }
}

// ---- 面板狀態 ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    None,
    Close,
    Back,
    Header,
    Cat(usize),
    Cell(usize),
}

struct Gfx {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory2,
    target: Option<ID2D1HwndRenderTarget>,
    /// 畫到記憶體（--panel-shot 截圖用）時的目標；有它就不建視窗的目標。
    offscreen: Option<ID2D1RenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    symbol: Option<IDWriteTextFormat>,
    text: Option<IDWriteTextFormat>,
    bold: Option<IDWriteTextFormat>,
    format_scale: f32,
}

struct Panel {
    hwnd: HWND,
    dict: Arc<Dict>,
    model: Model,
    fonts: Option<Fonts>,
    gfx: Option<Gfx>,
    theme: Theme,
    scale: f32,
    sections: Vec<(String, Section)>,
    /// 左邊反白的分類（網格顯示區塊或變體時，仍標著原本的分類）。
    cat: usize,
    cat_scroll: usize,
    view: Section,
    /// 進到區塊或變體之前的畫面與捲動位置（「返回」用）。
    back: Vec<(Section, usize)>,
    cells: Vec<Cell>,
    /// 網格捲到第幾列。
    scroll: usize,
    hover: Hit,
    tracking: bool,
    recent: Vec<String>,
    tone: u8,
    search: Vec<String>,
    notice: Option<String>,
    generation: u64,
    cache: HashMap<String, bool>,
    block_cache: HashMap<u16, bool>,
    emoji_max: Option<u32>,
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

/// 借用面板狀態做事；正被借用（重入）或面板不存在時回傳 None。
fn with_panel<T>(f: impl FnOnce(&mut Panel) -> T) -> Option<T> {
    PANEL.with(|p| p.try_borrow_mut().ok().and_then(|mut p| p.as_mut().map(f)))
}

impl Panel {
    fn new(hwnd: HWND, dict: Arc<Dict>, fonts: Option<Fonts>) -> Panel {
        let model = Model::new(&dict);
        Panel {
            hwnd,
            dict,
            model,
            fonts,
            gfx: None,
            theme: load_theme(),
            scale: 1.0,
            sections: Vec::new(),
            cat: 0,
            cat_scroll: 0,
            view: Section::Recent,
            back: Vec::new(),
            cells: Vec::new(),
            scroll: 0,
            hover: Hit::None,
            tracking: false,
            recent: Vec::new(),
            tone: 0,
            search: Vec::new(),
            notice: None,
            generation: 0,
            cache: HashMap::new(),
            block_cache: HashMap::new(),
            emoji_max: None,
        }
    }

    fn px(&self, v: f32) -> f32 {
        v * self.scale
    }

    fn size(&self) -> (i32, i32) {
        let wdt = PAD + CATS_W + PAD + COLS as f32 * CELL + PAD;
        let h = HEADER + ROWS as f32 * CELL + FOOTER;
        (self.px(wdt).ceil() as i32, self.px(h).ceil() as i32)
    }

    fn grid_origin(&self) -> (f32, f32) {
        (self.px(PAD + CATS_W + PAD), self.px(HEADER))
    }

    fn is_blocks(&self) -> bool {
        self.view == Section::Blocks
    }

    fn visible_rows(&self) -> usize {
        if self.is_blocks() {
            ((ROWS as f32 * CELL) / BLOCK_ROW) as usize
        } else {
            ROWS
        }
    }

    fn total_rows(&self) -> usize {
        if self.is_blocks() {
            self.cells.len()
        } else {
            self.cells.len().div_ceil(COLS)
        }
    }

    fn cat_rows(&self) -> usize {
        ((ROWS as f32 * CELL) / CAT_ROW) as usize
    }

    /// emoji 字型支援到的版本×10：各版本的探測字依序檢查，第一個畫不出來的版本之前為止。
    fn emoji_max(&mut self) -> u32 {
        if let Some(v) = self.emoji_max {
            return v;
        }
        let mut max = 255;
        let probes: Vec<(u32, String)> = sym::probes(&self.dict).into_iter().map(|(v, s)| (v, s.to_string())).collect();
        for (v, s) in probes {
            if !self.renderable(&s) {
                max = v.saturating_sub(1);
                break;
            }
        }
        self.emoji_max = Some(max);
        max
    }

    fn renderable(&mut self, s: &str) -> bool {
        if let Some(&ok) = self.cache.get(s) {
            return ok;
        }
        let ok = self.fonts.as_ref().is_none_or(|f| f.renderable(s));
        self.cache.insert(s.to_string(), ok);
        ok
    }

    fn symbol_ok(&mut self, s: &str, flags: u32) -> bool {
        if flags & FLAG_EMOJI != 0 && sym::emoji_version(flags) > self.emoji_max() {
            return false;
        }
        !sym::is_flag(s) && self.renderable(s)
    }

    fn cell_ok(&mut self, c: &Cell) -> bool {
        match c {
            Cell::Symbol { text, flags, .. } => self.symbol_ok(text, *flags),
            Cell::Block { id, .. } => {
                if let Some(&ok) = self.block_cache.get(id) {
                    return ok;
                }
                let syms: Vec<(String, u32)> =
                    sym::category_symbols(&self.dict, *id).into_iter().map(|(s, f)| (s.to_string(), f)).collect();
                let ok = syms.iter().any(|(s, f)| self.symbol_ok(s, *f));
                self.block_cache.insert(*id, ok);
                ok
            }
        }
    }

    fn rebuild(&mut self) {
        let cells = self.model.cells(&self.dict, &self.view, &self.recent, &self.search, self.tone);
        let mut out = Vec::with_capacity(cells.len());
        for c in cells {
            if self.cell_ok(&c) {
                out.push(c);
            }
        }
        self.cells = out;
        self.scroll = self.scroll.min(self.total_rows().saturating_sub(self.visible_rows()));
        self.hover = Hit::None;
    }

    fn reload_sections(&mut self) {
        let current = self.sections.get(self.cat).map(|(_, s)| s.clone());
        self.sections = self.model.sections(&self.dict, !self.search.is_empty());
        self.cat = current.and_then(|c| self.sections.iter().position(|(_, s)| *s == c)).unwrap_or(0);
    }

    fn select_cat(&mut self, i: usize) {
        let Some((_, s)) = self.sections.get(i).cloned() else { return };
        self.cat = i;
        self.view = s;
        self.back.clear();
        self.scroll = 0;
        self.notice = None;
        self.rebuild();
    }

    fn push_view(&mut self, v: Section) {
        self.back.push((self.view.clone(), self.scroll));
        self.view = v;
        self.scroll = 0;
        self.rebuild();
    }

    fn pop_view(&mut self) {
        if let Some((v, scroll)) = self.back.pop() {
            self.view = v;
            self.rebuild();
            self.scroll = scroll.min(self.total_rows().saturating_sub(self.visible_rows()));
        }
    }

    fn title(&self) -> String {
        match &self.view {
            Section::Variants(b) => format!("{b} 的變體"),
            Section::Block(id) => sym::categories(&self.dict)
                .into_iter()
                .find(|c| c.id == *id)
                .map_or_else(String::new, |c| format!("所有符號：{}", c.name)),
            _ => self.sections.get(self.cat).map_or_else(String::new, |(n, _)| n.clone()),
        }
    }

    // ---- 點擊判斷（實體像素，視窗座標） ----

    fn close_rect(&self) -> (f32, f32, f32, f32) {
        let (wd, _) = self.size();
        (wd as f32 - self.px(HEADER), 0.0, wd as f32, self.px(HEADER))
    }

    fn back_rect(&self) -> Option<(f32, f32, f32, f32)> {
        (!self.back.is_empty()).then(|| (self.px(PAD), 0.0, self.px(PAD + CATS_W), self.px(HEADER)))
    }

    fn cell_rect(&self, i: usize) -> Option<(f32, f32, f32, f32)> {
        let (gx, gy) = self.grid_origin();
        if self.is_blocks() {
            let row = i.checked_sub(self.scroll)?;
            if row >= self.visible_rows() {
                return None;
            }
            let y = gy + self.px(row as f32 * BLOCK_ROW);
            Some((gx, y, gx + self.px(COLS as f32 * CELL), y + self.px(BLOCK_ROW)))
        } else {
            let row = (i / COLS).checked_sub(self.scroll)?;
            if row >= ROWS {
                return None;
            }
            let x = gx + self.px((i % COLS) as f32 * CELL);
            let y = gy + self.px(row as f32 * CELL);
            Some((x, y, x + self.px(CELL), y + self.px(CELL)))
        }
    }

    fn cat_rect(&self, i: usize) -> Option<(f32, f32, f32, f32)> {
        let row = i.checked_sub(self.cat_scroll)?;
        if row >= self.cat_rows() {
            return None;
        }
        let y = self.px(HEADER + row as f32 * CAT_ROW);
        Some((self.px(PAD), y, self.px(PAD + CATS_W), y + self.px(CAT_ROW)))
    }

    fn hit(&self, x: f32, y: f32) -> Hit {
        let inside = |r: (f32, f32, f32, f32)| x >= r.0 && x < r.2 && y >= r.1 && y < r.3;
        if inside(self.close_rect()) {
            return Hit::Close;
        }
        if self.back_rect().is_some_and(inside) {
            return Hit::Back;
        }
        if y < self.px(HEADER) {
            return Hit::Header;
        }
        for i in self.cat_scroll..self.sections.len() {
            match self.cat_rect(i) {
                Some(r) if inside(r) => return Hit::Cat(i),
                None => break,
                _ => {}
            }
        }
        let first = if self.is_blocks() { self.scroll } else { self.scroll * COLS };
        for i in first..self.cells.len() {
            match self.cell_rect(i) {
                Some(r) if inside(r) => return Hit::Cell(i),
                None => break,
                _ => {}
            }
        }
        Hit::None
    }

    // ---- 繪製 ----

    fn ensure_gfx(&mut self) -> bool {
        if self.gfx.is_none() {
            // SAFETY: 標準的 Direct2D／DirectWrite 建立。
            let made = unsafe {
                let d2d: WinResult<ID2D1Factory> = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None);
                let dwrite: WinResult<IDWriteFactory2> = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED);
                match (d2d, dwrite) {
                    (Ok(d2d), Ok(dwrite)) => Some(Gfx {
                        d2d,
                        dwrite,
                        target: None,
                        offscreen: None,
                        brush: None,
                        symbol: None,
                        text: None,
                        bold: None,
                        format_scale: 0.0,
                    }),
                    _ => None,
                }
            };
            self.gfx = made;
        }
        let scale = self.scale;
        let (wd, ht) = self.size();
        let hwnd = self.hwnd;
        let theme = self.theme;
        let Some(g) = self.gfx.as_mut() else { return false };
        if g.format_scale != scale {
            let make = |size: f32, bold: bool, center: bool| -> Option<IDWriteTextFormat> {
                // SAFETY: 參數有效。
                unsafe {
                    let f = g
                        .dwrite
                        .CreateTextFormat(
                            wide!("Microsoft JhengHei UI"),
                            None,
                            if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                            DWRITE_FONT_STYLE_NORMAL,
                            DWRITE_FONT_STRETCH_NORMAL,
                            size * scale,
                            wide!("zh-TW"),
                        )
                        .ok()?;
                    let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let _ = f.SetTextAlignment(if center { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING });
                    let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                    let _ = f.SetTrimming(&trim, None);
                    Some(f)
                }
            };
            g.symbol = make(SYMBOL_SIZE, false, true);
            g.text = make(TEXT_SIZE, false, false);
            g.bold = make(TEXT_SIZE, true, false);
            g.format_scale = scale;
        }
        if g.target.is_none() && g.offscreen.is_none() {
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_UNKNOWN, alphaMode: D2D1_ALPHA_MODE_UNKNOWN },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: windows::Win32::Foundation::HWND(hwnd),
                pixelSize: D2D_SIZE_U { width: wd.max(1) as u32, height: ht.max(1) as u32 },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            // SAFETY: 參數有效。
            unsafe {
                let Ok(t) = g.d2d.CreateHwndRenderTarget(&props, &hprops) else { return false };
                t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                g.brush = t.CreateSolidColorBrush(&theme.text, None).ok();
                g.target = Some(t);
            }
        }
        (g.target.is_some() || g.offscreen.is_some()) && g.brush.is_some() && g.symbol.is_some() && g.text.is_some() && g.bold.is_some()
    }

    fn paint(&mut self) {
        if !self.ensure_gfx() {
            return;
        }
        let t = self.theme;
        let (wd, ht) = self.size();
        let (wd, ht) = (wd as f32, ht as f32);
        let title = self.title();
        let hover = self.hover;
        let footer = self.notice.clone().unwrap_or_else(|| match hover {
            Hit::Cell(i) => self.cells.get(i).map_or_else(String::new, |c| self.model.describe(&self.dict, c)),
            _ => String::new(),
        });
        let footer = if footer.is_empty() {
            match &self.view {
                Section::Blocks => "點區塊名稱看裡面的符號".to_string(),
                _ => "點符號送出；右鍵點有 ▸ 的 emoji 展開膚色等變體".to_string(),
            }
        } else {
            footer
        };
        let rects: Vec<(usize, (f32, f32, f32, f32))> = {
            let first = if self.is_blocks() { self.scroll } else { self.scroll * COLS };
            (first..self.cells.len()).map_while(|i| self.cell_rect(i).map(|r| (i, r))).collect()
        };
        let cats: Vec<(usize, (f32, f32, f32, f32))> =
            (self.cat_scroll..self.sections.len()).map_while(|i| self.cat_rect(i).map(|r| (i, r))).collect();
        let back = self.back_rect();
        let close = self.close_rect();
        let s = self.scale;
        let rows_total = self.total_rows();
        let rows_vis = self.visible_rows();
        let scroll = self.scroll;
        let (gx, gy) = self.grid_origin();
        let Some(g) = self.gfx.as_ref() else { return };
        let rt: &ID2D1RenderTarget = match (&g.offscreen, &g.target) {
            (Some(o), _) => o,
            (None, Some(t)) => t,
            _ => return,
        };
        let (Some(brush), Some(fsym), Some(ftext), Some(fbold)) =
            (g.brush.as_ref(), g.symbol.as_ref(), g.text.as_ref(), g.bold.as_ref())
        else {
            return;
        };
        let rect = |r: (f32, f32, f32, f32)| D2D_RECT_F { left: r.0, top: r.1, right: r.2, bottom: r.3 };
        // SAFETY: 在 BeginDraw／EndDraw 之間使用有效的資源。
        let result = unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&t.background));
            let fill = |r: (f32, f32, f32, f32), c: &D2D1_COLOR_F, round: bool| {
                brush.SetColor(c);
                if round {
                    let rr = D2D1_ROUNDED_RECT { rect: rect(r), radiusX: RADIUS * s, radiusY: RADIUS * s };
                    rt.FillRoundedRectangle(&rr, brush);
                } else {
                    rt.FillRectangle(&rect(r), brush);
                }
            };
            let text = |str: &str, f: &IDWriteTextFormat, r: (f32, f32, f32, f32), c: &D2D1_COLOR_F| {
                brush.SetColor(c);
                let u: Vec<u16> = str.encode_utf16().collect();
                rt.DrawText(
                    &u,
                    f,
                    &rect(r),
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            };
            // 外框。
            fill((0.0, 0.0, wd, s.max(1.0)), &t.border, false);
            fill((0.0, ht - s.max(1.0), wd, ht), &t.border, false);
            fill((0.0, 0.0, s.max(1.0), ht), &t.border, false);
            fill((wd - s.max(1.0), 0.0, wd, ht), &t.border, false);

            // 標題列：返回或名稱、目前畫面、關閉。
            match back {
                Some(b) => {
                    if hover == Hit::Back {
                        fill(b, &t.hover, true);
                    }
                    text("‹ 返回", ftext, (b.0 + 8.0 * s, b.1, b.2, b.3), &t.text);
                }
                None => text("方倉符號", fbold, (8.0 * s + PAD * s, 0.0, PAD * s + CATS_W * s, HEADER * s), &t.secondary),
            }
            text(&title, fbold, (gx, 0.0, close.0 - 4.0 * s, HEADER * s), &t.text);
            if hover == Hit::Close {
                fill(close, &t.hover, false);
            }
            text("✕", ftext, (close.0 + (close.2 - close.0) / 2.0 - 5.0 * s, close.1, close.2, close.3), &t.text);
            fill((PAD * s, HEADER * s - s.max(1.0), wd - PAD * s, HEADER * s), &t.border, false);

            // 分類。
            for (i, r) in &cats {
                let selected = *i == self.cat;
                if selected {
                    fill(*r, &t.accent, true);
                } else if hover == Hit::Cat(*i) {
                    fill(*r, &t.hover, true);
                }
                let name = &self.sections[*i].0;
                text(name, ftext, (r.0 + 8.0 * s, r.1, r.2 - 4.0 * s, r.3), if selected { &t.accent_text } else { &t.text });
            }

            // 網格。
            for (i, r) in &rects {
                if hover == Hit::Cell(*i) {
                    fill(*r, &t.hover, true);
                }
                match &self.cells[*i] {
                    Cell::Symbol { text: sy, base, .. } => {
                        text(sy, fsym, *r, &t.text);
                        if base.is_some() && !matches!(self.view, Section::Variants(_)) {
                            // 有變體：右下角小三角。
                            text("▸", ftext, (r.2 - 12.0 * s, r.3 - 16.0 * s, r.2, r.3), &t.secondary);
                        }
                    }
                    Cell::Block { name, .. } => text(name, ftext, (r.0 + 8.0 * s, r.1, r.2 - 8.0 * s, r.3), &t.text),
                }
            }
            if self.cells.is_empty() {
                let msg = if self.view == Section::Search { "沒有符合的符號" } else { "這裡沒有系統字型畫得出來的符號" };
                text(msg, ftext, (gx + 8.0 * s, gy, gx + COLS as f32 * CELL * s, gy + CELL * s), &t.secondary);
            }
            // 捲軸。
            if rows_total > rows_vis {
                let track = ROWS as f32 * CELL * s;
                let h = (track * rows_vis as f32 / rows_total as f32).max(16.0 * s);
                let y = gy + (track - h) * scroll as f32 / (rows_total - rows_vis) as f32;
                let x = gx + COLS as f32 * CELL * s + 1.0 * s;
                fill((x, y, x + 3.0 * s, y + h), &t.secondary, true);
            }

            // 頁尾。
            let fy = (HEADER + ROWS as f32 * CELL) * s;
            fill((PAD * s, fy, wd - PAD * s, fy + s.max(1.0)), &t.border, false);
            text(&footer, ftext, (PAD * s + 8.0 * s, fy, wd - PAD * s - 8.0 * s, ht), &t.secondary);
            rt.EndDraw(None, None)
        };
        if result.is_err() {
            // 裝置遺失等：下次重建。
            if let Some(g) = self.gfx.as_mut() {
                g.target = None;
                g.brush = None;
            }
        }
    }

    // ---- 動作 ----

    fn click(&mut self, hit: Hit) {
        match hit {
            Hit::Close => hide(self.hwnd),
            Hit::Back => self.pop_view(),
            Hit::Cat(i) => self.select_cat(i),
            Hit::Cell(i) => match self.cells.get(i).cloned() {
                Some(Cell::Block { id, .. }) => self.push_view(Section::Block(id)),
                Some(Cell::Symbol { text, .. }) => {
                    if panel::insert(&text) {
                        self.recent.retain(|x| *x != text);
                        self.recent.insert(0, text.clone());
                        self.recent.truncate(MAX_RECENT);
                        if let Some(t) = sym::skin_tone_of(&text) {
                            self.tone = t;
                        }
                        self.notice = Some(format!("已送出 {text}"));
                    } else {
                        self.notice = Some("沒有連著的程式：請在要輸入的地方開符號表，再按 Ctrl+` 打開面板".to_string());
                    }
                }
                None => {}
            },
            _ => {}
        }
    }

    fn right_click(&mut self, hit: Hit) {
        if let Hit::Cell(i) = hit {
            if let Some(Cell::Symbol { base: Some(b), .. }) = self.cells.get(i).cloned() {
                if !matches!(self.view, Section::Variants(_)) {
                    self.push_view(Section::Variants(b));
                }
            }
        }
    }

    fn wheel(&mut self, x: f32, delta: i32) {
        let steps = -(delta / 40).clamp(-12, 12);
        if x < self.px(PAD + CATS_W + PAD / 2.0) {
            let max = self.sections.len().saturating_sub(self.cat_rows());
            self.cat_scroll = (self.cat_scroll as i64 + steps.signum() as i64 * 2).clamp(0, max as i64) as usize;
        } else {
            let max = self.total_rows().saturating_sub(self.visible_rows());
            self.scroll = (self.scroll as i64 + steps.signum() as i64 * 2).clamp(0, max as i64) as usize;
        }
    }

    fn release_target(&mut self) {
        if let Some(g) = self.gfx.as_mut() {
            g.target = None;
            g.brush = None;
        }
    }
}

// ---- 視窗 ----

fn hinstance() -> windows_sys::Win32::Foundation::HINSTANCE {
    // SAFETY: 取本程式的模組。
    unsafe { GetModuleHandleW(null()) }
}

fn hide(hwnd: HWND) {
    panel::detach();
    // SAFETY: 有效視窗。
    unsafe { ShowWindow(hwnd, SW_HIDE) };
}

fn invalidate(hwnd: HWND) {
    // SAFETY: 有效視窗。
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

fn monitor_scale(rc: &RECT) -> (f32, RECT) {
    // SAFETY: 標準查詢。
    unsafe {
        let mon = MonitorFromRect(rc, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 {
            dx = 96;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        GetMonitorInfoW(mon, &mut mi);
        (dx as f32 / 96.0, mi.rcWork)
    }
}

fn create_window() -> Option<HWND> {
    let class = w(CLASS);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(wndproc),
        hInstance: hinstance(),
        // SAFETY: 系統游標。
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    let title = w("方倉符號面板");
    // SAFETY: 註冊與建立視窗；類別已註冊時 RegisterClassExW 失敗但不影響。
    unsafe {
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            100,
            100,
            null_mut(),
            null_mut(),
            hinstance(),
            null(),
        );
        if hwnd.is_null() {
            return None;
        }
        let corner = DWMWCP_ROUND;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&corner as *const i32).cast(), 4);
        // 焦點換到別的程式就收起來。
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, null_mut(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        Some(hwnd)
    }
}

/// 前景視窗換了：不是面板連著的程式（也不是方倉助手自己）就收起面板。
unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32) {
    if hwnd.is_null() {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == GetCurrentProcessId() || Some(pid) == panel::client_pid() {
        return;
    }
    // 商店程式的外框（ApplicationFrameHost）與主控台視窗屬於別的程式，但打字的地方還是同一個。
    let mut cls = [0u16; 64];
    let n = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
    let cls = String::from_utf16_lossy(&cls[..n]);
    if cls == "ApplicationFrameWindow" || cls == "ConsoleWindowClass" || cls == "CASCADIA_HOSTING_WINDOW_CLASS" {
        return;
    }
    let target = with_panel(|p| p.hwnd);
    if let Some(h) = target {
        if IsWindowVisible(h) != 0 {
            hide(h);
        }
    }
}

/// 開面板（輸入法來連線時，由主視窗呼叫）：放在文字游標附近，不搶焦點。
pub fn open() {
    let shared = panel::shared();
    let exists = PANEL.with(|p| p.borrow().is_some());
    if !exists {
        let Some(dict) = ui::system_dict() else { return };
        let Some(hwnd) = create_window() else { return };
        let fonts = {
            // SAFETY: 標準的 DirectWrite 建立。
            let f: WinResult<IDWriteFactory2> = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) };
            f.ok().and_then(|f| Fonts::new(&f))
        };
        let p = Panel::new(hwnd, dict, fonts);
        PANEL.with(|cell| *cell.borrow_mut() = Some(p));
    }
    let (recent, tone) = ui::symbol_prefs();
    let place = with_panel(|p| {
        p.recent = recent;
        p.tone = tone;
        p.search = shared.state.as_ref().map(|s| s.items.clone()).unwrap_or_default();
        p.notice = None;
        p.reload_sections();
        let i = if p.search.is_empty() { p.sections.iter().position(|(_, s)| *s == Section::Recent).unwrap_or(0) } else { 0 };
        p.cat_scroll = 0;
        p.select_cat(i);
        // SAFETY: 有效視窗。
        let visible = unsafe { IsWindowVisible(p.hwnd) } != 0;
        let moved = !visible || p.generation != shared.generation;
        p.generation = shared.generation;
        moved.then_some(p.hwnd)
    })
    .flatten();
    if let Some(hwnd) = place {
        position(hwnd, shared.rect);
    }
    if let Some(h) = with_panel(|p| p.hwnd) {
        invalidate(h);
    }
}

/// 放在文字游標上方（放不下才放下方，避開候選視窗），並依所在螢幕的 DPI 縮放。
fn position(hwnd: HWND, caret: [i32; 4]) {
    let rc = RECT { left: caret[0], top: caret[1], right: caret[2], bottom: caret[3] };
    let (scale, work) = monitor_scale(&rc);
    let size = with_panel(|p| {
        if p.scale != scale {
            p.scale = scale;
            p.release_target();
        }
        p.size()
    });
    let Some((wd, ht)) = size else { return };
    let gap = (8.0 * scale) as i32;
    let mut y = rc.top - gap - ht;
    if y < work.top {
        // 下方：跳過候選視窗大約的高度。
        y = rc.bottom + gap + (110.0 * scale) as i32;
    }
    let x = rc.left.clamp(work.left, (work.right - wd).max(work.left));
    let y = y.clamp(work.top, (work.bottom - ht).max(work.top));
    // SAFETY: 有效視窗。
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, wd, ht, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    if let Some(Some(t)) = with_panel(|p| p.gfx.as_ref().and_then(|g| g.target.clone())) {
        // SAFETY: 有效的 render target。
        let _ = unsafe { t.Resize(&D2D_SIZE_U { width: wd as u32, height: ht as u32 }) };
    }
}

/// 輸入法的符號表狀態變了（使用者在原程式打搜尋）。
pub fn refresh() {
    let shared = panel::shared();
    let hwnd = with_panel(|p| {
        let items = shared.state.as_ref().map(|s| s.items.clone()).unwrap_or_default();
        let was = !p.search.is_empty();
        p.search = items;
        p.reload_sections();
        if !p.search.is_empty() {
            p.cat_scroll = 0;
            p.select_cat(0);
        } else if was && (p.view == Section::Search || p.sections.get(p.cat).is_none_or(|(_, s)| *s != Section::Search)) {
            let i = p.sections.iter().position(|(_, s)| *s == Section::Recent).unwrap_or(0);
            if p.view == Section::Search {
                p.select_cat(i);
            }
        }
        p.hwnd
    });
    if let Some(h) = hwnd {
        invalidate(h);
    }
}

fn client_point(lp: LPARAM) -> (f32, f32) {
    ((lp & 0xFFFF) as i16 as f32, ((lp >> 16) & 0xFFFF) as i16 as f32)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            BeginPaint(hwnd, &mut ps);
            with_panel(|p| p.paint());
            EndPaint(hwnd, &ps);
            return 0;
        }
        WM_NCHITTEST => {
            let mut pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            ScreenToClient(hwnd, &mut pt);
            if with_panel(|p| p.hit(pt.x as f32, pt.y as f32)) == Some(Hit::Header) {
                // 標題列可以拖曳移動。
                return HTCAPTION as LRESULT;
            }
            return HTCLIENT as LRESULT;
        }
        WM_MOUSEMOVE => {
            let (x, y) = client_point(lp);
            let changed = with_panel(|p| {
                if !p.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tme);
                    p.tracking = true;
                }
                let h = p.hit(x, y);
                let changed = h != p.hover;
                if changed {
                    p.hover = h;
                    if matches!(h, Hit::Cell(_)) {
                        p.notice = None;
                    }
                }
                changed
            });
            if changed == Some(true) {
                invalidate(hwnd);
            }
            return 0;
        }
        WM_MOUSELEAVE => {
            with_panel(|p| {
                p.tracking = false;
                p.hover = Hit::None;
            });
            invalidate(hwnd);
            return 0;
        }
        WM_LBUTTONUP => {
            let (x, y) = client_point(lp);
            with_panel(|p| {
                let h = p.hit(x, y);
                p.click(h);
            });
            invalidate(hwnd);
            return 0;
        }
        WM_RBUTTONUP => {
            let (x, y) = client_point(lp);
            with_panel(|p| {
                let h = p.hit(x, y);
                p.right_click(h);
            });
            invalidate(hwnd);
            return 0;
        }
        WM_MOUSEWHEEL => {
            let mut pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            ScreenToClient(hwnd, &mut pt);
            let delta = ((wp >> 16) & 0xFFFF) as i16 as i32;
            with_panel(|p| {
                p.wheel(pt.x as f32, delta);
                p.hover = p.hit(pt.x as f32, pt.y as f32);
            });
            invalidate(hwnd);
            return 0;
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            let dpi = GetDpiForWindow(hwnd).max(96);
            with_panel(|p| {
                p.scale = dpi as f32 / 96.0;
                p.release_target();
            });
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            return 0;
        }
        WM_SIZE => {
            let (wd, ht) = ((lp & 0xFFFF) as u32, ((lp >> 16) & 0xFFFF) as u32);
            if let Some(Some(t)) = with_panel(|p| p.gfx.as_ref().and_then(|g| g.target.clone())) {
                let _ = t.Resize(&D2D_SIZE_U { width: wd.max(1), height: ht.max(1) });
            }
            return 0;
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
            with_panel(|p| {
                p.theme = load_theme();
                p.cache.clear();
                p.block_cache.clear();
                p.emoji_max = None;
                p.release_target();
            });
            invalidate(hwnd);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

// ---- 截圖（開發與文件用：不必有輸入法連線，也不必有螢幕） ----

/// 把面板畫成 BMP 檔。`view` 是分類名稱，或「變體:基本形」；`hover` 是滑鼠停在第幾格；
/// `search` 模擬原程式裡的搜尋結果（以空白分隔的符號）。
pub fn snapshot(dict: Arc<Dict>, out: &std::path::Path, view: &str, scale: f32, hover: Option<usize>, search: &str, tone: u8) -> std::result::Result<(), String> {
    use windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_IGNORE;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS,
    };
    let fonts = {
        // SAFETY: 標準的 DirectWrite 建立。
        let f: WinResult<IDWriteFactory2> = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) };
        f.ok().and_then(|f| Fonts::new(&f))
    };
    let mut p = Panel::new(null_mut(), dict, fonts);
    p.scale = scale;
    p.tone = tone;
    p.search = search.split_whitespace().map(str::to_string).collect();
    p.reload_sections();
    if let Some(base) = view.strip_prefix("變體:") {
        p.select_cat(0);
        p.push_view(Section::Variants(base.to_string()));
    } else {
        let i = p.sections.iter().position(|(n, _)| n == view).ok_or_else(|| {
            let names: Vec<&str> = p.sections.iter().map(|(n, _)| n.as_str()).collect();
            format!("沒有這個分類：{view}（有：{}）", names.join("、"))
        })?;
        p.select_cat(i);
    }
    if let Some(h) = hover {
        p.hover = Hit::Cell(h);
    }
    let (wd, ht) = p.size();
    // SAFETY: 建立記憶體點陣圖並以 Direct2D 畫在上面；資源在函式結束前釋放。
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: wd,
            biHeight: -ht,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let dc = CreateCompatibleDC(null_mut());
        let mut bits: *mut core::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            DeleteDC(dc);
            return Err("無法建立點陣圖".into());
        }
        let old = SelectObject(dc, bmp);
        let result = (|| -> std::result::Result<(), String> {
            // 先建工廠與字型格式（沒有視窗，所以視窗的目標建不起來，回傳 false 沒關係）。
            let _ = p.ensure_gfx();
            let g = p.gfx.as_mut().ok_or("無法建立 Direct2D")?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let t = g.d2d.CreateDCRenderTarget(&props).map_err(|e| e.to_string())?;
            let rc = windows::Win32::Foundation::RECT { left: 0, top: 0, right: wd, bottom: ht };
            t.BindDC(windows::Win32::Graphics::Gdi::HDC(dc), &rc).map_err(|e| e.to_string())?;
            t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            g.brush = t.CreateSolidColorBrush(&p.theme.text, None).ok();
            g.offscreen = Some(t.into());
            p.paint();
            let data = std::slice::from_raw_parts(bits as *const u8, (wd * ht * 4) as usize);
            let mut f = Vec::with_capacity(54 + data.len());
            let size = 54 + data.len() as u32;
            f.extend_from_slice(b"BM");
            f.extend_from_slice(&size.to_le_bytes());
            f.extend_from_slice(&0u32.to_le_bytes());
            f.extend_from_slice(&54u32.to_le_bytes());
            f.extend_from_slice(&40u32.to_le_bytes());
            f.extend_from_slice(&wd.to_le_bytes());
            f.extend_from_slice(&(-ht).to_le_bytes());
            f.extend_from_slice(&1u16.to_le_bytes());
            f.extend_from_slice(&32u16.to_le_bytes());
            f.extend_from_slice(&[0u8; 24]);
            f.extend_from_slice(data);
            std::fs::write(out, f).map_err(|e| e.to_string())
        })();
        p.gfx = None;
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        result
    }
}
