//! Closed captions (line 21, CEA-608) on a DVD. The port of
//! `dvdcc/captions.py`.
//!
//! A DVD carries line-21 captions in its MPEG-2 video: user data after every
//! GOP header, "CC", then one caption word pair per frame of the GOP (in
//! display order) for each field. A caption decoder in the player or TV turns
//! them back into text. They come from
//!
//! * a Scenarist (.scc) file: CEA-608 byte pairs with the timecode they start
//!   at, as caption tools write them, used as they are; or
//! * subtitles (SubRip, WebVTT, ...): each one sent as a "pop-on" caption: the
//!   text is loaded into the hidden memory before its time, shown at its start
//!   (end of caption) and erased at its end.
//!
//! A pop-on caption is at most 4 rows of 32 characters from the CEA-608 basic
//! set (ASCII less a few, plus some accented letters). What a subtitle has
//! beyond that cannot be carried as written: [`check`] reports it cue by cue
//! (characters with no caption character, such as Japanese, become spaces;
//! longer lines are wrapped; rows past the fourth are left out), and the
//! caption is still sent, so nothing is dropped without a word.
//!
//! Captions are NTSC only (line 21 of a 525-line picture), on 29.97 fps
//! video, field 1 (CC1).

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};

use crate::errors::{Error, Result};
use crate::py;
use crate::subtitles::{self, Cue, Position};

pub const FPS: f64 = 30000.0 / 1001.0;
pub const COLUMNS: usize = 32;
/// rows of a pop-on caption (dvdcc's, and the usual)
pub const ROWS: usize = 4;

/// A caption word pair (two bytes). A Scenarist file may hold values past a
/// byte, which only fail when written, as in the Python package.
pub type Pair = (u32, u32);

/// no data (two nulls with odd parity)
pub const FILLER: Pair = (0x80, 0x80);

/// preamble address code, first and second byte base, for rows 1..15
const PAC_ROWS: [(u32, u32); 15] = [
    (0x11, 0x40),
    (0x11, 0x60),
    (0x12, 0x40),
    (0x12, 0x60),
    (0x15, 0x40),
    (0x15, 0x60),
    (0x16, 0x40),
    (0x16, 0x60),
    (0x17, 0x40),
    (0x17, 0x60),
    (0x10, 0x40),
    (0x13, 0x40),
    (0x13, 0x60),
    (0x14, 0x40),
    (0x14, 0x60),
];

/// the basic character set is ASCII but for these
fn special(c: char) -> Option<u32> {
    Some(match c {
        'á' => 0x2A,
        'é' => 0x5C,
        'í' => 0x5E,
        'ó' => 0x5F,
        'ú' => 0x60,
        'ç' => 0x7B,
        '÷' => 0x7C,
        'Ñ' => 0x7D,
        'ñ' => 0x7E,
        '█' => 0x7F,
        _ => return None,
    })
}

/// The byte with its odd-parity bit (bit 7).
pub fn parity(b: u32) -> u32 {
    let b = b & 0x7F;
    if b.count_ones() % 2 == 0 {
        b | 0x80
    } else {
        b
    }
}

pub fn pair(a: u32, b: u32) -> Pair {
    (parity(a), parity(b))
}

// CC1 control codes (first byte 0x14, field 1, data channel 1), with parity
pub const RCL: Pair = (0x94, 0x20);
pub const EDM: Pair = (0x94, 0x2C);
pub const ENM: Pair = (0x94, 0xAE);
pub const EOC: Pair = (0x94, 0x2F);

/// Preamble address code: row 1..15, white, indented to `column` (a
/// multiple of 4; the rest is padding with spaces).
pub fn pac(row: usize, column: usize) -> Pair {
    let (first, base) = PAC_ROWS[row - 1];
    pair(
        first,
        if column >= 4 {
            base + 0x10 + (column as u32 / 4) * 2
        } else {
            base
        },
    )
}

/// Whether the CEA-608 basic set (as dvdcc sends it) has `c`.
pub fn has_character(c: char) -> bool {
    special(c).is_some() || ((' '..='~').contains(&c) && !"*\\^_`{|}~".contains(c))
}

/// Characters of one caption row as byte pairs; what the basic set has no
/// character for becomes a space. Returns (pairs, characters dropped).
pub fn text_pairs(text: &str) -> (Vec<Pair>, usize) {
    let mut codes = Vec::new();
    let mut dropped = 0;
    for c in text.chars() {
        if let Some(code) = special(c) {
            codes.push(code);
        } else if has_character(c) {
            codes.push(c as u32);
        } else {
            codes.push(0x20);
            dropped += 1;
        }
    }
    if codes.len() % 2 == 1 {
        codes.push(0x00);
    }
    (codes.chunks(2).map(|p| pair(p[0], p[1])).collect(), dropped)
}

/// Caption rows of at most 32 characters (words wrapped), at most
/// `rows_max` (`None`: all of them).
pub fn wrap<S: AsRef<str>>(lines: &[S], rows_max: Option<usize>) -> Vec<String> {
    let mut rows = Vec::new();
    for line in lines {
        let mut cur = String::new();
        for w in py::split_ws(line.as_ref()) {
            let mut w = w.to_string();
            while py::clen(&w) > COLUMNS {
                if !cur.is_empty() {
                    rows.push(std::mem::take(&mut cur));
                }
                rows.push(py::head(&w, COLUMNS).to_string());
                w = py::tail(&w, COLUMNS).to_string();
            }
            if cur.is_empty() {
                cur = w;
            } else if py::clen(&cur) + 1 + py::clen(&w) <= COLUMNS {
                cur.push(' ');
                cur.push_str(&w);
            } else {
                rows.push(std::mem::replace(&mut cur, w));
            }
        }
        if !cur.is_empty() {
            rows.push(cur);
        }
    }
    if let Some(n) = rows_max {
        rows.truncate(n);
    }
    rows
}

fn round_error(e: py::RoundError) -> Error {
    match e {
        py::RoundError::NaN => Error::value("cannot convert float NaN to integer"),
        py::RoundError::Infinite => Error::Uncaught {
            kind: "OverflowError",
            message: "cannot convert float infinity to integer".into(),
        },
        py::RoundError::TooLarge => Error::Uncaught {
            kind: "OverflowError",
            message: "time too large for dvdcc in Rust".into(),
        },
    }
}

/// `int(round(t * FPS))`.
pub fn frame_of(t: f64) -> Result<i64> {
    py::round_int(t * FPS).map_err(round_error)
}

/// Caption word pairs per frame (field 1).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Schedule {
    pub frames: HashMap<i64, Pair>,
}

impl Schedule {
    pub fn new() -> Schedule {
        Schedule::default()
    }

    pub fn free(&self, f: i64) -> bool {
        !self.frames.contains_key(&f)
    }

    pub fn put(&mut self, f: i64, p: Pair) {
        self.frames.insert(f, p);
    }

    /// Put pairs on the free frames from `f` on; returns the last frame used.
    pub fn put_from(&mut self, mut f: i64, pairs: &[Pair]) -> i64 {
        let mut last = f;
        for &p in pairs {
            while !self.free(f) {
                f += 1;
            }
            self.put(f, p);
            last = f;
            f += 1;
        }
        last
    }

    pub fn pairs(&self, count: i64) -> Vec<Pair> {
        (0..count)
            .map(|f| *self.frames.get(&f).unwrap_or(&FILLER))
            .collect()
    }
}

fn clock(t: f64) -> Result<String> {
    let ms = py::round_int(t * 1000.0).map_err(round_error)?;
    let (h, rest) = (ms.div_euclid(3_600_000), ms.rem_euclid(3_600_000));
    let (m, rest) = (rest.div_euclid(60_000), rest.rem_euclid(60_000));
    Ok(format!(
        "{h:02}:{m:02}:{:02}.{:03}",
        rest / 1000,
        rest % 1000
    ))
}

/// One thing a pop-on caption cannot carry as written.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    /// the cue's number, from 1
    pub cue: usize,
    /// its start and end, rounded to the millisecond
    pub start: f64,
    pub end: f64,
    /// "characters", "long_line", "long_word", "rows", "vertical" or "image"
    pub kind: &'static str,
    pub message: String,
    /// the cue's text
    pub text: String,
}

impl Problem {
    pub fn to_json(&self) -> py::Json {
        use py::Json;
        Json::Obj(vec![
            ("cue".into(), Json::Int(self.cue as i64)),
            ("start".into(), Json::Float(self.start)),
            ("end".into(), Json::Float(self.end)),
            ("kind".into(), Json::Str(self.kind.into())),
            ("message".into(), Json::Str(self.message.clone())),
            ("text".into(), Json::Str(self.text.clone())),
        ])
    }
}

/// What of each cue a pop-on caption cannot carry as written. A picture (an
/// image script's cue) has no text for a caption and is reported as
/// "image". Nothing is reported for a cue that fits.
pub fn check(cues: &[Cue]) -> Result<Vec<Problem>> {
    let mut problems = Vec::new();
    for (i, c) in cues.iter().enumerate() {
        let n = i + 1;
        let mut found: Vec<(&'static str, String)> = Vec::new();
        let mut say = |kind: &'static str, message: String| found.push((kind, message));
        if let Some(img) = c.image.as_deref().filter(|s| !s.is_empty()) {
            // a picture (an image script's cue): no text for a caption
            say(
                "image",
                format!(
                    "is a picture ({}), not text: no caption is sent",
                    py::basename(img)
                ),
            );
        } else {
            let text: String = c.lines.concat();
            let missing: Vec<char> = text
                .chars()
                .filter(|&ch| !py::is_space(ch) && !has_character(ch))
                .collect();
            if !missing.is_empty() {
                let mut shown: Vec<char> = Vec::new();
                for ch in &missing {
                    if !shown.contains(ch) {
                        shown.push(*ch);
                    }
                }
                let more = if shown.len() > 10 { "..." } else { "" };
                let first: String = shown.iter().take(10).collect();
                say(
                "characters",
                format!(
                    "{} character(s) have no closed-caption character and become spaces: {first}{more}",
                    missing.len()
                ),
            );
            }
            for (k, line) in c.lines.iter().enumerate() {
                let width = py::clen(&py::split_ws(line).join(" "));
                if width > COLUMNS {
                    let rows = wrap(&[line], None).len();
                    say(
                    "long_line",
                    format!("line {} is {width} characters, a caption row holds {COLUMNS}: wrapped onto {rows} rows", k + 1),
                );
                }
                for w in py::split_ws(line) {
                    if py::clen(w) > COLUMNS {
                        say(
                            "long_word",
                            format!(
                                "\"{}...\" is {} characters without a space: cut across rows",
                                py::head(w, 20),
                                py::clen(w)
                            ),
                        );
                    }
                }
            }
            let rows = wrap(&c.lines, None);
            if rows.len() > ROWS {
                let lost = rows[ROWS..].join(" ");
                let more = if py::clen(&lost) > 40 { "..." } else { "" };
                say(
                    "rows",
                    format!(
                        "needs {} rows, a pop-on caption shows {ROWS}: \"{}{more}\" is left out",
                        rows.len(),
                        py::head(&lost, 40)
                    ),
                );
            }
            if c.vertical {
                say(
                    "vertical",
                    "is written vertically; captions run across: sent horizontally".into(),
                );
            }
        }
        // (the time is worked out only for a cue with something to say, as in Python)
        for (kind, message) in found {
            problems.push(Problem {
                cue: n,
                start: py::round_n(c.start, 3),
                end: py::round_n(c.end, 3),
                kind,
                message: format!("cue {n} at {}: {message}", clock(c.start)?),
                text: c.lines.join("\n"),
            });
        }
    }
    Ok(problems)
}

/// A Schedule from subtitles: one pop-on caption each. Returns (schedule,
/// notes): one note for each thing [`check`] finds (what a caption cannot
/// carry as written) and for each caption shown late.
pub fn from_cues(cues: &[Cue], position: Position) -> Result<(Schedule, Vec<String>)> {
    let mut s = Schedule::new();
    let mut notes: Vec<String> = check(cues)?.into_iter().map(|p| p.message).collect();
    let mut shown_until: i64 = -1; // the frame the last caption was shown at (its EOC)
    let mut last_end: Option<i64> = None;
    for (i, c) in cues.iter().enumerate() {
        let n = i + 1;
        let rows = wrap(&c.lines, Some(ROWS));
        if rows.is_empty() {
            continue;
        }
        let mut load = vec![RCL, RCL, ENM, ENM];
        let top = c.position.unwrap_or(position) == Position::Top;
        let first_row = if top { 2 } else { 16 - rows.len() };
        for (k, row) in rows.iter().enumerate() {
            let col = (COLUMNS - py::clen(row)) / 2;
            let p = pac(first_row + k, col);
            let (chars, _) = text_pairs(&format!("{}{row}", " ".repeat(col % 4)));
            load.push(p);
            load.push(p);
            load.extend(chars);
        }
        let (start, end) = (frame_of(c.start)?, frame_of(c.end)?);
        // load into the hidden memory after the previous caption went up
        // (its EOC swaps the memories), ending just before this one's start
        let first = (shown_until + 2).max(start - load.len() as i64 - 2);
        let loaded = s.put_from(first, &load);
        let show = start.max(loaded + 1);
        if show > start + 2 {
            notes.push(format!(
                "cue {n} at {}: shown {}s late (too much text since the previous one)",
                clock(c.start)?,
                py::format_fixed((show - start) as f64 / FPS, 2)
            ));
        }
        if let Some(le) = last_end {
            if le < show {
                s.put_from(le, &[EDM, EDM]); // the previous one goes at its end
            }
        }
        shown_until = s.put_from(show, &[EOC, EOC]);
        last_end = Some(end.max(shown_until + 1));
    }
    if let Some(le) = last_end {
        s.put_from(le, &[EDM, EDM]);
    }
    Ok((s, notes))
}

/// `^(\d{1,2}[:;]\d{2}[:;]\d{2}[:;.]\d{2})\s+((?:[0-9a-fA-F]{4}\s*)+)$`:
/// the timecode and the byte pairs' words.
fn scc_line(line: &str) -> Option<(String, Vec<String>)> {
    let c: Vec<char> = line.chars().collect();
    let run = |i: usize| {
        c[i.min(c.len())..]
            .iter()
            .take_while(|x| py::is_decimal(**x))
            .count()
    };
    let mut i = 0;
    let d = run(i);
    if !(1..=2).contains(&d) {
        return None;
    }
    i += d;
    for seps in [":;", ":;", ":;."] {
        if !c.get(i).is_some_and(|x| seps.contains(*x)) {
            return None;
        }
        i += 1;
        if run(i) != 2 {
            return None;
        }
        i += 2;
    }
    let tc: String = c[..i].iter().collect();
    let ws = c[i..].iter().take_while(|x| py::is_space(**x)).count();
    if ws == 0 {
        return None;
    }
    i += ws;
    let words_start = i;
    let mut groups = 0;
    while i < c.len() {
        if i + 4 > c.len() || !c[i..i + 4].iter().all(|x| x.is_ascii_hexdigit()) {
            // ($ also matches before a newline that ends the string)
            if c[i..] == ['\n'] && groups > 0 {
                break;
            }
            return None;
        }
        i += 4;
        groups += 1;
        while i < c.len() && py::is_space(c[i]) && c[i..] != ['\n'] {
            i += 1;
        }
    }
    if groups == 0 {
        return None;
    }
    let rest: String = c[words_start..].iter().collect();
    Some((
        tc,
        py::split_ws(&rest)
            .into_iter()
            .map(str::to_string)
            .collect(),
    ))
}

fn hex_value(s: &str) -> u32 {
    let mut v: u32 = 0;
    for c in s.chars() {
        v = (v * 16 + c.to_digit(16).unwrap()).min(0x100);
    }
    v
}

/// A Scenarist caption file -> Schedule (its byte pairs as they are, from
/// the frame of their timecode on).
pub fn parse_scc(text: &str) -> Result<Schedule> {
    let lines: Vec<&str> = py::splitlines(text)
        .into_iter()
        .map(py::strip)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() || !lines[0].starts_with("Scenarist_SCC") {
        return Err(Error::value(
            "not a Scenarist caption file (no Scenarist_SCC header)",
        ));
    }
    let mut s = Schedule::new();
    for (k, line) in lines[1..].iter().enumerate() {
        let n = k + 2;
        let (tc, words) = scc_line(line)
            .ok_or_else(|| Error::value(format!("line {n}: expected a timecode and byte pairs")))?;
        let tc = tc.replace('.', ";");
        let t = subtitles::timecode_seconds(&tc, "NTSC").map_err(|e| match e {
            Error::Value(m) => Error::value(format!("line {n}: {m}")),
            e => e,
        })?;
        let f = frame_of(t)?;
        let pairs: Vec<Pair> = words
            .iter()
            .map(|w| (hex_value(py::head(w, 2)), hex_value(py::tail(w, 2))))
            .collect();
        s.put_from(f, &pairs);
    }
    Ok(s)
}

/// Captions of a file: .scc as they are, anything else as subtitles.
/// `offset` (seconds) is taken off every time. Returns (schedule, notes).
pub fn load(
    path: &str,
    offset: f64,
    position: Position,
    standard: &str,
) -> Result<(Schedule, Vec<String>)> {
    if path.to_lowercase().ends_with(".scc") {
        let text = py::decode_utf8_sig_lossy(&subtitles::read_file(path)?);
        let mut s = parse_scc(&text).map_err(|e| match e {
            Error::Value(m) => Error::Caption(format!("{path}: {m}")),
            e => e,
        })?;
        if offset != 0.0 || offset.is_nan() {
            let shift = frame_of(offset)?;
            s.frames = s
                .frames
                .into_iter()
                .filter(|(f, _)| *f >= shift)
                .map(|(f, p)| (f - shift, p))
                .collect();
        }
        return Ok((s, Vec::new()));
    }
    let cues = subtitles::shifted(subtitles::load_subtitles(path, standard)?, offset);
    from_cues(&cues, position)
}

// -- the MPEG-2 video stream ------------------------------------------------------

/// Pictures in each GOP of an MPEG-2 elementary stream, in order.
pub fn gop_sizes(b: &[u8]) -> Vec<usize> {
    let mut scan = Scan::new(b.len() as u64);
    scan.feed(b, 0, true);
    scan.sizes
}

/// The two walks over a stream that `inject_file` makes, done together in
/// one pass: the GOP sizes as `gop_sizes` finds them (each start code
/// looked for after the 4 bytes of the last one), and where the user data
/// goes (each GOP header looked for from 8 bytes after the last one).
struct Scan {
    len: u64,
    sizes: Vec<usize>,
    next_code: u64,
    codes_done: bool,
    heads: Vec<u64>,
    next_head: u64,
}

impl Scan {
    fn new(len: u64) -> Scan {
        Scan {
            len,
            sizes: Vec::new(),
            next_code: 0,
            codes_done: false,
            heads: Vec::new(),
            next_head: 0,
        }
    }

    /// Look at `b`, the bytes from `base` on. Positions are looked at only
    /// while 4 bytes from them are in `b`, or all of them when `last`.
    /// Returns how many positions were looked at.
    fn feed(&mut self, b: &[u8], base: u64, last: bool) -> usize {
        let limit = if last {
            b.len()
        } else {
            b.len().saturating_sub(3)
        };
        for p in 0..limit {
            if b[p] != 0 || p + 2 >= b.len() || b[p + 1] != 0 || b[p + 2] != 1 {
                continue;
            }
            let at = base + p as u64;
            if !self.codes_done && at >= self.next_code {
                if at + 4 > self.len {
                    self.codes_done = true;
                } else {
                    match b[p + 3] {
                        0xB8 => self.sizes.push(0),
                        0x00 if !self.sizes.is_empty() => *self.sizes.last_mut().unwrap() += 1,
                        _ => {}
                    }
                    self.next_code = at + 4;
                }
            }
            if at >= self.next_head && p + 3 < b.len() && b[p + 3] == 0xB8 {
                self.heads.push(at);
                self.next_head = at + 8;
            }
        }
        limit
    }
}

/// The DVD caption user data for a GOP: its frames' word pairs (field 1,
/// with field 2 empty), odd field first.
pub fn user_data(pairs: &[Pair]) -> Result<Vec<u8>> {
    let n = pairs.len();
    if n > 31 {
        return Err(Error::value(
            "a GOP of more than 31 pictures cannot carry DVD captions",
        ));
    }
    let mut out = b"\x00\x00\x01\xb2CC\x01\xf8".to_vec();
    out.push(0x80 | ((n as u8) << 1));
    for &(a, b) in pairs {
        if a > 0xFF || b > 0xFF {
            return Err(Error::value("bytes must be in range(0, 256)"));
        }
        out.extend([0xFF, a as u8, b as u8, 0xFE, 0x80, 0x80]);
    }
    Ok(out)
}

const CHUNK: usize = 1 << 20;

/// Write the captions into an MPEG-2 elementary stream (in place): after
/// each GOP header, the user data for that GOP's frames. Returns the number
/// of frames. The stream is read in pieces, never whole.
pub fn inject_file(path: &str, schedule: &Schedule) -> Result<i64> {
    let os = |e: std::io::Error| Error::os(path, &e);
    let mut f = File::open(path).map_err(os)?;
    let meta = f.metadata().map_err(os)?;
    if meta.is_dir() {
        return Err(Error::os(path, &std::io::Error::from_raw_os_error(21)));
    }
    let len = meta.len();
    if len == 0 {
        return Err(Error::value("cannot mmap an empty file"));
    }
    // one pass: GOP sizes and where each GOP header ends
    let mut scan = Scan::new(len);
    {
        let mut src = (&mut f).take(len);
        let mut buf: Vec<u8> = Vec::with_capacity(CHUNK + 8);
        let mut base = 0u64;
        loop {
            let have = buf.len();
            buf.resize(have + CHUNK, 0);
            let mut got = 0;
            while got < CHUNK {
                let n = src.read(&mut buf[have + got..]).map_err(os)?;
                if n == 0 {
                    break;
                }
                got += n;
            }
            buf.truncate(have + got);
            let last = got < CHUNK;
            let done = scan.feed(&buf, base, last);
            if last {
                break;
            }
            buf.drain(..done);
            base += done as u64;
        }
    }
    let sizes = scan.sizes;
    let total: i64 = sizes.iter().map(|&s| s as i64).sum();
    let frames = schedule.pairs(total);
    let tmp = format!("{path}.cc");
    let out = File::create(&tmp).map_err(|e| Error::os(&tmp, &e))?;
    let mut out = BufWriter::with_capacity(CHUNK, out);
    f.seek(SeekFrom::Start(0)).map_err(os)?;
    let mut src = BufReader::with_capacity(CHUNK, f.take(len));
    let mut copied = 0u64;
    let mut frame = 0usize;
    let write_err = |e: std::io::Error| Error::os(&tmp, &e);
    let mut result = Ok(());
    for (k, &at) in scan.heads.iter().enumerate() {
        let head = (at + 8).min(len); // the start code and the 4 header bytes
        if head > copied {
            std::io::copy(&mut (&mut src).take(head - copied), &mut out).map_err(write_err)?;
            copied = head;
        }
        let Some(&size) = sizes.get(k) else {
            result = Err(Error::Uncaught {
                kind: "IndexError",
                message: "list index out of range".into(),
            });
            break;
        };
        let a = frame.min(frames.len());
        let b = (frame + size).min(frames.len());
        match user_data(&frames[a..b]) {
            Ok(d) => out.write_all(&d).map_err(write_err)?,
            Err(e) => {
                result = Err(e);
                break;
            }
        }
        frame += size;
    }
    if result.is_ok() {
        std::io::copy(&mut src, &mut out).map_err(write_err)?;
    }
    out.flush().map_err(write_err)?;
    drop(out);
    // (on an error the Python package leaves the .cc file as it is, and so does this)
    result?;
    std::fs::rename(&tmp, path).map_err(|e| Error::os(&tmp, &e))?;
    Ok(frame as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parity_and_codes() {
        assert_eq!(parity(0x14), 0x94);
        assert_eq!(parity(0x20), 0x20);
        assert_eq!(EOC, pair(0x14, 0x2F));
        assert_eq!(
            (RCL, EDM, ENM),
            (pair(0x14, 0x20), pair(0x14, 0x2C), pair(0x14, 0x2E))
        );
        assert_eq!(pac(15, 0), (0x94, 0xE0));
        assert_eq!(pac(15, 8), (0x94, 0xF4));
        assert_eq!(pac(1, 0), (0x91, 0x40));
    }

    #[test]
    fn text() {
        let (pairs, dropped) = text_pairs("Año *");
        assert_eq!(
            pairs,
            vec![pair(0x41, 0x7E), pair(0x6F, 0x20), pair(0x20, 0x00)]
        );
        assert_eq!(dropped, 1);
        let a = "a ".repeat(20);
        assert_eq!(
            wrap(&[a.as_str()], Some(ROWS)),
            vec![format!("{}a", "a ".repeat(15)), "a a a a".to_string()]
        );
        assert_eq!(wrap(&["x"; 6], Some(ROWS)).len(), 4);
    }

    #[test]
    fn pop_on() {
        let (s, notes) = from_cues(
            &[
                Cue::new(1.0, 3.0, vec!["Hi".into()]),
                Cue::new(4.0, 5.0, vec!["Again".into()]),
            ],
            Position::Bottom,
        )
        .unwrap();
        let f = &s.frames;
        let (start, end) = (frame_of(1.0).unwrap(), frame_of(3.0).unwrap());
        assert_eq!((f[&start], f[&(start + 1)]), (EOC, EOC));
        assert_eq!(f[&end], EDM);
        let first = *f.keys().filter(|k| **k < start).min().unwrap();
        assert_eq!(f[&first], RCL);
        assert!(notes.is_empty());
        let long = vec!["x".repeat(32); 4];
        let (_, notes) = from_cues(
            &[
                Cue::new(1.0, 1.1, vec!["a".into()]),
                Cue::new(1.2, 3.0, long),
            ],
            Position::Bottom,
        )
        .unwrap();
        assert!(notes.iter().any(|n| n.contains("late")), "{notes:?}");
    }

    #[test]
    fn scc() {
        let s =
            parse_scc("Scenarist_SCC V1.0\n\n00:00:01:00\t9420 9420 94ae\n\n00:00:01;00\t942f\n")
                .unwrap();
        let f = frame_of(1.0).unwrap();
        let got: Vec<Pair> = (f..f + 4).map(|k| s.frames[&k]).collect();
        assert_eq!(
            got,
            vec![(0x94, 0x20), (0x94, 0x20), (0x94, 0xAE), (0x94, 0x2F)]
        );
        assert!(parse_scc("1\n00:00:01,000 --> 00:00:02,000\nnot scc\n").is_err());
    }

    #[test]
    fn stream() {
        let d = user_data(&[(0x94, 0x20), FILLER]).unwrap();
        assert_eq!(
            d,
            b"\x00\x00\x01\xb2CC\x01\xf8\x84\xff\x94\x20\xfe\x80\x80\xff\x80\x80\xfe\x80\x80"
        );
        assert_eq!(
            gop_sizes(b"\0\0\x01\xb8xxxx\0\0\x01\0aa\0\0\x01\0bb\0\0\x01\xb8yyyy\0\0\x01\0"),
            vec![2, 1]
        );
        assert!(user_data(&vec![FILLER; 32]).is_err());
    }

    #[test]
    fn limits() {
        let fits = check(&[
            Cue::new(1.0, 2.0, vec!["Año".into(), "x".repeat(32)]),
            Cue::new(3.0, 4.0, vec!["a ".repeat(16)]),
        ])
        .unwrap();
        assert!(fits.is_empty());
        let p = check(&[Cue::new(
            1.0,
            2.0,
            ["one", "two", "three", "four", "five", "six"]
                .map(String::from)
                .to_vec(),
        )])
        .unwrap();
        assert_eq!(p.len(), 1);
        assert!(
            p[0].message.contains("needs 6 rows")
                && p[0].message.contains("\"five six\" is left out")
        );
        let p = check(&[Cue::new(1.0, 2.0, vec!["y".repeat(40)])]).unwrap();
        assert_eq!(
            p.iter().map(|x| x.kind).collect::<Vec<_>>(),
            vec!["long_line", "long_word"]
        );
        let p = check(&[Cue::new(1.0, 2.0, vec!["50% off * now ♪".into()])]).unwrap();
        assert!(p[0].message.contains("2 character(s)") && p[0].message.ends_with(": *♪"));
    }
}
