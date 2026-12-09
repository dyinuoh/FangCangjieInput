// SPDX-License-Identifier: GPL-3.0-or-later
//! 構詞碼：由詞中各字的倉頡碼算出詞碼（見 docs/design/選詞系統設計-v0.1.md）。
//!
//! 記號：A、B、C 是第 1、2、3 字，Y、Z 是倒數第 2 字與最後一字；
//! a 是首碼、b 是次碼、z 是尾碼。
//!
//! | 詞長 | 規則一（首尾四碼） | 規則二（RIME 五碼構詞） |
//! | --- | --- | --- |
//! | 2 字 | AaAzBaBz | AaAzBaBbBz |
//! | 3 字 | AaBaCaCz | AaAzBaBzCz |
//! | 4 字以上 | AaBaCaZz | AaBzCaYzZz |
//!
//! 字的碼可以是構詞碼表（rime-cangjie cangjie5.stem）的構詞碼，其中的 ' 標出取尾碼的位置
//!（RIME 的 tail_anchor）。規則一的尾碼取第一個 ' 前面那一碼，例如 國 w'irm 的尾碼是 w；
//! 規則二照 librime 的算法。
//!
//! 規則一：一碼的字首碼與尾碼相同（中 = l，中文 = llyk）。
//!
//! 規則二照 librime `TableEncoder::Encode` 與 rime-cangjie cangjie5.dict.yaml 的設定逐步計算，
//! 包括它的去重：同一字已經取過的碼不再取，所以一碼的字只取一次（中文 = lyk）。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// 首尾四碼（預設）。
    FirstLast4,
    /// RIME 五碼構詞。
    Rime5,
}

/// RIME 的 tail_anchor。
pub const TAIL_ANCHOR: u8 = b'\'';

/// 規則二最多幾字（cangjie5.dict.yaml 的 length_in_range: [4, 10]）。
const RIME_MAX_CHARS: usize = 10;

fn code_ok(c: &str) -> bool {
    !c.is_empty()
        && c.bytes().all(|b| b.is_ascii_lowercase() || b == TAIL_ANCHOR)
        && c.bytes().any(|b| b.is_ascii_lowercase())
        && c.as_bytes()[0] != TAIL_ANCHOR
}

/// 由各字的倉頡碼算出詞碼。少於兩字或任何一字沒有碼時回傳 None。
pub fn word_code(codes: &[&str], rule: Rule) -> Option<String> {
    if codes.len() < 2 || !codes.iter().all(|c| code_ok(c)) {
        return None;
    }
    match rule {
        Rule::FirstLast4 => Some(first_last4(codes)),
        Rule::Rime5 => rime5(codes),
    }
}

// ---- 規則一 ----

#[derive(Clone, Copy)]
enum Part {
    First,
    Last,
}

fn part(code: &str, p: Part) -> Option<char> {
    let b = code.as_bytes();
    let letters: Vec<u8> = b.iter().copied().filter(|&c| c != TAIL_ANCHOR).collect();
    match p {
        Part::First => letters.first().map(|&c| c as char),
        Part::Last => match b.iter().position(|&c| c == TAIL_ANCHOR) {
            Some(i) => Some(b[i - 1] as char),
            None => letters.last().map(|&c| c as char),
        },
    }
}

fn first_last4(codes: &[&str]) -> String {
    use Part::*;
    let n = codes.len();
    // (第幾字, 取哪一碼)；負數表示從後面數。
    let spec: &[(isize, Part)] = match n {
        2 => &[(0, First), (0, Last), (1, First), (1, Last)],
        3 => &[(0, First), (1, First), (2, First), (2, Last)],
        _ => &[(0, First), (1, First), (2, First), (-1, Last)],
    };
    let mut out = String::with_capacity(4);
    for &(i, p) in spec {
        let idx = if i < 0 { (n as isize + i) as usize } else { i as usize };
        if let Some(c) = part(codes[idx], p) {
            out.push(c);
        }
    }
    out
}

// ---- 規則二：librime TableEncoder ----

/// 公式的一項：(第幾字, 第幾碼)，負數從後面數（Z、z = -1，Y、y = -2）。
type Coord = (i32, i32);

const A: i32 = 0;
const B: i32 = 1;
const C: i32 = 2;
const Y: i32 = -2;
const Z: i32 = -1;
const FA: i32 = 0;
const FB: i32 = 1;
const FZ: i32 = -1;

fn rime_formula(n: usize) -> Option<&'static [Coord]> {
    match n {
        2 => Some(&[(A, FA), (A, FZ), (B, FA), (B, FB), (B, FZ)]),
        3 => Some(&[(A, FA), (A, FZ), (B, FA), (B, FZ), (C, FZ)]),
        4..=RIME_MAX_CHARS => Some(&[(A, FA), (B, FZ), (C, FA), (Y, FZ), (Z, FZ)]),
        _ => None,
    }
}

/// librime `TableEncoder::CalculateCodeIndex`。
fn code_index(code: &[u8], index: i32, start: i32) -> i32 {
    let n = code.len() as i32;
    let anchor = |k: i32| k >= 0 && k < n && code[k as usize] == TAIL_ANCHOR;
    let mut k;
    let mut index = index;
    if index < 0 {
        k = n - 1;
        let from = (start + 1).max(0) as usize;
        if let Some(p) = code.iter().skip(from).position(|&c| c == TAIL_ANCHOR) {
            k = (from + p) as i32 - 1;
        }
        while index < -1 {
            index += 1;
            loop {
                k -= 1;
                if !(k >= 0 && anchor(k)) {
                    break;
                }
            }
        }
    } else {
        k = 0;
        while index > 0 {
            index -= 1;
            loop {
                k += 1;
                if !(k < n && anchor(k)) {
                    break;
                }
            }
        }
    }
    k
}

/// librime `TableEncoder::Encode`（單一組碼）。
fn rime5(codes: &[&str]) -> Option<String> {
    let n = codes.len() as i32;
    let formula = rime_formula(codes.len())?;
    let mut out = String::with_capacity(5);
    let mut previous: Coord = (0, 0);
    let mut encoded: Coord = (0, 0);
    for &current in formula {
        let mut ci = current.0;
        if ci < 0 {
            ci += n;
        }
        if ci >= n || ci < 0 {
            continue;
        }
        if current.0 < 0 && ci < encoded.0 {
            continue;
        }
        let start = if ci == encoded.0 { encoded.1 + 1 } else { 0 };
        let code = codes[ci as usize].as_bytes();
        let k = code_index(code, current.1, start);
        if k >= code.len() as i32 || k < 0 {
            continue;
        }
        if (current.0 < 0 || current.1 < 0) && ci == encoded.0 && k <= encoded.1 && current != previous {
            continue;
        }
        out.push(code[k as usize] as char);
        previous = current;
        encoded = (ci, k);
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_examples() {
        // (詞的各字碼, 規則一, 規則二)。規則二的結果照 librime 的演算法。
        let cases: &[(&[&str], &str, &str)] = &[
            (&["l", "yk"], "llyk", "lyk"),
            (&["mbwu", "bvvw"], "mubw", "mubvw"),
            (&["oiar", "grmbc"], "orgc", "orgrc"),
            (&["hqi", "oan"], "hion", "hioan"),
            (&["jjomn", "oh", "egi"], "joei", "jnohi"),
            (&["l", "tmtj", "rvp", "wirm"], "ltrm", "ljrpm"),
            (&["oin", "mk"], "onmk", "onmk"),
            (&["ir", "egcrf"], "iref", "iregf"),
            (&["a", "a"], "aaaa", "aa"),
        ];
        for (codes, r1, r2) in cases {
            assert_eq!(word_code(codes, Rule::FirstLast4).as_deref(), Some(*r1), "{codes:?}");
            assert_eq!(word_code(codes, Rule::Rime5).as_deref(), Some(*r2), "{codes:?}");
        }
    }

    #[test]
    fn tail_anchor() {
        // librime encoder.cc 註解裡的例子（tail_anchor 換成 '）。
        let code = b"ab'cd'ef'g";
        assert_eq!(code_index(code, -1, 1), 1); // (Aa)Az -> b
        assert_eq!(code_index(code, -1, 4), 4); // (AaAb)Az -> d
        assert_eq!(code_index(code, -2, 4), 3); // (AaAb)Ay -> c
        assert_eq!(code_index(code, 2, 0), 3); // Ac -> c
        // 國 w'irm：尾碼取 w。
        assert_eq!(word_code(&["w'irm", "yk"], Rule::FirstLast4).as_deref(), Some("wwyk"));
        assert_eq!(word_code(&["yk", "w'irm"], Rule::FirstLast4).as_deref(), Some("ykww"));
        // 規則二：國 在前時，Az 從首碼之後的第 2 碼起找 '，找不到，取最後的 m（照 librime）。
        assert_eq!(word_code(&["w'irm", "yk"], Rule::Rime5).as_deref(), Some("wmyk"));
        // 國 在後：Ba = w，Bb 跳過 ' 取 i，Bz 已過 '，取最後的 m。
        assert_eq!(word_code(&["yk", "w'irm"], Rule::Rime5).as_deref(), Some("ykwim"));
        // 同 b'mr 在第 2 字的 4 字詞（AaBzCaYzZz）：Bz = b。
        assert_eq!(word_code(&["a", "b'mr", "cd", "ef"], Rule::Rime5).as_deref(), Some("abcdf"));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(word_code(&["l"], Rule::FirstLast4), None);
        assert_eq!(word_code(&["l", ""], Rule::FirstLast4), None);
        assert_eq!(word_code(&["l", "X"], Rule::Rime5), None);
        assert_eq!(word_code(&["l", "'a"], Rule::Rime5), None);
    }
}
