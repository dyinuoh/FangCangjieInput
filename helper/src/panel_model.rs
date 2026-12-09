// SPDX-License-Identifier: GPL-3.0-or-later
//! 符號面板的內容（與畫面無關，可單獨測試）：左邊的分類、右邊網格裡的格子。
//!
//! 分類與輸入法候選視窗裡的符號表一樣：最近使用（接原本的常用符號）、精選分類、emoji 分類、
//! 所有符號（Unicode 區塊）；使用者在原程式打搜尋時，最上面多一個「搜尋結果」。
//! 有膚色變體的 emoji 以偏好膚色顯示；按右鍵展開全部變體。

use std::collections::HashMap;

use fangcang_core::punct;
use fangcang_core::symbols::{self as sym, FLAG_VARIANTS, KIND_BLOCK};
use fangcang_core::Dict;

/// 左邊的一個分類，或網格目前顯示的東西。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Section {
    /// 使用者在原程式打的搜尋（由輸入法同步過來）。
    Search,
    Recent,
    Category(u16),
    /// 所有符號：區塊清單。
    Blocks,
    Block(u16),
    /// 某個 emoji 的全部變體。
    Variants(String),
}

/// 網格裡的一格。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    /// 符號；`base` 是有變體時的基本形（右鍵展開變體用）。
    Symbol { text: String, base: Option<String>, flags: u32 },
    /// 所有符號裡的一個區塊。
    Block { id: u16, name: String },
}

impl Cell {
    pub fn text(&self) -> &str {
        match self {
            Cell::Symbol { text, .. } => text,
            Cell::Block { name, .. } => name,
        }
    }
}

pub struct Model {
    /// 符號 → 旗標（清單與變體）。
    flags: HashMap<String, u32>,
    /// 變體 → 基本形。
    bases: HashMap<String, String>,
}

impl Model {
    pub fn new(dict: &Dict) -> Model {
        let mut flags = HashMap::new();
        let mut bases = HashMap::new();
        for (k, f) in dict.text_entries(sym::LIST_ID) {
            // 同一個符號可能在好幾個分類（例如也在 Unicode 區塊裡），旗標合起來。
            if let Some(s) = k.get(7..) {
                *flags.entry(s.to_string()).or_insert(0) |= f;
            }
        }
        for (k, f) in dict.text_entries(sym::VAR_ID) {
            if let Some((base, rest)) = k.split_once('\t') {
                if let Some(v) = rest.get(2..) {
                    flags.entry(v.to_string()).or_insert(f);
                    bases.insert(v.to_string(), base.to_string());
                }
            }
        }
        Model { flags, bases }
    }

    pub fn flags(&self, s: &str) -> u32 {
        self.flags.get(s).copied().unwrap_or(0)
    }

    /// 左邊的分類清單。
    pub fn sections(&self, dict: &Dict, searching: bool) -> Vec<(String, Section)> {
        let mut v = Vec::new();
        if searching {
            v.push(("搜尋結果".to_string(), Section::Search));
        }
        v.push(("最近使用".to_string(), Section::Recent));
        let cats = sym::categories(dict);
        for c in cats.iter().filter(|c| c.kind != KIND_BLOCK) {
            v.push((c.name.to_string(), Section::Category(c.id)));
        }
        if cats.iter().any(|c| c.kind == KIND_BLOCK) {
            v.push(("所有符號".to_string(), Section::Blocks));
        }
        v
    }

    /// 一個符號的格子：有膚色變體的 emoji 換成偏好膚色（tone 1–5；0 表示不換）。
    pub fn symbol_cell(&self, dict: &Dict, s: &str, tone: u8) -> Cell {
        let f = self.flags(s);
        if let Some(base) = self.bases.get(s) {
            return Cell::Symbol { text: s.to_string(), base: Some(base.clone()), flags: f | FLAG_VARIANTS };
        }
        if f & FLAG_VARIANTS != 0 {
            if let Some(t) = (tone > 0).then(|| sym::toned_variant(dict, s, tone)).flatten() {
                return Cell::Symbol { text: t.to_string(), base: Some(s.to_string()), flags: self.flags(t) | FLAG_VARIANTS };
            }
            return Cell::Symbol { text: s.to_string(), base: Some(s.to_string()), flags: f };
        }
        Cell::Symbol { text: s.to_string(), base: None, flags: f }
    }

    /// 網格的內容（還沒過濾畫不出來的）。
    pub fn cells(&self, dict: &Dict, section: &Section, recent: &[String], search: &[String], tone: u8) -> Vec<Cell> {
        match section {
            Section::Search => search.iter().map(|s| self.symbol_cell(dict, s, tone)).collect(),
            Section::Recent => {
                let mut v: Vec<&str> = recent.iter().map(String::as_str).collect();
                for s in punct::SYMBOLS {
                    if !v.contains(s) {
                        v.push(s);
                    }
                }
                v.into_iter().map(|s| self.symbol_cell(dict, s, tone)).collect()
            }
            Section::Category(id) | Section::Block(id) => {
                sym::category_symbols(dict, *id).into_iter().map(|(s, _)| self.symbol_cell(dict, s, tone)).collect()
            }
            Section::Blocks => sym::categories(dict)
                .into_iter()
                .filter(|c| c.kind == KIND_BLOCK)
                .map(|c| Cell::Block { id: c.id, name: c.name.to_string() })
                .collect(),
            Section::Variants(base) => {
                let mut v = vec![Cell::Symbol { text: base.clone(), base: None, flags: self.flags(base) & !FLAG_VARIANTS }];
                v.extend(
                    sym::variants(dict, base)
                        .into_iter()
                        .map(|(s, f)| Cell::Symbol { text: s.to_string(), base: None, flags: f }),
                );
                v
            }
        }
    }

    /// 頁尾顯示的說明：名稱（變體沒有自己的名稱時用基本形的），單一字元加上碼位。
    pub fn describe(&self, dict: &Dict, cell: &Cell) -> String {
        let Cell::Symbol { text, base, .. } = cell else { return String::new() };
        let name = sym::display_name(dict, text)
            .or_else(|| base.as_deref().and_then(|b| sym::display_name(dict, b)))
            .unwrap_or("");
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if name.is_empty() => format!("U+{:04X}", c as u32),
            (Some(c), None) => format!("{name}　U+{:04X}", c as u32),
            _ => name.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fangcang_core::fcd::write_ext;
    use fangcang_core::symbols::{cat_key, list_key, name_key, var_key, FLAG_EMOJI, KIND_EMOJI};

    fn dict() -> Dict {
        let list = vec![
            (list_key(0x001, 0, "，"), 0),
            (list_key(0x010, 0, "👍"), FLAG_EMOJI | FLAG_VARIANTS),
            (list_key(0x100, 0, "☃"), 0),
            // 區塊裡的同一個 emoji 沒有變體旗標：不可蓋掉分類裡的。
            (list_key(0x100, 1, "👍"), FLAG_EMOJI),
        ];
        let cats = vec![
            (cat_key(0x001, "標點"), sym::KIND_CURATED),
            (cat_key(0x010, "人物"), KIND_EMOJI),
            (cat_key(0x100, "雜項符號"), KIND_BLOCK),
        ];
        let var = vec![
            (var_key("👍", 0, "👍🏻"), FLAG_EMOJI),
            (var_key("👍", 1, "👍🏼"), FLAG_EMOJI),
        ];
        let zh = vec![(name_key("👍", "讚", &[]), 0), (name_key("☃", "雪人", &[]), 0)];
        let bytes = write_ext(
            &[],
            &[(sym::LIST_ID, list), (sym::CAT_ID, cats), (sym::VAR_ID, var), (sym::ZH_ID, zh)],
            0,
        )
        .unwrap();
        Dict::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn sections_and_cells() {
        let d = dict();
        let m = Model::new(&d);
        let names: Vec<String> = m.sections(&d, false).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["最近使用", "標點", "人物", "所有符號"]);
        assert_eq!(m.sections(&d, true)[0].1, Section::Search);

        // 偏好膚色 2：👍 顯示成 👍🏼，基本形記著，右鍵可展開。
        let cells = m.cells(&d, &Section::Category(0x010), &[], &[], 2);
        assert_eq!(
            cells,
            [Cell::Symbol { text: "👍🏼".into(), base: Some("👍".into()), flags: FLAG_EMOJI | FLAG_VARIANTS }]
        );
        assert_eq!(m.describe(&d, &cells[0]), "讚");
        let v: Vec<String> =
            m.cells(&d, &Section::Variants("👍".into()), &[], &[], 2).iter().map(|c| c.text().to_string()).collect();
        assert_eq!(v, ["👍", "👍🏻", "👍🏼"]);

        // 最近使用接原本的常用符號，不重複。
        let recent = m.cells(&d, &Section::Recent, &["☃".into(), "，".into()], &[], 0);
        assert_eq!(recent[0].text(), "☃");
        assert_eq!(recent[1].text(), "，");
        assert_eq!(recent.iter().filter(|c| c.text() == "，").count(), 1);
        assert_eq!(m.describe(&d, &recent[0]), "雪人　U+2603");

        assert_eq!(m.cells(&d, &Section::Block(0x100), &[], &[], 2)[1].text(), "👍🏼");
        assert_eq!(m.cells(&d, &Section::Blocks, &[], &[], 0), [Cell::Block { id: 0x100, name: "雜項符號".into() }]);
        assert_eq!(m.cells(&d, &Section::Search, &[], &["☃".into()], 0)[0].text(), "☃");
    }
}
