//! Aggregation of the engine's `INFO` stream into PVs and a final result.

use crate::coord::Coord;
use crate::event::EngineEvent;
use crate::protocol::RealtimeKind;
use serde::ser::{SerializeStruct, Serializer};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EvalKind {
    Score,
    Mate,
    MateUnknown,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Eval {
    raw: String,
}

impl Eval {
    pub fn new(raw: impl Into<String>) -> Self {
        Self { raw: raw.into() }
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    pub fn kind(&self) -> EvalKind {
        let r = self.raw.trim();
        if r.starts_with("+M") || r.starts_with("-M") {
            if r.ends_with('*') {
                EvalKind::MateUnknown
            } else {
                EvalKind::Mate
            }
        } else if r.contains("VAL_NONE") || r.contains("VAL_INF") || r == "-" {
            EvalKind::None
        } else if r.parse::<i32>().is_ok() {
            EvalKind::Score
        } else {
            EvalKind::None
        }
    }

    /// Centipawn-like value for `kind() == Score`.
    pub fn score(&self) -> Option<i32> {
        if self.kind() == EvalKind::Score {
            self.raw.trim().parse().ok()
        } else {
            None
        }
    }

    /// Positive = side to move wins, value = plies to mate.
    pub fn mate_plies(&self) -> Option<i32> {
        let r = self.raw.trim();
        let rest = r.strip_prefix('+').or_else(|| r.strip_prefix('-'))?;
        let digits = rest.strip_prefix('M')?;
        let sign = if r.starts_with('-') { -1 } else { 1 };
        if digits == "*" {
            None
        } else {
            digits.parse::<i32>().ok().map(|n| sign * n)
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self.kind() {
            EvalKind::Score => "score",
            EvalKind::Mate => "mate",
            EvalKind::MateUnknown => "mate_unknown",
            EvalKind::None => "none",
        }
    }
}

impl Serialize for Eval {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("Eval", 3)?;
        s.serialize_field("kind", self.kind_name())?;
        let value = match self.kind() {
            EvalKind::Score => self.score().unwrap_or(0),
            EvalKind::Mate => self.mate_plies().unwrap_or(0),
            _ => 0,
        };
        s.serialize_field("value", &value)?;
        s.serialize_field("raw", &self.raw)?;
        s.end()
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Pv {
    pub rank: usize,
    pub depth: Option<i32>,
    pub seldepth: Option<i32>,
    pub nodes: Option<u64>,
    pub time_ms: Option<u64>,
    pub speed: Option<u64>,
    pub eval: Option<Eval>,
    pub winrate: Option<f32>,
    pub drawrate: Option<f32>,
    pub line: Vec<Coord>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AnalysisResult {
    pub best: Option<Coord>,
    pub eval: Option<Eval>,
    pub winrate: Option<f32>,
    pub depth: Option<i32>,
    pub seldepth: Option<i32>,
    pub nodes: u64,
    pub time_ms: u64,
    pub pv: Vec<Coord>,
    pub num_pv: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct AnalysisSnapshot {
    pub thinking: bool,
    pub num_pv: usize,
    pub total_nodes: u64,
    pub total_time_ms: u64,
    pub speed: u64,
    pub pvs: Vec<Pv>,
    pub best_marker: Option<Coord>,
    pub lost_markers: Vec<Coord>,
    pub forbid: Vec<Coord>,
    pub messages: Vec<String>,
}

/// Consumes [`EngineEvent`]s of one search and exposes the accumulated state.
#[derive(Clone, Debug)]
pub struct Analysis {
    pvs: BTreeMap<usize, Pv>,
    cur: Option<usize>,
    num_pv: usize,
    total_nodes: u64,
    total_time_ms: u64,
    speed: u64,
    best_marker: Option<Coord>,
    lost_markers: Vec<Coord>,
    forbid: Vec<Coord>,
    messages: Vec<String>,
    finished: Option<AnalysisResult>,
    thinking: bool,
}

impl Default for Analysis {
    fn default() -> Self {
        Self::new()
    }
}

impl Analysis {
    pub fn new() -> Self {
        Self {
            pvs: BTreeMap::new(),
            cur: None,
            num_pv: 1,
            total_nodes: 0,
            total_time_ms: 0,
            speed: 0,
            best_marker: None,
            lost_markers: Vec::new(),
            forbid: Vec::new(),
            messages: Vec::new(),
            finished: None,
            thinking: false,
        }
    }

    /// Reset per-search state, keeping forbidden points.
    pub fn begin_search(&mut self) {
        self.pvs.clear();
        self.cur = None;
        self.num_pv = 1;
        self.total_nodes = 0;
        self.total_time_ms = 0;
        self.speed = 0;
        self.best_marker = None;
        self.lost_markers.clear();
        self.messages.clear();
        self.finished = None;
        self.thinking = true;
    }

    pub fn is_thinking(&self) -> bool {
        self.thinking
    }

    pub fn forbid(&self) -> &[Coord] {
        &self.forbid
    }

    /// Replace the forbidden-point markers (e.g. after the position changed).
    pub fn set_forbid(&mut self, points: Vec<Coord>) {
        self.forbid = points;
    }

    /// Forget everything, including the forbidden points.
    pub fn clear(&mut self) {
        self.pvs.clear();
        self.cur = None;
        self.num_pv = 1;
        self.total_nodes = 0;
        self.total_time_ms = 0;
        self.speed = 0;
        self.best_marker = None;
        self.lost_markers.clear();
        self.forbid.clear();
        self.messages.clear();
        self.finished = None;
        self.thinking = false;
    }

    /// Feed one engine event. Returns the result as soon as the best move arrives.
    pub fn feed(&mut self, event: EngineEvent) -> Option<AnalysisResult> {
        match event {
            EngineEvent::Info { key, value } => self.on_info(&key, &value),
            EngineEvent::PvLine(line) => self.slot().line = line,
            EngineEvent::Realtime { kind, coord } => match kind {
                RealtimeKind::Refresh => {
                    self.best_marker = None;
                    self.lost_markers.clear();
                }
                RealtimeKind::Best => self.best_marker = coord,
                RealtimeKind::Lost => {
                    if let Some(c) = coord {
                        self.lost_markers.push(c);
                    }
                }
                _ => {}
            },
            EngineEvent::Forbid(points) => self.forbid = points,
            EngineEvent::BestMove(moves) => {
                self.thinking = false;
                let best = moves.first().copied().or_else(|| {
                    self.pvs
                        .values()
                        .find_map(|pv| pv.line.first().copied())
                });
                let result = self.make_result(best);
                self.finished = Some(result.clone());
                return Some(result);
            }
            EngineEvent::Error(message) => {
                self.messages.push(format!("ERROR {message}"));
            }
            EngineEvent::Message(message) => self.messages.push(message),
            EngineEvent::About(_) | EngineEvent::Ok | EngineEvent::Unknown(_) => {}
        }
        None
    }

    pub fn result(&self) -> Option<&AnalysisResult> {
        self.finished.as_ref()
    }

    fn slot(&mut self) -> &mut Pv {
        let rank = self.cur.unwrap_or(0);
        self.pvs.entry(rank).or_insert_with(|| Pv {
            rank,
            ..Default::default()
        })
    }

    fn on_info(&mut self, key: &str, value: &str) {
        match key {
            "PV" => {
                if value.eq_ignore_ascii_case("DONE") {
                    self.cur = None;
                } else if let Ok(idx) = value.parse::<usize>() {
                    self.cur = Some(idx);
                    self.pvs.entry(idx).or_insert_with(|| Pv {
                        rank: idx,
                        ..Default::default()
                    });
                }
            }
            "NUMPV" => {
                if let Ok(n) = value.parse::<usize>() {
                    self.num_pv = n.max(1);
                }
            }
            "DEPTH" => {
                if let Ok(v) = value.parse::<i32>() {
                    self.slot().depth = Some(v);
                }
            }
            "SELDEPTH" => {
                if let Ok(v) = value.parse::<i32>() {
                    self.slot().seldepth = Some(v);
                }
            }
            "NODES" => {
                if let Ok(v) = value.parse::<u64>() {
                    self.slot().nodes = Some(v);
                }
            }
            "TOTALNODES" => {
                if let Ok(v) = value.parse::<u64>() {
                    self.total_nodes = v;
                }
            }
            "TOTALTIME" => {
                if let Ok(v) = value.parse::<u64>() {
                    self.total_time_ms = v;
                }
            }
            "SPEED" => {
                if let Ok(v) = value.parse::<u64>() {
                    self.speed = v;
                }
            }
            "EVAL" => self.slot().eval = Some(Eval::new(value)),
            "WINRATE" => {
                if let Ok(v) = value.parse::<f32>() {
                    self.slot().winrate = Some(v);
                }
            }
            "DRAWRATE" => {
                if let Ok(v) = value.parse::<f32>() {
                    self.slot().drawrate = Some(v);
                }
            }
            _ => {}
        }
    }

    fn make_result(&self, best: Option<Coord>) -> AnalysisResult {
        let first = self
            .pvs
            .get(&0)
            .or_else(|| self.pvs.values().next())
            .cloned()
            .unwrap_or_default();
        AnalysisResult {
            best,
            eval: first.eval.clone(),
            winrate: first.winrate,
            depth: first.depth,
            seldepth: first.seldepth,
            nodes: self.total_nodes,
            time_ms: self.total_time_ms,
            pv: first.line,
            num_pv: self.num_pv,
        }
    }

    pub fn snapshot(&self) -> AnalysisSnapshot {
        AnalysisSnapshot {
            thinking: self.thinking,
            num_pv: self.num_pv,
            total_nodes: self.total_nodes,
            total_time_ms: self.total_time_ms,
            speed: self.speed,
            pvs: self.pvs.values().cloned().collect(),
            best_marker: self.best_marker,
            lost_markers: self.lost_markers.clone(),
            forbid: self.forbid.clone(),
            messages: self.messages.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(k: &str, v: &str) -> EngineEvent {
        EngineEvent::Info {
            key: k.into(),
            value: v.into(),
        }
    }

    #[test]
    fn eval_parsing() {
        assert_eq!(Eval::new("139").kind(), EvalKind::Score);
        assert_eq!(Eval::new("139").score(), Some(139));
        assert_eq!(Eval::new("+M13").kind(), EvalKind::Mate);
        assert_eq!(Eval::new("+M13").mate_plies(), Some(13));
        assert_eq!(Eval::new("-M7").mate_plies(), Some(-7));
        assert_eq!(Eval::new("+M*").kind(), EvalKind::MateUnknown);
        assert_eq!(Eval::new("VAL_NONE").kind(), EvalKind::None);
    }

    #[test]
    fn aggregates_multi_pv() {
        let mut a = Analysis::new();
        a.begin_search();
        for ev in [
            info("PV", "0"),
            info("NUMPV", "2"),
            info("DEPTH", "10"),
            info("EVAL", "100"),
            info("WINRATE", "0.6"),
            EngineEvent::PvLine(vec![Coord::new(7, 7), Coord::new(8, 8)]),
            info("PV", "DONE"),
            info("PV", "1"),
            info("DEPTH", "9"),
            info("EVAL", "50"),
            EngineEvent::PvLine(vec![Coord::new(6, 6)]),
            info("PV", "DONE"),
            EngineEvent::Realtime {
                kind: RealtimeKind::Best,
                coord: Some(Coord::new(7, 7)),
            },
        ] {
            assert!(a.feed(ev).is_none());
        }
        let snap = a.snapshot();
        assert_eq!(snap.pvs.len(), 2);
        assert_eq!(snap.pvs[0].rank, 0);
        assert_eq!(snap.pvs[0].depth, Some(10));
        assert_eq!(snap.best_marker, Some(Coord::new(7, 7)));

        let result = a.feed(EngineEvent::BestMove(vec![Coord::new(7, 7)])).unwrap();
        assert_eq!(result.best, Some(Coord::new(7, 7)));
        assert_eq!(result.eval.unwrap().score(), Some(100));
        assert_eq!(result.depth, Some(10));
        assert_eq!(result.pv.len(), 2);
    }

    #[test]
    fn falls_back_to_first_pv_move_without_bestmove() {
        let mut a = Analysis::new();
        a.begin_search();
        a.feed(info("PV", "0"));
        a.feed(EngineEvent::PvLine(vec![Coord::new(1, 2)]));
        let r = a.feed(EngineEvent::BestMove(vec![])).unwrap();
        assert_eq!(r.best, Some(Coord::new(1, 2)));
    }
}
