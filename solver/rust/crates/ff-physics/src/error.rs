//! The crate's one error type. The C# code throws `InvalidDataException`,
//! `DirectoryNotFoundException`, `FileNotFoundException` and JSON exceptions;
//! here they are variants of [`Error`], with the same messages.

use std::fmt;
use std::path::PathBuf;

/// Everything ff-physics can fail with.
#[derive(Debug)]
pub enum Error {
    /// C# `InvalidDataException`: malformed level data, shape, kind or `.lvl` text.
    /// The message is the C# one verbatim (e.g. `"bad shape char 'a'"`,
    /// `"tiny.lvl: no map"`).
    InvalidData(String),
    /// C# `InvalidOperationException`: an invariant of the engine broke (a
    /// settle that does not converge while building a room).
    InvalidOperation(String),
    /// C# `DirectoryNotFoundException` from [`crate::Corpus::resolve`].
    DirectoryNotFound(String),
    /// A file could not be read.
    Io { path: PathBuf, source: std::io::Error },
    /// A level or index file is not valid JSON for its schema.
    Json { path: PathBuf, source: serde_json::Error },
}

impl Error {
    /// Shorthand for [`Error::InvalidData`].
    pub fn invalid_data(message: impl Into<String>) -> Self {
        Error::InvalidData(message.into())
    }

    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io { path: path.into(), source }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidData(message) | Error::InvalidOperation(message) | Error::DirectoryNotFound(message) => {
                f.write_str(message)
            }
            // C# FileNotFoundException's message, with the full path as .NET gives it.
            Error::Io { path, source } if source.kind() == std::io::ErrorKind::NotFound => {
                let full = std::path::absolute(path).unwrap_or_else(|_| path.clone());
                write!(f, "Could not find file '{}'.", full.display())
            }
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Json { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            Error::Json { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// `Result<T, ff_physics::Error>`.
pub type Result<T, E = Error> = std::result::Result<T, E>;
