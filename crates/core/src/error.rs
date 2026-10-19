//! Error type shared by the backend.

use std::fmt;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The engine process closed its stdout (crashed or exited).
    EngineExited,
    Timeout,
    /// The engine reported `ERROR ...`.
    Engine(String),
    Coord(String),
    IllegalMove(String),
    Config(String),
    Protocol(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "engine i/o: {e}"),
            Error::EngineExited => write!(f, "engine exited unexpectedly"),
            Error::Timeout => write!(f, "timed out waiting for engine"),
            Error::Engine(m) => write!(f, "engine error: {m}"),
            Error::Coord(m) => write!(f, "invalid coordinate: {m}"),
            Error::IllegalMove(m) => write!(f, "illegal move: {m}"),
            Error::Config(m) => write!(f, "config: {m}"),
            Error::Protocol(m) => write!(f, "protocol: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
