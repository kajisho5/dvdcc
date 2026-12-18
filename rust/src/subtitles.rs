//! Subtitle files read as cues: SubRip, WebVTT, ASS / SSA and text scripts
//! (number, start and end timecode, text), with drop-frame and non-drop
//! timecodes. The port of `dvdcc/subtitles.py`: the regular expressions
//! there are written out here as the matchers they amount to, each taking
//! the same text the same way (Python's `\d` and `\s` are Unicode's).

use crate::errors::{Error, Result};
use crate::py;

/// Where a cue asks to be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Top,
    Bottom,
}

/// One subtitle.
#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub lines: Vec<String>,
    /// from the cue itself; `None`: the track's or the default
    pub position: Option<Position>,
    /// "#RRGGBB" fill colour from the cue itself
    pub color: Option<String>,
    /// the subtitle file's style colour (after the track's)
    pub style_color: Option<String>,
    /// an image script's picture (absolute path): no text
    pub image: Option<String>,
    /// WebVTT "vertical:rl" / "vertical:lr": written top to bottom
    pub vertical: bool,
}

impl Cue {
    pub fn new(start: f64, end: f64, lines: Vec<String>) -> Cue {
        Cue {
            start,
            end,
            lines,
            position: None,
            color: None,
            style_color: None,
            image: None,
            vertical: false,
        }
    }
}

type Chars = Vec<char>;

fn chars(s: &str) -> Chars {
    s.chars().collect()
}

fn string(c: &[char]) -> String {
    c.iter().collect()
}

/// Length of the run of decimal digits at `i`.
fn digits(s: &[char], i: usize) -> usize {
    s[i.min(s.len())..]
        .iter()
        .take_while(|c| py::is_decimal(**c))
        .count()
}

/// The value of a run of decimal digits; `None` past u128.
fn digits_value(s: &[char]) -> Option<u128> {
    let mut v: u128 = 0;
    for &c in s {
        v = v.checked_mul(10)?.checked_add(py::decimal(c)? as u128)?;
    }
    Some(v)
}

fn too_large() -> Error {
    // (Python's integers have no limit; times this large are not subtitles)
    Error::Uncaught {
        kind: "OverflowError",
        message: "time too large for dvdcc in Rust".into(),
    }
}

/// `h * 3600 + mi * 60 + s + int(ms.ljust(3, "0")) / 1000`, in Python's order.
fn seconds_of(h: &[char], mi: &[char], s: &[char], ms: &[char]) -> Result<f64> {
    let whole = digits_value(h)
        .and_then(|h| h.checked_mul(3600))
        .and_then(|v| v.checked_add(digits_value(mi)? * 60))
        .and_then(|v| v.checked_add(digits_value(s)?))
        .ok_or_else(too_large)?;
    let mut frac = digits_value(ms).ok_or_else(too_large)?;
    for _ in ms.len()..3 {
        frac *= 10;
    }
    Ok(whole as f64 + frac as f64 / 1000.0)
}

/// `_TIME = (\d+):(\d{1,2}):(\d{1,2})[,.](\d{1,3})` matched at `p`: its end
/// and the four groups.
fn time_at(s: &[char], p: usize) -> Option<(usize, [(usize, usize); 4])> {
    let h = digits(s, p);
    let mut i = p + h;
    if h == 0 || s.get(i) != Some(&':') {
        return None;
    }
    i += 1;
    let mi0 = i;
    let mi = digits(s, i);
    i += mi;
    if !(1..=2).contains(&mi) || s.get(i) != Some(&':') {
        return None;
    }
    i += 1;
    let s0 = i;
    let sl = digits(s, i);
    i += sl;
    if !(1..=2).contains(&sl) || !matches!(s.get(i), Some(',') | Some('.')) {
        return None;
    }
    i += 1;
    let ms = digits(s, i).min(3);
    if ms == 0 {
        return None;
    }
    Some((
        i + ms,
        [(p, p + h), (mi0, mi0 + mi), (s0, s0 + sl), (i, i + ms)],
    ))
}

fn time_seconds(s: &[char], g: &[(usize, usize); 4]) -> Result<f64> {
    seconds_of(
        &s[g[0].0..g[0].1],
        &s[g[1].0..g[1].1],
        &s[g[2].0..g[2].1],
        &s[g[3].0..g[3].1],
    )
}

/// `re.split(r"\n\s*\n", s)`.
fn split_blank_lines(s: &str) -> Vec<String> {
    let c = chars(s);
    let mut out = Vec::new();
    let (mut piece, mut p) = (0, 0);
    while p < c.len() {
        if c[p] == '\n' {
            let mut q = p + 1;
            let mut last = None;
            while q < c.len() && py::is_space(c[q]) {
                if c[q] == '\n' {
                    last = Some(q);
                }
                q += 1;
            }
            if let Some(r) = last {
                out.push(string(&c[piece..p]));
                piece = r + 1;
                p = r + 1;
                continue;
            }
        }
        p += 1;
    }
    out.push(string(&c[piece..]));
    out
}

/// `_VTT_TIME.sub(lambda m: "00:" + m.group(0), s)`, `_VTT_TIME =
/// (?<![\d:])\d{1,2}:\d{2}\.\d{3}`: MM:SS.mmm made H:MM:SS.mmm.
fn vtt_hours(s: &str) -> String {
    let c = chars(s);
    let mut out = String::with_capacity(s.len());
    let mut p = 0;
    while p < c.len() {
        let behind_ok = p == 0 || !(py::is_decimal(c[p - 1]) || c[p - 1] == ':');
        let d = digits(&c, p);
        let i = p + d;
        let hit = behind_ok
            && (1..=2).contains(&d)
            && c.get(i) == Some(&':')
            && c.len() >= i + 7
            && py::is_decimal(c[i + 1])
            && py::is_decimal(c[i + 2])
            && c[i + 3] == '.'
            && c[i + 4..i + 7].iter().all(|x| py::is_decimal(*x));
        if hit {
            out.push_str("00:");
            out.extend(&c[p..i + 7]);
            p = i + 7;
        } else {
            out.push(c[p]);
            p += 1;
        }
    }
    out
}

fn newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// (position, colour) from override tags in a cue's text: ASS-style {\an8}
/// (also common in SRT) and {\c&HBBGGRR&}, or SRT <font color="#RRGGBB">.
fn style_of(text: &str) -> (Option<Position>, Option<String>) {
    let c = chars(text);
    let (mut pos, mut color) = (None, None);
    // re.findall(r"\{([^}]*)\}", text)
    let mut p = 0;
    while p < c.len() {
        if c[p] == '{' {
            if let Some(k) = c[p + 1..].iter().position(|&x| x == '}') {
                let block = &c[p + 1..p + 1 + k];
                if let Some(n) = an_digit(block) {
                    let has_an = string(block).contains("an");
                    let top = if has_an { (7..=9).contains(&n) } else { n >= 5 };
                    pos = Some(if top { Position::Top } else { Position::Bottom });
                }
                if let Some(hex) = ass_color(block) {
                    let h = py::tail(&hex, py::clen(&hex).saturating_sub(6));
                    let bgr = format!("{h:0>6}");
                    color = Some(
                        format!("#{}{}{}", &bgr[4..6], &bgr[2..4], &bgr[0..2]).to_ascii_uppercase(),
                    );
                }
                p = p + 2 + k;
                continue;
            }
        }
        p += 1;
    }
    if let Some(hex) = font_color(&c) {
        color = Some(format!("#{}", hex.to_ascii_uppercase()));
    }
    (pos, color)
}

/// `_AN = \\an?(\d)` searched: the digit's value.
fn an_digit(b: &[char]) -> Option<u32> {
    for p in 0..b.len() {
        if b[p] != '\\' || b.get(p + 1) != Some(&'a') {
            continue;
        }
        if b.get(p + 2) == Some(&'n') {
            if let Some(d) = b.get(p + 3).and_then(|c| py::decimal(*c)) {
                return Some(d);
            }
        }
        if let Some(d) = b.get(p + 2).and_then(|c| py::decimal(*c)) {
            return Some(d);
        }
    }
    None
}

/// `_ASS_COLOR = \\1?c&H([0-9A-Fa-f]{2,8})&?` searched: the hex digits.
fn ass_color(b: &[char]) -> Option<String> {
    for p in 0..b.len() {
        if b[p] != '\\' {
            continue;
        }
        let mut i = p + 1;
        if b.get(i) == Some(&'1') {
            i += 1;
        }
        if b.get(i) != Some(&'c') || b.get(i + 1) != Some(&'&') || b.get(i + 2) != Some(&'H') {
            continue;
        }
        i += 3;
        let n = b[i..]
            .iter()
            .take_while(|c| c.is_ascii_hexdigit())
            .count()
            .min(8);
        if n >= 2 {
            return Some(string(&b[i..i + n]));
        }
    }
    None
}

fn ci_at(c: &[char], i: usize, word: &str) -> bool {
    let w: Vec<char> = word.chars().collect();
    i + w.len() <= c.len()
        && c[i..i + w.len()]
            .iter()
            .zip(&w)
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
}

/// `_FONT_COLOR = <font[^>]*color\s*=\s*"?#?([0-9A-Fa-f]{6})"?` (ignoring
/// case) searched: the six hex digits.
fn font_color(c: &[char]) -> Option<String> {
    for p in 0..c.len() {
        if !ci_at(c, p, "<font") {
            continue;
        }
        let gt = c[p + 5..]
            .iter()
            .position(|&x| x == '>')
            .map(|k| p + 5 + k)
            .unwrap_or(c.len());
        // [^>]* is greedy: the last "color" that fits comes first
        for j in (p + 5..gt).rev() {
            if !ci_at(c, j, "color") {
                continue;
            }
            let mut k = j + 5;
            while k < c.len() && py::is_space(c[k]) {
                k += 1;
            }
            if c.get(k) != Some(&'=') {
                continue;
            }
            k += 1;
            while k < c.len() && py::is_space(c[k]) {
                k += 1;
            }
            if c.get(k) == Some(&'"') {
                k += 1;
            }
            if c.get(k) == Some(&'#') {
                k += 1;
            }
            if k + 6 <= c.len() && c[k..k + 6].iter().all(|x| x.is_ascii_hexdigit()) {
                return Some(string(&c[k..k + 6]));
            }
        }
    }
    None
}

/// `_TAG.sub("", s)`, `_TAG = </?[a-zA-Z][^>]*>|\{\\[^}]*\}`.
fn remove_tags(s: &str) -> String {
    let c = chars(s);
    let mut out = String::with_capacity(s.len());
    let mut p = 0;
    while p < c.len() {
        if c[p] == '<' {
            let mut k = p + 1;
            if c.get(k) == Some(&'/') {
                k += 1;
            }
            if c.get(k).is_some_and(|x| x.is_ascii_alphabetic()) {
                if let Some(g) = c[k + 1..].iter().position(|&x| x == '>') {
                    p = k + 1 + g + 1;
                    continue;
                }
            }
        } else if c[p] == '{' && c.get(p + 1) == Some(&'\\') {
            if let Some(g) = c[p + 2..].iter().position(|&x| x == '}') {
                p = p + 2 + g + 1;
                continue;
            }
        }
        out.push(c[p]);
        p += 1;
    }
    out
}

/// `_RUBY_TEXT.sub("", s)`, `_RUBY_TEXT = <(rt|rp)\b[^>]*>.*?</\1>` (dot
/// matching newlines): a ruby reading is not part of the line's text.
fn remove_ruby(s: &str) -> String {
    let c = chars(s);
    let mut out = String::with_capacity(s.len());
    let mut p = 0;
    'scan: while p < c.len() {
        if c[p] == '<'
            && c.get(p + 1) == Some(&'r')
            && matches!(c.get(p + 2), Some('t') | Some('p'))
        {
            let boundary = c.get(p + 3).is_none_or(|x| !py::is_word(*x));
            if boundary {
                if let Some(g) = c[p + 3..].iter().position(|&x| x == '>') {
                    let close: Vec<char> = vec!['<', '/', 'r', c[p + 2], '>'];
                    let from = p + 3 + g + 1;
                    if let Some(k) = c[from..].windows(5).position(|w| w == close.as_slice()) {
                        p = from + k + 5;
                        continue 'scan;
                    }
                }
            }
        }
        out.push(c[p]);
        p += 1;
    }
    out
}

/// `re.search(r"\bline:(-?\d+(?:\.\d+)?)(%?)", s)`: (the number, a percent).
fn vtt_line_setting(c: &[char]) -> Option<(String, bool)> {
    for p in 0..c.len() {
        if p > 0 && py::is_word(c[p - 1]) {
            continue;
        }
        if !c[p..].starts_with(&['l', 'i', 'n', 'e', ':']) {
            continue;
        }
        let g0 = p + 5;
        let mut i = g0;
        if c.get(i) == Some(&'-') {
            i += 1;
        }
        let d = digits(c, i);
        if d == 0 {
            continue;
        }
        i += d;
        if c.get(i) == Some(&'.') {
            let f = digits(c, i + 1);
            if f > 0 {
                i += 1 + f;
            }
        }
        return Some((string(&c[g0..i]), c.get(i) == Some(&'%')));
    }
    None
}

/// `re.search(r"\bvertical:(rl|lr)\b", s)`.
fn vtt_vertical(c: &[char]) -> bool {
    let word: Vec<char> = "vertical:".chars().collect();
    (0..c.len()).any(|p| {
        (p == 0 || !py::is_word(c[p - 1]))
            && c[p..].starts_with(&word)
            && (c[p + 9..].starts_with(&['r', 'l']) || c[p + 9..].starts_with(&['l', 'r']))
            && c.get(p + 11).is_none_or(|x| !py::is_word(*x))
    })
}

/// Parse SubRip (or, with `vtt`, WebVTT) text into a sorted list of
/// non-overlapping cues.
pub fn parse_srt(text: &str, vtt: bool) -> Result<Vec<Cue>> {
    let mut text = newlines(text.trim_start_matches('\u{feff}'));
    if vtt {
        text = vtt_hours(&text);
    }
    let mut cues = Vec::new();
    for block in split_blank_lines(py::strip(&text)) {
        let lines: Vec<&str> = block.split('\n').collect();
        let Some(idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let timing = chars(lines[idx]);
        let mut times = Vec::new();
        let mut p = 0;
        while p < timing.len() && times.len() < 2 {
            match time_at(&timing, p) {
                Some((end, g)) => {
                    times.push(g);
                    p = end;
                }
                None => p += 1,
            }
        }
        if times.len() < 2 {
            return Err(Error::value(format!(
                "bad SRT timing line: {}",
                py::repr(lines[idx])
            )));
        }
        let start = time_seconds(&timing, &times[0])?;
        let end = time_seconds(&timing, &times[1])?;
        let raw_body = &lines[idx + 1..];
        let (mut pos, color) = style_of(&raw_body.join("\n"));
        if pos.is_none() && vtt {
            if let Some((num, percent)) = vtt_line_setting(&timing) {
                let v = py::float(&num).unwrap_or(f64::NAN);
                let top = if percent {
                    (0.0..50.0).contains(&v)
                } else {
                    (0.0..6.0).contains(&v)
                };
                pos = Some(if top { Position::Top } else { Position::Bottom });
            }
        }
        // (ruby readings are removed from the whole body first: an <rt> may
        // span lines)
        let mut body: Vec<String> = remove_ruby(&raw_body.join("\n"))
            .split('\n')
            .map(|l| py::strip(&remove_tags(l)).to_string())
            .collect();
        if vtt {
            body = body.iter().map(|l| py::html_unescape(l)).collect();
        }
        body.retain(|l| !l.is_empty());
        if !body.is_empty() && end > start {
            let mut c = Cue::new(start, end, body);
            c.position = pos;
            c.color = color;
            c.vertical = vtt && vtt_vertical(&timing);
            cues.push(c);
        }
    }
    Ok(tidy(cues))
}

fn tidy(mut cues: Vec<Cue>) -> Vec<Cue> {
    cues.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    // a subpicture stream shows one image at a time: clip overlaps
    for i in 1..cues.len() {
        if cues[i - 1].end > cues[i].start {
            cues[i - 1].end = cues[i].start;
        }
    }
    cues.retain(|c| c.end - c.start >= 0.04);
    cues
}

pub fn parse_vtt(text: &str) -> Result<Vec<Cue>> {
    if !text.trim_start_matches('\u{feff}').starts_with("WEBVTT") {
        return Err(Error::value("not a WebVTT file (no WEBVTT header)"));
    }
    let keep: Vec<String> = split_blank_lines(&newlines(text))
        .into_iter()
        .filter(|b| b.contains("-->"))
        .collect();
    parse_srt(&keep.join("\n\n"), true)
}

/// `dict(zip(keys, [x.strip() for x in val.split(",", len(keys) - 1)]))`:
/// later keys win, as in a dict.
fn fields<'a>(keys: &'a [String], val: &'a str) -> Vec<(&'a str, &'a str)> {
    let vals: Vec<&str> = val.splitn(keys.len(), ',').map(py::strip).collect();
    keys.iter().map(String::as_str).zip(vals).collect()
}

fn get<'a>(f: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    f.iter().rev().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn format_keys(val: &str) -> Vec<String> {
    val.split(',')
        .map(|x| py::strip(x).to_lowercase())
        .collect()
}

/// `_TIME.match(t.replace(".", ",") + "0")` turned into seconds.
fn ass_time(t: &str) -> Option<Result<f64>> {
    let c = chars(&(t.replace('.', ",") + "0"));
    time_at(&c, 0).map(|(_, g)| time_seconds(&c, &g))
}

/// an ASS style: its position and its alignment text
type Style = (Option<Position>, Option<String>);

/// Dialogue lines of an ASS / SSA script (styles: alignment and colour).
pub fn parse_ass(text: &str) -> Result<Vec<Cue>> {
    let text = newlines(text.trim_start_matches('\u{feff}'));
    let mut styles: Vec<(String, Style)> = Vec::new();
    let (mut fmt, mut sfmt): (Option<Vec<String>>, Option<Vec<String>>) = (None, None);
    let mut cues = Vec::new();
    let mut section = String::new();
    for line in text.split('\n') {
        let line = py::strip(line);
        if line.starts_with('[') {
            section = line.to_lowercase();
            continue;
        }
        let (key, val) = line.split_once(':').unwrap_or((line, ""));
        let in_styles = section.contains("styles");
        let in_events = section.contains("events");
        if in_styles && key == "Format" {
            sfmt = Some(format_keys(val));
        } else if in_styles && key == "Style" && sfmt.is_some() {
            let keys = sfmt.as_ref().unwrap();
            let f = fields(keys, val);
            let a = get(&f, "alignment").unwrap_or("2");
            let align = if a.is_empty() {
                2
            } else {
                py::int(a).ok_or_else(|| Error::value(py::int_error(a)))?
            };
            let colour = get(&f, "primarycolour").unwrap_or("");
            let scol = if colour.starts_with("&H") {
                style_of(&format!("{{\\c{colour}&}}")).1
            } else {
                None
            };
            let spos = if (7..=9).contains(&align) {
                Some(Position::Top)
            } else {
                None
            };
            styles.push((get(&f, "name").unwrap_or("").to_string(), (spos, scol)));
        } else if in_events && key == "Format" {
            fmt = Some(format_keys(val));
        } else if in_events && key == "Dialogue" && fmt.is_some() {
            let keys = fmt.as_ref().unwrap();
            let f = fields(keys, val);
            let bad = || {
                Error::value(format!(
                    "bad ASS dialogue line: {}",
                    py::repr(py::head(line, 60))
                ))
            };
            let start = match get(&f, "start").and_then(ass_time) {
                Some(t) => t?,
                None => return Err(bad()),
            };
            let end = match get(&f, "end").and_then(ass_time) {
                Some(t) => t?,
                None => return Err(bad()),
            };
            let raw = get(&f, "text").unwrap_or("");
            let style = get(&f, "style").unwrap_or("");
            let (spos, scol) = styles
                .iter()
                .rev()
                .find(|(n, _)| n == style)
                .map(|(_, s)| s.clone())
                .unwrap_or((None, None));
            let (pos, color) = style_of(raw);
            let body = remove_braces(raw).replace("\\h", " ");
            let body: Vec<String> = split_ass_breaks(&body)
                .into_iter()
                .map(|l| py::strip(&l).to_string())
                .filter(|l| !l.is_empty())
                .collect();
            if !body.is_empty() && end > start {
                let mut c = Cue::new(start, end, body);
                c.position = pos.or(spos);
                c.color = color;
                c.style_color = scol;
                cues.push(c);
            }
        }
    }
    if fmt.is_none() {
        return Err(Error::value(
            "no [Events] Format line: not an ASS / SSA script",
        ));
    }
    Ok(tidy(cues))
}

/// `re.sub(r"\{[^}]*\}", "", s)`.
fn remove_braces(s: &str) -> String {
    let c = chars(s);
    let mut out = String::with_capacity(s.len());
    let mut p = 0;
    while p < c.len() {
        if c[p] == '{' {
            if let Some(k) = c[p + 1..].iter().position(|&x| x == '}') {
                p = p + 1 + k + 1;
                continue;
            }
        }
        out.push(c[p]);
        p += 1;
    }
    out
}

/// `re.split(r"\\[Nn]", s)`.
fn split_ass_breaks(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' && matches!(it.peek(), Some('N') | Some('n')) {
            it.next();
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

// -- text scripts ---------------------------------------------------------------
// The plain subtitle script of disc authoring tools: a number, the start and
// end timecode, the text; lines after it (up to the next numbered line) are
// more lines of the same subtitle. Spaces or tabs between the fields.
//   1 00;00;02;02 00;00;03;15 The cat never came back.
//   She just walked away.
// Timecode: hh;mm;ss;ff is NTSC drop frame; hh:mm:ss:ff counts frames of 30
// (NTSC, non drop frame) or 25 (PAL); leading zeros may be left out. A time
// hh:mm:ss,mmm (or .mmm) is read too.

/// `_TC = ^(\d{1,2})([:;])(\d{1,2})([:;])(\d{1,2})([:;.,])(\d{1,3})$`: the
/// numbers' digits and the three separators.
struct Timecode {
    h: Chars,
    m: Chars,
    s: Chars,
    f: Chars,
    seps: [char; 3],
}

fn match_tc(s: &str) -> Option<Timecode> {
    let c = chars(s);
    let mut i = 0;
    let mut nums: Vec<Chars> = Vec::new();
    let mut seps = ['\0'; 3];
    for (k, slot) in seps.iter_mut().enumerate() {
        let d = digits(&c, i);
        if !(1..=2).contains(&d) {
            return None;
        }
        nums.push(c[i..i + d].to_vec());
        i += d;
        let sep = *c.get(i)?;
        let ok = if k < 2 {
            matches!(sep, ':' | ';')
        } else {
            matches!(sep, ':' | ';' | '.' | ',')
        };
        if !ok {
            return None;
        }
        *slot = sep;
        i += 1;
    }
    let d = digits(&c, i);
    // ($ also matches before a newline that ends the string)
    let rest = &c[i + d..];
    if !(1..=3).contains(&d) || !(rest.is_empty() || rest == ['\n']) {
        return None;
    }
    let f = c[i..i + d].to_vec();
    let mut it = nums.into_iter();
    Some(Timecode {
        h: it.next()?,
        m: it.next()?,
        s: it.next()?,
        f,
        seps,
    })
}

/// Seconds from a timecode of the disc's `standard` ("NTSC" or another,
/// which counts frames of 25).
pub fn timecode_seconds(tc: &str, standard: &str) -> Result<f64> {
    let m = match_tc(py::strip(tc)).ok_or_else(|| {
        Error::value(format!(
            "{} is not a timecode (hh;mm;ss;ff or hh:mm:ss:ff)",
            py::repr(tc)
        ))
    })?;
    let num = |d: &Chars| digits_value(d).unwrap() as i64;
    let (h, mi, s) = (num(&m.h), num(&m.m), num(&m.s));
    if mi > 59 || s > 59 {
        return Err(Error::value(format!(
            "{}: minutes and seconds go to 59",
            py::repr(tc)
        )));
    }
    let last = m.seps[2];
    if last == '.' || last == ',' {
        return seconds_of(&m.h, &m.m, &m.s, &m.f);
    }
    let f = num(&m.f);
    let drop = m.seps.contains(&';');
    let base = if drop || standard == "NTSC" { 30 } else { 25 };
    if f >= base {
        return Err(Error::value(format!(
            "{}: frame {f} of {base}",
            py::repr(tc)
        )));
    }
    let mut frames = (h * 3600 + mi * 60 + s) * base + f;
    if drop {
        // two frame numbers are left out every minute, except every tenth
        let minutes = h * 60 + mi;
        frames -= 2 * (minutes - minutes.div_euclid(10));
    }
    Ok(if base == 30 {
        (frames * 1001) as f64 / 30000.0
    } else {
        frames as f64 / 25.0
    })
}

fn round_frames(x: f64) -> Result<i64> {
    py::round_int(x).map_err(|e| match e {
        py::RoundError::NaN => Error::value("cannot convert float NaN to integer"),
        py::RoundError::Infinite => Error::Uncaught {
            kind: "OverflowError",
            message: "cannot convert float infinity to integer".into(),
        },
        py::RoundError::TooLarge => too_large(),
    })
}

/// The timecode of a moment: drop frame on NTSC (;), frames of 25 on PAL (:).
pub fn seconds_timecode(t: f64, standard: &str) -> Result<String> {
    if standard != "NTSC" {
        let frames = round_frames(t * 25.0)?;
        let (f, s) = (frames.rem_euclid(25), frames.div_euclid(25));
        return Ok(format!(
            "{:02}:{:02}:{:02}:{:02}",
            s.div_euclid(3600),
            s.div_euclid(60).rem_euclid(60),
            s.rem_euclid(60),
            f
        ));
    }
    let mut frames = round_frames(t * 30000.0 / 1001.0)?;
    // (drop frame: 17982 frames per ten minutes, 1798 in each but the first minute)
    let (tens, rest) = (frames.div_euclid(17982), frames.rem_euclid(17982));
    frames += 18 * tens
        + if rest > 1 {
            2 * (rest - 2).div_euclid(1798)
        } else {
            0
        };
    let (f, s) = (frames.rem_euclid(30), frames.div_euclid(30));
    Ok(format!(
        "{:02};{:02};{:02};{:02}",
        s.div_euclid(3600),
        s.div_euclid(60).rem_euclid(60),
        s.rem_euclid(60),
        f
    ))
}

/// `_SCRIPT_LINE = ^\s*(\d+)[ \t]+(\S+)[ \t]+(\S+)(?:[ \t]+(.*))?$` on a
/// stripped line: number, start, end and the text (if any).
fn script_line(line: &str) -> Option<(String, String, String, Option<String>)> {
    let c = chars(line);
    let mut i = c.iter().take_while(|x| py::is_space(**x)).count();
    let tab = |x: &char| *x == ' ' || *x == '\t';
    let n0 = i;
    let d = digits(&c, i);
    i += d;
    if d == 0 {
        return None;
    }
    let num = string(&c[n0..i]);
    let field = |i: &mut usize| -> Option<String> {
        let sp = c[*i..].iter().take_while(|x| tab(x)).count();
        if sp == 0 {
            return None;
        }
        *i += sp;
        let w = c[*i..].iter().take_while(|x| !py::is_space(**x)).count();
        if w == 0 {
            return None;
        }
        *i += w;
        Some(string(&c[*i - w..*i]))
    };
    let start = field(&mut i)?;
    let end = field(&mut i)?;
    let rest = &c[i..];
    if rest.is_empty() || rest == ['\n'] {
        return Some((num, start, end, None));
    }
    let sp = rest.iter().take_while(|x| tab(x)).count();
    if sp == 0 {
        return None;
    }
    // (.*) and $: the rest of the line, short of a newline
    let text = &rest[sp..];
    let text = match text.iter().position(|&x| x == '\n') {
        Some(k) if k + 1 == text.len() => &text[..k],
        Some(_) => return None,
        None => text,
    };
    Some((num, start, end, Some(string(text))))
}

/// `IMAGE_FILE = \.(png|bmp|tiff?|jpe?g|webp)$` (ignoring case) searched.
fn image_file(s: &str) -> bool {
    // ignoring case, Python's re lets i stand for I, the dotted capital I
    // and the dotless small i too
    let low: String = s
        .chars()
        .map(|c| match c {
            '\u{130}' | '\u{131}' => 'i',
            c => c.to_ascii_lowercase(),
        })
        .collect();
    let low = low.strip_suffix('\n').unwrap_or(&low);
    [".png", ".bmp", ".tif", ".tiff", ".jpg", ".jpeg", ".webp"]
        .iter()
        .any(|e| low.ends_with(e))
}

/// Cues of a text script. With `base` (the script's folder), a subtitle
/// whose text is just a picture file's name (relative to it) is that
/// picture: an image script.
pub fn parse_text_script(text: &str, standard: &str, base: Option<&str>) -> Result<Vec<Cue>> {
    let mut cues: Vec<Cue> = Vec::new();
    for (n, raw) in py::splitlines(text).into_iter().enumerate() {
        let n = n + 1;
        let line = py::strip(raw);
        let m = script_line(line).filter(|m| match_tc(&m.1).is_some() && match_tc(&m.2).is_some());
        if let Some((num, a, b, rest)) = m {
            let tc = |t: &str| {
                timecode_seconds(t, standard).map_err(|e| Error::value(format!("line {n}: {e}")))
            };
            let (start, end) = (tc(&a)?, tc(&b)?);
            if end <= start {
                return Err(Error::value(format!(
                    "line {n}: subtitle {num} ends before it starts"
                )));
            }
            let first: Vec<String> = rest
                .map(|r| py::strip(&r).to_string())
                .filter(|r| !r.is_empty())
                .into_iter()
                .collect();
            cues.push(Cue::new(start, end, first));
        } else if !line.is_empty() && !cues.is_empty() {
            cues.last_mut().unwrap().lines.push(line.to_string());
        } else if !line.is_empty() {
            return Err(Error::value(format!(
                "line {n}: expected \"number start end text\", got {}",
                py::repr(py::head(line, 40))
            )));
        }
    }
    if cues.is_empty() {
        return Err(Error::value(
            "no subtitles (lines of number, start and end timecode, text)",
        ));
    }
    if let Some(base) = base {
        for (n, c) in cues.iter_mut().enumerate() {
            if c.lines.len() == 1 && image_file(&c.lines[0]) {
                let path = py::normpath(&py::join(base, &c.lines[0]));
                if !std::path::Path::new(&path).is_file() {
                    return Err(Error::value(format!(
                        "subtitle {}: picture {} not found next to the script",
                        n + 1,
                        py::repr(&c.lines[0])
                    )));
                }
                c.image = Some(path);
                c.lines.clear();
            }
        }
    }
    cues.retain(|c| !c.lines.is_empty() || c.image.is_some());
    Ok(tidy(cues))
}

/// Cues -> a text script (no positions or colours: a script has none).
pub fn to_text_script(cues: &[Cue], standard: &str) -> Result<String> {
    let mut out: Vec<String> = Vec::new();
    for (n, c) in cues.iter().enumerate() {
        // (a picture: its file name, as an image script has it)
        let lines: Vec<String> = match &c.image {
            Some(img) => vec![py::basename(img).to_string()],
            None if c.lines.is_empty() => vec![String::new()],
            None => c.lines.clone(),
        };
        out.push(format!(
            "{}\t{}\t{}\t{}",
            n + 1,
            seconds_timecode(c.start, standard)?,
            seconds_timecode(c.end, standard)?,
            lines[0]
        ));
        out.extend(lines[1..].iter().cloned());
    }
    Ok(out.join("\n") + "\n")
}

/// Cues `offset` seconds earlier (a script timed against a source's own
/// timecode, e.g. one starting at 01;00;00;00); what ends before 0 goes.
pub fn shifted(cues: Vec<Cue>, offset: f64) -> Vec<Cue> {
    if offset == 0.0 {
        return cues;
    }
    cues.into_iter()
        .filter(|c| c.end - offset > 0.0)
        .map(|mut c| {
            let s = c.start - offset;
            c.start = if s > 0.0 { s } else { 0.0 };
            c.end -= offset;
            c
        })
        .collect()
}

/// The encodings to try on a subtitle file: UTF-16 when it has a byte
/// order mark or its every other byte is 0 (subtitle scripts are often
/// saved as UTF-16), else UTF-8, Shift_JIS, Latin-1.
fn decodings(raw: &[u8]) -> Vec<Option<String>> {
    if raw.starts_with(b"\xFF\xFE") || raw.starts_with(b"\xFE\xFF") {
        return vec![py::decode_utf16(raw, None)];
    }
    if raw.len() >= 4 {
        let half = (raw.len() / 2) as f64;
        let odd_zero = raw.iter().skip(1).step_by(2).filter(|b| **b == 0).count() as f64;
        let even_zero = raw.iter().step_by(2).filter(|b| **b == 0).count() as f64;
        if odd_zero > half * 0.4 && even_zero == 0.0 {
            return vec![py::decode_utf16(raw, Some(true))];
        }
        if even_zero > half * 0.4 && odd_zero == 0.0 {
            return vec![py::decode_utf16(raw, Some(false))];
        }
    }
    // (each tried only when the one before it fails)
    let mut v = vec![py::decode_utf8_sig(raw)];
    if v[0].is_none() {
        v.push(py::decode_cp932(raw));
        if v[1].is_none() {
            v.push(Some(py::decode_latin1(raw)));
        }
    }
    v
}

/// Read a file as Python's `open(path, "rb").read()` does: a folder is an
/// error ("Is a directory") there.
pub(crate) fn read_file(path: &str) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| Error::os(path, &e))?;
    if f.metadata().map(|m| m.is_dir()).unwrap_or(false) {
        return Err(Error::os(path, &std::io::Error::from_raw_os_error(21)));
    }
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| Error::os(path, &e))?;
    Ok(buf)
}

/// Cues of a subtitle file (timecodes of a text script are the disc
/// `standard`'s).
pub fn load_subtitles(path: &str, standard: &str) -> Result<Vec<Cue>> {
    let ext = py::splitext_ext(path).to_lowercase();
    let raw = read_file(path)?;
    let base = if ext == ".txt" {
        Some(py::dirname(&py::abspath(path)))
    } else {
        None
    };
    // the first encoding that decodes is parsed; a parse error is final
    let Some(text) = decodings(&raw).into_iter().flatten().next() else {
        return Err(Error::Caption(format!(
            "{path}: cannot decode subtitle file"
        )));
    };
    let parsed = match ext.as_str() {
        ".vtt" => parse_vtt(&text),
        ".ass" | ".ssa" => parse_ass(&text),
        ".txt" => parse_text_script(&text, standard, base.as_deref()),
        _ => parse_srt(&text, false),
    };
    parsed.map_err(|e| match e {
        Error::Value(m) => Error::Caption(format!("{path}: {m}")),
        e => e,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str =
        "\u{feff}1\r\n00:00:01,000 --> 00:00:04,000\r\n<i>Hello</i> there\r\nsecond line\r\n\r\n\
                       2\r\n00:00:03.500 --> 00:00:06,25\r\n{\\an8}Overlapping cue\r\n\r\n\
                       3\r\n00:00:07,000 --> 00:00:07,000\r\nzero length is dropped\r\n\r\n\
                       4\r\n00:01:02,5 --> 00:01:03,000\r\n\r\n";

    #[test]
    fn srt() {
        let cues = parse_srt(SRT, false).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].lines, vec!["Hello there", "second line"]);
        assert_eq!((cues[0].start, cues[0].end), (1.0, 3.5));
        assert_eq!(cues[1].lines, vec!["Overlapping cue"]);
        assert_eq!(cues[1].position, Some(Position::Top));
        assert!((cues[1].end - 6.25).abs() < 1e-9);
        assert!(parse_srt("1\n00:00:01 --> soon\ntext\n", false).is_err());
        let c = parse_srt(
            "1\n00:00:01,000 --> 00:00:02,000\n<font color=\"#ffff00\">Y</font>\n",
            false,
        )
        .unwrap();
        assert_eq!(
            (c[0].color.as_deref(), c[0].lines.clone()),
            (Some("#FFFF00"), vec!["Y".to_string()])
        );
    }

    #[test]
    fn vtt() {
        let cues = parse_vtt(
            "WEBVTT - demo\n\nNOTE a comment\n\nSTYLE\n::cue { color: red }\n\n\
             intro\n00:01.000 --> 00:02.500 line:0 align:center\n<b>Top</b>\n\n\
             01:00:03.000 --> 01:00:04.000\nAn hour in\n",
        )
        .unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(
            (cues[0].start, cues[0].end, cues[0].position),
            (1.0, 2.5, Some(Position::Top))
        );
        assert_eq!((cues[1].start, cues[1].position), (3603.0, None));
        assert!(parse_vtt("1\n00:00:01,000 --> 00:00:02,000\nnot vtt\n").is_err());
        let cues = parse_vtt(
            "WEBVTT\n\nc1\n00:00:01.000 --> 00:00:02.000 vertical:rl\n<ruby>漢字<rt>かんじ</rt></ruby>\n\n\
             c2\n00:00:03.000 --> 00:00:04.000\n<ruby>Tokyo<rp>(</rp><rt>TOH-kyoh</rt><rp>)</rp></ruby>\n",
        )
        .unwrap();
        assert_eq!(cues[0].lines, vec!["漢字"]);
        assert_eq!(cues[1].lines, vec!["Tokyo"]);
        assert!(cues[0].vertical && !cues[1].vertical);
    }

    #[test]
    fn ass() {
        let ass = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
                   Format: Name, Fontname, Fontsize, PrimaryColour, Bold, Alignment\n\
                   Style: Default,Arial,20,&H00FFFFFF,0,2\nStyle: Sign,Arial,20,&H0000FFFF,0,8\n\n\
                   [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                   Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line, with comma\\Nsecond\n\
                   Dialogue: 0,0:00:03.00,0:00:04.50,Sign,,0,0,0,,{\\c&H0000FF&}Red sign\n\
                   Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,ignored\n";
        let cues = parse_ass(ass).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].lines, vec!["Line, with comma", "second"]);
        assert_eq!(
            (cues[1].position, cues[1].color.as_deref()),
            (Some(Position::Top), Some("#FF0000"))
        );
        assert_eq!(
            (cues[0].color.as_deref(), cues[0].style_color.as_deref()),
            (None, Some("#FFFFFF"))
        );
    }

    #[test]
    fn timecodes() {
        let f = 1001.0 / 30000.0;
        let close = |a: f64, b: f64| (a - b).abs() < 1e-7;
        assert!(close(
            timecode_seconds("00;00;02;02", "NTSC").unwrap(),
            62.0 * f
        ));
        assert!(close(
            timecode_seconds("0;0;12;3", "NTSC").unwrap(),
            363.0 * f
        ));
        assert!(close(
            timecode_seconds("00;01;00;02", "NTSC").unwrap(),
            1800.0 * f
        ));
        assert!(close(
            timecode_seconds("00;10;00;00", "NTSC").unwrap(),
            17982.0 * f
        ));
        assert!(close(timecode_seconds("00:01:00:00", "PAL").unwrap(), 60.0));
        assert!(close(timecode_seconds("00:00:01:24", "PAL").unwrap(), 1.96));
        assert!(close(
            timecode_seconds("01:02:03,250", "NTSC").unwrap(),
            3723.25
        ));
        for (bad, std) in [
            ("00;00;01;30", "NTSC"),
            ("00:00:01:25", "PAL"),
            ("00;61;00;00", "NTSC"),
            ("12:00", "NTSC"),
        ] {
            assert!(timecode_seconds(bad, std).is_err(), "{bad}");
        }
        for frame in [
            0u32, 1, 29, 30, 1799, 1800, 1801, 17981, 17982, 107892, 107893,
        ] {
            let t = frame as f64 * f;
            let code = seconds_timecode(t, "NTSC").unwrap();
            assert!(close(timecode_seconds(&code, "NTSC").unwrap(), t), "{code}");
        }
        assert_eq!(seconds_timecode(1800.0 * f, "NTSC").unwrap(), "00;01;00;02");
        assert_eq!(
            seconds_timecode(107892.0 * f, "NTSC").unwrap(),
            "01;00;00;00"
        );
        assert_eq!(seconds_timecode(61.96, "PAL").unwrap(), "00:01:01:24");
    }

    #[test]
    fn text_scripts() {
        let ex = "1 00;00;02;02 00;00;03;15 The cat never came back.\nShe just walked away.\n\
                  2 00;00;05;18 00;00;09;20 I hope she's all right.\n\
                  She always looked out the window with a special kind of longing.\n";
        let cues = parse_text_script(ex, "NTSC", None).unwrap();
        assert_eq!(
            cues[0].lines,
            vec!["The cat never came back.", "She just walked away."]
        );
        let cues2 = parse_text_script("1\t0:0:1:0\t0:0:2:0\n\nOnly below\n", "PAL", None).unwrap();
        assert_eq!(
            (cues2[0].start, cues2[0].end, cues2[0].lines.clone()),
            (1.0, 2.0, vec!["Only below".to_string()])
        );
        for (text, why) in [
            (
                "1 00;00;03;00 00;00;02;00 Backwards\n",
                "ends before it starts",
            ),
            ("Just some notes\n", "expected"),
            ("\n\n", "no subtitles"),
        ] {
            let e = parse_text_script(text, "NTSC", None)
                .unwrap_err()
                .to_string();
            assert!(e.contains(why), "{e}");
        }
        let again =
            parse_text_script(&to_text_script(&cues, "NTSC").unwrap(), "NTSC", None).unwrap();
        for (a, b) in again.iter().zip(&cues) {
            assert_eq!(
                (py::round_n(a.start, 3), &a.lines),
                (py::round_n(b.start, 3), &b.lines)
            );
        }
        let pal =
            to_text_script(&[Cue::new(1.0, 2.5, vec!["A".into(), "B".into()])], "PAL").unwrap();
        assert_eq!(pal, "1\t00:00:01:00\t00:00:02:12\tA\nB\n");
    }

    #[test]
    fn offset() {
        let cues = vec![
            Cue::new(3600.5, 3602.0, vec!["a".into()]),
            Cue::new(3599.0, 3600.2, vec!["b".into()]),
            Cue::new(3590.0, 3595.0, vec!["gone".into()]),
        ];
        let out = shifted(cues.clone(), 3600.0);
        assert_eq!(out.len(), 2);
        assert_eq!(
            (py::round_n(out[0].start, 3), py::round_n(out[0].end, 3)),
            (0.5, 2.0)
        );
        assert_eq!((out[1].start, py::round_n(out[1].end, 3)), (0.0, 0.2));
        assert_eq!(shifted(cues.clone(), 0.0), cues);
    }
}
