//! Events coming out of the engine, already converted to external coordinates.

use crate::coord::Coord;
use crate::protocol::RealtimeKind;

#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    Ok,
    About(String),
    /// `INFO <key> <value>` that is not a coordinate list.
    Info { key: String, value: String },
    /// `INFO BESTLINE ...`, converted.
    PvLine(Vec<Coord>),
    Realtime {
        kind: RealtimeKind,
        coord: Option<Coord>,
    },
    Forbid(Vec<Coord>),
    /// Final best move (one coordinate, or two for swap2).
    BestMove(Vec<Coord>),
    Message(String),
    Error(String),
    Unknown(String),
}
