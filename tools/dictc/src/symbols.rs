// SPDX-License-Identifier: GPL-3.0-or-later
//! `dictc import-symbols`：從 Unicode 字元資料庫、emoji-test.txt、CLDR 與方倉自編的分類表
//! 產生 data/symbols.tsv；`dictc build --symbols` 再把它編進 system.fcd（見 core/src/symbols.rs）。
//!
//! data/symbols.tsv 每行以 Tab 分隔，第一欄是種類：
//!
//! ```text
//! C  分類代號（3 位十六進位）  種類（0 精選、1 emoji、2 區塊）  分類名稱
//! S  分類代號  符號  旗標（1 = emoji、2 = 有變體）          依分類內順序排列
//! N  符號  中文名稱  中文關鍵字（以 | 分隔）
//! E  符號  英文名稱  英文關鍵字（以 | 分隔）
//! V  基本形  變體                                          依變體順序排列
//! ```

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use fangcang_core::symbols::{self as sym, FLAG_EMOJI, FLAG_VARIANTS, KIND_BLOCK, KIND_CURATED, KIND_EMOJI};

use crate::{read_text, Result};

/// emoji-test.txt 的分組 → （分類代號，中文名稱）。Component（膚色、髮型元件）不收。
const EMOJI_GROUPS: &[(&str, u16, &str)] = &[
    ("Smileys & Emotion", 0x010, "笑臉與情感"),
    ("People & Body", 0x011, "人物與身體"),
    ("Animals & Nature", 0x012, "動物與自然"),
    ("Food & Drink", 0x013, "食物與飲料"),
    ("Travel & Places", 0x014, "旅遊與地點"),
    ("Activities", 0x015, "活動"),
    ("Objects", 0x016, "物品"),
    ("Symbols", 0x017, "符號"),
    ("Flags", 0x018, "旗幟"),
];

/// 「所有符號」底下各區塊的分類代號從這裡開始。
const FIRST_BLOCK_ID: u16 = 0x100;

const SKIN_TONES: std::ops::RangeInclusive<char> = '\u{1F3FB}'..='\u{1F3FF}';
const VS16: char = '\u{FE0F}';
/// 方向變體的結尾：ZWJ ＋ ➡ ＋ VS16（例如 🏃‍➡️）。
const DIRECTION_SUFFIX: &str = "\u{200D}\u{27A1}\u{FE0F}";

/// UnicodeData.txt：碼位 → （一般類別，英文名稱）。只收單一碼位的條目（範圍條目都是文字或私用區）。
pub(crate) fn parse_unicode_data(text: &str) -> BTreeMap<u32, (String, String)> {
    let mut m = BTreeMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split(';').collect();
        if f.len() < 3 || f[1].starts_with('<') {
            continue;
        }
        if let Ok(cp) = u32::from_str_radix(f[0], 16) {
            m.insert(cp, (f[2].to_string(), f[1].to_string()));
        }
    }
    m
}

/// Blocks.txt：（起、迄、英文名稱）。
pub(crate) fn parse_blocks(text: &str) -> Vec<(u32, u32, String)> {
    let mut v = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((range, name)) = line.split_once(';') else { continue };
        let Some((a, b)) = range.trim().split_once("..") else { continue };
        if let (Ok(a), Ok(b)) = (u32::from_str_radix(a, 16), u32::from_str_radix(b, 16)) {
            v.push((a, b, name.trim().to_string()));
        }
    }
    v
}

/// emoji-test.txt 的一筆完整限定（fully-qualified）emoji。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EmojiEntry {
    pub group: String,
    pub seq: String,
    pub name: String,
    /// emoji 版本 ×10（E16.0 → 160）。
    pub version: u32,
}

impl EmojiEntry {
    fn flags(&self) -> u32 {
        FLAG_EMOJI | (self.version.min(255) << 8)
    }
}

pub(crate) fn parse_emoji_test(text: &str) -> Vec<EmojiEntry> {
    let mut out = Vec::new();
    let mut group = String::new();
    for line in text.lines() {
        if let Some(g) = line.strip_prefix("# group:") {
            group = g.trim().to_string();
            continue;
        }
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let Some((cps, rest)) = line.split_once(';') else { continue };
        let Some((status, comment)) = rest.split_once('#') else { continue };
        if status.trim() != "fully-qualified" {
            continue;
        }
        let seq: Option<String> = cps.split_whitespace().map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32)).collect();
        let Some(seq) = seq else { continue };
        // 註解：「😀 E1.0 grinning face」。
        let mut parts = comment.trim().splitn(3, ' ');
        let version = parts
            .nth(1)
            .and_then(|v| v.strip_prefix('E'))
            .and_then(|v| v.parse::<f64>().ok())
            .map_or(0, |v| (v * 10.0).round() as u32);
        let name = parts.next().unwrap_or("").trim().to_string();
        out.push(EmojiEntry { group: group.clone(), seq, name, version });
    }
    out
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// CLDR annotations（含 annotationsDerived）：符號（已去掉 U+FE0F）→ （名稱，關鍵字）。
pub(crate) fn parse_cldr_annotations(xml: &str, out: &mut HashMap<String, (String, Vec<String>)>) {
    let mut rest = xml;
    while let Some(i) = rest.find("<annotation cp=\"") {
        rest = &rest[i + "<annotation cp=\"".len()..];
        let Some(q) = rest.find('"') else { break };
        let cp = unescape_xml(&rest[..q]);
        let Some(gt) = rest.find('>') else { break };
        let attrs = &rest[q + 1..gt];
        let Some(end) = rest.find("</annotation>") else { break };
        let body = unescape_xml(rest[gt + 1..end].trim());
        rest = &rest[end..];
        if attrs.contains("draft=\"unconfirmed\"") || body.is_empty() || body == "↑↑↑" {
            continue;
        }
        let e = out.entry(cp).or_default();
        if attrs.contains("type=\"tts\"") {
            e.0 = body;
        } else {
            e.1 = body.split('|').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
        }
    }
}

/// 一般類別是否可當符號（排除控制、格式、組合、空白、代理、私用與未指派）。
fn printable(gc: &str) -> bool {
    !matches!(gc, "Cc" | "Cf" | "Cs" | "Co" | "Cn" | "Mn" | "Mc" | "Me" | "Zs" | "Zl" | "Zp")
}

/// 「所有符號」收的類別：符號、標點、數字符號。
fn is_symbol_class(gc: &str) -> bool {
    gc.starts_with('S') || gc.starts_with('P') || gc == "No" || gc == "Nl"
}

fn parse_cp(s: &str) -> Option<u32> {
    u32::from_str_radix(s.strip_prefix("U+")?, 16).ok()
}

/// 精選分類表（data/symbols/categories.txt）：（代號，名稱，符號）。
pub(crate) fn parse_categories(text: &str, ucd: &BTreeMap<u32, (String, String)>) -> Result<Vec<(u16, String, Vec<String>)>> {
    let mut cats: Vec<(u16, String, Vec<String>)> = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = |why: &str| format!("categories.txt 第 {} 行：{why}：{line}", ln + 1);
        if let Some(h) = line.strip_prefix('@') {
            let (id, name) = h.split_once(' ').ok_or_else(|| bad("分類行應為「@代號 名稱」"))?;
            let id = u16::from_str_radix(id, 16).map_err(|_| bad("代號不是十六進位"))?;
            if id == 0 || id >= 0x10 || cats.iter().any(|c| c.0 == id) {
                return Err(bad("代號須為 01～0f 且不重複"));
            }
            cats.push((id, name.trim().to_string(), Vec::new()));
            continue;
        }
        let Some(cat) = cats.last_mut() else { return Err(bad("第一個分類行之前不能有符號")) };
        for tok in line.split_whitespace() {
            if let Some(gc) = tok.strip_prefix('&') {
                if gc.is_empty() {
                    return Err(bad("& 後面要接一般類別"));
                }
                for (&cp, (g, _)) in ucd {
                    if g == gc || (gc.len() == 1 && g.starts_with(gc)) {
                        if let Some(c) = char::from_u32(cp) {
                            cat.2.push(c.to_string());
                        }
                    }
                }
            } else if tok.starts_with("U+") {
                let (a, b) = match tok.split_once("..") {
                    Some((a, b)) => (parse_cp(a), parse_cp(b)),
                    None => (parse_cp(tok), parse_cp(tok)),
                };
                let (Some(a), Some(b)) = (a, b) else { return Err(bad("碼位格式錯誤")) };
                if a > b {
                    return Err(bad("範圍起點大於終點"));
                }
                for cp in a..=b {
                    let ok = ucd.get(&cp).is_some_and(|(g, _)| printable(g));
                    if let (true, Some(c)) = (ok, char::from_u32(cp)) {
                        cat.2.push(c.to_string());
                    }
                }
            } else if let Some(inner) = tok.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
                if inner.is_empty() {
                    return Err(bad("{} 是空的"));
                }
                cat.2.push(inner.to_string());
            } else {
                cat.2.extend(tok.chars().map(|c| c.to_string()));
            }
        }
    }
    for c in &mut cats {
        let mut seen = HashSet::new();
        c.2.retain(|s| seen.insert(s.clone()));
    }
    cats.sort_by_key(|c| c.0);
    Ok(cats)
}

/// 去掉膚色、VS16 與方向結尾，用來把變體對到基本形。
fn variant_key(seq: &str) -> String {
    let s = seq.strip_suffix(DIRECTION_SUFFIX).unwrap_or(seq);
    s.chars().filter(|c| !SKIN_TONES.contains(c) && *c != VS16).collect()
}

fn is_variant(seq: &str) -> bool {
    seq.chars().any(|c| SKIN_TONES.contains(&c)) || seq.ends_with(DIRECTION_SUFFIX)
}

/// 匯入的全部結果。
#[derive(Debug, Default)]
pub(crate) struct Symbols {
    pub cats: Vec<(u16, u32, String)>,
    pub lists: Vec<(u16, String, u32)>,
    pub names_zh: BTreeMap<String, (String, Vec<String>)>,
    pub names_en: BTreeMap<String, (String, Vec<String>)>,
    pub variants: Vec<(String, String, u32)>,
    /// 各 emoji 版本的探測字（該版本第一個單一碼位的 emoji），用來判斷系統 emoji 字型支援到哪一版。
    pub probes: Vec<(u32, String)>,
}

pub(crate) struct Sources<'a> {
    pub unicode_data: &'a str,
    pub blocks: &'a str,
    pub emoji_test: &'a str,
    pub cldr_zh: &'a [String],
    pub cldr_en: &'a [String],
    pub categories: &'a str,
    pub blocks_zh: &'a str,
    pub names_zh: &'a str,
}

/// 自編中文名稱（data/symbols/names-zh.tsv）：符號 → （名稱，關鍵字）。
fn parse_manual_names(text: &str) -> Result<HashMap<String, (String, Vec<String>)>> {
    let mut m = HashMap::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 2 || f[0].is_empty() || f[1].is_empty() {
            return Err(format!("names-zh.tsv 第 {} 行格式錯誤：{line}", i + 1));
        }
        let kw = f.get(2).map_or(Vec::new(), |k| k.split('|').filter(|x| !x.is_empty()).map(str::to_string).collect());
        m.insert(f[0].to_string(), (f[1].to_string(), kw));
    }
    Ok(m)
}

/// UnicodeData.txt 的分解欄（第 6 欄，例如 `<circle> 0031`）與數值欄（第 9 欄）。
fn parse_decompositions(text: &str) -> HashMap<u32, (String, String)> {
    let mut m = HashMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split(';').collect();
        if f.len() > 8 && (!f[5].is_empty() || !f[8].is_empty()) {
            if let Ok(cp) = u32::from_str_radix(f[0], 16) {
                m.insert(cp, (f[5].to_string(), f[8].to_string()));
            }
        }
    }
    m
}

/// 依 Unicode 資料推出中文名稱：相容分解（圓圈、上標、全形…）與注音、假名、希臘、西里爾等字母。
fn rule_name(c: char, ucd: &BTreeMap<u32, (String, String)>, decomp: &HashMap<u32, (String, String)>) -> Option<(String, Vec<String>)> {
    let cp = c as u32;
    let numeric = decomp.get(&cp).map(|(_, n)| n.as_str()).filter(|n| !n.is_empty());
    if let Some((d, _)) = decomp.get(&cp) {
        if let Some((tag, rest)) = d.strip_prefix('<').and_then(|x| x.split_once('>')) {
            let base: Option<String> =
                rest.split_whitespace().map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32)).collect();
            let base = base?;
            let prefix = match tag {
                "circle" => "圓圈",
                "super" => "上標",
                "sub" => "下標",
                "wide" => "全形",
                "narrow" => "半形",
                "square" => "方形",
                "fraction" => "分數",
                "vertical" => "直排",
                "small" => "小型",
                "compat" if base.starts_with('(') => "括號",
                "compat" if base.ends_with('.') => "數字句點",
                _ => return None,
            };
            let inner = base.trim_matches(|x| x == '(' || x == ')' || x == '.').to_string();
            let name = if tag == "fraction" { base.clone() } else { format!("{prefix}{inner}") };
            return Some((name, vec![inner, prefix.to_string()]));
        }
    }
    let (_, en) = ucd.get(&cp)?;
    let script = [
        ("BOPOMOFO", "注音符號"),
        ("HIRAGANA", "平假名"),
        ("KATAKANA", "片假名"),
        ("GREEK", "希臘字母"),
        ("CYRILLIC", "西里爾字母"),
        ("BOX DRAWINGS", "框線"),
        ("BRAILLE PATTERN", "點字"),
        ("ROMAN NUMERAL", "羅馬數字"),
        ("NEGATIVE CIRCLED", "黑底圓圈數字"),
        ("MAHJONG TILE", "麻將牌"),
        ("PLAYING CARD", "撲克牌"),
        ("DOMINO TILE", "骨牌"),
        ("HEXAGRAM FOR", "易經卦"),
        ("CHESS", "西洋棋"),
    ];
    let (_, zh) = script.iter().find(|(k, _)| en.contains(k))?;
    let numbered = matches!(*zh, "羅馬數字" | "黑底圓圈數字");
    match numeric {
        Some(n) if numbered => Some((format!("{zh}{n}"), vec![zh.to_string(), n.to_string()])),
        _ => Some((format!("{zh}{c}"), vec![zh.to_string()])),
    }
}

pub(crate) fn collect(src: &Sources) -> Result<Symbols> {
    let ucd = parse_unicode_data(src.unicode_data);
    if ucd.is_empty() {
        return Err("UnicodeData.txt 沒有內容".into());
    }
    let mut out = Symbols::default();

    // 精選分類。
    for (id, name, list) in parse_categories(src.categories, &ucd)? {
        out.cats.push((id, KIND_CURATED, name));
        out.lists.extend(list.into_iter().map(|s| (id, s, 0)));
    }

    // emoji：基本形依 emoji-test 的順序放進各分組，變體另列。
    let emoji = parse_emoji_test(src.emoji_test);
    if emoji.is_empty() {
        return Err("emoji-test.txt 沒有內容".into());
    }
    let mut base_of: HashMap<String, String> = HashMap::new();
    for e in emoji.iter().filter(|e| !is_variant(&e.seq)) {
        base_of.entry(variant_key(&e.seq)).or_insert_with(|| e.seq.clone());
    }
    let mut has_variants = HashSet::new();
    for e in emoji.iter().filter(|e| is_variant(&e.seq)) {
        if let Some(base) = base_of.get(&variant_key(&e.seq)) {
            out.variants.push((base.clone(), e.seq.clone(), e.flags()));
            has_variants.insert(base.clone());
        }
    }
    let emoji_set: HashMap<&str, u32> = emoji.iter().map(|e| (e.seq.as_str(), e.flags())).collect();
    for e in &emoji {
        if e.seq.chars().count() == 1 && !out.probes.iter().any(|(v, _)| *v == e.version) {
            out.probes.push((e.version, e.seq.clone()));
        }
    }
    out.probes.sort();
    for &(group, id, name) in EMOJI_GROUPS {
        out.cats.push((id, KIND_EMOJI, name.to_string()));
        for e in emoji.iter().filter(|e| e.group == group && !is_variant(&e.seq)) {
            let f = e.flags() | if has_variants.contains(&e.seq) { FLAG_VARIANTS } else { 0 };
            out.lists.push((id, e.seq.clone(), f));
        }
    }
    // 精選分類裡本身就是完整 emoji 的字元（例如 😀）也標成 emoji。
    for (_, s, f) in out.lists.iter_mut() {
        if let Some(ef) = emoji_set.get(s.as_str()) {
            *f |= ef;
        }
    }

    // 所有符號：每個有符號類字元的區塊一個分類。
    let zh_blocks: HashMap<&str, &str> = src
        .blocks_zh
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.trim_end_matches('\r').split_once('\t'))
        .collect();
    let mut next = FIRST_BLOCK_ID;
    for (a, b, name) in parse_blocks(src.blocks) {
        let chars: Vec<String> = ucd
            .range(a..=b)
            .filter(|(_, (g, _))| is_symbol_class(g))
            .filter_map(|(&cp, _)| char::from_u32(cp).map(|c| c.to_string()))
            .collect();
        if chars.is_empty() {
            continue;
        }
        let zh = zh_blocks.get(name.as_str()).map_or(name.clone(), |s| s.to_string());
        out.cats.push((next, KIND_BLOCK, zh));
        for c in chars {
            let f = emoji_set.get(c.as_str()).copied().unwrap_or(0);
            out.lists.push((next, c, f));
        }
        next = next.checked_add(1).ok_or("區塊太多")?;
    }

    // 名稱：CLDR 以去掉 VS16 的符號為鍵；英文查不到時用 Unicode 字元名稱。
    let mut zh = HashMap::new();
    for x in src.cldr_zh {
        parse_cldr_annotations(x, &mut zh);
    }
    let mut en = HashMap::new();
    for x in src.cldr_en {
        parse_cldr_annotations(x, &mut en);
    }
    let mut all: Vec<&str> = out.lists.iter().map(|(_, s, _)| s.as_str()).collect();
    all.extend(out.variants.iter().map(|(_, v, _)| v.as_str()));
    let emoji_names: HashMap<&str, &str> = emoji.iter().map(|e| (e.seq.as_str(), e.name.as_str())).collect();
    let manual = parse_manual_names(src.names_zh)?;
    let decomp = parse_decompositions(src.unicode_data);
    // 精選分類的名稱當關鍵字（打「箭頭」找得到沒有中文名的箭頭）。
    let cat_names: HashMap<u16, &str> = out.cats.iter().filter(|c| c.1 == KIND_CURATED).map(|c| (c.0, c.2.as_str())).collect();
    let mut cat_kw: HashMap<&str, Vec<String>> = HashMap::new();
    for (id, s, _) in &out.lists {
        if let Some(n) = cat_names.get(id) {
            let v = cat_kw.entry(s.as_str()).or_default();
            if !v.iter().any(|x| x == n) {
                v.push(n.to_string());
            }
        }
    }
    for s in all {
        let key: String = s.chars().filter(|&c| c != VS16).collect();
        let single = {
            let mut it = s.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => Some(c),
                _ => None,
            }
        };
        let (name, mut kw) = if let Some(m) = manual.get(s) {
            m.clone()
        } else if let Some((n, k)) = zh.get(&key).or_else(|| zh.get(s)).filter(|(n, _)| !n.is_empty()) {
            (n.clone(), k.clone())
        } else if let Some(r) = single.and_then(|c| rule_name(c, &ucd, &decomp)) {
            r
        } else {
            (String::new(), Vec::new())
        };
        if let Some(extra) = cat_kw.get(s) {
            for e in extra {
                if !kw.contains(e) && name != *e {
                    kw.push(e.clone());
                }
            }
        }
        // 沒有名稱只有分類關鍵字時名稱留空（頁尾改顯示英文名稱）。
        if !name.is_empty() || !kw.is_empty() {
            kw.dedup();
            out.names_zh.insert(s.to_string(), (name, kw));
        }
        let fallback = || -> Option<String> {
            if let Some(n) = emoji_names.get(s) {
                return Some(n.to_string());
            }
            let mut it = s.chars();
            let c = it.next()?;
            if it.next().is_some() {
                return None;
            }
            ucd.get(&(c as u32)).map(|(_, n)| n.to_lowercase())
        };
        let cldr = en.get(&key).or_else(|| en.get(s));
        let name = cldr.map(|(n, _)| n.to_lowercase()).filter(|n| !n.is_empty()).or_else(fallback);
        if let Some(n) = name {
            let kw = cldr.map(|(_, k)| k.iter().map(|x| x.to_lowercase()).collect()).unwrap_or_default();
            out.names_en.insert(s.to_string(), (n, kw));
        }
    }
    Ok(out)
}

/// 寫成 data/symbols.tsv。
pub(crate) fn to_tsv(s: &Symbols, header: &str) -> String {
    let mut t = String::new();
    t.push_str(header);
    for (id, kind, name) in &s.cats {
        let _ = writeln!(t, "C\t{id:03x}\t{kind}\t{name}");
    }
    for (id, sym, f) in &s.lists {
        let _ = writeln!(t, "S\t{id:03x}\t{sym}\t{f}");
    }
    let clean = |x: &str| x.replace(['\t', '\n', '|'], " ");
    for (sym, (n, k)) in &s.names_zh {
        let kw: Vec<String> = k.iter().map(|x| clean(x)).collect();
        let _ = writeln!(t, "N\t{sym}\t{}\t{}", clean(n), kw.join("|"));
    }
    for (sym, (n, k)) in &s.names_en {
        let kw: Vec<String> = k.iter().map(|x| clean(x)).collect();
        let _ = writeln!(t, "E\t{sym}\t{}\t{}", clean(n), kw.join("|"));
    }
    for (b, v, f) in &s.variants {
        let _ = writeln!(t, "V\t{b}\t{v}\t{f}");
    }
    for (ver, c) in &s.probes {
        let _ = writeln!(t, "P\t{ver}\t{c}");
    }
    t
}

/// 讀 data/symbols.tsv，轉成 system.fcd 的文字表 40～44。
pub(crate) fn read_tsv(path: &str) -> Result<Vec<(u32, Vec<(String, u32)>)>> {
    let mut list = Vec::new();
    let mut cats = Vec::new();
    let mut zh = Vec::new();
    let mut en = Vec::new();
    let mut var = Vec::new();
    let mut probes = Vec::new();
    let mut counts: HashMap<u16, usize> = HashMap::new();
    let mut vcounts: HashMap<String, usize> = HashMap::new();
    for (i, line) in read_text(path)?.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        let bad = || format!("{path} 第 {} 行格式錯誤：{line}", i + 1);
        let id = |s: &str| u16::from_str_radix(s, 16).map_err(|_| bad());
        match (f[0], f.len()) {
            ("C", 4) => cats.push((sym::cat_key(id(f[1])?, f[3]), f[2].parse::<u32>().map_err(|_| bad())?)),
            ("S", 4) => {
                let c = id(f[1])?;
                let n = counts.entry(c).or_default();
                if *n > 0xFFFF || f[2].is_empty() {
                    return Err(bad());
                }
                list.push((sym::list_key(c, *n, f[2]), f[3].parse::<u32>().map_err(|_| bad())?));
                *n += 1;
            }
            ("N", 4) | ("E", 4) => {
                let kw: Vec<&str> = f[3].split('|').collect();
                let k = sym::name_key(f[1], f[2], &kw);
                if f[0] == "N" { zh.push((k, 0)) } else { en.push((k, 0)) }
            }
            ("V", 4) => {
                let n = vcounts.entry(f[1].to_string()).or_default();
                if *n > 0xFF {
                    return Err(bad());
                }
                var.push((sym::var_key(f[1], *n, f[2]), f[3].parse::<u32>().map_err(|_| bad())?));
                *n += 1;
            }
            ("P", 3) => {
                let v = f[1].parse::<u32>().map_err(|_| bad())?;
                probes.push((sym::probe_key(v, f[2]), 0));
            }
            _ => return Err(bad()),
        }
    }
    Ok(vec![(sym::LIST_ID, list), (sym::ZH_ID, zh), (sym::EN_ID, en), (sym::VAR_ID, var), (sym::CAT_ID, cats), (sym::PROBE_ID, probes)])
}

fn read_opt(dir: &Path, name: &str) -> Result<String> {
    let p = dir.join(name);
    read_text(&p.to_string_lossy())
}

/// `dictc import-symbols --unicode data/unicode --cldr data/cldr --categories data/symbols/categories.txt
///  --blocks-zh data/symbols/blocks-zh.tsv -o data/symbols.tsv`
pub(crate) fn import(opts: &HashMap<String, String>) -> Result<()> {
    let get = |k: &str| opts.get(k).ok_or_else(crate::usage);
    let uni = Path::new(get("unicode")?);
    let cldr = Path::new(get("cldr")?);
    let out = get("o")?;
    let unicode_data = read_opt(uni, "UnicodeData.txt")?;
    let blocks = read_opt(uni, "Blocks.txt")?;
    let emoji_test = read_opt(uni, "emoji-test.txt")?;
    let cldr_zh = vec![read_opt(cldr, "annotations-zh_Hant.xml")?, read_opt(cldr, "annotationsDerived-zh_Hant.xml")?];
    let cldr_en = vec![read_opt(cldr, "annotations-en.xml")?, read_opt(cldr, "annotationsDerived-en.xml")?];
    let categories = read_text(get("categories")?)?;
    let blocks_zh = match opts.get("blocks-zh") {
        Some(p) => read_text(p)?,
        None => String::new(),
    };
    let names_zh = match opts.get("names-zh") {
        Some(p) => read_text(p)?,
        None => String::new(),
    };
    let version = |text: &str, tag: &str| -> String {
        text.lines().find_map(|l| l.strip_prefix(tag)).unwrap_or("?").trim().to_string()
    };
    let src = Sources {
        unicode_data: &unicode_data,
        blocks: &blocks,
        emoji_test: &emoji_test,
        cldr_zh: &cldr_zh,
        cldr_en: &cldr_en,
        categories: &categories,
        blocks_zh: &blocks_zh,
        names_zh: &names_zh,
    };
    let s = collect(&src)?;
    let header = format!(
        "# 由 tools/dictc import-symbols 產生，請勿手動修改。來源與授權見 data/LICENSES.md\n\
         # Unicode {}（Blocks.txt）、Emoji {}、CLDR annotations（zh_Hant、en）、data/symbols/categories.txt\n",
        version(&blocks, "# Blocks-").trim_end_matches(".txt"),
        version(&emoji_test, "# Version:"),
    );
    std::fs::write(out, to_tsv(&s, &header)).map_err(|e| format!("寫入 {out} 失敗：{e}"))?;
    let blocks_n = s.cats.iter().filter(|c| c.1 == KIND_BLOCK).count();
    let in_blocks = s.lists.iter().filter(|l| l.0 >= FIRST_BLOCK_ID).count();
    eprintln!(
        "分類 {}（其中區塊 {blocks_n}）、清單 {} 筆（區塊內 {in_blocks}）、中文名 {}、英文名 {}、變體 {}",
        s.cats.len(),
        s.lists.len(),
        s.names_zh.len(),
        s.names_en.len(),
        s.variants.len()
    );
    let missing: Vec<&str> = s.cats.iter().filter(|c| c.1 == KIND_BLOCK && c.2.is_ascii()).map(|c| c.2.as_str()).collect();
    if !missing.is_empty() {
        eprintln!("沒有中文名稱的區塊 {} 個：{}", missing.len(), missing.join("、"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const UCD: &str = "0021;EXCLAMATION MARK;Po;0;ON;;;;;N;;;;;\n\
        002B;PLUS SIGN;Sm;0;ES;;;;;N;;;;;\n\
        0041;LATIN CAPITAL LETTER A;Lu;0;L;;;;;N;;;;0061;\n\
        0300;COMBINING GRAVE ACCENT;Mn;230;NSM;;;;;N;;;;;\n\
        2190;LEFTWARDS ARROW;Sm;0;ON;;;;;N;;;;;\n\
        2192;RIGHTWARDS ARROW;Sm;0;ON;;;;;N;;;;;\n\
        2603;SNOWMAN;So;0;ON;;;;;N;;;;;\n\
        2764;HEAVY BLACK HEART;So;0;ON;;;;;N;;;;;\n\
        3400;<CJK Ideograph Extension A, First>;Lo;0;L;;;;;N;;;;;\n\
        1F44D;THUMBS UP SIGN;So;0;ON;;;;;N;;;;;\n\
        1F600;GRINNING FACE;So;0;ON;;;;;N;;;;;\n";

    const BLOCKS: &str = "# Blocks-18.0.0.txt\n0000..007F; Basic Latin\n0300..036F; Combining Diacritical Marks\n\
        2190..21FF; Arrows\n2600..26FF; Miscellaneous Symbols\n1F300..1F5FF; Miscellaneous Symbols and Pictographs\n\
        1F600..1F64F; Emoticons\n";

    const EMOJI: &str = "# Version: 18.0\n# group: Smileys & Emotion\n# subgroup: face-smiling\n\
        1F600 ; fully-qualified # 😀 E1.0 grinning face\n\
        2764 FE0F ; fully-qualified # ❤️ E0.6 red heart\n\
        2764 ; unqualified # ❤ E0.6 red heart\n\
        # group: People & Body\n\
        1F44D ; fully-qualified # 👍 E0.6 thumbs up\n\
        1F44D 1F3FB ; fully-qualified # 👍🏻 E1.0 thumbs up: light skin tone\n\
        1F3C3 ; fully-qualified # 🏃 E0.6 person running\n\
        1F3C3 200D 27A1 FE0F ; fully-qualified # 🏃‍➡️ E15.1 person running facing right\n\
        # group: Component\n1F3FB ; fully-qualified # 🏻 E1.0 light skin tone\n";

    const ZH: &str = r#"<annotations>
        <annotation cp="😀">笑 | 臉 | 露齒笑臉</annotation>
        <annotation cp="😀" type="tts">露齒笑臉</annotation>
        <annotation cp="❤">愛心 | 心</annotation>
        <annotation cp="❤" type="tts">紅心</annotation>
        <annotation cp="→" type="tts">右箭頭</annotation>
        <annotation cp="&lt;" type="tts">小於符號</annotation>
        </annotations>"#;

    const EN: &str = r#"<annotation cp="😀">face | grin</annotation><annotation cp="😀" type="tts">grinning face</annotation>"#;

    const CATS: &str = "# x\n@01 標點\n！ {……} U+0021 U+0300\n@05 箭頭\n→ U+2190..U+2192 &Sm\n";

    fn run() -> Symbols {
        let zh = vec![ZH.to_string()];
        let en = vec![EN.to_string()];
        collect(&Sources {
            unicode_data: UCD,
            blocks: BLOCKS,
            emoji_test: EMOJI,
            cldr_zh: &zh,
            cldr_en: &en,
            categories: CATS,
            blocks_zh: "Arrows\t箭頭\n",
            names_zh: "# x\n！\t全形驚嘆號\t驚嘆號\n",
        })
        .unwrap()
    }

    #[test]
    fn curated_categories() {
        let ucd = parse_unicode_data(UCD);
        let c = parse_categories(CATS, &ucd).unwrap();
        assert_eq!(c[0].2, ["！", "……", "!"], "組合字元不收");
        assert_eq!(c[1].2, ["→", "←", "+"], "範圍只收已指派的；&Sm 接在後面、去重");
        assert!(parse_categories("！\n", &ucd).is_err());
        assert!(parse_categories("@10 x\n", &ucd).is_err());
        assert!(parse_categories("@01 x\nU+2192..U+2190\n", &ucd).is_err());
    }

    #[test]
    fn emoji_groups_and_variants() {
        let s = run();
        let in_cat = |id: u16| -> Vec<(&str, u32)> {
            s.lists.iter().filter(|l| l.0 == id).map(|l| (l.1.as_str(), l.2)).collect()
        };
        assert_eq!(in_cat(0x10), [("😀", FLAG_EMOJI | 10 << 8), ("❤️", FLAG_EMOJI | 6 << 8)]);
        assert_eq!(in_cat(0x11), [("👍", FLAG_EMOJI | FLAG_VARIANTS | 6 << 8), ("🏃", FLAG_EMOJI | FLAG_VARIANTS | 6 << 8)]);
        assert_eq!(
            s.variants,
            [
                ("👍".to_string(), "👍🏻".to_string(), FLAG_EMOJI | 10 << 8),
                ("🏃".to_string(), "🏃\u{200D}➡️".to_string(), FLAG_EMOJI | 151 << 8)
            ]
        );
        assert_eq!(s.probes, [(6, "👍".to_string()), (10, "😀".to_string())]);
        assert!(!s.lists.iter().any(|l| l.1 == "🏻"), "Component 不收");
    }

    #[test]
    fn blocks_and_names() {
        let s = run();
        let blocks: Vec<&str> = s.cats.iter().filter(|c| c.1 == KIND_BLOCK).map(|c| c.2.as_str()).collect();
        // 沒有符號的區塊（組合附加符號）不列。
        assert_eq!(blocks, ["Basic Latin", "箭頭", "Miscellaneous Symbols", "Miscellaneous Symbols and Pictographs", "Emoticons"]);
        assert!(s.lists.iter().any(|l| l.0 >= FIRST_BLOCK_ID && l.1 == "😀" && l.2 == FLAG_EMOJI | 10 << 8));
        assert!(!s.lists.iter().any(|l| l.0 >= FIRST_BLOCK_ID && l.1 == "A"), "文字不收");
        assert_eq!(s.names_zh["❤️"], ("紅心".to_string(), vec!["愛心".to_string(), "心".to_string()]));
        assert_eq!(s.names_zh["→"].0, "右箭頭");
        assert!(s.names_zh["→"].1.contains(&"箭頭".to_string()), "精選分類名稱當關鍵字");
        assert_eq!(s.names_zh["！"], ("全形驚嘆號".to_string(), vec!["驚嘆號".to_string(), "標點".to_string()]), "自編名稱優先");
        assert_eq!(s.names_zh["←"], (String::new(), vec!["箭頭".to_string()]), "沒有名稱時只有分類關鍵字");
        assert_eq!(s.names_en["😀"].0, "grinning face");
        assert_eq!(s.names_en["☃"].0, "snowman", "沒有 CLDR 時用 Unicode 名稱");
        assert_eq!(s.names_en["👍🏻"].0, "thumbs up: light skin tone", "emoji 變體用 emoji-test 的名稱");
    }

    #[test]
    fn rule_based_names() {
        let ucd = parse_unicode_data(
            "2460;CIRCLED DIGIT ONE;No;0;ON;<circle> 0031;;1;1;N;;;;;\n\
             3220;PARENTHESIZED IDEOGRAPH ONE;No;0;L;<compat> 0028 4E00 0029;;;1;N;;;;;\n\
             2488;DIGIT ONE FULL STOP;No;0;EN;<compat> 0031 002E;;1;1;N;;;;;\n\
             00BD;VULGAR FRACTION ONE HALF;No;0;ON;<fraction> 0031 2044 0032;;;1/2;N;;;;;\n\
             FF0C;FULLWIDTH COMMA;Po;0;CS;<wide> 002C;;;;N;;;;;\n\
             3105;BOPOMOFO LETTER B;Lo;0;L;;;;;N;;;;;\n\
             2776;DINGBAT NEGATIVE CIRCLED DIGIT ONE;No;0;ON;;;1;1;N;;;;;\n",
        );
        let text = "2460;CIRCLED DIGIT ONE;No;0;ON;<circle> 0031;;1;1;N;;;;;\n\
             3220;PARENTHESIZED IDEOGRAPH ONE;No;0;L;<compat> 0028 4E00 0029;;;1;N;;;;;\n\
             2488;DIGIT ONE FULL STOP;No;0;EN;<compat> 0031 002E;;1;1;N;;;;;\n\
             00BD;VULGAR FRACTION ONE HALF;No;0;ON;<fraction> 0031 2044 0032;;;1/2;N;;;;;\n\
             FF0C;FULLWIDTH COMMA;Po;0;CS;<wide> 002C;;;;N;;;;;\n\
             2776;DINGBAT NEGATIVE CIRCLED DIGIT ONE;No;0;ON;;;1;1;N;;;;;\n";
        let d = parse_decompositions(text);
        let n = |c: char| rule_name(c, &ucd, &d).map(|x| x.0);
        assert_eq!(n('①').as_deref(), Some("圓圈1"));
        assert_eq!(n('㈠').as_deref(), Some("括號一"));
        assert_eq!(rule_name('㈠', &ucd, &d).unwrap().1[0], "一", "打「一」找得到 ㈠");
        assert_eq!(n('⒈').as_deref(), Some("數字句點1"));
        assert_eq!(n('½').as_deref(), Some("1⁄2"));
        assert_eq!(n('，').as_deref(), Some("全形,"));
        assert_eq!(n('ㄅ').as_deref(), Some("注音符號ㄅ"));
        assert_eq!(n('❶').as_deref(), Some("黑底圓圈數字1"));
        assert_eq!(n('x'), None);
    }

    #[test]
    fn tsv_roundtrip() {
        let s = run();
        let dir = std::env::temp_dir().join(format!("dictc-sym-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("symbols.tsv");
        std::fs::write(&p, to_tsv(&s, "# test\n")).unwrap();
        let texts = read_tsv(&p.to_string_lossy()).unwrap();
        let bytes = fangcang_core::fcd::write_ext(&[], &texts, 0).unwrap();
        let d = fangcang_core::Dict::from_bytes(&bytes).unwrap();
        assert_eq!(sym::category_symbols(&d, 0x11)[0], ("👍", FLAG_EMOJI | FLAG_VARIANTS | 6 << 8));
        assert_eq!(sym::variants(&d, "👍"), [("👍🏻", FLAG_EMOJI | 10 << 8)]);
        assert_eq!(sym::probes(&d), [(6, "👍"), (10, "😀")]);
        assert_eq!(sym::zh_name(&d, "❤️"), Some("紅心"));
        assert_eq!(sym::search_zh(&d, &["心"]), ["❤️"]);
        assert_eq!(sym::search_en(&d, "grin"), ["😀"]);
        assert!(sym::categories(&d).iter().any(|c| c.name == "笑臉與情感" && c.kind == KIND_EMOJI));
        let _ = std::fs::remove_dir_all(dir);
    }
}
