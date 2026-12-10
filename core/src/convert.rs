// SPDX-License-Identifier: GPL-3.0-or-later
//! 格式轉換：把格式轉換模式裡打的半形英數符號（數字、日期、時間、算式…）轉成各種寫法。
//!
//! 規劃見 docs/design/格式轉換規劃-v0.2.md。這裡全是純函式，不依賴引擎與 Win32：
//! [`convert`] 收到輸入字串與「現在」的本地時間，回傳依「最可能」排好的寫法清單
//! （不含原樣，原樣由引擎放在最後）。
//!
//! 計算一律用分數（[`Ratio`]，i128），避免浮點誤差（0.1+0.2 = 0.3）；
//! 只有單位換算用 f64（結果取 4 位有效數字）。

use std::fmt::Write as _;

/// 類別旗標（設定頁可個別關掉）。
pub const KIND_NUMBER: u32 = 1;
pub const KIND_DATE: u32 = 2;
pub const KIND_TIME: u32 = 4;
pub const KIND_CALC: u32 = 8;
pub const KIND_PHONE: u32 = 16;
pub const KIND_RADIX: u32 = 32;
pub const KIND_UNIT: u32 = 64;
pub const KIND_ALL: u32 = 127;

/// 輸入最長幾個字元。
pub const MAX_INPUT: usize = 48;

/// 一個寫法。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversion {
    pub text: String,
    /// 類別名稱，顯示在候選的提示欄（「數字」「日期」…）。
    pub label: &'static str,
}

/// 轉換的條件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ctx {
    /// 「現在」的本地時間。
    pub now: DateTime,
    /// 要列出的類別（KIND_* 的組合）。
    pub kinds: u32,
    /// 日期的民國年寫法排在西元前面。
    pub roc_first: bool,
}

// ---------------------------------------------------------------------------
// 日期與時間

/// 本地日期時間（西元年，可為負，但實際只用 1–9999）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateTime {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl DateTime {
    /// Unix 毫秒加上 UTC 偏移（分鐘）得到本地時間。
    pub fn from_unix_ms(ms: u64, offset_min: i32) -> DateTime {
        let secs = (ms / 1000) as i64 + offset_min as i64 * 60;
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        DateTime {
            year,
            month,
            day,
            hour: (rem / 3600) as u32,
            minute: (rem % 3600 / 60) as u32,
            second: (rem % 60) as u32,
        }
    }

    fn date(year: i64, month: u32, day: u32) -> Option<DateTime> {
        (valid_date(year, month, day)).then_some(DateTime { year, month, day, hour: 0, minute: 0, second: 0 })
    }

    fn days(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    /// 星期：0 = 星期日。
    fn weekday(&self) -> u32 {
        (self.days() + 4).rem_euclid(7) as u32
    }

    fn seconds_of_day(&self) -> i64 {
        (self.hour * 3600 + self.minute * 60 + self.second) as i64
    }
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        2 => 28,
        _ => 0,
    }
}

fn valid_date(y: i64, m: u32, d: u32) -> bool {
    (1..=9999).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m)
}

/// Howard Hinnant 的演算法：1970-01-01 起算的天數。
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 加減月份：日子不存在時取該月最後一天。
fn add_months(dt: DateTime, months: i64) -> Option<DateTime> {
    let total = dt.year * 12 + (dt.month as i64 - 1) + months;
    let year = total.div_euclid(12);
    let month = (total.rem_euclid(12) + 1) as u32;
    if !(1..=9999).contains(&year) {
        return None;
    }
    let day = dt.day.min(days_in_month(year, month));
    Some(DateTime { year, month, day, ..dt })
}

fn add_days(dt: DateTime, days: i64) -> Option<DateTime> {
    let (year, month, day) = civil_from_days(dt.days().checked_add(days)?);
    (1..=9999).contains(&year).then_some(DateTime { year, month, day, ..dt })
}

fn add_seconds(dt: DateTime, secs: i64) -> Option<DateTime> {
    let total = dt.seconds_of_day().checked_add(secs)?;
    let dt = add_days(dt, total.div_euclid(86_400))?;
    let rem = total.rem_euclid(86_400);
    Some(DateTime { hour: (rem / 3600) as u32, minute: (rem % 3600 / 60) as u32, second: (rem % 60) as u32, ..dt })
}

const WEEKDAYS: [&str; 7] = ["日", "一", "二", "三", "四", "五", "六"];
const MONTHS_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

// ---------------------------------------------------------------------------
// 分數

/// 有理數（分母恆正、已約分）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    pub num: i128,
    pub den: i128,
}

/// 數值上限：超過就不算（避免溢位，也避免沒意義的大數）。
const LIMIT: i128 = 1_000_000_000_000_000_000_000_000; // 10^24

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Ratio {
    fn new(num: i128, den: i128) -> Option<Ratio> {
        if den == 0 {
            return None;
        }
        let g = gcd(num, den).max(1);
        let (mut n, mut d) = (num / g, den / g);
        if d < 0 {
            n = n.checked_neg()?;
            d = d.checked_neg()?;
        }
        (n.abs() < LIMIT * d.max(1) && d < LIMIT).then_some(Ratio { num: n, den: d })
    }
    fn int(n: i128) -> Ratio {
        Ratio { num: n, den: 1 }
    }
    fn add(self, o: Ratio) -> Option<Ratio> {
        let g = gcd(self.den, o.den).max(1);
        let a = self.num.checked_mul(o.den / g)?;
        let b = o.num.checked_mul(self.den / g)?;
        Ratio::new(a.checked_add(b)?, (self.den / g).checked_mul(o.den)?)
    }
    fn neg(self) -> Ratio {
        Ratio { num: -self.num, den: self.den }
    }
    fn mul(self, o: Ratio) -> Option<Ratio> {
        let g1 = gcd(self.num, o.den).max(1);
        let g2 = gcd(o.num, self.den).max(1);
        Ratio::new((self.num / g1).checked_mul(o.num / g2)?, (self.den / g2).checked_mul(o.den / g1)?)
    }
    fn div(self, o: Ratio) -> Option<Ratio> {
        if o.num == 0 {
            return None;
        }
        self.mul(Ratio { num: o.den, den: o.num }.normalized()?)
    }
    fn normalized(self) -> Option<Ratio> {
        Ratio::new(self.num, self.den)
    }
    fn pow(self, e: i128) -> Option<Ratio> {
        if e.abs() > 128 {
            return None;
        }
        let mut r = Ratio::int(1);
        for _ in 0..e.abs() {
            r = r.mul(self)?;
        }
        if e < 0 {
            Ratio::int(1).div(r)
        } else {
            Some(r)
        }
    }
    fn is_int(&self) -> bool {
        self.den == 1
    }
    /// 分母只含 2 與 5（能寫成有限小數）。
    fn terminates(&self) -> bool {
        let mut d = self.den;
        while d % 2 == 0 {
            d /= 2;
        }
        while d % 5 == 0 {
            d /= 5;
        }
        d == 1
    }
    fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }
}

/// 一個數字的十進位表示：符號、整數部分、小數部分（數字字串）。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Decimal {
    neg: bool,
    int: String,
    frac: String,
}

impl Decimal {
    fn to_plain(&self) -> String {
        let mut s = String::new();
        if self.neg {
            s.push('-');
        }
        s.push_str(&self.int);
        if !self.frac.is_empty() {
            s.push('.');
            s.push_str(&self.frac);
        }
        s
    }
    fn int_value(&self) -> Option<i128> {
        if self.int.len() > 30 {
            return None;
        }
        self.int.parse::<i128>().ok()
    }
    fn to_ratio(&self) -> Option<Ratio> {
        if self.int.len() + self.frac.len() > 30 {
            return None;
        }
        let digits: i128 = format!("{}{}", self.int, self.frac).parse().ok()?;
        let r = Ratio::new(digits, 10i128.checked_pow(self.frac.len() as u32)?)?;
        Some(if self.neg { r.neg() } else { r })
    }
}

/// 分數轉十進位：能整除時完整寫出，否則取 places 位小數（四捨五入，去掉尾端 0）。
fn ratio_decimal(r: Ratio, places: u32) -> Decimal {
    let neg = r.num < 0;
    let n = r.num.abs();
    let int = n / r.den;
    let mut rem = n % r.den;
    let mut frac = String::new();
    if r.terminates() {
        while rem != 0 && frac.len() < 40 {
            rem *= 10;
            frac.push(char::from(b'0' + (rem / r.den) as u8));
            rem %= r.den;
        }
        return Decimal { neg: neg && (int != 0 || !frac.is_empty()), int: int.to_string(), frac };
    }
    // 四捨五入到 places 位。
    let scale = 10i128.pow(places);
    let scaled = (n * scale * 2 + r.den) / (r.den * 2);
    let int = scaled / scale;
    let f = scaled % scale;
    let mut frac = format!("{:0width$}", f, width = places as usize);
    while frac.ends_with('0') {
        frac.pop();
    }
    Decimal { neg: neg && (int != 0 || !frac.is_empty()), int: int.to_string(), frac }
}

// ---------------------------------------------------------------------------
// 數字寫法

fn group3(int: &str) -> String {
    let b = int.as_bytes();
    let mut s = String::new();
    for (i, &c) in b.iter().enumerate() {
        if i > 0 && (b.len() - i).is_multiple_of(3) {
            s.push(',');
        }
        s.push(c as char);
    }
    s
}

fn with_commas(d: &Decimal) -> String {
    let mut s = String::new();
    if d.neg {
        s.push('-');
    }
    s.push_str(&group3(&d.int));
    if !d.frac.is_empty() {
        s.push('.');
        s.push_str(&d.frac);
    }
    s
}

const BIG_UNITS: [&str; 5] = ["", "萬", "億", "兆", "京"];
const SMALL_DIGITS: [&str; 10] = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
const CAP_DIGITS: [&str; 10] = ["零", "壹", "貳", "參", "肆", "伍", "陸", "柒", "捌", "玖"];
const SMALL_UNITS: [&str; 4] = ["", "十", "百", "千"];
const CAP_UNITS: [&str; 4] = ["", "拾", "佰", "仟"];

/// 萬進位：123萬4,567；中間整段是 0 時略過，不滿千時加「零」（1萬零5）。
fn wan_style(int: i128) -> Option<String> {
    if int < 10_000 || int >= 10i128.pow(20) {
        return None;
    }
    let mut groups = Vec::new();
    let mut n = int;
    while n > 0 {
        groups.push(n % 10_000);
        n /= 10_000;
    }
    let mut s = String::new();
    let mut need_zero = false;
    for i in (0..groups.len()).rev() {
        let g = groups[i];
        if g == 0 {
            need_zero = true;
            continue;
        }
        if !s.is_empty() && (need_zero || g < 1000) {
            s.push('零');
        }
        s.push_str(&group3(&g.to_string()));
        s.push_str(BIG_UNITS[i]);
        need_zero = false;
    }
    Some(s)
}

/// 整數的中文讀法（小寫或大寫）。0 ≤ n < 10^20。
fn chinese_int(n: i128, cap: bool) -> Option<String> {
    if !(0..10i128.pow(20)).contains(&n) {
        return None;
    }
    let (digits, units) = if cap { (CAP_DIGITS, CAP_UNITS) } else { (SMALL_DIGITS, SMALL_UNITS) };
    if n == 0 {
        return Some(digits[0].to_string());
    }
    let mut groups = Vec::new();
    let mut m = n;
    while m > 0 {
        groups.push((m % 10_000) as u32);
        m /= 10_000;
    }
    let mut s = String::new();
    let mut zero = false;
    for gi in (0..groups.len()).rev() {
        let g = groups[gi];
        if g == 0 {
            zero = !s.is_empty();
            continue;
        }
        if !s.is_empty() && g < 1000 {
            zero = true;
        }
        for pos in (0..4).rev() {
            let d = (g / 10u32.pow(pos)) % 10;
            if d == 0 {
                if !s.is_empty() {
                    zero = true;
                }
                continue;
            }
            if zero {
                s.push_str(digits[0]);
                zero = false;
            }
            s.push_str(digits[d as usize]);
            s.push_str(units[pos as usize]);
        }
        s.push_str(BIG_UNITS[gi]);
        zero = false;
    }
    // 小寫的「一十」開頭讀作「十」（15 → 十五）。
    if !cap && s.starts_with("一十") {
        s = s["一".len()..].to_string();
    }
    Some(s)
}

fn chinese_decimal(d: &Decimal, cap: bool) -> Option<String> {
    let digits = if cap { CAP_DIGITS } else { SMALL_DIGITS };
    let mut s = String::new();
    if d.neg {
        s.push('負');
    }
    s.push_str(&chinese_int(d.int_value()?, cap)?);
    if !d.frac.is_empty() {
        s.push('點');
        for c in d.frac.chars() {
            s.push_str(digits[c.to_digit(10)? as usize]);
        }
    }
    Some(s)
}

/// 金額大寫：新臺幣壹萬貳仟參佰元整、……元伍角陸分。最多兩位小數、不可為負。
fn money(d: &Decimal) -> Option<String> {
    if d.neg || d.frac.len() > 2 {
        return None;
    }
    let int = d.int_value()?;
    let mut s = String::from("新臺幣");
    let jiao = d.frac.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(0);
    let fen = d.frac.chars().nth(1).and_then(|c| c.to_digit(10)).unwrap_or(0);
    if int > 0 || (jiao == 0 && fen == 0) {
        let mut w = chinese_int(int, true)?;
        // 大寫一律寫「壹拾」，chinese_int 已保留。
        if w.is_empty() {
            w = "零".into();
        }
        s.push_str(&w);
        s.push('元');
    }
    if jiao == 0 && fen == 0 {
        s.push('整');
        return Some(s);
    }
    if jiao > 0 {
        s.push_str(CAP_DIGITS[jiao as usize]);
        s.push('角');
    } else if int > 0 {
        s.push('零');
    }
    if fen > 0 {
        s.push_str(CAP_DIGITS[fen as usize]);
        s.push('分');
    }
    Some(s)
}

/// 逐字：1234.5 → 一二三四.五（0 寫成〇）。
fn digit_by_digit(d: &Decimal) -> String {
    d.to_plain()
        .chars()
        .map(|c| match c.to_digit(10) {
            Some(0) => '〇',
            Some(n) => SMALL_DIGITS[n as usize].chars().next().unwrap_or(c),
            None => c,
        })
        .collect()
}

fn full_width(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '!'..='~' => char::from_u32(c as u32 - 0x21 + 0xFF01).unwrap_or(c),
            ' ' => '\u{3000}',
            _ => c,
        })
        .collect()
}

const SUPERSCRIPT: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
const SUBSCRIPT: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];

fn script(s: &str, table: &[char; 10], minus: char) -> String {
    s.chars()
        .map(|c| match c.to_digit(10) {
            Some(n) => table[n as usize],
            None if c == '-' => minus,
            None => c,
        })
        .collect()
}

/// 科學記號：1.23456789×10⁶。
fn scientific(d: &Decimal) -> Option<String> {
    let digits: String = format!("{}{}", d.int, d.frac);
    let first = digits.find(|c: char| c != '0')?;
    let exp = d.int.len() as i64 - 1 - first as i64;
    if (-3..6).contains(&exp) {
        return None;
    }
    let sig = digits[first..].trim_end_matches('0');
    let mut s = String::new();
    if d.neg {
        s.push('-');
    }
    s.push_str(&sig[..1]);
    if sig.len() > 1 {
        s.push('.');
        s.push_str(&sig[1..]);
    }
    s.push_str("×10");
    s.push_str(&script(&exp.to_string(), &SUPERSCRIPT, '⁻'));
    Some(s)
}

fn circled(n: i128) -> Vec<String> {
    let mut v = Vec::new();
    let c = match n {
        1..=20 => char::from_u32(0x2460 + n as u32 - 1),
        21..=35 => char::from_u32(0x3251 + n as u32 - 21),
        36..=50 => char::from_u32(0x32B1 + n as u32 - 36),
        _ => None,
    };
    v.extend(c.map(String::from));
    if (1..=20).contains(&n) {
        v.extend(char::from_u32(0x2474 + n as u32 - 1).map(String::from)); // ⑴
        v.extend(char::from_u32(0x2488 + n as u32 - 1).map(String::from)); // ⒈
    }
    v
}

fn roman(n: i128) -> Vec<String> {
    if !(1..=3999).contains(&n) {
        return Vec::new();
    }
    let table = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut s = String::new();
    let mut m = n;
    for (v, r) in table {
        while m >= v {
            s.push_str(r);
            m -= v;
        }
    }
    let mut out = Vec::new();
    if n <= 12 {
        out.extend(char::from_u32(0x2160 + n as u32 - 1).map(String::from));
    }
    out.push(s);
    out
}

/// 一個數字的各種寫法。
fn number_forms(d: &Decimal, out: &mut Vec<Conversion>) {
    let push = |out: &mut Vec<Conversion>, s: String| out.push(Conversion { text: s, label: "數字" });
    let int = d.int_value();
    if d.int.len() > 3 {
        push(out, with_commas(d));
    }
    // 打的時候有逗號：也列出沒有逗號的寫法（沒有逗號時和原樣相同，會被去掉）。
    push(out, d.to_plain());
    if let Some(w) = int.filter(|_| !d.neg).and_then(wan_style) {
        let mut w = w;
        if !d.frac.is_empty() {
            w.push('.');
            w.push_str(&d.frac);
        }
        push(out, w);
    }
    if let Some(s) = chinese_decimal(d, false) {
        push(out, s);
    }
    if let Some(s) = chinese_decimal(d, true) {
        push(out, s);
    }
    if let Some(s) = money(d) {
        push(out, s);
    }
    let Some(int) = int else { return };
    let plain = d.to_plain();
    if d.frac.is_empty() && !d.neg {
        if (1000..=2999).contains(&int) && d.int.len() == 4 {
            push(out, digit_by_digit(d)); // 年份讀法：二〇二六
        }
        if (1..=99).contains(&int) {
            push(out, format!("第{}", chinese_int(int, false).unwrap_or_default()));
        }
        for c in circled(int) {
            push(out, c);
        }
        for r in roman(int) {
            push(out, r);
        }
    }
    if !((1000..=2999).contains(&int) && d.int.len() == 4 && d.frac.is_empty()) && d.int.len() + d.frac.len() > 1 {
        push(out, digit_by_digit(d));
    }
    push(out, full_width(&plain));
    if let Some(s) = scientific(d) {
        push(out, s);
    }
    if d.int == "0" && !d.frac.is_empty() && !d.neg {
        // 0.25 → 25%
        if let Some(r) = d.to_ratio().and_then(|r| r.mul(Ratio::int(100))) {
            push(out, format!("{}%", ratio_decimal(r, 8).to_plain()));
        }
    }
    if d.frac.is_empty() && d.int.len() <= 4 {
        push(out, script(&plain, &SUPERSCRIPT, '⁻'));
        push(out, script(&plain, &SUBSCRIPT, '₋'));
    }
}

fn radix_forms(n: i128, out: &mut Vec<Conversion>) {
    if n < 0 {
        return;
    }
    for s in [format!("0x{n:X}"), format!("0b{n:b}"), format!("0o{n:o}")] {
        out.push(Conversion { text: s, label: "進位" });
    }
}

/// 數字字面值：-1,234.5、007、.5。逗號只能在整數部分的數字之間。
fn parse_number(s: &str) -> Option<Decimal> {
    let (neg, body) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (int, frac) = match body.split_once('.') {
        Some((a, b)) => (a, b),
        None => (body, ""),
    };
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    if !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if int.starts_with(',') || int.ends_with(',') || int.contains(",,") {
        return None;
    }
    if !int.chars().all(|c| c.is_ascii_digit() || c == ',') {
        return None;
    }
    let int: String = int.chars().filter(|&c| c != ',').collect();
    let trimmed = int.trim_start_matches('0');
    let int = if trimmed.is_empty() { "0".to_string() } else { trimmed.to_string() };
    if int.len() > 24 || frac.len() > 12 {
        return None;
    }
    Some(Decimal { neg, int, frac: frac.to_string() })
}

// ---------------------------------------------------------------------------
// 日期寫法

fn date_forms(dt: DateTime, roc_first: bool, out: &mut Vec<Conversion>) {
    let (y, m, d) = (dt.year, dt.month, dt.day);
    let wd = WEEKDAYS[dt.weekday() as usize];
    let mut roc = Vec::new();
    if y >= 1912 {
        let r = y - 1911;
        roc.push(format!("民國{r}年{m}月{d}日"));
        roc.push(format!("民國{r}年{m}月{d}日（星期{wd}）"));
        roc.push(format!(
            "中華民國{}年{}月{}日",
            chinese_int(r as i128, false).unwrap_or_default(),
            chinese_int(m as i128, false).unwrap_or_default(),
            chinese_int(d as i128, false).unwrap_or_default()
        ));
        roc.push(format!("{r}/{m:02}/{d:02}"));
        if m < 10 || d < 10 {
            roc.push(format!("{r}/{m}/{d}"));
        }
        roc.push(format!("{r}.{m:02}.{d:02}"));
    }
    let digits_year: String = digit_by_digit(&Decimal { neg: false, int: y.to_string(), frac: String::new() });
    let mut ad = vec![
        format!("{y}年{m}月{d}日"),
        format!("{y}年{m}月{d}日（星期{wd}）"),
        format!(
            "{digits_year}年{}月{}日",
            chinese_int(m as i128, false).unwrap_or_default(),
            chinese_int(d as i128, false).unwrap_or_default()
        ),
        format!("{y}/{m:02}/{d:02}"),
    ];
    if m < 10 || d < 10 {
        ad.push(format!("{y}/{m}/{d}"));
    }
    ad.push(format!("{y}-{m:02}-{d:02}"));
    ad.push(format!("{y}.{m:02}.{d:02}"));
    let (first, second) = if roc_first { (roc, ad) } else { (ad, roc) };
    for s in first.into_iter().chain(second) {
        out.push(Conversion { text: s, label: "日期" });
    }
    for s in [
        format!("{m}月{d}日"),
        format!("{m}月{d}日（{wd}）"),
        format!("星期{wd}"),
        format!("週{wd}"),
        format!("{} {d}, {y}", MONTHS_EN[m as usize - 1]),
    ] {
        out.push(Conversion { text: s, label: "日期" });
    }
}

/// 時段：凌晨、上午、中午、下午、晚上。
fn period(h: u32) -> &'static str {
    match h {
        0..=5 => "凌晨",
        6..=11 => "上午",
        12 => "中午",
        13..=17 => "下午",
        _ => "晚上",
    }
}

fn hour12(h: u32) -> u32 {
    match h % 12 {
        0 => 12,
        x => x,
    }
}

/// 口語的點數：2 → 兩點、12 → 十二點。
fn spoken_hour(h: u32) -> String {
    match h {
        2 => "兩".into(),
        _ => chinese_int(h as i128, false).unwrap_or_default(),
    }
}

fn time_forms(t: DateTime, show_seconds: bool, label: &'static str, out: &mut Vec<Conversion>) {
    let (h, mi, s) = (t.hour, t.minute, t.second);
    let h12 = hour12(h);
    let ampm = if h < 12 { "上午" } else { "下午" };
    let p = period(h);
    let sec = |sep: &str| if show_seconds { format!("{sep}{s:02}") } else { String::new() };
    let mut v = vec![format!("{h:02}:{mi:02}{}", sec(":"))];
    if h < 10 {
        v.push(format!("{h}:{mi:02}{}", sec(":")));
    }
    v.push(format!("{p}{h12}:{mi:02}{}", sec(":")));
    if p != ampm {
        v.push(format!("{ampm}{h12}:{mi:02}{}", sec(":")));
    }
    v.push(format!("{h12}:{mi:02}{} {}", sec(":"), if h < 12 { "AM" } else { "PM" }));
    let sec_cn = if show_seconds { format!("{s}秒") } else { String::new() };
    // 整點（沒有秒）不寫「0分」。
    let whole = mi == 0 && !show_seconds;
    let min_cn = if whole { String::new() } else { format!("{mi}分") };
    v.push(format!("{p}{h12}點{min_cn}{sec_cn}"));
    v.push(format!("{h}時{min_cn}{sec_cn}"));
    // 口語：下午兩點半、下午兩點、晚上八點十五分。
    if !show_seconds || s == 0 {
        let hour = spoken_hour(h12);
        let rest = match mi {
            0 => String::new(),
            30 => "半".into(),
            m if m < 10 => format!("零{}分", chinese_int(m as i128, false).unwrap_or_default()),
            m => format!("{}分", chinese_int(m as i128, false).unwrap_or_default()),
        };
        v.push(format!("{p}{hour}點{rest}"));
    }
    let cn = |n: u32| chinese_int(n as i128, false).unwrap_or_default();
    let sec_full = if show_seconds { format!("{}秒", cn(s)) } else { String::new() };
    let min_full = match mi {
        _ if whole => String::new(),
        0 => "零分".into(),
        m => format!("{}分", cn(m)),
    };
    v.push(format!("{}時{min_full}{sec_full}", cn(h)));
    for s in v {
        out.push(Conversion { text: s, label });
    }
}

fn datetime_forms(dt: DateTime, roc_first: bool, out: &mut Vec<Conversion>) {
    let (y, m, d) = (dt.year, dt.month, dt.day);
    let p = period(dt.hour);
    let h12 = hour12(dt.hour);
    let roc = (y >= 1912).then(|| format!("民國{}年{m}月{d}日 {p}{h12}:{:02}", y - 1911, dt.minute));
    let ad = format!("{y}年{m}月{d}日 {p}{h12}:{:02}", dt.minute);
    let iso = format!("{y}-{m:02}-{d:02} {:02}:{:02}", dt.hour, dt.minute);
    let slash = format!("{y}/{m:02}/{d:02} {:02}:{:02}", dt.hour, dt.minute);
    let mut v = Vec::new();
    if roc_first {
        v.extend(roc.clone());
        v.push(ad);
    } else {
        v.push(ad);
        v.extend(roc.clone());
    }
    v.push(iso);
    v.push(slash);
    for s in v {
        out.push(Conversion { text: s, label: "日期時間" });
    }
}

// ---------------------------------------------------------------------------
// 解析日期、時間

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// 年份：3 位以下是民國年，4 位是西元年。
fn year_of(s: &str) -> Option<i64> {
    let y: i64 = s.parse().ok()?;
    match s.len() {
        1..=3 if y >= 1 => Some(y + 1911),
        4 => Some(y),
        _ => None,
    }
}

/// 日期字面值：20261210、1151210、1210（今年）、2026/12/10、115-12-10、12/10、2026.12.10。
fn parse_date(s: &str, now: DateTime) -> Option<DateTime> {
    if all_digits(s) {
        return match s.len() {
            8 => DateTime::date(s[..4].parse().ok()?, s[4..6].parse().ok()?, s[6..].parse().ok()?),
            7 => DateTime::date(s[..3].parse::<i64>().ok()? + 1911, s[3..5].parse().ok()?, s[5..].parse().ok()?),
            4 => DateTime::date(now.year, s[..2].parse().ok()?, s[2..].parse().ok()?),
            _ => None,
        };
    }
    let sep = ['/', '-', '.'].into_iter().find(|&c| s.contains(c))?;
    let parts: Vec<&str> = s.split(sep).collect();
    if !parts.iter().all(|p| all_digits(p) && p.len() <= 4) {
        return None;
    }
    match parts.len() {
        3 => DateTime::date(year_of(parts[0])?, parts[1].parse().ok()?, parts[2].parse().ok()?),
        // 只有月日：今年。小數點的兩段是小數，不當日期。
        2 if sep != '.' && parts[0].len() <= 2 && parts[1].len() <= 2 => {
            DateTime::date(now.year, parts[0].parse().ok()?, parts[1].parse().ok()?)
        }
        _ => None,
    }
}

/// 時間字面值：14:30、9:05:30、930、1430、143015、2pm、2:30pm、230am。回傳（時間, 是否有秒）。
fn parse_time(s: &str) -> Option<(DateTime, bool)> {
    let (body, ampm) = if let Some(b) = s.strip_suffix("am") {
        (b, Some(false))
    } else if let Some(b) = s.strip_suffix("pm") {
        (b, Some(true))
    } else {
        (s, None)
    };
    let (h, m, sec, has_sec): (u32, u32, u32, bool) = if body.contains(':') {
        let p: Vec<&str> = body.split(':').collect();
        if !p.iter().all(|x| all_digits(x) && x.len() <= 2) || !(2..=3).contains(&p.len()) {
            return None;
        }
        if p[1].len() != 2 || p.get(2).is_some_and(|x| x.len() != 2) {
            return None;
        }
        (p[0].parse().ok()?, p[1].parse().ok()?, p.get(2).map_or(Some(0), |x| x.parse().ok())?, p.len() == 3)
    } else if all_digits(body) {
        match body.len() {
            1 | 2 if ampm.is_some() => (body.parse().ok()?, 0, 0, false),
            3 => (body[..1].parse().ok()?, body[1..].parse().ok()?, 0, false),
            4 => (body[..2].parse().ok()?, body[2..].parse().ok()?, 0, false),
            6 => (body[..2].parse().ok()?, body[2..4].parse().ok()?, body[4..].parse().ok()?, true),
            _ => return None,
        }
    } else {
        return None;
    };
    let h = match ampm {
        Some(pm) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            (h % 12) + if pm { 12 } else { 0 }
        }
        None => h,
    };
    if h > 23 || m > 59 || sec > 59 {
        return None;
    }
    Some((DateTime { year: 2000, month: 1, day: 1, hour: h, minute: m, second: sec }, has_sec))
}

/// 加減的基準：有日期、有時間或兩者都有。
#[derive(Clone, Copy, Debug)]
struct Base {
    dt: DateTime,
    has_date: bool,
    has_time: bool,
    has_sec: bool,
}

fn parse_base(s: &str, now: DateTime) -> Option<Base> {
    match s {
        "t" => return Some(Base { dt: DateTime { hour: 0, minute: 0, second: 0, ..now }, has_date: true, has_time: false, has_sec: false }),
        "n" => return Some(Base { dt: now, has_date: false, has_time: true, has_sec: false }),
        "tn" | "nt" => return Some(Base { dt: now, has_date: true, has_time: true, has_sec: false }),
        _ => {}
    }
    if let Some(dt) = parse_date(s, now) {
        return Some(Base { dt, has_date: true, has_time: false, has_sec: false });
    }
    let (t, has_sec) = parse_time(s)?;
    let dt = DateTime { year: now.year, month: now.month, day: now.day, ..t };
    Some(Base { dt, has_date: false, has_time: true, has_sec })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Day,
    Week,
    Month,
    Year,
    Hour,
    Minute,
}

/// 「+2d-1m」這種加減串。
fn parse_offsets(mut s: &str) -> Option<Vec<(i64, Option<Unit>)>> {
    let mut v = Vec::new();
    while !s.is_empty() {
        let sign = match s.as_bytes()[0] {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        s = &s[1..];
        let n_end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        if n_end == 0 || n_end > 6 {
            return None;
        }
        let n: i64 = s[..n_end].parse().ok()?;
        s = &s[n_end..];
        let u_end = s.find(['+', '-']).unwrap_or(s.len());
        let unit = match &s[..u_end] {
            "" => None,
            "d" => Some(Unit::Day),
            "w" => Some(Unit::Week),
            "m" => Some(Unit::Month),
            "y" => Some(Unit::Year),
            "h" => Some(Unit::Hour),
            "min" => Some(Unit::Minute),
            _ => return None,
        };
        s = &s[u_end..];
        v.push((sign * n, unit));
    }
    Some(v)
}

/// 日期／時間加減：t+2d、t-2m、t+1y-2d、20261210+30、n+90min、1430+3h。
fn date_arith(s: &str, ctx: &Ctx, out: &mut Vec<Conversion>) -> bool {
    // 從最長的基準開始試：基準本身可能含 '-'（2026-12-10）。
    let cut_points: Vec<usize> = s.char_indices().filter(|&(i, c)| i > 0 && (c == '+' || c == '-')).map(|(i, _)| i).collect();
    for &cut in cut_points.iter().rev() {
        let (base_s, rest) = s.split_at(cut);
        let Some(base) = parse_base(base_s, ctx.now) else { continue };
        let Some(offs) = parse_offsets(rest) else { continue };
        // 1210-1001 這種：短的純數字基準後面接沒有單位的數字，是減法不是日期加減。
        if all_digits(base_s) && base_s.len() <= 6 && offs.iter().any(|o| o.1.is_none()) {
            continue;
        }
        let mut dt = base.dt;
        let mut ok = true;
        let mut touched_time = false;
        for (n, unit) in offs {
            let unit = unit.unwrap_or(if base.has_date && !base.has_time { Unit::Day } else { Unit::Minute });
            let r = match unit {
                Unit::Day | Unit::Week | Unit::Month | Unit::Year if !base.has_date && !base_s.starts_with('n') => None,
                Unit::Day => add_days(dt, n),
                Unit::Week => add_days(dt, n * 7),
                Unit::Month => add_months(dt, n),
                Unit::Year => add_months(dt, n * 12),
                Unit::Hour | Unit::Minute if base.has_date && !base.has_time => None,
                Unit::Hour => {
                    touched_time = true;
                    add_seconds(dt, n * 3600)
                }
                Unit::Minute => {
                    touched_time = true;
                    add_seconds(dt, n * 60)
                }
            };
            match r {
                Some(x) => dt = x,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        if base.has_date && !base.has_time {
            if ctx.kinds & KIND_DATE != 0 {
                date_forms(dt, ctx.roc_first, out);
            }
        } else if base.has_date || dt.days() != base.dt.days() || base_s.starts_with('n') && !touched_time {
            // 有日期，或時間加減跨了日子，或 n 加了天數：連日期一起列。
            if ctx.kinds & (KIND_DATE | KIND_TIME) != 0 {
                datetime_forms(dt, ctx.roc_first, out);
            }
            if ctx.kinds & KIND_TIME != 0 {
                time_forms(dt, base.has_sec, "時間", out);
            }
        } else if ctx.kinds & KIND_TIME != 0 {
            time_forms(dt, base.has_sec, "時間", out);
        }
        return true;
    }
    false
}

/// 兩個日期相減：20261210-20261001 → 70 天、2 個月 9 天、10 週。
fn date_diff(s: &str, ctx: &Ctx, out: &mut Vec<Conversion>) -> bool {
    for (i, c) in s.char_indices() {
        if c != '-' || i == 0 {
            continue;
        }
        let (a, b) = (&s[..i], &s[i + 1..]);
        let da = if a == "t" { Some(ctx.now) } else { parse_date(a, ctx.now) };
        let db = if b == "t" { Some(ctx.now) } else { parse_date(b, ctx.now) };
        let (Some(da), Some(db)) = (da, db) else { continue };
        // 兩邊都是純數字時，至少一邊要像完整日期（7–8 位），避免 1210-1001 這種減法被當成日期。
        if all_digits(a) && all_digits(b) && a.len() < 7 && b.len() < 7 {
            continue;
        }
        if ctx.kinds & KIND_DATE == 0 {
            return true;
        }
        let (early, late) = if da <= db { (da, db) } else { (db, da) };
        let days = late.days() - early.days();
        let push = |out: &mut Vec<Conversion>, t: String| out.push(Conversion { text: t, label: "日期相減" });
        push(out, format!("{days} 天"));
        // 幾個月幾天：從早的日期往後數整月。
        let mut months = (late.year - early.year) * 12 + late.month as i64 - early.month as i64;
        while months > 0 && add_months(early, months).is_some_and(|d| d > late) {
            months -= 1;
        }
        if months > 0 {
            let rest = late.days() - add_months(early, months).map_or(0, |d| d.days());
            let (y, m) = (months / 12, months % 12);
            let mut t = String::new();
            if y > 0 {
                let _ = write!(t, "{y} 年 ");
            }
            if m > 0 {
                let _ = write!(t, "{m} 個月 ");
            }
            if rest > 0 {
                let _ = write!(t, "{rest} 天");
            }
            push(out, t.trim_end().to_string());
        }
        if days >= 7 {
            push(out, if days % 7 == 0 { format!("{} 週", days / 7) } else { format!("{} 週 {} 天", days / 7, days % 7) });
        }
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// 計算

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok {
    Num(Ratio),
    Op(char),
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let b = s.as_bytes();
    let mut v = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.' || (b[i] == b',' && i + 1 < b.len() && b[i + 1].is_ascii_digit())) {
                i += 1;
            }
            v.push(Tok::Num(parse_number(&s[start..i])?.to_ratio()?));
            continue;
        }
        match c {
            '+' | '-' | '*' | '/' | '^' | '%' | '(' | ')' => v.push(Tok::Op(c)),
            'x' => v.push(Tok::Op('*')),
            ' ' => {}
            _ => return None,
        }
        i += 1;
    }
    Some(v)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<Tok> {
        self.toks.get(self.pos).copied()
    }
    fn eat(&mut self, op: char) -> bool {
        if self.peek() == Some(Tok::Op(op)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Option<Ratio> {
        let mut v = self.term()?;
        loop {
            if self.eat('+') {
                v = v.add(self.term()?)?;
            } else if self.eat('-') {
                v = v.add(self.term()?.neg())?;
            } else {
                return Some(v);
            }
        }
    }
    fn term(&mut self) -> Option<Ratio> {
        let mut v = self.unary()?;
        loop {
            if self.eat('*') {
                v = v.mul(self.unary()?)?;
            } else if self.eat('/') {
                v = v.div(self.unary()?)?;
            } else if matches!(self.peek(), Some(Tok::Op('(')) | Some(Tok::Num(_))) {
                // 省略乘號：2(3+4)、(1+2)(3+4)。
                v = v.mul(self.unary()?)?;
            } else {
                return Some(v);
            }
        }
    }
    fn unary(&mut self) -> Option<Ratio> {
        if self.eat('-') {
            return Some(self.unary()?.neg());
        }
        if self.eat('+') {
            return self.unary();
        }
        self.power()
    }
    fn power(&mut self) -> Option<Ratio> {
        let base = self.postfix()?;
        if self.eat('^') {
            let e = self.unary()?;
            if !e.is_int() {
                return None;
            }
            return base.pow(e.num);
        }
        Some(base)
    }
    fn postfix(&mut self) -> Option<Ratio> {
        let mut v = self.atom()?;
        while self.eat('%') {
            v = v.div(Ratio::int(100))?;
        }
        Some(v)
    }
    fn atom(&mut self) -> Option<Ratio> {
        match self.peek()? {
            Tok::Num(r) => {
                self.pos += 1;
                Some(r)
            }
            Tok::Op('(') => {
                self.pos += 1;
                let v = self.expr()?;
                if !self.eat(')') {
                    return None;
                }
                Some(v)
            }
            _ => None,
        }
    }
}

/// 算式的值；算不出來（除以零、括號不成對、太大）時 None。
pub fn evaluate(s: &str) -> Option<Ratio> {
    let toks = tokenize(s)?;
    let mut p = Parser { toks, pos: 0 };
    let v = p.expr()?;
    (p.pos == p.toks.len()).then_some(v)
}

fn has_operator(s: &str) -> bool {
    let body = s.strip_prefix('-').unwrap_or(s);
    body.contains(['+', '-', '*', '/', '^', '%', '(', ')', 'x'])
}

fn pretty_expr(s: &str) -> String {
    s.replace(['*', 'x'], "×").replace('/', "÷")
}

fn calc_forms(expr: &str, v: Ratio, out: &mut Vec<Conversion>) {
    let push = |out: &mut Vec<Conversion>, t: String| out.push(Conversion { text: t, label: "計算" });
    let d = ratio_decimal(v, 10);
    let result = d.to_plain();
    push(out, result.clone());
    push(out, format!("{expr}={result}"));
    if pretty_expr(expr) != expr {
        push(out, format!("{}={result}", pretty_expr(expr)));
    }
    if d.int.len() > 3 {
        push(out, with_commas(&d));
    }
    if !v.terminates() {
        let r2 = ratio_decimal(v, 2).to_plain();
        if r2 != result {
            push(out, r2);
        }
        push(out, format!("{}/{}", v.num, v.den));
    }
    if v.is_int() {
        if let Some(c) = chinese_decimal(&d, false) {
            push(out, c);
        }
    }
}

// ---------------------------------------------------------------------------
// 電話號碼

/// 市話區碼（長的先比對）。
const AREA_CODES: [&str; 13] = ["0836", "0826", "082", "089", "037", "049", "02", "03", "04", "05", "06", "07", "08"];

fn split_local(local: &str) -> String {
    let n = local.len();
    let cut = match n {
        8 => 4,
        7 | 6 => 3,
        _ => 2,
    };
    format!("{}-{}", &local[..cut], &local[cut..])
}

fn phone_forms(s: &str, out: &mut Vec<Conversion>) -> bool {
    if !all_digits(s) || !s.starts_with('0') {
        return false;
    }
    let push = |out: &mut Vec<Conversion>, t: String| out.push(Conversion { text: t, label: "電話" });
    if s.len() == 10 && s.starts_with("09") {
        push(out, format!("{}-{}-{}", &s[..4], &s[4..7], &s[7..]));
        push(out, format!("{} {} {}", &s[..4], &s[4..7], &s[7..]));
        push(out, format!("+886 {} {} {}", &s[1..4], &s[4..7], &s[7..]));
        push(out, format!("+886-{}-{}-{}", &s[1..4], &s[4..7], &s[7..]));
        return true;
    }
    if s.len() == 10 && (s.starts_with("0800") || s.starts_with("0809")) {
        push(out, format!("{}-{}-{}", &s[..4], &s[4..7], &s[7..]));
        return true;
    }
    for code in AREA_CODES {
        if let Some(local) = s.strip_prefix(code) {
            if !(5..=8).contains(&local.len()) || local.starts_with('0') || s.len() < 9 || s.len() > 10 {
                continue;
            }
            push(out, format!("({code}){}", split_local(local)));
            push(out, format!("{code}-{}", split_local(local)));
            push(out, format!("+886-{}-{}", &code[1..], split_local(local)));
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// 單位換算

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dim {
    Area,
    Mass,
    Length,
    Temp,
    Volume,
    Speed,
}

/// （縮寫, 類別, 換成基本單位的倍數, 中文名, 符號）。基本單位：m²、kg、m、°C、L、km/h。
const UNITS: &[(&str, Dim, f64, &str, &str)] = &[
    ("ping", Dim::Area, 400.0 / 121.0, "坪", "坪"),
    ("m2", Dim::Area, 1.0, "平方公尺", "m²"),
    ("ha", Dim::Area, 10_000.0, "公頃", "ha"),
    ("ft2", Dim::Area, 0.092_903_04, "平方英尺", "ft²"),
    ("jin", Dim::Mass, 0.6, "台斤", "台斤"),
    ("liang", Dim::Mass, 0.0375, "台兩", "台兩"),
    ("kg", Dim::Mass, 1.0, "公斤", "kg"),
    ("g", Dim::Mass, 0.001, "公克", "g"),
    ("lb", Dim::Mass, 0.453_592_37, "磅", "lb"),
    ("oz", Dim::Mass, 0.028_349_523_125, "盎司", "oz"),
    ("mm", Dim::Length, 0.001, "公釐", "mm"),
    ("cm", Dim::Length, 0.01, "公分", "cm"),
    ("m", Dim::Length, 1.0, "公尺", "m"),
    ("km", Dim::Length, 1000.0, "公里", "km"),
    ("in", Dim::Length, 0.0254, "英寸", "in"),
    ("ft", Dim::Length, 0.3048, "英尺", "ft"),
    ("yd", Dim::Length, 0.9144, "碼", "yd"),
    ("mi", Dim::Length, 1609.344, "英里", "mi"),
    ("c", Dim::Temp, 1.0, "攝氏", "°C"),
    ("f", Dim::Temp, 1.0, "華氏", "°F"),
    ("ml", Dim::Volume, 0.001, "毫升", "mL"),
    ("l", Dim::Volume, 1.0, "公升", "L"),
    ("gal", Dim::Volume, 3.785_411_784, "加侖", "gal"),
    ("floz", Dim::Volume, 0.029_573_529_562_5, "液量盎司", "fl oz"),
    ("kmh", Dim::Speed, 1.0, "公里/小時", "km/h"),
    ("mph", Dim::Speed, 1.609_344, "英里/小時", "mph"),
];

/// 取 4 位有效數字，去掉尾端 0。
fn sig4(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return "0".into();
    }
    let mag = x.abs().log10().floor() as i32;
    let places = (3 - mag).clamp(0, 10) as usize;
    let mut s = format!("{:.*}", places, x);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

fn unit_forms(s: &str, out: &mut Vec<Conversion>) -> bool {
    let split = s.find(|c: char| c.is_ascii_alphabetic());
    let Some(split) = split else { return false };
    let (num_s, unit_s) = s.split_at(split);
    let Some(num) = parse_number(num_s).and_then(|d| d.to_ratio()) else { return false };
    let Some(&(_, dim, factor, from_name, _)) = UNITS.iter().find(|u| u.0 == unit_s) else { return false };
    let x = num.to_f64();
    let mut names = Vec::new();
    let mut symbols = Vec::new();
    for &(abbr, d, f, name, sym) in UNITS {
        if d != dim || abbr == unit_s {
            continue;
        }
        let v = if dim == Dim::Temp {
            if from_name == "攝氏" {
                x * 9.0 / 5.0 + 32.0
            } else {
                (x - 32.0) * 5.0 / 9.0
            }
        } else {
            x * factor / f
        };
        let n = sig4(v);
        names.push((abbr, if dim == Dim::Temp { format!("{name} {n} 度") } else { format!("{n} {name}") }));
        if sym != name {
            symbols.push((abbr, if dim == Dim::Temp { format!("{n}{sym}") } else { format!("{n} {sym}") }));
        }
    }
    // 常用的換算目標排前面。
    let pref: &[&str] = match unit_s {
        "ping" => &["m2"],
        "m2" | "ha" => &["ping"],
        "jin" | "lb" => &["kg"],
        "liang" | "oz" => &["g"],
        "kg" => &["jin", "lb"],
        "g" => &["liang", "oz"],
        "mm" | "cm" => &["in"],
        "m" => &["ft"],
        "km" => &["mi"],
        "in" | "ft" => &["cm", "m"],
        "yd" => &["m"],
        "mi" => &["km"],
        "ml" => &["floz"],
        "l" => &["gal"],
        "gal" => &["l"],
        "floz" => &["ml"],
        _ => &[],
    };
    let order = |list: Vec<(&str, String)>| {
        let mut list = list;
        list.sort_by_key(|(abbr, _)| pref.iter().position(|p| p == abbr).unwrap_or(pref.len()));
        list.into_iter().map(|(_, t)| t).collect::<Vec<_>>()
    };
    let names = order(names);
    let symbols = order(symbols);
    for t in names.into_iter().chain(symbols) {
        out.push(Conversion { text: t, label: "單位" });
    }
    true
}

// ---------------------------------------------------------------------------

/// 各種寫法，依最可能的排前面；不含原樣（引擎放在最後）。重複的寫法只留第一個。
pub fn convert(input: &str, ctx: &Ctx) -> Vec<Conversion> {
    let s: String = input.trim().to_ascii_lowercase();
    let mut out: Vec<Conversion> = Vec::new();
    if s.is_empty() || s.chars().count() > MAX_INPUT {
        return out;
    }
    let k = ctx.kinds;
    let s = s.as_str();
    let now = ctx.now;
    // 結尾的 = 表示「我要算」：拿掉。
    let s = s.strip_suffix('=').unwrap_or(s);

    if all_digits(s) {
        // 純數字：依長度決定先列哪一類。
        let mut phone = Vec::new();
        let is_phone = k & KIND_PHONE != 0 && phone_forms(s, &mut phone);
        if is_phone {
            out.extend(phone);
        }
        let date = (k & KIND_DATE != 0).then(|| parse_date(s, now)).flatten();
        let time = (k & KIND_TIME != 0).then(|| parse_time(s)).flatten();
        let mut num = Vec::new();
        if k & KIND_NUMBER != 0 {
            if let Some(d) = parse_number(s) {
                number_forms(&d, &mut num);
            }
        }
        let date_first = matches!(s.len(), 7 | 8);
        if date_first {
            if let Some(d) = date {
                date_forms(d, ctx.roc_first, &mut out);
            }
            out.extend(num);
        } else {
            out.extend(num);
            if let Some((t, sec)) = time {
                time_forms(t, sec, "時間", &mut out);
            }
            if let Some(d) = date {
                date_forms(d, ctx.roc_first, &mut out);
            }
        }
        if k & KIND_RADIX != 0 && s.len() <= 18 {
            if let Some(n) = parse_number(s).and_then(|d| d.int_value()) {
                radix_forms(n, &mut out);
            }
        }
    } else if let Some(n) = radix_literal(s) {
        if k & KIND_RADIX != 0 {
            let d = Decimal { neg: false, int: n.to_string(), frac: String::new() };
            out.push(Conversion { text: n.to_string(), label: "進位" });
            if d.int.len() > 3 {
                out.push(Conversion { text: with_commas(&d), label: "進位" });
            }
            radix_forms(n, &mut out);
        }
    } else if matches!(s, "t" | "n" | "tn" | "nt") {
        match s {
            "t" if k & KIND_DATE != 0 => date_forms(now, ctx.roc_first, &mut out),
            "n" if k & KIND_TIME != 0 => time_forms(now, false, "時間", &mut out),
            "tn" | "nt" if k & (KIND_DATE | KIND_TIME) != 0 => datetime_forms(now, ctx.roc_first, &mut out),
            _ => {}
        }
    } else if date_diff(s, ctx, &mut out) || date_arith(s, ctx, &mut out) {
        // 日期相減、日期時間加減（t+2d、20261210+30、n+90min）。
        if k & KIND_CALC != 0 && has_operator(s) && !s.contains(['t', 'n', 'd', 'w', 'm', 'y', 'h']) {
            if let Some(v) = evaluate(s) {
                calc_forms(s, v, &mut out);
            }
        }
    } else if let Some((t, sec)) = parse_time(s).filter(|_| s.contains(':') || s.ends_with('m')) {
        if k & KIND_TIME != 0 {
            time_forms(t, sec, "時間", &mut out);
        }
    } else if let Some(d) = parse_date(s, now) {
        if k & KIND_DATE != 0 {
            date_forms(d, ctx.roc_first, &mut out);
        }
        // 2026-12-10、12/10 也可能是算式。
        if k & KIND_CALC != 0 && !s.contains('.') {
            if let Some(v) = evaluate(s) {
                calc_forms(s, v, &mut out);
            }
        }
    } else if let Some(d) = parse_number(s) {
        if k & KIND_NUMBER != 0 {
            number_forms(&d, &mut out);
        }
    } else if s.ends_with(|c: char| c.is_ascii_alphabetic()) && unit_forms(s, &mut Vec::new()) {
        if k & KIND_UNIT != 0 {
            unit_forms(s, &mut out);
        }
    } else if has_operator(s) && k & KIND_CALC != 0 {
        if let Some(v) = evaluate(s) {
            calc_forms(s, v, &mut out);
        }
    }

    let mut seen: Vec<String> = vec![input.trim().to_string()];
    out.retain(|c| {
        if seen.contains(&c.text) {
            false
        } else {
            seen.push(c.text.clone());
            true
        }
    });
    out
}

/// 0xff、0b1010、0o17。
fn radix_literal(s: &str) -> Option<i128> {
    let (radix, body) = [("0x", 16), ("0b", 2), ("0o", 8)]
        .into_iter()
        .find_map(|(p, r)| s.strip_prefix(p).map(|b| (r, b)))?;
    if body.is_empty() || body.len() > 60 {
        return None;
    }
    i128::from_str_radix(body, radix).ok().filter(|&n| n < LIMIT)
}

/// 算式有沒有算不出來（給引擎顯示「無法計算」）。
pub fn calc_failed(input: &str) -> bool {
    let s = input.trim().to_ascii_lowercase();
    let s = s.strip_suffix('=').unwrap_or(&s);
    has_operator(s)
        && s.chars().all(|c| c.is_ascii_digit() || "+-*/^%().,x ".contains(c))
        && evaluate(s).is_none()
        && parse_date(s, DateTime { year: 2000, month: 1, day: 1, hour: 0, minute: 0, second: 0 }).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        // 2026-12-10（星期四）14:30:05
        Ctx {
            now: DateTime { year: 2026, month: 12, day: 10, hour: 14, minute: 30, second: 5 },
            kinds: KIND_ALL,
            roc_first: true,
        }
    }

    fn texts(s: &str) -> Vec<String> {
        convert(s, &ctx()).into_iter().map(|c| c.text).collect()
    }

    fn has(s: &str, want: &str) {
        let t = texts(s);
        assert!(t.iter().any(|x| x == want), "{s}: 沒有 {want}，得到 {t:?}");
    }

    fn first(s: &str) -> String {
        texts(s).into_iter().next().unwrap_or_default()
    }

    #[test]
    fn civil_days_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 10)), (2026, 12, 10));
        assert_eq!(DateTime::date(2026, 12, 10).unwrap().weekday(), 4);
        let dt = DateTime::from_unix_ms(1_796_884_205_000, 480);
        assert_eq!((dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second), (2026, 12, 10, 14, 30, 5));
    }

    #[test]
    fn chinese_numbers() {
        let c = |n| chinese_int(n, false).unwrap();
        assert_eq!(c(0), "零");
        assert_eq!(c(15), "十五");
        assert_eq!(c(115), "一百一十五");
        assert_eq!(c(1005), "一千零五");
        assert_eq!(c(10_005), "一萬零五");
        assert_eq!(c(100_000_005), "一億零五");
        assert_eq!(c(1_234_567), "一百二十三萬四千五百六十七");
        assert_eq!(c(20_000), "二萬");
        assert_eq!(c(110_000), "十一萬");
        assert_eq!(chinese_int(1_234_567, true).unwrap(), "壹佰貳拾參萬肆仟伍佰陸拾柒");
        assert_eq!(chinese_int(15, true).unwrap(), "壹拾伍");
    }

    #[test]
    fn number_examples() {
        let t = texts("1234567.89");
        assert_eq!(t[0], "1,234,567.89");
        assert_eq!(t[1], "123萬4,567.89");
        assert_eq!(t[2], "一百二十三萬四千五百六十七點八九");
        assert_eq!(t[3], "壹佰貳拾參萬肆仟伍佰陸拾柒點捌玖");
        assert_eq!(t[4], "新臺幣壹佰貳拾參萬肆仟伍佰陸拾柒元捌角玖分");
        has("1234567.89", "一二三四五六七.八九");
        has("1234567.89", "１２３４５６７．８９");
        has("1234567.89", "1.23456789×10⁶");
        has("10005", "1萬零5");
        has("12000", "新臺幣壹萬貳仟元整");
        has("12000.05", "新臺幣壹萬貳仟元零伍分");
        has("7", "⑦");
        has("7", "第七");
        has("12", "Ⅻ");
        has("2026", "二〇二六");
        has("2026", "MMXXVI");
        has("0.25", "25%");
        has("2", "²");
        has("-1,234.5", "-1234.5");
    }

    #[test]
    fn date_examples() {
        let t = texts("20261210");
        assert_eq!(t[0], "民國115年12月10日");
        has("20261210", "中華民國一百一十五年十二月十日");
        has("20261210", "2026年12月10日（星期四）");
        has("20261210", "二〇二六年十二月十日");
        has("20261210", "2026-12-10");
        has("20261210", "Dec 10, 2026");
        assert_eq!(first("1151210"), "民國115年12月10日");
        assert_eq!(first("115/12/10"), "民國115年12月10日");
        assert_eq!(first("12/10"), "民國115年12月10日");
        has("2026/1/5", "2026/01/05");
        has("2026/1/5", "115/1/5");
        assert!(!texts("20261340").iter().any(|x| x.contains('月')));
        // 西元在前。
        let mut c = ctx();
        c.roc_first = false;
        assert_eq!(convert("20261210", &c)[0].text, "2026年12月10日");
        // 2026-12-10 同時列減法結果。
        has("2026-12-10", "2004");
    }

    #[test]
    fn time_examples() {
        has("1430", "14:30");
        has("1430", "下午2:30");
        has("1430", "2:30 PM");
        has("1430", "下午兩點半");
        has("1430", "十四時三十分");
        // 和原樣相同的寫法不列（原樣由引擎放在最後）。
        assert_eq!(first("14:30"), "下午2:30");
        has("930", "上午9:30");
        has("2pm", "14:00");
        has("2pm", "下午兩點");
        has("0:05", "凌晨12:05");
        has("20:15", "晚上8:15");
        has("20:15", "下午8:15");
        has("9:05:30", "09:05:30");
        assert!(texts("24:00").is_empty());
        // 4 位數：數字在前，接著時間、日期。
        let t = texts("1210");
        assert_eq!(t[0], "1,210");
        assert!(t.iter().position(|x| x == "12:10") < t.iter().position(|x| x == "民國115年12月10日"));
    }

    #[test]
    fn calc_examples() {
        assert_eq!(first("3*4+5"), "17");
        has("3*4+5", "3*4+5=17");
        has("3*4+5", "3×4+5=17");
        assert_eq!(first("0.1+0.2"), "0.3");
        assert_eq!(first("0.1+0.2="), "0.3");
        assert_eq!(first("(100-20)/3"), "26.6666666667");
        has("(100-20)/3", "26.67");
        has("(100-20)/3", "80/3");
        assert_eq!(first("2^10"), "1024");
        has("2^10", "一千零二十四");
        assert_eq!(first("15%*200"), "30");
        assert_eq!(first("2(3+4)"), "14");
        assert_eq!(first("3x4"), "12");
        assert!(texts("1/0").is_empty());
        assert!(calc_failed("1/0"));
        assert!(calc_failed("(2+3"));
        assert!(!calc_failed("2+3"));
        assert_eq!(first("-5"), "負五");
    }

    #[test]
    fn date_arithmetic() {
        assert_eq!(first("t"), "民國115年12月10日");
        assert_eq!(first("t+2d"), "民國115年12月12日");
        has("t+2d", "民國115年12月12日（星期六）");
        assert_eq!(first("t-2m"), "民國115年10月10日");
        assert_eq!(first("t+1y"), "民國116年12月10日");
        assert_eq!(first("t+1w"), "民國115年12月17日");
        assert_eq!(first("t+30"), "民國116年1月9日");
        assert_eq!(first("t+1y-2d"), "民國116年12月8日");
        assert_eq!(first("20261210+30d"), "民國116年1月9日");
        assert_eq!(first("115/12/10-1m"), "民國115年11月10日");
        assert_eq!(first("20260131+1m"), "民國115年2月28日");
        assert_eq!(first("20280229+1y"), "民國118年2月28日");
        assert_eq!(first("n"), "14:30");
        assert_eq!(first("n+90min"), "16:00");
        assert_eq!(first("1430+3h"), "17:30");
        assert_eq!(first("tn"), "民國115年12月10日 下午2:30");
        assert_eq!(first("n+12h"), "民國115年12月11日 凌晨2:30");
        assert_eq!(first("2026-12-10+1d"), "民國115年12月11日");
    }

    #[test]
    fn date_difference() {
        let t = texts("20261210-20261001");
        assert_eq!(t[0], "70 天");
        assert_eq!(t[1], "2 個月 9 天");
        assert_eq!(t[2], "10 週");
        has("20261210-20261001", "20261210-20261001=209");
        assert_eq!(first("t-20260101"), "343 天");
        // 1210-1001 是減法。
        assert_eq!(first("1210-1001"), "209");
    }

    #[test]
    fn phone_numbers() {
        assert_eq!(first("0912345678"), "0912-345-678");
        has("0912345678", "+886 912 345 678");
        assert_eq!(first("0223456789"), "(02)2345-6789");
        has("0223456789", "02-2345-6789");
        assert_eq!(first("037123456"), "(037)123-456");
        assert_eq!(first("0800123456"), "0800-123-456");
    }

    #[test]
    fn radix() {
        assert_eq!(first("0xff"), "255");
        assert_eq!(first("0b1010"), "10");
        has("255", "0xFF");
        has("255", "0b11111111");
        let t = texts("255");
        assert!(t.iter().position(|x| x == "0xFF") > t.iter().position(|x| x == "二百五十五"));
    }

    #[test]
    fn units() {
        assert_eq!(first("30ping"), "99.17 平方公尺");
        has("30ping", "99.17 m²");
        assert_eq!(first("2jin"), "1.2 公斤");
        has("6ft", "182.9 公分");
        has("100f", "攝氏 37.78 度");
        has("100c", "華氏 212 度");
        has("1gal", "3.785 公升");
        has("60mph", "96.56 公里/小時");
        assert_eq!(first("5m"), "16.4 英尺");
        assert_eq!(first("6ft"), "182.9 公分");
    }

    #[test]
    fn kinds_filter() {
        let mut c = ctx();
        c.kinds = KIND_NUMBER;
        assert!(!convert("20261210", &c).iter().any(|x| x.label == "日期"));
        c.kinds = KIND_ALL & !KIND_RADIX;
        assert!(!convert("255", &c).iter().any(|x| x.label == "進位"));
    }

    #[test]
    fn odd_inputs_do_not_panic() {
        for s in ["", "-", ".", "..", "+", "()", "t+", "t+d", "0x", "1e5", "abc", "99999999999999999999999999999999",
            "1/3/5/7", "12:", ":30", "2026//12", "t-t", "9^9999", "0.0000001", "１２", "n-30000000min"] {
            let _ = convert(s, &ctx());
            let _ = calc_failed(s);
        }
    }
}
