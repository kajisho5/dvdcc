//! The errors dvdcc reports, as the Python package raises them.

use std::fmt;
use std::io;

/// What can go wrong. The variants are the Python exceptions the command
/// line tells apart, so the Rust command prints what the Python one does.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// `CaptionError`: a caption or subtitle file cannot be used as it is.
    Caption(String),
    /// `ValueError`: a value (a timecode, a stream) dvdcc cannot use.
    Value(String),
    /// `OSError`: a file could not be read or written. `None` where the
    /// Python exception has no file name or no system message (it prints
    /// "None" there).
    Os {
        filename: Option<String>,
        strerror: Option<String>,
    },
    /// An exception the Python code does not catch: Python stops with a
    /// traceback whose last line is `"{kind}: {message}"`.
    Uncaught { kind: &'static str, message: String },
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn value(m: impl Into<String>) -> Error {
        Error::Value(m.into())
    }

    /// An OSError of a file, with the system's message for `e`.
    pub fn os(filename: &str, e: &io::Error) -> Error {
        Error::Os {
            filename: Some(filename.to_string()),
            strerror: Some(strerror(e)),
        }
    }

    /// An OSError raised with only a message (shutil's SameFileError and
    /// the like): Python prints neither a file name nor a reason.
    pub fn os_bare() -> Error {
        Error::Os {
            filename: None,
            strerror: None,
        }
    }
}

/// The C library's text for an I/O error, without Rust's " (os error N)".
pub fn strerror(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(code) => {
            let s = io::Error::from_raw_os_error(code).to_string();
            match s.rfind(" (os error ") {
                Some(i) => s[..i].to_string(),
                None => s,
            }
        }
        None => e.to_string(),
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Caption(m) | Error::Value(m) => f.write_str(m),
            Error::Os { filename, strerror } => write!(
                f,
                "{}: {}",
                filename.as_deref().unwrap_or("None"),
                strerror.as_deref().unwrap_or("None")
            ),
            Error::Uncaught { kind, message } => write!(f, "{kind}: {message}"),
        }
    }
}

impl std::error::Error for Error {}
