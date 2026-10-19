//! Backend for a Gomoku Calculator style frontend.
//!
//! * [`Engine`] owns a Rapfi (Piskvork protocol) child process.
//! * [`Analysis`] turns the engine's `INFO` stream into PVs and a result.
//! * [`Game`] holds the position, legality and win detection.
//!
//! Coordinates are always the external convention of gomoku-calculator:
//! `x` from the left, `y` from the top, `Coord::new(7, 7)` == `H8` on 15x15.

pub mod analysis;
pub mod coord;
pub mod engine;
pub mod error;
pub mod event;
pub mod game;
pub mod protocol;
pub mod rule;

pub use analysis::{Analysis, AnalysisResult, AnalysisSnapshot, Eval, EvalKind, Pv};
pub use coord::{format_position, parse_position, Coord, CoordMode};
pub use engine::{analyze_blocking, Engine, EngineConfig, SearchOptions};
pub use error::{Error, Result};
pub use event::EngineEvent;
pub use game::{Color, Game};
pub use rule::Rule;
