//! The command line, as `dvdcc/__main__.py` has it:
//!
//! * `dvdcc VIDEO.m2v CAPTIONS [-o OUT] [--offset T] [--top]`
//! * `dvdcc check SUBTITLES [--json]`: what closed captions cannot carry as
//!   written
//! * `dvdcc contract [--json]`: the machine-readable contract
//!
//! The Python command reads its arguments with argparse, so its usage lines,
//! help and errors are argparse's. They are made here the same way: the
//! parsing below follows argparse's (Python 3.13), and so does the help
//! layout, which depends on the terminal's width as Python finds it.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;

use crate::captions;
use crate::contract;
use crate::errors::Error;
use crate::py::{self, Json};
use crate::subtitles::{self, Position};
use crate::tables;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Help,
    Version,
    /// store_true
    Flag,
    /// an option with one value
    Value,
    Positional,
}

struct Act {
    opts: &'static [&'static str],
    dest: &'static str,
    kind: Kind,
    help: &'static str,
}

impl Act {
    /// argparse's name for it in errors.
    fn name(&self) -> String {
        if self.opts.is_empty() {
            self.dest.to_string()
        } else {
            self.opts.join("/")
        }
    }

    fn takes_value(&self) -> bool {
        matches!(self.kind, Kind::Value | Kind::Positional)
    }

    fn invocation(&self) -> String {
        match self.kind {
            Kind::Positional => self.dest.to_string(),
            Kind::Value => format!("{} {}", self.opts.join(", "), self.dest.to_uppercase()),
            _ => self.opts.join(", "),
        }
    }

    fn usage(&self) -> String {
        match self.kind {
            Kind::Positional => self.dest.to_string(),
            Kind::Value => format!("[{} {}]", self.opts[0], self.dest.to_uppercase()),
            _ => format!("[{}]", self.opts[0]),
        }
    }
}

struct Parser {
    prog: &'static str,
    description: &'static str,
    acts: Vec<Act>,
}

const HELP: Act = Act {
    opts: &["-h", "--help"],
    dest: "help",
    kind: Kind::Help,
    help: "show this help message and exit",
};

fn main_parser() -> Parser {
    Parser {
        prog: "dvdcc",
        description: "Put line-21 closed captions (CEA-608, CC1) into the MPEG-2 video of a DVD (29.97 fps NTSC), \
                      without re-encoding it.",
        acts: vec![
            HELP,
            Act {
                opts: &["--version"],
                dest: "version",
                kind: Kind::Version,
                help: "show program's version number and exit",
            },
            Act { opts: &[], dest: "video", kind: Kind::Positional, help: "an MPEG-2 video elementary stream (.m2v)" },
            Act {
                opts: &[],
                dest: "captions",
                kind: Kind::Positional,
                help: "a Scenarist .scc file, or subtitles: .srt, .vtt, .ass, .txt (text script)",
            },
            Act {
                opts: &["-o", "--output"],
                dest: "output",
                kind: Kind::Value,
                help: "write here (default: change the video in place)",
            },
            Act {
                opts: &["--offset"],
                dest: "offset",
                kind: Kind::Value,
                help: "taken off every time: seconds, or a timecode such as 01;00;00;00",
            },
            Act { opts: &["--top"], dest: "top", kind: Kind::Flag, help: "subtitles' captions at the top" },
        ],
    }
}

fn check_parser() -> Parser {
    Parser {
        prog: "dvdcc check",
        description: "Say, cue by cue, what of a subtitle file CEA-608 pop-on captions cannot carry as written \
                      (32 columns, 4 rows, the caption character set). Nothing is written.",
        acts: vec![
            HELP,
            Act {
                opts: &[],
                dest: "subtitles",
                kind: Kind::Positional,
                help: "subtitles: .srt, .vtt, .ass, .txt (text script)",
            },
            Act { opts: &["--json"], dest: "json", kind: Kind::Flag, help: "the report as JSON" },
        ],
    }
}

// -- help text (argparse.HelpFormatter, textwrap) ---------------------------------

/// The help's width: the terminal's columns less 2, as argparse takes them
/// (`shutil.get_terminal_size`: $COLUMNS, else standard output's terminal,
/// else 80).
fn help_width() -> i64 {
    let env = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| py::int(&v))
        .unwrap_or(0);
    let columns = if env > 0 {
        env.min(i64::MAX as i128 / 2) as i64
    } else {
        match terminal_columns() {
            Some(c) if c > 0 => c,
            _ => 80,
        }
    };
    columns - 2
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn terminal_columns() -> Option<i64> {
    use std::ffi::{c_int, c_ulong};
    #[repr(C)]
    struct Winsize {
        rows: u16,
        cols: u16,
        xpixel: u16,
        ypixel: u16,
    }
    extern "C" {
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }
    #[cfg(target_os = "linux")]
    const TIOCGWINSZ: c_ulong = 0x5413;
    #[cfg(target_os = "macos")]
    const TIOCGWINSZ: c_ulong = 0x4008_7468;
    let mut ws = Winsize {
        rows: 0,
        cols: 0,
        xpixel: 0,
        ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ writes one struct winsize, which `ws` is.
    let r = unsafe { ioctl(1, TIOCGWINSZ, &mut ws as *mut Winsize) };
    if r == 0 {
        Some(ws.cols as i64)
    } else {
        None
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn terminal_columns() -> Option<i64> {
    None
}

/// textwrap's chunks of a text: from the table for argparse's texts (made
/// by Python's textwrap), else words and the spaces between them.
fn chunks(text: &str) -> Vec<String> {
    if let Some((_, c)) = tables::HELP_CHUNKS.iter().find(|(t, _)| *t == text) {
        return c.iter().map(|s| s.to_string()).collect();
    }
    let mut out: Vec<String> = Vec::new();
    for (i, w) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(" ".into());
        }
        if !w.is_empty() {
            out.push(w.into());
        }
    }
    out
}

/// `textwrap.wrap(text, width, initial_indent=indent, subsequent_indent=indent)`.
fn wrap_text(text: &str, width: i64, indent: &str) -> Vec<String> {
    let mut stack: Vec<String> = chunks(text);
    stack.reverse();
    let mut lines: Vec<String> = Vec::new();
    let len = |s: &str| py::clen(s) as i64;
    while !stack.is_empty() {
        let mut cur: Vec<String> = Vec::new();
        let mut cur_len: i64 = 0;
        let w = width - len(indent);
        if !lines.is_empty() && py::strip(stack.last().unwrap()).is_empty() {
            stack.pop();
        }
        while let Some(c) = stack.last() {
            let l = len(c);
            if cur_len + l <= w {
                cur_len += l;
                cur.push(stack.pop().unwrap());
            } else {
                break;
            }
        }
        if stack.last().is_some_and(|c| len(c) > w) {
            // _handle_long_word
            let space_left = if w < 1 { 1 } else { w - cur_len };
            if space_left > 0 {
                let chunk = stack.last().unwrap().clone();
                let mut end = space_left as usize;
                if len(&chunk) > space_left {
                    let head = py::head(&chunk, space_left as usize);
                    if let Some(hy) = head
                        .chars()
                        .collect::<Vec<_>>()
                        .iter()
                        .rposition(|c| *c == '-')
                    {
                        if hy > 0 && py::head(&chunk, hy).chars().any(|c| c != '-') {
                            end = hy + 1;
                        }
                    }
                }
                cur.push(py::head(&chunk, end).to_string());
                *stack.last_mut().unwrap() = py::tail(&chunk, end).to_string();
            } else if cur.is_empty() {
                cur.push(stack.pop().unwrap());
            }
        }
        if cur.last().is_some_and(|c| py::strip(c).is_empty()) {
            cur.pop();
        }
        if !cur.is_empty() {
            lines.push(format!("{indent}{}", cur.concat()));
        }
    }
    lines
}

impl Parser {
    /// The usage, without its final newline.
    fn usage(&self, width: i64) -> String {
        let prefix = "usage: ";
        let prog = self.prog;
        let opt_parts: Vec<String> = self
            .acts
            .iter()
            .filter(|a| !a.opts.is_empty())
            .map(Act::usage)
            .collect();
        let pos_parts: Vec<String> = self
            .acts
            .iter()
            .filter(|a| a.opts.is_empty())
            .map(Act::usage)
            .collect();
        let all: Vec<String> = opt_parts.iter().chain(&pos_parts).cloned().collect();
        let mut usage = format!("{prog} {}", all.join(" "));
        let text_width = width;
        let len = |s: &str| py::clen(s) as i64;
        if len(prefix) + len(&usage) > text_width {
            let get_lines = |parts: &[String], indent: &str, prefix: Option<&str>| -> Vec<String> {
                let mut lines: Vec<String> = Vec::new();
                let mut line: Vec<&str> = Vec::new();
                let indent_length = len(indent);
                let mut line_len = match prefix {
                    Some(p) => len(p) - 1,
                    None => indent_length - 1,
                };
                for part in parts {
                    if line_len + 1 + len(part) > text_width && !line.is_empty() {
                        lines.push(format!("{indent}{}", line.join(" ")));
                        line.clear();
                        line_len = indent_length - 1;
                    }
                    line.push(part);
                    line_len += len(part) + 1;
                }
                if !line.is_empty() {
                    lines.push(format!("{indent}{}", line.join(" ")));
                }
                if prefix.is_some() {
                    lines[0] = py::tail(&lines[0], indent_length as usize).to_string();
                }
                lines
            };
            let with_prog = |parts: &[String]| -> Vec<String> {
                std::iter::once(prog.to_string())
                    .chain(parts.iter().cloned())
                    .collect()
            };
            let lines: Vec<String> = if (len(prefix) + len(prog)) as f64 <= 0.75 * text_width as f64
            {
                let indent = " ".repeat((len(prefix) + len(prog) + 1) as usize);
                if !opt_parts.is_empty() {
                    let mut l = get_lines(&with_prog(&opt_parts), &indent, Some(prefix));
                    l.extend(get_lines(&pos_parts, &indent, None));
                    l
                } else if !pos_parts.is_empty() {
                    get_lines(&with_prog(&pos_parts), &indent, Some(prefix))
                } else {
                    vec![prog.to_string()]
                }
            } else {
                let indent = " ".repeat(len(prefix) as usize);
                let mut l = get_lines(&all, &indent, None);
                if l.len() > 1 {
                    l = get_lines(&opt_parts, &indent, None);
                    l.extend(get_lines(&pos_parts, &indent, None));
                }
                std::iter::once(prog.to_string()).chain(l).collect()
            };
            usage = lines.join("\n");
        }
        format!("{prefix}{usage}")
    }

    fn help(&self, width: i64) -> String {
        let max_help_position = 24.min((width - 20).max(4));
        let len = |s: &str| py::clen(s) as i64;
        let action_max_length = self
            .acts
            .iter()
            .map(|a| len(&a.invocation()) + 2)
            .max()
            .unwrap_or(0);
        let mut out = format!("{}\n\n", self.usage(width));
        out.push_str(&wrap_text(self.description, width.max(11), "").join("\n"));
        out.push_str("\n\n");
        let format_action = |a: &Act| -> String {
            let help_position = (action_max_length + 2).min(max_help_position);
            let help_width = (width - help_position).max(11);
            let action_width = help_position - 2 - 2;
            let inv = a.invocation();
            let (mut s, indent_first) = if len(&inv) <= action_width {
                let pad = " ".repeat((action_width - len(&inv)) as usize);
                (format!("  {inv}{pad}  "), 0)
            } else {
                (format!("  {inv}\n"), help_position)
            };
            let lines = wrap_text(a.help, help_width, "");
            s.push_str(&format!(
                "{}{}\n",
                " ".repeat(indent_first as usize),
                lines[0]
            ));
            for l in &lines[1..] {
                s.push_str(&format!("{}{l}\n", " ".repeat(help_position as usize)));
            }
            s
        };
        for (title, positional) in [("positional arguments", true), ("options", false)] {
            let items: String = self
                .acts
                .iter()
                .filter(|a| a.opts.is_empty() == positional)
                .map(format_action)
                .collect();
            if !items.is_empty() {
                out.push_str(&format!("\n{title}:\n{items}\n"));
            }
        }
        while out.contains("\n\n\n") {
            out = out.replace("\n\n\n", "\n\n");
        }
        format!("{}\n", out.trim_matches('\n'))
    }

    fn version(&self, width: i64) -> String {
        let text = format!("dvdcc {}", crate::VERSION);
        format!("{}\n", wrap_text(&text, width.max(11), "").join("\n"))
    }
}

// -- parsing (argparse.ArgumentParser._parse_known_args) ---------------------------

/// What was given, by dest.
#[derive(Default)]
struct Parsed {
    values: HashMap<&'static str, String>,
    flags: HashSet<&'static str>,
    offset: Option<f64>,
}

#[derive(Clone)]
struct OptTuple {
    act: Option<usize>,
    opt: String,
    sep: Option<String>,
    explicit: Option<String>,
}

struct Io<'a> {
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
}

/// The program stops: argparse exits (help, version: 0; an error: 2).
struct Exit(i32);

fn negative_number(s: &str) -> bool {
    // ^-\d+$|^-\d*\.\d+$ ($: also before a newline that ends it)
    let s = s.strip_suffix('\n').unwrap_or(s);
    let Some(t) = s.strip_prefix('-') else {
        return false;
    };
    let all = |x: &str| x.chars().all(py::is_decimal);
    if !t.is_empty() && all(t) {
        return true;
    }
    match t.split_once('.') {
        Some((a, b)) => all(a) && !b.is_empty() && all(b),
        None => false,
    }
}

/// `dvdcc --offset`'s type: seconds, or a timecode.
fn offset_value(v: &str) -> Option<f64> {
    py::float(v).or_else(|| subtitles::timecode_seconds(v, "NTSC").ok())
}

impl Parser {
    fn options(&self) -> Vec<(&'static str, usize)> {
        let mut v = Vec::new();
        for (i, a) in self.acts.iter().enumerate() {
            for o in a.opts {
                v.push((*o, i));
            }
        }
        v
    }

    fn error(&self, io: &mut Io, width: i64, message: &str) -> Exit {
        let _ = write!(
            io.err,
            "{}\n{}: error: {}\n",
            self.usage(width),
            self.prog,
            message
        );
        Exit(2)
    }

    fn parse_optional(&self, arg: &str) -> Option<Vec<OptTuple>> {
        let options = self.options();
        let find = |s: &str| options.iter().find(|(o, _)| *o == s).map(|(_, i)| *i);
        if arg.is_empty() || !arg.starts_with('-') {
            return None;
        }
        if let Some(i) = find(arg) {
            return Some(vec![OptTuple {
                act: Some(i),
                opt: arg.into(),
                sep: None,
                explicit: None,
            }]);
        }
        if py::clen(arg) == 1 {
            return None;
        }
        if let Some((o, e)) = arg.split_once('=') {
            if let Some(i) = find(o) {
                return Some(vec![OptTuple {
                    act: Some(i),
                    opt: o.into(),
                    sep: Some("=".into()),
                    explicit: Some(e.into()),
                }]);
            }
        }
        // _get_option_tuples
        let mut result = Vec::new();
        let (prefix, sep, explicit) = match arg.split_once('=') {
            Some((p, e)) => (p, Some("=".to_string()), Some(e.to_string())),
            None => (arg, None, None),
        };
        if arg[1..].starts_with('-') {
            for (o, i) in &options {
                if o.starts_with(prefix) {
                    result.push(OptTuple {
                        act: Some(*i),
                        opt: o.to_string(),
                        sep: sep.clone(),
                        explicit: explicit.clone(),
                    });
                }
            }
        } else {
            let short = py::head(arg, 2);
            let short_explicit = py::tail(arg, 2);
            for (o, i) in &options {
                if *o == short {
                    result.push(OptTuple {
                        act: Some(*i),
                        opt: o.to_string(),
                        sep: Some(String::new()),
                        explicit: Some(short_explicit.to_string()),
                    });
                } else if o.starts_with(prefix) {
                    result.push(OptTuple {
                        act: Some(*i),
                        opt: o.to_string(),
                        sep: sep.clone(),
                        explicit: explicit.clone(),
                    });
                }
            }
        }
        if !result.is_empty() {
            return Some(result);
        }
        if negative_number(arg) || arg.contains(' ') {
            return None;
        }
        Some(vec![OptTuple {
            act: None,
            opt: arg.into(),
            sep: None,
            explicit: None,
        }])
    }

    fn parse(&self, args: &[String], io: &mut Io) -> Result<Parsed, Exit> {
        let width = help_width();
        let mut pattern: Vec<char> = Vec::new();
        let mut tuples: HashMap<usize, Vec<OptTuple>> = HashMap::new();
        let mut after_dashes = false;
        for (i, a) in args.iter().enumerate() {
            if after_dashes {
                pattern.push('A');
            } else if a == "--" {
                pattern.push('-');
                after_dashes = true;
            } else if let Some(t) = self.parse_optional(a) {
                tuples.insert(i, t);
                pattern.push('O');
            } else {
                pattern.push('A');
            }
        }
        let mut st = State {
            parser: self,
            args,
            pattern: &pattern,
            parsed: Parsed::default(),
            seen: HashSet::new(),
            extras: Vec::new(),
            positionals: (0..self.acts.len())
                .filter(|i| self.acts[*i].opts.is_empty())
                .collect(),
            width,
        };
        let max_opt = tuples.keys().max().copied();
        let mut start = 0usize;
        if let Some(max_opt) = max_opt {
            while start <= max_opt {
                let mut next = start;
                while next <= max_opt && !tuples.contains_key(&next) {
                    next += 1;
                }
                if start != next {
                    let end = st.consume_positionals(start, io)?;
                    if end > start {
                        start = end;
                        continue;
                    }
                    start = end;
                }
                if !tuples.contains_key(&start) {
                    st.extras.extend(args[start..next].iter().cloned());
                    start = next;
                }
                start = st.consume_optional(start, &tuples[&start], io)?;
            }
        }
        let stop = st.consume_positionals(start, io)?;
        st.extras.extend(args[stop..].iter().cloned());
        let missing: Vec<String> = (0..self.acts.len())
            .filter(|i| self.acts[*i].opts.is_empty() && !st.seen.contains(i))
            .map(|i| self.acts[i].name())
            .collect();
        if !missing.is_empty() {
            return Err(self.error(
                io,
                width,
                &format!(
                    "the following arguments are required: {}",
                    missing.join(", ")
                ),
            ));
        }
        if !st.extras.is_empty() {
            return Err(self.error(
                io,
                width,
                &format!("unrecognized arguments: {}", st.extras.join(" ")),
            ));
        }
        Ok(st.parsed)
    }
}

struct State<'p> {
    parser: &'p Parser,
    args: &'p [String],
    pattern: &'p [char],
    parsed: Parsed,
    seen: HashSet<usize>,
    extras: Vec<String>,
    positionals: Vec<usize>,
    width: i64,
}

impl State<'_> {
    fn fail(&self, io: &mut Io, act: Option<usize>, message: &str) -> Exit {
        let m = match act {
            Some(i) => format!("argument {}: {message}", self.parser.acts[i].name()),
            None => message.to_string(),
        };
        self.parser.error(io, self.width, &m)
    }

    fn take_action(&mut self, i: usize, values: Vec<String>, io: &mut Io) -> Result<(), Exit> {
        self.seen.insert(i);
        let a = &self.parser.acts[i];
        match a.kind {
            Kind::Help => {
                let _ = io.out.write_all(self.parser.help(self.width).as_bytes());
                Err(Exit(0))
            }
            Kind::Version => {
                let _ = io.out.write_all(self.parser.version(self.width).as_bytes());
                Err(Exit(0))
            }
            Kind::Flag => {
                self.parsed.flags.insert(a.dest);
                Ok(())
            }
            Kind::Value | Kind::Positional => {
                let v = values.into_iter().next().unwrap_or_default();
                if a.dest == "offset" {
                    match offset_value(&v) {
                        Some(x) => self.parsed.offset = Some(x),
                        None => {
                            return Err(self.fail(
                                io,
                                Some(i),
                                &format!("invalid _offset value: {}", py::repr(&v)),
                            ))
                        }
                    }
                }
                self.parsed.values.insert(a.dest, v);
                Ok(())
            }
        }
    }

    /// `_match_argument`: how many of the strings after an option it takes.
    fn match_argument(&self, i: usize, pattern: &[char], io: &mut Io) -> Result<usize, Exit> {
        if !self.parser.acts[i].takes_value() {
            return Ok(0);
        }
        if pattern.first() == Some(&'A') {
            Ok(1)
        } else {
            Err(self.fail(io, Some(i), "expected one argument"))
        }
    }

    fn consume_optional(
        &mut self,
        start: usize,
        tuples: &[OptTuple],
        io: &mut Io,
    ) -> Result<usize, Exit> {
        if tuples.len() > 1 {
            let opts: Vec<&str> = tuples.iter().map(|t| t.opt.as_str()).collect();
            return Err(self.fail(
                io,
                None,
                &format!(
                    "ambiguous option: {} could match {}",
                    self.args[start],
                    opts.join(", ")
                ),
            ));
        }
        let OptTuple {
            mut act,
            mut opt,
            mut sep,
            mut explicit,
        } = tuples[0].clone();
        let mut taken: Vec<(usize, Vec<String>)> = Vec::new();
        let stop;
        loop {
            let Some(a) = act else {
                self.extras.push(self.args[start].clone());
                return Ok(start + 1);
            };
            if let Some(ex) = explicit.clone() {
                let count = self.match_argument(a, &['A'], io)?;
                let second = opt.chars().nth(1).unwrap_or('\0');
                if count == 0 && second != '-' && !ex.is_empty() {
                    if sep.as_deref().is_some_and(|s| !s.is_empty()) || ex.starts_with('-') {
                        return Err(self.fail(
                            io,
                            Some(a),
                            &format!("ignored explicit argument {}", py::repr(&ex)),
                        ));
                    }
                    taken.push((a, Vec::new()));
                    let ch = opt.chars().next().unwrap();
                    let first = ex.chars().next().unwrap();
                    opt = format!("{ch}{first}");
                    match self.parser.options().iter().find(|(o, _)| *o == opt) {
                        Some((_, i)) => {
                            act = Some(*i);
                            let rest = py::tail(&ex, 1).to_string();
                            if rest.is_empty() {
                                sep = None;
                                explicit = None;
                            } else if let Some(r) = rest.strip_prefix('=') {
                                sep = Some("=".into());
                                explicit = Some(r.to_string());
                            } else {
                                sep = Some(String::new());
                                explicit = Some(rest);
                            }
                        }
                        None => {
                            self.extras.push(format!("{ch}{ex}"));
                            stop = start + 1;
                            break;
                        }
                    }
                } else if count == 1 {
                    stop = start + 1;
                    taken.push((a, vec![ex]));
                    break;
                } else {
                    return Err(self.fail(
                        io,
                        Some(a),
                        &format!("ignored explicit argument {}", py::repr(&ex)),
                    ));
                }
            } else {
                let s = start + 1;
                let count = self.match_argument(a, &self.pattern[s..], io)?;
                stop = s + count;
                taken.push((a, self.args[s..stop].to_vec()));
                break;
            }
        }
        for (a, values) in taken {
            self.take_action(a, values, io)?;
        }
        Ok(stop)
    }

    fn consume_positionals(&mut self, mut start: usize, io: &mut Io) -> Result<usize, Exit> {
        // _match_arguments_partial: as many positionals as match, each -*A-*
        let sel = &self.pattern[start..];
        let mut counts: Vec<usize> = Vec::new();
        for n in (1..=self.positionals.len()).rev() {
            let mut p = 0;
            let mut got = Vec::new();
            for _ in 0..n {
                let g0 = p;
                while sel.get(p) == Some(&'-') {
                    p += 1;
                }
                if sel.get(p) != Some(&'A') {
                    break;
                }
                p += 1;
                while sel.get(p) == Some(&'-') {
                    p += 1;
                }
                got.push(p - g0);
            }
            if got.len() == n {
                if p < sel.len() && sel[p] == 'O' {
                    while got.last() == Some(&0) {
                        got.pop();
                    }
                }
                counts = got;
                break;
            }
        }
        let acts: Vec<usize> = self.positionals.drain(..counts.len()).collect();
        for (a, count) in acts.into_iter().zip(counts) {
            let mut values: Vec<String> = self.args[start..start + count].to_vec();
            if self.pattern[start..start + count].contains(&'-') {
                if let Some(k) = values.iter().position(|v| v == "--") {
                    values.remove(k);
                }
            }
            start += count;
            self.take_action(a, values, io)?;
        }
        Ok(start)
    }
}

// -- the commands ------------------------------------------------------------------

fn crash(io: &mut Io, e: &Error) -> i32 {
    // Python stops with a traceback; its last line is the exception
    let last = match e {
        Error::Uncaught { kind, message } => format!("{kind}: {message}"),
        Error::Value(m) => format!("ValueError: {m}"),
        Error::Caption(m) => format!("dvdcc.errors.CaptionError: {m}"),
        Error::Os { .. } => format!("OSError: {e}"),
    };
    let _ = write!(
        io.err,
        "Traceback (most recent call last):\n  (dvdcc in Rust: no Python frames)\n{last}\n"
    );
    1
}

fn check_main(args: &[String], io: &mut Io) -> i32 {
    let p = check_parser();
    let parsed = match p.parse(args, io) {
        Ok(v) => v,
        Err(Exit(code)) => return code,
    };
    let path = parsed.values["subtitles"].clone();
    if path.to_lowercase().ends_with(".scc") {
        let _ = writeln!(
            io.err,
            "dvdcc: {path} is a Scenarist file: its caption bytes are sent as they are, so there is nothing to check"
        );
        return 1;
    }
    let cues = match subtitles::load_subtitles(&path, "NTSC") {
        Ok(c) => c,
        Err(Error::Caption(m)) => {
            let _ = writeln!(io.err, "dvdcc: {m}");
            return 1;
        }
        Err(e @ Error::Os { .. }) => {
            let _ = writeln!(io.err, "dvdcc: {e}");
            return 1;
        }
        Err(e) => return crash(io, &e),
    };
    let problems = match captions::check(&cues) {
        Ok(p) => p,
        Err(e) => return crash(io, &e),
    };
    let bad = problems.iter().map(|p| p.cue).collect::<HashSet<_>>().len();
    if parsed.flags.contains("json") {
        let report = Json::Obj(vec![
            ("file".into(), Json::Str(path.clone())),
            ("cues".into(), Json::Int(cues.len() as i64)),
            ("cues_not_as_written".into(), Json::Int(bad as i64)),
            (
                "limits".into(),
                Json::Obj(vec![
                    ("columns".into(), Json::Int(captions::COLUMNS as i64)),
                    ("rows".into(), Json::Int(captions::ROWS as i64)),
                    ("mode".into(), Json::Str("pop-on".into())),
                ]),
            ),
            (
                "problems".into(),
                Json::List(problems.iter().map(captions::Problem::to_json).collect()),
            ),
        ]);
        let _ = writeln!(io.out, "{}", py::json_dumps(&report, false));
        return 0;
    }
    for pr in &problems {
        let _ = writeln!(io.out, "{path}: {}", pr.message);
    }
    if bad > 0 {
        let _ = writeln!(
            io.out,
            "{path}: {bad} of {} cue(s) cannot be carried as written",
            cues.len()
        );
    } else {
        let _ = writeln!(
            io.out,
            "{path}: all {} cue(s) fit closed captions",
            cues.len()
        );
    }
    0
}

/// `shutil.copyfile(src, dst)`.
fn copyfile(src: &str, dst: &str) -> Result<(), Error> {
    use std::path::Path;
    if let (Ok(a), Ok(b)) = (std::fs::metadata(src), std::fs::metadata(dst)) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if a.dev() == b.dev() && a.ino() == b.ino() {
                return Err(Error::os_bare()); // SameFileError
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (a, b);
            if std::fs::canonicalize(src).ok() == std::fs::canonicalize(dst).ok() {
                return Err(Error::os_bare());
            }
        }
    }
    #[cfg(unix)]
    for f in [src, dst] {
        use std::os::unix::fs::FileTypeExt;
        if std::fs::metadata(f).is_ok_and(|m| m.file_type().is_fifo()) {
            return Err(Error::os_bare()); // SpecialFileError
        }
    }
    let mut fin = File::open(src).map_err(|e| Error::os(src, &e))?;
    if fin.metadata().is_ok_and(|m| m.is_dir()) {
        return Err(Error::os(src, &std::io::Error::from_raw_os_error(21)));
    }
    let mut fout = File::create(dst).map_err(|e| {
        if e.raw_os_error() == Some(21) && !Path::new(dst).exists() {
            Error::os_bare() // "Directory does not exist"
        } else {
            Error::os(dst, &e)
        }
    })?;
    std::io::copy(&mut fin, &mut fout).map_err(|e| Error::os(dst, &e))?;
    Ok(())
}

fn captions_main(args: &[String], io: &mut Io) -> i32 {
    let p = main_parser();
    let parsed = match p.parse(args, io) {
        Ok(v) => v,
        Err(Exit(code)) => return code,
    };
    let video = parsed.values["video"].clone();
    let caps = parsed.values["captions"].clone();
    let output = parsed.values.get("output").cloned().unwrap_or_default();
    let offset = parsed.offset.unwrap_or(0.0);
    let position = if parsed.flags.contains("top") {
        Position::Top
    } else {
        Position::Bottom
    };
    let run = || -> Result<(String, i64, Vec<String>), Error> {
        let (schedule, notes) = captions::load(&caps, offset, position, "NTSC")?;
        let target = if output.is_empty() {
            video.clone()
        } else {
            output.clone()
        };
        if !output.is_empty() {
            copyfile(&video, &output)?;
        }
        let frames = captions::inject_file(&target, &schedule)?;
        Ok((target, frames, notes))
    };
    match run() {
        Ok((target, frames, notes)) => {
            for n in notes {
                let _ = writeln!(io.err, "dvdcc: note: {n}");
            }
            let _ = writeln!(io.out, "{target}: captions over {frames} frames");
            0
        }
        Err(e @ (Error::Caption(_) | Error::Value(_) | Error::Os { .. })) => {
            let _ = writeln!(io.err, "dvdcc: {e}");
            1
        }
        Err(e) => crash(io, &e),
    }
}

/// Run the command line on `args` (without the program name), writing to
/// `out` and `err`. Returns the exit status.
pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut io = Io { out, err };
    if args == ["contract"] || args == ["contract", "--json"] {
        let _ = writeln!(io.out, "{}", py::json_dumps(&contract::contract(), true));
        return 0;
    }
    if args.first().map(String::as_str) == Some("check") {
        return check_main(&args[1..], &mut io);
    }
    captions_main(args, &mut io)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_str(args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&args, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn help_at_80_columns() {
        let p = main_parser();
        assert_eq!(
            p.help(78),
            "usage: dvdcc [-h] [--version] [-o OUTPUT] [--offset OFFSET] [--top]\n             video captions\n\n\
             Put line-21 closed captions (CEA-608, CC1) into the MPEG-2 video of a DVD\n\
             (29.97 fps NTSC), without re-encoding it.\n\n\
             positional arguments:\n  video                an MPEG-2 video elementary stream (.m2v)\n\
             \x20 captions             a Scenarist .scc file, or subtitles: .srt, .vtt, .ass,\n\
             \x20                      .txt (text script)\n\n\
             options:\n  -h, --help           show this help message and exit\n\
             \x20 --version            show program's version number and exit\n\
             \x20 -o, --output OUTPUT  write here (default: change the video in place)\n\
             \x20 --offset OFFSET      taken off every time: seconds, or a timecode such as\n\
             \x20                      01;00;00;00\n\
             \x20 --top                subtitles' captions at the top\n"
        );
    }

    #[test]
    fn argument_errors() {
        let (code, out, err) = run_str(&[]);
        assert_eq!((code, out.as_str()), (2, ""));
        assert!(
            err.ends_with("dvdcc: error: the following arguments are required: video, captions\n"),
            "{err}"
        );
        let (code, _, err) = run_str(&["a", "b", "--o", "x"]);
        assert_eq!(code, 2);
        assert!(
            err.ends_with("ambiguous option: --o could match --output, --offset\n"),
            "{err}"
        );
        let (code, _, err) = run_str(&["a", "b", "--offset", "soon"]);
        assert_eq!(code, 2);
        assert!(
            err.ends_with("argument --offset: invalid _offset value: 'soon'\n"),
            "{err}"
        );
        let (code, _, err) = run_str(&["check", "a", "b"]);
        assert_eq!(code, 2);
        assert!(
            err.ends_with("dvdcc check: error: unrecognized arguments: b\n"),
            "{err}"
        );
        let (code, out, _) = run_str(&["--version"]);
        assert_eq!((code, out), (0, format!("dvdcc {}\n", crate::VERSION)));
    }

    #[test]
    fn bad_files() {
        let (code, _, err) = run_str(&["nothing.m2v", "nothing.scc"]);
        assert_eq!(code, 1);
        assert_eq!(err, "dvdcc: nothing.scc: No such file or directory\n");
        let (code, _, err) = run_str(&["check", "x.scc"]);
        assert_eq!(code, 1);
        assert!(err.starts_with("dvdcc: x.scc is a Scenarist file"));
    }
}
