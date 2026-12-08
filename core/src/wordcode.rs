// SPDX-License-Identifier: GPL-3.0-or-later
//! 構詞碼：由詞中各字的倉頡碼算出詞碼（見 docs/design/選詞系統設計-v0.1.md）。
//!
//! 記號：A、B、C 是第 1、2、3 字，Y、Z 是倒數第 2 字與最後一字；
//! a 是首碼、b 是次碼、z 是尾碼。一碼的字首碼與尾碼相同；碼長不足三碼時沒有次碼，略過。
//!
//! | 詞長 | 規則一（首尾四碼） | 規則二（RIME 五碼構詞） |
//! | --- | --- | --- |
//! | 2 字 | AaAzBaBz | AaAzBaBbBz |
//! | 3 字 | AaBaCaCz | AaAzBaBzCz |
//! | 4 字以上 | AaBaCaZz | AaBaCaYzZz |

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// 首尾四碼（預設）。
    FirstLast4,
    /// RIME 五碼構詞。
    Rime5,
}

#[derive(Clone, Copy)]
enum Part {
    First,
    Second,
    Last,
}

fn part(code: &str, p: Part) -> Option<char> {
    let b = code.as_bytes();
    match p {
        Part::First => b.first().map(|&c| c as char),
        Part::Last => b.last().map(|&c| c as char),
        Part::Second if b.len() >= 3 => Some(b[1] as char),
        Part::Second => None,
    }
}

/// 由各字的倉頡碼算出詞碼。少於兩字或任何一字沒有碼時回傳 None。
pub fn word_code(codes: &[&str], rule: Rule) -> Option<String> {
    let n = codes.len();
    if n < 2 || codes.iter().any(|c| c.is_empty() || !c.bytes().all(|b| b.is_ascii_lowercase())) {
        return None;
    }
    use Part::*;
    // (第幾字, 取哪一碼)；負數表示從後面數。
    let spec: &[(isize, Part)] = match (rule, n) {
        (Rule::FirstLast4, 2) => &[(0, First), (0, Last), (1, First), (1, Last)],
        (Rule::FirstLast4, 3) => &[(0, First), (1, First), (2, First), (2, Last)],
        (Rule::FirstLast4, _) => &[(0, First), (1, First), (2, First), (-1, Last)],
        (Rule::Rime5, 2) => &[(0, First), (0, Last), (1, First), (1, Second), (1, Last)],
        (Rule::Rime5, 3) => &[(0, First), (0, Last), (1, First), (1, Last), (2, Last)],
        (Rule::Rime5, _) => &[(0, First), (1, First), (2, First), (-2, Last), (-1, Last)],
    };
    let mut out = String::with_capacity(5);
    for &(i, p) in spec {
        let idx = if i < 0 { (n as isize + i) as usize } else { i as usize };
        if let Some(c) = part(codes[idx], p) {
            out.push(c);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_from_design_doc() {
        // (詞的各字碼, 規則一, 規則二)，取自 docs/design/sample-dict.csv。
        let cases: &[(&[&str], &str, &str)] = &[
            (&["l", "yk"], "llyk", "llyk"),
            (&["mbwu", "bvvw"], "mubw", "mubvw"),
            (&["oiar", "grmbc"], "orgc", "orgrc"),
            (&["hqi", "oan"], "hion", "hioan"),
            (&["jjomn", "oh", "egi"], "joei", "jnohi"),
            (&["l", "tmtj", "rvp", "wirm"], "ltrm", "ltrpm"),
            (&["oin", "mk"], "onmk", "onmk"),
            (&["ir", "egcrf"], "iref", "iregf"),
        ];
        for (codes, r1, r2) in cases {
            assert_eq!(word_code(codes, Rule::FirstLast4).as_deref(), Some(*r1), "{codes:?}");
            assert_eq!(word_code(codes, Rule::Rime5).as_deref(), Some(*r2), "{codes:?}");
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(word_code(&["l"], Rule::FirstLast4), None);
        assert_eq!(word_code(&["l", ""], Rule::FirstLast4), None);
        assert_eq!(word_code(&["l", "X"], Rule::Rime5), None);
    }
}
