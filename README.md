<p><img src="docs/images/logo/lockup-dark.svg" alt="dvdcc" height="56"></p>

# dvdcc

Put **line-21 closed captions** (CEA-608, CC1) into the MPEG-2 video of a
**DVD**, without re-encoding it. Pure Python, no dependencies.

* **From a Scenarist (.scc) file:** the byte pairs caption tools write are
  used as they are, from the frame of their timecode.
* **From subtitles** (SubRip, WebVTT, ASS / SSA, text scripts; UTF-8, UTF-16
  or Shift_JIS): each is sent as a pop-on caption.
  * It is loaded into the hidden memory before its time, shown at its start,
    and erased at its end.
  * Long lines are wrapped to 32 columns and 4 rows.
  * A caption with too much text to load in time is shown late, with a note.
* **Into the video:** the captions go into the stream as the DVD's GOP user
  data (`00 00 01 B2 'C' 'C' 01 F8`), one word pair per frame. This is the
  data a DVD player sends to line 21.

日本語の説明は [README.ja.md](README.ja.md) にあります。

## Why

Plenty of tools read DVD captions back, but very few put them in. ffmpeg
cannot embed .scc files. The open caption libraries that write CEA-608
target H.264 and HEVC (A/53 SEI), not the DVD's MPEG-2 user data.

## Install

```sh
pip install dvdcc
```

A release is made by the version: when the version in `pyproject.toml`
(and `dvdcc/__init__.py`) reaches `main` without a tag of its own,
`.github/workflows/release.yml` runs the tests, builds the package, makes
the GitHub release with its tag and publishes to PyPI (trusted publishing,
environment `pypi`). Merging the version bump is all it takes.

## Versions

1.0.0 is 0.2.2 with another number: [oncemore](https://github.com/kajisho5/oncemore)
makes its captions with it, and the Python package and the Rust crate write the
same bytes. It covers what this README describes: the functions, the command
line and `contract/contract.json`. From here on the first number goes up when a
change breaks a caller of these, or when the same input gives other bytes and no
fault was the reason.

## Use

```sh
dvdcc video.m2v captions.scc              # in place
dvdcc video.m2v subs.srt -o captioned.m2v --offset 01;00;00;00
dvdcc check subs.srt                      # what captions cannot carry as written, cue by cue
dvdcc contract --json                     # machine-readable contract (AI Video Production OS registry)
```

`contract/contract.json` is that contract committed as a file (the `contract --json` output,
unchanged), so any release's contract is `git show vX.Y.Z:contract/contract.json`, with nothing
installed or run. Regenerate it with `python contract/generate.py` after a contract change or a
version bump; a unit test fails when it is stale.

A pop-on caption holds 4 rows of 32 characters from the caption character
set. `dvdcc check` (or `--json`) names every cue that goes past that, and
what happens to it; a caption run sends every cue all the same and prints
the same lines as notes:

```text
$ dvdcc check tests/fixtures/subtitle_skill.srt
tests/fixtures/subtitle_skill.srt: cue 2 at 00:00:03.500: line 1 is 40 characters, a caption row holds 32: wrapped onto 2 rows
tests/fixtures/subtitle_skill.srt: cue 3 at 00:00:06.500: 8 character(s) have no closed-caption character and become spaces: 日本語の字幕です
tests/fixtures/subtitle_skill.srt: 2 of 4 cue(s) cannot be carried as written
```

```python
from dvdcc import captions

schedule, notes = captions.load("subs.srt")      # or a .scc; notes: what did not fit
frames = captions.inject_file("video.m2v", schedule)
```

Then mux and author the disc as usual. Tell the authoring tool that the
titleset has line-21 captions, so players that look find them. With
dvdauthor, that is `<video ... caption="field1"/>`.

A cue of an image script (a picture, not text) has nothing a caption can
carry: `dvdcc check` reports it with the kind `image` (since 0.2.2), and a
caption run notes it. Ruby readings (`<rt>`, `<rp>`) are left out of a
cue's text, also when one spans lines.

**Limits:**

* NTSC only, since line 21 belongs to the 525-line picture.
* 29.97 frames per second. Film with soft 3:2 pulldown counts its fields
  differently, so it is not supported.
* Field 1 (CC1) only.

## Tests

```sh
python -m unittest discover -s tests -t .
```

The tests cover:

* the caption bytes: parity, preamble address codes, the character set;
* pop-on timing and Scenarist parsing;
* the limits report: subtitle files as subtitle-skill writes them, with a
  40-character line and a Japanese line, both reported;
* the user data layout;
* with ffmpeg, captions put into a test video that **ffmpeg's own caption
  decoder** (lavfi `subcc`) reads back as the text at the right times;
* with dvdauthor as well, a whole authored disc whose VOB decodes to the
  captions and whose IFO marks line-21 captions.

dvdcc was first written for [oncemore](https://github.com/kajisho5/oncemore),
a DVD and Blu-ray authoring app.

## Rust implementation

`rust/` holds a second implementation of dvdcc in Rust (standard library
only, no other crates). It offers the same commands, arguments, exit codes
and output as the Python one. `tests/test_rust_parity.py` runs both on the
same inputs, about 190 cases and a fixed-seed sweep of timestamps, and
checks that they give the same bytes: written files, standard output and
error messages.

```sh
cargo build --release --manifest-path rust/Cargo.toml   # rust/target/release/dvdcc
cargo test --manifest-path rust/Cargo.toml
```

The Python package is still the one released to PyPI and the one oncemore
uses; the Rust crate is not published.

## Support

dvdcc is free and stays free. If it saves you time, you can support its
development through [GitHub Sponsors](https://github.com/sponsors/kajisho5)
(the **Sponsor** button at the top of this repository). Bug reports help just
as much: [Issues](https://github.com/kajisho5/dvdcc/issues).

The logo, colours and writing rules: [docs/DESIGN.md](docs/DESIGN.md).

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
