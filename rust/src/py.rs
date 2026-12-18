//! What the Python package gets from CPython, done the same way here.
//!
//! dvdcc's behaviour is defined by its Python code, and that code leans on
//! CPython for Unicode (`str.isspace`, `str.split`, `str.splitlines`, the
//! regular expressions' `\d`, `\w` and `\s`), for number parsing (`int()`,
//! `float()`), for rounding and formatting floats (`round()`, `repr()`,
//! `format(x, ".2f")`), for `repr()` of strings in messages, for the
//! decoders it tries on subtitle files and for `json.dumps`. Each function
//! here is the one piece of CPython it is named after, with the same answer
//! for every input dvdcc gives it. The Unicode data comes from
//! `tables.rs`, generated from Python by `tools/gen_tables.py`.

use crate::tables;

// -- characters ---------------------------------------------------------------

fn in_ranges(r: &[(u32, u32)], u: u32) -> bool {
    let i = r.partition_point(|&(a, _)| a <= u);
    i > 0 && u <= r[i - 1].1
}

/// `str.isspace()` (and the regular expressions' `\s`).
pub fn is_space(c: char) -> bool {
    let u = c as u32;
    if u < 0x80 {
        matches!(u, 9..=13 | 28..=32)
    } else {
        tables::WHITESPACE.binary_search(&u).is_ok()
    }
}

/// A line boundary of `str.splitlines()`.
pub fn is_line_break(c: char) -> bool {
    tables::LINE_BREAKS.contains(&(c as u32))
}

/// The value of a decimal digit (`\d`, `str.isdecimal()`, `int()`), any script.
pub fn decimal(c: char) -> Option<u32> {
    let u = c as u32;
    if c.is_ascii_digit() {
        return Some(u - 0x30);
    }
    if u < 0x80 {
        return None;
    }
    let r = &tables::DECIMAL;
    let i = r.partition_point(|&(a, _, _)| a <= u);
    if i > 0 && u <= r[i - 1].1 {
        Some(r[i - 1].2 + (u - r[i - 1].0))
    } else {
        None
    }
}

pub fn is_decimal(c: char) -> bool {
    decimal(c).is_some()
}

/// The regular expressions' `\w`: `str.isalnum()` or an underscore.
pub fn is_word(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        in_ranges(&tables::WORD, c as u32)
    }
}

/// `str.isprintable()` for one character.
pub fn is_printable(c: char) -> bool {
    in_ranges(&tables::PRINTABLE, c as u32)
}

// -- strings ------------------------------------------------------------------

pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// `str.split()` with no separator.
pub fn split_ws(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|w| !w.is_empty()).collect()
}

/// `str.splitlines()`.
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if is_line_break(c) {
            out.push(&s[start..i]);
            let mut next = i + c.len_utf8();
            if c == '\r' {
                if let Some(&(j, '\n')) = it.peek() {
                    it.next();
                    next = j + 1;
                }
            }
            start = next;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Length in characters (code points), as Python's `len()`.
pub fn clen(s: &str) -> usize {
    s.chars().count()
}

/// `s[:n]`, by characters.
pub fn head(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// `s[n:]`, by characters.
pub fn tail(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[i..],
        None => "",
    }
}

/// `repr()` of a string.
pub fn repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        let u = c as u32;
        if c == quote || c == '\\' {
            out.push('\\');
            out.push(c);
        } else if c == '\t' {
            out.push_str("\\t");
        } else if c == '\n' {
            out.push_str("\\n");
        } else if c == '\r' {
            out.push_str("\\r");
        } else if u < 0x20 || u == 0x7F {
            out.push_str(&format!("\\x{u:02x}"));
        } else if u < 0x7F || is_printable(c) {
            out.push(c);
        } else if u <= 0xFF {
            out.push_str(&format!("\\x{u:02x}"));
        } else if u <= 0xFFFF {
            out.push_str(&format!("\\u{u:04x}"));
        } else {
            out.push_str(&format!("\\U{u:08x}"));
        }
    }
    out.push(quote);
    out
}

// -- numbers from text ----------------------------------------------------------

/// What `int()` and `float()` read: decimal digits of any script made
/// ASCII, other whitespace a space (CPython's
/// `_PyUnicode_TransformDecimalAndSpaceToASCII`); `None` for any other
/// character past ASCII.
fn number_ascii(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let u = c as u32;
        if u < 127 {
            out.push(c);
        } else if is_space(c) {
            out.push(' ');
        } else {
            out.push(char::from_digit(decimal(c)?, 10).unwrap());
        }
    }
    Some(out)
}

fn ascii_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// Underscores between digits removed, as `int()` and `float()` allow them;
/// `None` when one is anywhere else.
fn without_underscores(s: &str) -> Option<String> {
    if !s.contains('_') {
        return Some(s.to_string());
    }
    let mut out = String::with_capacity(s.len());
    let mut prev = '\0';
    for c in s.chars() {
        if c == '_' {
            if !prev.is_ascii_digit() {
                return None;
            }
        } else {
            if prev == '_' && !c.is_ascii_digit() {
                return None;
            }
            out.push(c);
        }
        prev = c;
    }
    if prev == '_' {
        return None;
    }
    Some(out)
}

/// `int(s)` (base 10): `Some(value)`, saturated to the range of `i128`, or
/// `None` where Python raises ValueError.
pub fn int(s: &str) -> Option<i128> {
    let a = number_ascii(s)?;
    let b = a.as_bytes();
    let (mut i, mut j) = (0, b.len());
    while i < j && ascii_space(b[i]) {
        i += 1;
    }
    while j > i && ascii_space(b[j - 1]) {
        j -= 1;
    }
    let mut t = &a[i..j];
    let neg = t.starts_with('-');
    if t.starts_with('-') || t.starts_with('+') {
        t = &t[1..];
    }
    if t.is_empty() || !t.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    let digits = without_underscores(t)?;
    if digits.is_empty() || !digits.bytes().all(|d| d.is_ascii_digit()) {
        return None;
    }
    let mut v: i128 = 0;
    for d in digits.bytes() {
        v = v.saturating_mul(10).saturating_add((d - b'0') as i128);
    }
    Some(if neg { -v } else { v })
}

/// The message of the ValueError `int(s)` raises.
pub fn int_error(s: &str) -> String {
    // CPython formats it with %.200R: the repr, cut to 200 characters
    format!(
        "invalid literal for int() with base 10: {}",
        head(&repr(s), 200)
    )
}

/// `float(s)`, or `None` where Python raises ValueError.
pub fn float(s: &str) -> Option<f64> {
    let a = number_ascii(s)?;
    let a = without_underscores(&a)?;
    let b = a.as_bytes();
    let (mut i, mut j) = (0, b.len());
    while i < j && ascii_space(b[i]) {
        i += 1;
    }
    while j > i && ascii_space(b[j - 1]) {
        j -= 1;
    }
    let t = &a[i..j];
    if t.is_empty() {
        return None;
    }
    let (sign, body) = match t.as_bytes()[0] {
        b'-' => (-1.0, &t[1..]),
        b'+' => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    let low = body.to_ascii_lowercase();
    if low == "inf" || low == "infinity" {
        return Some(sign * f64::INFINITY);
    }
    if low == "nan" {
        return Some(f64::NAN);
    }
    // digits [. digits] [e [sign] digits], at least one digit in the mantissa
    let bb = body.as_bytes();
    let mut k = 0;
    let mut mant = 0;
    while k < bb.len() && bb[k].is_ascii_digit() {
        k += 1;
        mant += 1;
    }
    if k < bb.len() && bb[k] == b'.' {
        k += 1;
        while k < bb.len() && bb[k].is_ascii_digit() {
            k += 1;
            mant += 1;
        }
    }
    if mant == 0 {
        return None;
    }
    if k < bb.len() && (bb[k] == b'e' || bb[k] == b'E') {
        k += 1;
        if k < bb.len() && (bb[k] == b'+' || bb[k] == b'-') {
            k += 1;
        }
        let e0 = k;
        while k < bb.len() && bb[k].is_ascii_digit() {
            k += 1;
        }
        if k == e0 {
            return None;
        }
    }
    if k != bb.len() {
        return None;
    }
    // (Rust's parser is correctly rounded, as CPython's dtoa is)
    body.parse::<f64>().ok().map(|v| sign * v)
}

// -- floats to text -------------------------------------------------------------

/// The exact decimal value of a finite `x >= 0`, as "integer.fraction".
fn exact(x: f64) -> String {
    // 1074 fractional digits hold every double exactly
    format!("{x:.1074}")
}

/// `x` (finite) rounded to `n` decimals, half to even on its exact binary
/// value, as CPython's dtoa does for `round(x, n)` and `format(x, ".nf")`.
/// No sign.
fn fixed_abs(x: f64, n: usize) -> String {
    let s = exact(x.abs());
    let dot = s.find('.').unwrap();
    let (int_part, frac) = (&s[..dot], &s[dot + 1..]);
    let mut kept: Vec<u8> = int_part.bytes().chain(frac.bytes().take(n)).collect();
    let rest = &frac.as_bytes()[n..];
    let up = match rest.first() {
        Some(&d) if d > b'5' => true,
        Some(&b'5') => {
            rest[1..].iter().any(|&d| d != b'0') || (kept.last().unwrap() - b'0') % 2 == 1
        }
        _ => false,
    };
    if up {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, b'1');
                break;
            }
            i -= 1;
            if kept[i] == b'9' {
                kept[i] = b'0';
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    let int_len = kept.len() - n;
    let mut out = String::from_utf8(kept[..int_len].to_vec()).unwrap();
    if n > 0 {
        out.push('.');
        out.push_str(std::str::from_utf8(&kept[int_len..]).unwrap());
    }
    out
}

/// `format(x, f".{n}f")`.
pub fn format_fixed(x: f64, n: usize) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let body = fixed_abs(x, n);
    if x.is_sign_negative() {
        format!("-{body}")
    } else {
        body
    }
}

/// `round(x, n)` for a float.
pub fn round_n(x: f64, n: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let v: f64 = fixed_abs(x, n).parse().unwrap();
    if x.is_sign_negative() {
        -v
    } else {
        v
    }
}

/// What `round(x)` (an int) can fail with.
#[derive(Debug, Clone, PartialEq)]
pub enum RoundError {
    /// ValueError: cannot convert float NaN to integer
    NaN,
    /// OverflowError: cannot convert float infinity to integer
    Infinite,
    /// past what this port keeps in an i64 (Python would go on)
    TooLarge,
}

/// `round(x)` for a float: half to even, an integer.
pub fn round_int(x: f64) -> Result<i64, RoundError> {
    if x.is_nan() {
        return Err(RoundError::NaN);
    }
    if x.is_infinite() {
        return Err(RoundError::Infinite);
    }
    let r = x.round_ties_even();
    if r.abs() >= 9.0e18 {
        return Err(RoundError::TooLarge);
    }
    Ok(r as i64)
}

/// `repr()` of a float.
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    // the shortest digits that read back as x (Rust and CPython agree on them)
    let e = format!("{:e}", x.abs());
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let decpt = exp + 1;
    let nd = digits.len() as i32;
    let body = if decpt <= -4 || decpt > 16 {
        let mut b = digits[..1].to_string();
        if nd > 1 {
            b.push('.');
            b.push_str(&digits[1..]);
        }
        let x = decpt - 1;
        format!("{b}e{}{:02}", if x < 0 { '-' } else { '+' }, x.abs())
    } else if decpt <= 0 {
        format!("0.{}{digits}", "0".repeat((-decpt) as usize))
    } else if decpt >= nd {
        format!("{digits}{}.0", "0".repeat((decpt - nd) as usize))
    } else {
        format!(
            "{}.{}",
            &digits[..decpt as usize],
            &digits[decpt as usize..]
        )
    };
    format!("{sign}{body}")
}

// -- decoders -------------------------------------------------------------------

/// `bytes.decode("utf-8-sig")`, strict.
pub fn decode_utf8_sig(b: &[u8]) -> Option<String> {
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    std::str::from_utf8(b).ok().map(str::to_string)
}

/// `bytes.decode("utf-8-sig", errors="replace")`.
pub fn decode_utf8_sig_lossy(b: &[u8]) -> String {
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

/// `bytes.decode("utf-16")` (byte order from the mark, which is dropped),
/// `"utf-16-le"` or `"utf-16-be"`, strict.
pub fn decode_utf16(b: &[u8], little: Option<bool>) -> Option<String> {
    let (b, little) = match little {
        Some(l) => (b, l),
        None => match b.get(..2) {
            Some([0xFF, 0xFE]) => (&b[2..], true),
            Some([0xFE, 0xFF]) => (&b[2..], false),
            _ => (b, cfg!(target_endian = "little")),
        },
    };
    if b.len() % 2 != 0 {
        return None;
    }
    let units = b.chunks(2).map(|p| {
        if little {
            u16::from_le_bytes([p[0], p[1]])
        } else {
            u16::from_be_bytes([p[0], p[1]])
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

/// `bytes.decode("cp932")`, strict.
pub fn decode_cp932(b: &[u8]) -> Option<String> {
    let mut out = String::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let s = tables::CP932_SINGLE[b[i] as usize];
        if s != u32::MAX {
            out.push(char::from_u32(s)?);
            i += 1;
            continue;
        }
        let t = *b.get(i + 1)?;
        let key = ((b[i] as u16) << 8) | t as u16;
        let k = tables::CP932_DOUBLE
            .binary_search_by_key(&key, |&(k, _)| k)
            .ok()?;
        out.push(char::from_u32(tables::CP932_DOUBLE[k].1 as u32)?);
        i += 2;
    }
    Some(out)
}

/// `bytes.decode("latin-1")`.
pub fn decode_latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

// -- html.unescape --------------------------------------------------------------

fn html5(name: &str) -> Option<&'static str> {
    tables::HTML5
        .binary_search_by(|&(k, _)| k.cmp(name))
        .ok()
        .map(|i| tables::HTML5[i].1)
}

/// `html.unescape(s)`.
pub fn html_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut p = 0;
    while p < c.len() {
        if c[p] == '&' {
            if let Some((end, rep)) = charref(&c, p + 1) {
                out.push_str(&rep);
                p = end;
                continue;
            }
        }
        out.push(c[p]);
        p += 1;
    }
    out
}

/// `&(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\f <&#;]{1,32};?)` at `p` (just
/// after the ampersand), and what html.unescape puts in its place.
fn charref(c: &[char], p: usize) -> Option<(usize, String)> {
    let at = |i: usize| c.get(i).copied();
    if at(p) == Some('#') {
        let (hex, d0) = match at(p + 1) {
            Some('x') | Some('X') => (true, p + 2),
            _ => (false, p + 1),
        };
        let mut k = d0;
        while let Some(d) = at(k) {
            if (hex && d.is_ascii_hexdigit()) || (!hex && d.is_ascii_digit()) {
                k += 1;
            } else {
                break;
            }
        }
        if k == d0 {
            // (#x with no hex digits: the decimal alternative has failed
            // too, and the named one cannot start with '#')
            return None;
        }
        let digits: String = c[d0..k].iter().collect();
        let end = if at(k) == Some(';') { k + 1 } else { k };
        let mut num: u64 = 0;
        for d in digits.chars() {
            num = num
                .saturating_mul(if hex { 16 } else { 10 })
                .saturating_add(d.to_digit(16).unwrap() as u64);
            num = num.min(0x7FFF_FFFF);
        }
        let n = num as u32;
        if let Ok(i) = tables::INVALID_CHARREFS.binary_search_by_key(&n, |&(k, _)| k) {
            return Some((end, tables::INVALID_CHARREFS[i].1.to_string()));
        }
        if (0xD800..=0xDFFF).contains(&n) || n > 0x10FFFF {
            return Some((end, "\u{FFFD}".to_string()));
        }
        if tables::INVALID_CODEPOINTS.binary_search(&n).is_ok() {
            return Some((end, String::new()));
        }
        return Some((end, char::from_u32(n).unwrap().to_string()));
    }
    let mut k = p;
    while k < c.len()
        && k - p < 32
        && !matches!(c[k], '\t' | '\n' | '\x0C' | ' ' | '<' | '&' | '#' | ';')
    {
        k += 1;
    }
    if k == p {
        return None;
    }
    let end = if at(k) == Some(';') { k + 1 } else { k };
    let name: String = c[p..end].iter().collect();
    if let Some(v) = html5(&name) {
        return Some((end, v.to_string()));
    }
    let n = end - p;
    for x in (2..n).rev() {
        let pre: String = c[p..p + x].iter().collect();
        if let Some(v) = html5(&pre) {
            let rest: String = c[p + x..end].iter().collect();
            return Some((end, format!("{v}{rest}")));
        }
    }
    Some((end, format!("&{name}")))
}

// -- paths (posixpath) ------------------------------------------------------------

/// `os.path.splitext(p)[1]`.
pub fn splitext_ext(p: &str) -> &str {
    let sep = p.rfind('/').map(|i| i as isize).unwrap_or(-1);
    let dot = match p.rfind('.') {
        Some(d) => d as isize,
        None => return "",
    };
    if dot > sep {
        let start = (sep + 1) as usize;
        if p[start..dot as usize].bytes().any(|b| b != b'.') {
            return &p[dot as usize..];
        }
    }
    ""
}

/// `os.path.normpath(p)` (POSIX).
pub fn normpath(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let mut slashes = if p.starts_with('/') { 1 } else { 0 };
    if p.starts_with("//") && !p.starts_with("///") {
        slashes = 2;
    }
    let mut new: Vec<&str> = Vec::new();
    for comp in p.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp != ".." || (slashes == 0 && new.is_empty()) || new.last() == Some(&"..") {
            new.push(comp);
        } else if !new.is_empty() {
            new.pop();
        }
    }
    let out = format!("{}{}", "/".repeat(slashes), new.join("/"));
    if out.is_empty() {
        ".".into()
    } else {
        out
    }
}

/// `os.path.join(a, b)` (POSIX).
pub fn join(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// `os.path.abspath(p)` (POSIX).
pub fn abspath(p: &str) -> String {
    if p.starts_with('/') {
        normpath(p)
    } else {
        let cwd = std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default();
        normpath(&join(&cwd, p))
    }
}

/// `os.path.dirname(p)` (POSIX).
pub fn dirname(p: &str) -> String {
    let i = p.rfind('/').map(|i| i + 1).unwrap_or(0);
    let head = &p[..i];
    if !head.is_empty() && head.bytes().any(|b| b != b'/') {
        head.trim_end_matches('/').to_string()
    } else {
        head.to_string()
    }
}

/// `os.path.basename(p)` (POSIX).
pub fn basename(p: &str) -> &str {
    p.rfind('/').map(|i| &p[i + 1..]).unwrap_or(p)
}

// -- json.dumps -------------------------------------------------------------------

/// A JSON value, its object keys in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

fn json_str(s: &str, ascii: bool, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0C' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if ascii && (c as u32) > 0x7E => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn json_into(v: &Json, ascii: bool, level: usize, out: &mut String) {
    let pad = |n: usize| "  ".repeat(n);
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(i) => out.push_str(&i.to_string()),
        Json::Float(f) => out.push_str(&if f.is_nan() {
            "NaN".to_string()
        } else if f.is_infinite() {
            if *f > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
        } else {
            float_repr(*f)
        }),
        Json::Str(s) => json_str(s, ascii, out),
        Json::List(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                out.push_str(if i > 0 { ",\n" } else { "\n" });
                out.push_str(&pad(level + 1));
                json_into(item, ascii, level + 1, out);
            }
            out.push('\n');
            out.push_str(&pad(level));
            out.push(']');
        }
        Json::Obj(items) => {
            if items.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, item)) in items.iter().enumerate() {
                out.push_str(if i > 0 { ",\n" } else { "\n" });
                out.push_str(&pad(level + 1));
                json_str(k, ascii, out);
                out.push_str(": ");
                json_into(item, ascii, level + 1, out);
            }
            out.push('\n');
            out.push_str(&pad(level));
            out.push('}');
        }
    }
}

/// `json.dumps(v, indent=2, ensure_ascii=ascii)`.
pub fn json_dumps(v: &Json, ascii: bool) -> String {
    let mut out = String::new();
    json_into(v, ascii, 0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats() {
        assert_eq!(float_repr(6.5), "6.5");
        assert_eq!(float_repr(1.0), "1.0");
        assert_eq!(float_repr(1e16), "1e+16");
        assert_eq!(float_repr(1234567890123456.0), "1234567890123456.0");
        assert_eq!(float_repr(0.0001), "0.0001");
        assert_eq!(float_repr(0.00001), "1e-05");
        assert_eq!(float_repr(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(float_repr(-0.0), "-0.0");
        assert_eq!(round_n(0.5005, 3), 0.5);
        assert_eq!(round_n(2.675, 2), 2.67);
        assert_eq!(round_n(0.0625, 3), 0.062); // a true tie: to even
        assert_eq!(round_n(0.1875, 3), 0.188);
        assert_eq!(format_fixed(0.125, 2), "0.12");
        assert_eq!(format_fixed(0.375, 2), "0.38");
        assert_eq!(format_fixed(9.995, 2), "9.99");
        assert_eq!(format_fixed(99.999, 2), "100.00");
        assert_eq!(round_int(2.5), Ok(2));
        assert_eq!(round_int(3.5), Ok(4));
        assert_eq!(round_int(-2.5), Ok(-2));
        assert_eq!(round_int(f64::NAN), Err(RoundError::NaN));
    }

    #[test]
    fn numbers_from_text() {
        assert_eq!(float(" 1_000.5 "), Some(1000.5));
        assert_eq!(float("1__0"), None);
        assert_eq!(float("_1"), None);
        assert_eq!(float("1."), Some(1.0));
        assert_eq!(float(".5"), Some(0.5));
        assert_eq!(float("."), None);
        assert_eq!(float("1e"), None);
        assert_eq!(float("-Infinity"), Some(f64::NEG_INFINITY));
        assert!(float("nan").unwrap().is_nan());
        assert_eq!(float("\u{0661}\u{0662}"), Some(12.0)); // Arabic-Indic digits
        assert_eq!(float("01;00;00;00"), None);
        assert_eq!(int(" 7 "), Some(7));
        assert_eq!(int("\u{FF17}"), Some(7)); // fullwidth
        assert_eq!(int("0_7"), Some(7));
        assert_eq!(int("7.0"), None);
        assert_eq!(int(""), None);
        assert_eq!(
            int_error("abc"),
            "invalid literal for int() with base 10: 'abc'"
        );
    }

    #[test]
    fn strings() {
        assert_eq!(repr("it's"), "\"it's\"");
        assert_eq!(
            repr("a\tb\u{feff}\u{3042}\x7f"),
            "'a\\tb\\ufeff\u{3042}\\x7f'"
        );
        assert_eq!(splitlines("a\r\nb\rc\u{2028}d\n"), vec!["a", "b", "c", "d"]);
        assert_eq!(splitlines("\n\nb"), vec!["", "", "b"]);
        assert!(splitlines("").is_empty());
        assert_eq!(split_ws(" a\u{3000}b\u{85}c "), vec!["a", "b", "c"]);
        assert_eq!(strip("\u{a0} x \u{1f}"), "x");
        assert_eq!(decimal('\u{0663}'), Some(3));
        assert!(!is_word('-') && is_word('\u{3042}') && is_word('_'));
    }

    #[test]
    fn decoders() {
        assert_eq!(
            decode_cp932(&[0x93, 0xFA, 0x96, 0x7B]).as_deref(),
            Some("日本")
        );
        assert_eq!(decode_cp932(&[0x93]), None);
        assert_eq!(decode_cp932(&[0xA0]).as_deref(), Some("\u{f8f0}"));
        assert_eq!(
            decode_utf16(&[0xFF, 0xFE, 0x41, 0x00], None).as_deref(),
            Some("A")
        );
        assert_eq!(decode_utf16(&[0x00, 0xD8, 0x41, 0x00], Some(true)), None);
        assert_eq!(
            html_unescape("Fish &amp; chips &ampx &#65;&#x42; &#0; &bogus;"),
            "Fish & chips &x AB \u{FFFD} &bogus;"
        );
    }

    #[test]
    fn paths() {
        assert_eq!(splitext_ext("a/b.SRT"), ".SRT");
        assert_eq!(splitext_ext("a.b/.srt"), "");
        assert_eq!(splitext_ext("..srt"), "");
        assert_eq!(splitext_ext(".a.srt"), ".srt");
        assert_eq!(normpath("/a/./b/../c//d/"), "/a/c/d");
        assert_eq!(normpath("../x"), "../x");
        assert_eq!(normpath("//a"), "//a");
        assert_eq!(dirname("/a/b/c.txt"), "/a/b");
        assert_eq!(dirname("/c.txt"), "/");
    }

    #[test]
    fn json() {
        let v = Json::Obj(vec![
            ("a".into(), Json::List(vec![])),
            ("b".into(), Json::Str("日\n\"".into())),
            ("c".into(), Json::Float(3.0)),
        ]);
        assert_eq!(
            json_dumps(&v, false),
            "{\n  \"a\": [],\n  \"b\": \"日\\n\\\"\",\n  \"c\": 3.0\n}"
        );
        assert_eq!(
            json_dumps(&Json::Str("日😀".into()), true),
            "\"\\u65e5\\ud83d\\ude00\""
        );
    }
}
