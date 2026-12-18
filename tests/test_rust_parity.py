"""The Rust implementation (rust/) against the Python one, byte for byte.

The test builds the Rust command with cargo, then runs it and the Python
command (`python -m dvdcc`) on the same command lines, each in its own copy
of the same folder, and compares everything they give back: the exit status,
standard output and standard error as bytes, and every file in the folder
afterwards (the captioned video, the copy made with -o, a .cc file left by an
error). The inputs cover what the other tests exercise and more: every
subtitle format and encoding, Scenarist files, offsets, the limits report,
late captions, argument errors, broken files and streams, a long stream read
in pieces, and a sweep of a few thousand random times (fixed seed) to catch
any difference in rounding.

Where Python stops with a traceback (an exception dvdcc does not catch), the
Rust command prints a stand-in; there only the traceback's last line (the
exception) is compared, with everything else.

argparse's help text changed in Python 3.13 (`-o, --output OUTPUT`); the
Rust command prints 3.13's, so help is compared on 3.13 only. The test is
skipped only when cargo is not installed; CI installs it.
"""

import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "tests" / "fixtures"
CARGO = shutil.which("cargo")
PY313 = sys.version_info[:2] == (3, 13)
FPS = 30000 / 1001

BIN = None


def setUpModule():
    global BIN
    if not CARGO:
        return
    out = subprocess.run([CARGO, "build", "--release", "--manifest-path", str(ROOT / "rust" / "Cargo.toml"),
                          "--message-format=json-render-diagnostics"],
                         capture_output=True, text=True)
    if out.returncode:
        raise RuntimeError("cargo build failed:\n" + out.stderr)
    for line in out.stdout.splitlines():
        msg = json.loads(line)
        if (msg.get("reason") == "compiler-artifact" and msg.get("executable")
                and msg["target"]["name"] == "dvdcc"):
            BIN = msg["executable"]
    if not BIN:
        raise RuntimeError("cargo built no dvdcc executable")


# -- inputs ---------------------------------------------------------------------------

def stream(gops, pictures=15, payload=40, seed=1, sequence=True):
    """An MPEG-2 elementary stream as far as dvdcc reads one: GOP headers
    and picture start codes (with slices of random bytes between them)."""
    rng = random.Random(seed)
    out = bytearray()
    if sequence:
        out += b"\0\0\1\xb3" + bytes([0x2D, 0x01, 0xE0, 0x24, 0x0F, 0xFF, 0xE0, 0xA0])
    for g in range(gops):
        out += b"\0\0\1\xb8" + bytes([0x00, 0x08, g & 0xFF, 0x40])
        for p in range(pictures):
            out += b"\0\0\1\x00" + bytes([p >> 2, (p & 3) << 6 | 0x0F, 0xFF, 0xF8])
            out += b"\0\0\1\x01" + bytes(rng.randrange(1, 256) for _ in range(payload))
    out += b"\0\0\1\xb7"
    return bytes(out)


VIDEO = stream(24)          # 360 frames, 12 seconds
LONG_VIDEO = stream(3600, payload=12, seed=2)    # 54000 frames, 30 minutes

SRT_CRLF = ("\ufeff1\r\n00:00:01,000 --> 00:00:04,000\r\n<i>Hello</i> there\r\nsecond line\r\n\r\n"
            "2\r\n00:00:03.500 --> 00:00:06,25\r\n{\\an8}Overlapping cue\r\n\r\n"
            "3\r\n00:00:07,000 --> 00:00:07,000\r\nzero length is dropped\r\n\r\n"
            "4\r\n00:01:02,5 --> 00:01:03,000\r\n\r\n")

SRT_STYLES = ("1\n00:00:00,500 --> 00:00:02,000\n<font color=\"#ffff00\">Yellow</font> and {\\an8}top\n\n"
              "2\n00:00:02,100 --> 00:00:03,000\n<FONT size=2 COLOR = \"#00ff7f\">case</FONT>\n\n"
              "3\n00:00:03,100 --> 00:00:04,000\n{\\a6}legacy top {\\c&HFF8000&}blue\n\n"
              "4\n00:00:04,100 --> 00:00:05,000\n{\\an2}{\\1c&H00FF00}green bottom\n\n"
              "5\n00:00:05,100 --> 00:00:06,000\nUnclosed <b tag and {\\no close\n\n"
              "6\n00:00:06,100 --> 00:00:07,500\n"
              "a line well past thirty-two characters, wrapped onto rows\n"
              "Supercalifragilisticexpialidociousandmorebesides\none\ntwo\nthree\n\n"
              "7\n00:00:07,600 --> 00:00:08,000\nAño ñ é í ó ú ç ÷ Ñ █ á — “quoted” ♪ 50% * ^_`{|}~ \\\n\n"
              "8\n00:00:08,100 --> 00:00:09,000\n\u3000全角\u3000スペース\u00a0nbsp\tand tab\n")

VTT = ("WEBVTT - demo\n\nNOTE a comment\n\nSTYLE\n::cue { color: red }\n\n"
       "intro\n00:01.000 --> 00:02.500 line:0 align:center\n<b>Top</b>\n\n"
       "c2\n00:02.600 --> 00:03.000 line:90%\nBottom &amp; &lt;b&gt; &copy; &ampx &notit; &#65;&#x42; "
       "&#0; &#128; &#x110000; &#xD800; &bogus; &\n\n"
       "c3\n00:03.100 --> 00:04.000 line:10.5%\n<c.yellow>styled</c> <v Ann>voice</v>\n\n"
       "c4\n00:04.100 --> 00:05.000 vertical:rl\n<ruby>漢字<rt>かんじ</rt></ruby>\n\n"
       "c5\n00:05.100 --> 00:06.000 xvertical:lr line:-1\n"
       "<ruby>Tokyo<rp>(</rp><rt>TOH-kyoh</rt><rp>)</rp></ruby> <rtc>kept</rtc>\n\n"
       "c6\n00:06.100 --> 00:07.000 vertical:lrx line:5\nnot vertical\n\n"
       "01:00:03.000 --> 01:00:04.000\nAn hour in\n")

ASS = ("[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n"
       "Format: Name, Fontname, Fontsize, PrimaryColour, Bold, Alignment\n"
       "Style: Default,Arial,20,&H00FFFFFF,0,2\nStyle: Sign,Arial,20,&H0000FFFF,0,8\n"
       "Style: Empty,Arial,20,&HFF,0,\n\n"
       "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
       "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line, with comma\\Nsecond\n"
       "Dialogue: 0,0:00:03.00,0:00:04.50,Sign,,0,0,0,,{\\c&H0000FF&}Red sign\n"
       "Dialogue: 0,0:00:05.5,0:00:06.123,Empty,,0,0,0,,hard\\hspace\\nsoft break {\\an7}top\n"
       "Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,ignored\n")

SCRIPT = ("1 00;00;02;02 00;00;03;15 The cat never came back.\n"
          "She just walked away.\n"
          "2 00;00;05;18 00;00;09;20 I hope she's all right.\n"
          "She always looked out the window with a special kind of longing.\n"
          "3\t0:0:10:0\t0:0:11:15\n\nOnly below\n"
          "4 00:00:11.500 00:00:11,900 Milliseconds\n")

SCRIPT_HOUR = ("1 01;00;00;15 01;00;01;15 At the start of the hour\n"
               "2 00;59;59;00 01;00;00;10 Before it: gone or cut\n"
               "3 01;00;02;02 01;00;04;00 Third\n")

SCC = ("Scenarist_SCC V1.0\n\n00:00:01:00\t9420 9420 94ae 94ae 94e0 94e0 4fcb 942f 942f\n\n"
       "00:00:04:00\t942c 942c\n\n00:00:04;00\t9420\n\n00:00:05.10   94209420 94ae\n")


def srt(cues):
    out = []
    for n, (a, b, text) in enumerate(cues, 1):
        out.append(f"{n}\n{stamp(a)} --> {stamp(b)}\n{text}\n")
    return "\n".join(out)


def stamp(ms):
    return f"{ms // 3600000:02d}:{ms // 60000 % 60:02d}:{ms // 1000 % 60:02d},{ms % 1000:03d}"


class Case:
    def __init__(self, argv, files=None, video="v.m2v", env=None, help_text=False):
        self.argv = argv
        self.files = dict(files or {})
        if video:
            self.files.setdefault(video, VIDEO)
        self.env = env or {}
        self.help_text = help_text


def text(s, enc="utf-8"):
    return s.encode(enc)


def cases():
    """(name, Case) for everything the two commands must agree on."""
    fx = {p.name: p.read_bytes() for p in FIXTURES.iterdir()}
    yield "srt fixture, in place", Case(["v.m2v", "s.srt"], {"s.srt": fx["subtitle_skill.srt"]})
    yield "vtt fixture, -o", Case(["v.m2v", "s.vtt", "-o", "out.m2v"], {"s.vtt": fx["subtitle_skill.vtt"]})
    for name in ("subtitle_skill.srt", "subtitle_skill.vtt"):
        yield f"check {name}", Case(["check", name], {name: fx[name]}, video=None)
        yield f"check --json {name}", Case(["check", "--json", name], {name: fx[name]}, video=None)
    yield "srt crlf bom, --top", Case(["v.m2v", "s.srt", "--top"], {"s.srt": text(SRT_CRLF)})
    yield "srt styles", Case(["v.m2v", "s.srt"], {"s.srt": text(SRT_STYLES)})
    yield "check srt styles", Case(["check", "s.srt"], {"s.srt": text(SRT_STYLES)}, video=None)
    yield "check --json srt styles", Case(["check", "s.srt", "--json"], {"s.srt": text(SRT_STYLES)}, video=None)
    yield "vtt", Case(["v.m2v", "s.vtt"], {"s.vtt": text(VTT)})
    yield "check --json vtt", Case(["check", "--json", "s.vtt"], {"s.vtt": text(VTT)}, video=None)
    yield "ass", Case(["v.m2v", "s.ass", "-o", "o.m2v"], {"s.ass": text(ASS)})
    yield "ssa, check --json", Case(["check", "s.ssa", "--json"], {"s.ssa": text(ASS)}, video=None)
    yield "text script", Case(["v.m2v", "s.txt"], {"s.txt": text(SCRIPT)})
    yield "check --json text script", Case(["check", "--json", "s.txt"], {"s.txt": text(SCRIPT)}, video=None)
    yield "text script, offset timecode", Case(["v.m2v", "s.txt", "--offset", "01;00;00;00"],
                                               {"s.txt": text(SCRIPT_HOUR)})
    yield "text script, offset seconds", Case(["v.m2v", "s.txt", "--offset=3599.9375"], {"s.txt": text(SCRIPT_HOUR)})
    yield "text script, offset non-drop", Case(["v.m2v", "s.txt", "--offset", " 01:00:00:00 "],
                                               {"s.txt": text(SCRIPT_HOUR)})
    for enc in ("utf-16", "utf-16-le", "utf-16-be", "utf-8-sig", "cp932"):
        yield f"text script {enc}", Case(["v.m2v", "s.txt"], {"s.txt": text(SCRIPT + "5 00;00;12;00 00;00;13;00 日本語\n", enc)})
        yield f"srt {enc}", Case(["check", "--json", "s.srt"],
                                 {"s.srt": text("1\r\n00:00:01,000 --> 00:00:02,000\r\n日本語の字幕\r\n", enc)}, video=None)
    yield "srt latin-1", Case(["check", "--json", "s.srt"],
                              {"s.srt": b"1\n00:00:01,000 --> 00:00:02,000\nCaf\xe9 \x81 \x85 \xa0x\n"}, video=None)
    yield "srt utf-16 odd length", Case(["check", "s.srt"], {"s.srt": b"\xff\xfe1\x00\n"}, video=None)
    yield "srt utf-16 lone surrogate", Case(["check", "s.srt"], {"s.srt": b"\xff\xfe\x00\xd8a\x00"}, video=None)
    yield "unknown extension read as srt", Case(["v.m2v", "s.sub"], {"s.sub": fx["subtitle_skill.srt"]})
    yield "upper-case extension", Case(["v.m2v", "S.SRT"], {"S.SRT": fx["subtitle_skill.srt"]})
    yield "no extension", Case(["check", "subs"], {"subs": fx["subtitle_skill.srt"]}, video=None)
    yield "dotted name", Case(["check", ".srt"], {".srt": fx["subtitle_skill.srt"]}, video=None)

    # Scenarist files
    yield "scc", Case(["v.m2v", "c.scc"], {"c.scc": text(SCC)})
    yield "scc upper-case, crlf, bom", Case(["v.m2v", "C.SCC"], {"C.SCC": text("\ufeff" + SCC.replace("\n", "\r\n"))})
    for off in ("0.5", "-1", "1e1", "1_0", "00:00:00;15", "-0", "+.25"):
        yield f"scc offset {off}", Case(["v.m2v", "c.scc", "--offset", off], {"c.scc": text(SCC)})
    yield "scc offset nan", Case(["v.m2v", "c.scc", "--offset", "nan"], {"c.scc": text(SCC)})
    yield "scc offset inf (Python: traceback)", Case(["v.m2v", "c.scc", "--offset", "inf"], {"c.scc": text(SCC)})
    yield "srt offset nan", Case(["v.m2v", "s.srt", "--offset", "NaN"], {"s.srt": fx["subtitle_skill.srt"]})
    yield "srt offset -inf (Python: traceback)", Case(["v.m2v", "s.srt", "--offset=-inf"],
                                                       {"s.srt": fx["subtitle_skill.srt"]})
    yield "srt offset unicode digits", Case(["v.m2v", "s.srt", "--offset", "\u0661\uff0e\u0665"],
                                            {"s.srt": fx["subtitle_skill.srt"]})
    yield "scc wide word", Case(["v.m2v", "c.scc"], {"c.scc": text("Scenarist_SCC V1.0\n00:00:01:00 9420942094ae1234\n")})
    yield "scc word past a byte", Case(["v.m2v", "c.scc"], {"c.scc": text("Scenarist_SCC V1.0\n00:00:01:00 942094201\n")})
    yield "scc word past a byte, written", Case(["v.m2v", "c.scc"],
                                                {"c.scc": text("Scenarist_SCC V1.0\n00:00:01:00 94209420ab12\n")})
    yield "scc no header", Case(["v.m2v", "c.scc"], {"c.scc": text("00:00:01:00 9420\n")})
    yield "scc empty", Case(["v.m2v", "c.scc"], {"c.scc": b""})
    yield "scc bad line", Case(["v.m2v", "c.scc"], {"c.scc": text("Scenarist_SCC V1.0\n\n\n00:00:01:00 942\n")})
    yield "scc minutes", Case(["v.m2v", "c.scc"], {"c.scc": text("Scenarist_SCC V1.0\n00:61:00:00 9420\n")})
    yield "scc frame 30", Case(["v.m2v", "c.scc"], {"c.scc": text("Scenarist_SCC V1.0\n00:00:01.30 9420\n")})
    yield "scc unicode digits", Case(["v.m2v", "c.scc"], {"c.scc": text("Scenarist_SCC V1.0\n\uff10\uff10:00:01:00 9420\n")})
    yield "scc invalid utf-8", Case(["v.m2v", "c.scc"], {"c.scc": b"Scenarist_SCC V1.0\n\xff00:00:01:00 9420\n"})
    yield "check scc", Case(["check", "c.SCC"], {"c.SCC": text(SCC)}, video=None)

    # the limits, late captions
    long_rows = "\n".join(["x" * 32] * 4)
    late = srt([(1000, 1100, "a"), (1200, 3000, long_rows), (3050, 3100, long_rows),
                (3150, 5000, long_rows + "\nfifth row\nsixth"), (9000, 9500, "y" * 40)])
    yield "late captions", Case(["v.m2v", "s.srt"], {"s.srt": text(late)})
    yield "check late captions", Case(["check", "--json", "s.srt"], {"s.srt": text(late)}, video=None)
    many = "\n".join(f"{n}" for n in range(1, 20))
    yield "many characters", Case(["check", "s.srt"],
                                  {"s.srt": text(srt([(0, 900, "日本語の字幕です、かなりの文字が並びます"),
                                                      (1000, 2000, many)]))}, video=None)

    # text-script errors and pictures
    for name, body in (("backwards", "1 00;00;03;00 00;00;02;00 Backwards\n"),
                       ("junk", "Just some notes\twith a tab and 'quotes' \u200b\U0001F600 and more past forty\n"),
                       ("blank", "\n\n"),
                       ("frame 30", "1 00;00;01;30 00;00;02;00 x\n"),
                       ("pal frame", "1 00:00:01:29 00:00:02:00 x\n"),
                       ("seconds 60", "1 00:00:60:00 00:01:02:00 x\n"),
                       ("double bom", "\ufeff1 00;00;01;00 00;00;02;00 x\n"),
                       ("ideographic space", "1 00;00;01;00\u300000;00;02;00 x\n"),
                       ("missing picture", "1 00;00;01;00 00;00;02;00 sub0001.png\n"),
                       ("picture", "1 00;00;01;00 00;00;02;00 pics/sub0001.PNG\n2 00;00;03;00 00;00;04;00 Text\n"),
                       ("picture dotless i", "1 00;00;01;00 00;00;02;00 pics/a.tıf\n")):
        files = {"s.txt": text(body), "pics/sub0001.PNG": b"\x89PNG", "pics/a.tıf": b"II*"}
        yield f"text script {name}", Case(["v.m2v", "s.txt"], files)
        yield f"check text script {name}", Case(["check", "--json", "s.txt"], files, video=None)

    # dvdcc#16/#20: ruby readings that span lines, pictures reported as "image"
    ruby_srt = ("1\n00:00:01,000 --> 00:00:02,000\n<ruby>漢字<rt>かん\nじ</rt></ruby> kanji\nnext\n\n"
                "2\n00:00:03,000 --> 00:00:04,000\nTokyo<rp>\n(</rp><rt>TOH-\nkyoh</rt><rp>)\n</rp> x\n\n"
                "3\n00:00:05,000 --> 00:00:06,000\n<rt>only\na\nreading</rt>\n\n"
                "4\n00:00:07,000 --> 00:00:08,000\n<rt>open, never closed\nstays\n")
    ruby_vtt = ("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<ruby>Tokyo<rt>TOH-\nkyoh</rt></ruby>\nline two\n\n"
                "00:00:03.000 --> 00:00:04.000 vertical:rl\n<ruby>漢<rt>か\nん</rt>字</ruby> &amp;\n")
    for name, files in (("srt", {"s.srt": text(ruby_srt)}), ("vtt", {"s.vtt": text(ruby_vtt)})):
        sub = next(iter(files))
        yield f"ruby across lines {name}", Case(["v.m2v", sub], files)
        yield f"check ruby across lines {name}", Case(["check", sub], files, video=None)
        yield f"check --json ruby across lines {name}", Case(["check", "--json", sub], files, video=None)
    pictures = {"s.txt": text("1 00;00;01;00 00;00;02;00 pics/sub0001.png\n2 00;00;03;00 00;00;04;00 Text\n"
                              "3 00;00;05;00 00;00;06;00 pics/sub0002.png\n"),
                "pics/sub0001.png": b"\x89PNG", "pics/sub0002.png": b"\x89PNG"}
    yield "check pictures", Case(["check", "s.txt"], pictures, video=None)
    yield "check --json pictures", Case(["check", "--json", "s.txt"], pictures, video=None)
    yield "captions with pictures", Case(["v.m2v", "s.txt", "-o", "o.m2v"], pictures)

    # broken subtitle files
    for name, ext, body in (("bad timing", "srt", "1\n00:00:01 --> soon\ntext\n"),
                            ("bad timing repr", "srt", "1\n12:00 --> x\t'\"\x7f\u200b\u3042\U0001F600\\\n"),
                            ("not vtt", "vtt", "1\n00:00:01,000 --> 00:00:02,000\nnot vtt\n"),
                            ("ass alignment", "ass", "[V4+ Styles]\nFormat: Name, Alignment\nStyle: A, abc\n"),
                            ("ass alignment long", "ass", "[V4+ Styles]\nFormat: Name, Alignment\nStyle: A, " + "x" * 300 + "\n"),
                            ("ass alignment unicode", "ass", "[V4+ Styles]\nFormat: Name, Alignment\nStyle: A, \uff18\n"
                             "[Events]\nFormat: Start, End, Style, Text\nDialogue: 0:00:01.00,0:00:02.00,A,top\n"),
                            ("ass bad dialogue", "ass", "[Events]\nFormat: Start, End, Text\nDialogue: soon, later, x\n"),
                            ("ass no start", "ass", "[Events]\nFormat: Layer, End, Text\nDialogue: 0, 0:00:01.00, x\n"),
                            ("ass no events", "ass", "[Script Info]\nTitle: x\n"),
                            ("empty srt", "srt", ""),
                            ("blank srt", "srt", "\n \n\t\n")):
        yield f"{name}", Case(["v.m2v", f"s.{ext}"], {f"s.{ext}": text(body)})
        yield f"check {name}", Case(["check", f"s.{ext}"], {f"s.{ext}": text(body)}, video=None)

    # files that are not there or not files
    yield "missing captions", Case(["v.m2v", "nothing.srt"])
    yield "missing scc", Case(["v.m2v", "nothing.scc"])
    yield "captions a folder", Case(["v.m2v", "d.srt"], {"d.srt/x": b""})
    yield "check missing", Case(["check", "nothing.srt"], video=None)
    yield "check a folder", Case(["check", "d"], {"d/x": b""}, video=None)
    yield "missing video", Case(["nothing.m2v", "s.srt"], {"s.srt": fx["subtitle_skill.srt"]}, video=None)
    yield "missing video, -o", Case(["nothing.m2v", "s.srt", "-o", "o.m2v"], {"s.srt": fx["subtitle_skill.srt"]},
                                    video=None)
    yield "video a folder", Case(["d", "s.srt"], {"s.srt": fx["subtitle_skill.srt"], "d/x": b""}, video=None)
    yield "video a folder, -o", Case(["d", "s.srt", "-o", "o.m2v"], {"s.srt": fx["subtitle_skill.srt"], "d/x": b""},
                                     video=None)
    yield "output in a missing folder", Case(["v.m2v", "s.srt", "-o", "no/o.m2v"], {"s.srt": fx["subtitle_skill.srt"]})
    yield "output a folder", Case(["v.m2v", "s.srt", "-o", "d"], {"s.srt": fx["subtitle_skill.srt"], "d/x": b""})
    yield "output a missing folder", Case(["v.m2v", "s.srt", "-o", "nodir/"], {"s.srt": fx["subtitle_skill.srt"]})
    yield "output the video", Case(["v.m2v", "s.srt", "-o", "./v.m2v"], {"s.srt": fx["subtitle_skill.srt"]})
    yield "output empty: in place", Case(["v.m2v", "s.srt", "-o", ""], {"s.srt": fx["subtitle_skill.srt"]})

    # streams
    s = fx["subtitle_skill.srt"]
    yield "empty video", Case(["v.m2v", "s.srt"], {"s.srt": s, "v.m2v": b""})
    yield "no GOP", Case(["v.m2v", "s.srt"], {"s.srt": s, "v.m2v": b"\0\0\1\xb3abcdefgh\0\0\1\0xx"})
    yield "GOP of 32", Case(["v.m2v", "s.srt"], {"s.srt": s, "v.m2v": stream(3, pictures=32)})
    yield "GOP of 31", Case(["v.m2v", "s.srt"], {"s.srt": s, "v.m2v": stream(3, pictures=31)})
    yield "GOP header at the end", Case(["v.m2v", "s.srt"], {"s.srt": s, "v.m2v": stream(2) + b"\0\0\1\xb8\0\1"})
    yield "start code at the very end", Case(["v.m2v", "s.srt"], {"s.srt": s, "v.m2v": stream(2) + b"\0\0\1"})
    yield "GOP headers 4 apart", Case(["v.m2v", "s.srt"],
                                      {"s.srt": s, "v.m2v": b"\0\0\1\xb8\0\0\1\xb8\0\0\1\0abcd\0\0\1\0ab"})
    yield "overlapping start codes (Python: traceback)", Case(
        ["v.m2v", "s.srt"], {"s.srt": s, "v.m2v": b"\0\0\1\xb8\1\2\3\4\0\0\1\0\0\1\xb8\1\2\3\4\0\0\1\0x"})
    edge = bytearray(stream(1))
    edge += bytes(range(1, 256)) * ((1 << 20) // 255 + 1)
    del edge[(1 << 20) - 2:]
    yield "GOP header across the 1 MiB read", Case(["v.m2v", "s.srt"], {"s.srt": s, "v.m2v": bytes(edge) + stream(40)})
    del edge[-1]
    yield "GOP header across the 1 MiB read, by one", Case(["v.m2v", "s.srt"],
                                                           {"s.srt": s, "v.m2v": bytes(edge) + stream(40)})
    del edge[-1]
    yield "GOP header across the 1 MiB read, by two", Case(["v.m2v", "s.srt"],
                                                           {"s.srt": s, "v.m2v": bytes(edge) + stream(40)})
    longsubs = srt([(k * 900 + 500, k * 900 + 1300, f"Line {k}: some text that is long enough to wrap " * (k % 3 + 1))
                    for k in range(2000)])
    yield "long stream, long subtitles", Case(["v.m2v", "s.srt"], {"s.srt": text(longsubs), "v.m2v": LONG_VIDEO})

    # the contract and the command line itself
    yield "contract", Case(["contract"], video=None)
    yield "contract --json", Case(["contract", "--json"], video=None)
    yield "contract --bogus", Case(["contract", "--bogus"], video=None)
    yield "no arguments", Case([], video=None)
    yield "version", Case(["--version"], video=None)
    yield "version wins", Case(["--version", "--bogus", "x"], video=None)
    yield "check, no arguments", Case(["check"], video=None)
    yield "check --json only", Case(["check", "--json"], video=None)
    yield "check, two files", Case(["check", "a.srt", "b.srt"], video=None)
    yield "check --js (abbreviated)", Case(["check", "--js", "s.srt"], {"s.srt": s}, video=None)
    yield "check --json=1", Case(["check", "--json=1", "s.srt"], {"s.srt": s}, video=None)
    for argv in (["v.m2v"], ["v.m2v", "s.srt", "extra"], ["--o", "x", "v.m2v", "s.srt"],
                 ["v.m2v", "s.srt", "--offset"], ["v.m2v", "s.srt", "--offset", "soon"],
                 ["v.m2v", "s.srt", "--offset", "-1;00;00;00"], ["v.m2v", "s.srt", "--offset", "00;00;01;30"],
                 ["v.m2v", "s.srt", "--offset", "\t1 2"], ["--top=1", "v.m2v", "s.srt"], ["--top=", "v.m2v", "s.srt"],
                 ["--to", "v.m2v", "s.srt"], ["-oo.m2v", "v.m2v", "s.srt"], ["-o=o.m2v", "v.m2v", "s.srt"],
                 ["--out=o.m2v", "v.m2v", "s.srt"], ["v.m2v", "--top", "s.srt"], ["--bogus", "v.m2v", "s.srt"],
                 ["-x", "v.m2v", "s.srt"], ["-", "s.srt"], ["--", "v.m2v", "s.srt"], ["v.m2v", "--", "s.srt"],
                 ["v.m2v", "s.srt", "--", "--top"], ["v.m2v", "s.srt", "-o"], ["v.m2v", "s.srt", "-o", "--top"],
                 ["v.m2v", "s.srt", "-h=x"], ["v.m2v", "s.srt", "--offset", "-5"], ["v.m2v", "s.srt", "--offset=-.5"],
                 ["v.m2v", "s.srt", "--offset", "-5 "], ["v.m2v", "s.srt", "-o", "a", "-o", "o.m2v"],
                 ["v.m2v", "s.srt", "--offset", "1", "--offset", "bad"], ["contract", "x"]):
        yield "argv " + " ".join(argv), Case(argv, {"s.srt": s})
    for argv, env in ((["-h"], {}), (["--help"], {"COLUMNS": "40"}), (["--he"], {"COLUMNS": "120"}),
                      (["check", "-h"], {}), (["check", "--help"], {"COLUMNS": "30"}),
                      (["--top", "-hx", "v.m2v"], {}), (["-ho", "x"], {"COLUMNS": "20"}),
                      (["check", "--json", "-h"], {"COLUMNS": "1"}), (["--help"], {"COLUMNS": "abc"}),
                      (["--help"], {"COLUMNS": "200"}), ([], {"COLUMNS": "30"}), (["check"], {"COLUMNS": "15"})):
        yield f"help {' '.join(argv)} {env}", Case(argv, env=env, video=None, help_text=True)


def sweep_cases():
    """Random times (fixed seed), many near a frame's or a millisecond's
    half, through every place dvdcc rounds."""
    rng = random.Random(608)
    # SubRip: every cue reported (a '*' has no caption character), so its
    # start and end come back through round(t, 3) and the clock
    cues, t = [], 0
    for _ in range(1500):
        k = rng.randrange(0, 40)
        near_half = int((t // 1000 * FPS + k + 0.5) / FPS * 1000)
        a = rng.choice([near_half, near_half + 1, t + rng.randrange(1, 4000)])
        a = max(a, t)
        b = a + rng.randrange(40, 3000)
        cues.append((a, b, rng.choice(["*", "a*b", "x" * 33 + "*", "♪ *", "*\n" * 5])))
        t = a + rng.randrange(0, 2500)
    body = srt(cues)
    yield "sweep srt check --json", Case(["check", "--json", "s.srt"], {"s.srt": text(body)}, video=None)
    yield "sweep srt captions", Case(["v.m2v", "s.srt"], {"s.srt": text(body), "v.m2v": LONG_VIDEO})
    # text scripts: drop-frame, non-drop and millisecond times
    lines = []
    for n in range(1, 1201):
        h, m, s = rng.randrange(0, 3), rng.randrange(0, 60), rng.randrange(0, 59)
        f = rng.choice([15, 0, 1, 2, 29, rng.randrange(0, 30)])
        sep = rng.choice([";", ":"])
        start = f"{h:02d}{sep}{m:02d}{sep}{s:02d}{sep}{f:02d}"
        if rng.random() < 0.2:
            start = f"{h}:{m:02d}:{s:02d}.{rng.randrange(0, 1000):03d}"
        end = f"{h:02d}{sep}{m:02d}{sep}{s + 1:02d}{sep}{f:02d}"
        lines.append(f"{n} {start} {end} cue {n} *")
    script = "\n".join(lines) + "\n"
    yield "sweep text script check --json", Case(["check", "--json", "s.txt"], {"s.txt": text(script)}, video=None)
    yield "sweep text script captions", Case(["v.m2v", "s.txt"], {"s.txt": text(script), "v.m2v": LONG_VIDEO})
    # offsets: exact binary halves of a millisecond, near-halves of a frame
    for k in range(12):
        off = rng.choice([f"{rng.randrange(0, 4000) / 16:.4f}", f"{rng.random() * 10:.9f}",
                          f"{(rng.randrange(0, 300) + 0.5) / FPS!r}", f"{rng.randrange(0, 8)}.{rng.randrange(0, 10**6):06d}"])
        yield f"sweep offset {off}", Case(["v.m2v", "s.srt", "--offset", off], {"s.srt": text(body), "v.m2v": VIDEO})
        yield f"sweep scc offset {off}", Case(["v.m2v", "c.scc", "--offset", off], {"c.scc": text(SCC)})
    # Scenarist timecodes
    lines = ["Scenarist_SCC V1.0", ""]
    for _ in range(600):
        h, m, s, f = rng.randrange(0, 1), rng.randrange(0, 60), rng.randrange(0, 60), rng.randrange(0, 30)
        sep = rng.choice([":", ";", "."])
        lines.append(f"{h:02d}:{m:02d}:{s:02d}{sep}{f:02d}\t" + " ".join(
            f"{rng.randrange(0, 256):02x}{rng.randrange(0, 256):02x}" for _ in range(rng.randrange(1, 6))))
    yield "sweep scc", Case(["v.m2v", "c.scc"], {"c.scc": text("\n".join(lines)), "v.m2v": LONG_VIDEO})


# -- running ---------------------------------------------------------------------------

def snapshot(d):
    return {str(p.relative_to(d)): p.read_bytes() for p in sorted(d.rglob("*")) if p.is_file()}


def run(cmd, case, d):
    d.mkdir()
    for name, data in case.files.items():
        p = d / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
    env = {k: v for k, v in os.environ.items() if k not in ("COLUMNS", "LINES")}
    env.update(PYTHONPATH=str(ROOT), PYTHONIOENCODING="utf-8", PYTHONDONTWRITEBYTECODE="1", **case.env)
    t = time.perf_counter()
    r = subprocess.run(cmd + case.argv, cwd=d, env=env, capture_output=True, stdin=subprocess.DEVNULL)
    return r, snapshot(d), time.perf_counter() - t


@unittest.skipUnless(CARGO, "needs cargo (the Rust toolchain)")
class TestRustParity(unittest.TestCase):
    times = {"python": 0.0, "rust": 0.0}

    def compare(self, name, case):
        with tempfile.TemporaryDirectory(prefix="dvdcc-parity-") as tmp:
            py, py_files, py_t = run([sys.executable, "-m", "dvdcc"], case, Path(tmp) / "py")
            rs, rs_files, rs_t = run([BIN], case, Path(tmp) / "rs")
        self.times["python"] += py_t
        self.times["rust"] += rs_t
        if case.help_text and not PY313:
            # (argparse's help layout differs before 3.13; the rest must agree)
            self.assertEqual(rs.returncode, py.returncode, name)
            return
        self.assertEqual(rs.returncode, py.returncode, f"{name}: exit status\n{py.stderr!r}\n{rs.stderr!r}")
        self.assertEqual(rs.stdout, py.stdout, f"{name}: standard output")
        if py.stderr.startswith(b"Traceback (most recent call last):"):
            self.assertTrue(rs.stderr.startswith(b"Traceback (most recent call last):"), name)
            self.assertEqual(rs.stderr.splitlines()[-1], py.stderr.splitlines()[-1], f"{name}: the exception")
        else:
            self.assertEqual(rs.stderr, py.stderr, f"{name}: standard error")
        self.assertEqual(sorted(rs_files), sorted(py_files), f"{name}: the files")
        for f in py_files:
            self.assertTrue(rs_files[f] == py_files[f], f"{name}: {f} differs")

    def test_cases(self):
        n = 0
        for name, case in cases():
            with self.subTest(name):
                self.compare(name, case)
            n += 1
        self.assertGreater(n, 180)

    def test_random_sweep(self):
        for name, case in sweep_cases():
            with self.subTest(name):
                self.compare(name, case)

    @classmethod
    def tearDownClass(cls):
        print(f"\n(parity runs: python {cls.times['python']:.1f} s, rust {cls.times['rust']:.1f} s)",
              file=sys.stderr)


if __name__ == "__main__":
    unittest.main()
