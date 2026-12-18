//! dvdcc: line-21 closed captions (CEA-608, CC1) for DVD-Video.
//!
//! Captions come from a Scenarist (.scc) file, used as it is, or from
//! subtitles (SubRip, WebVTT, ASS / SSA, text scripts) sent as pop-on
//! captions, and go into an MPEG-2 video elementary stream as the DVD's GOP
//! user data ("CC"), in place, without re-encoding. Author the disc with the
//! titleset marked as having line-21 captions (dvdauthor:
//! `<video caption="field1"/>`).
//!
//! This crate is a port of the Python package `dvdcc` (the one released
//! and the one oncemore vendors). It writes the same bytes and prints the
//! same text for the same input; `tests/test_rust_parity.py` in the
//! repository runs both and compares them.
//!
//! ```no_run
//! use dvdcc::{captions, subtitles::Position};
//!
//! let (schedule, notes) = captions::load("subs.srt", 0.0, Position::Bottom, "NTSC")?;
//! let frames = captions::inject_file("video.m2v", &schedule)?;
//! # Ok::<(), dvdcc::Error>(())
//! ```

pub mod captions;
pub mod cli;
pub mod contract;
pub mod errors;
pub mod py;
pub mod subtitles;
#[rustfmt::skip] // written by rust/tools/gen_tables.py
mod tables;

pub use errors::{Error, Result};

/// The version, the Python package's.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
