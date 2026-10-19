//! Engine process: spawn Rapfi, write commands, read and convert its output.

use crate::coord::CoordMode;
use crate::event::EngineEvent;
use crate::game::Game;
use crate::protocol::{self, ParsedLine};
use crate::rule::Rule;
use crate::{Error, Result};

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const STDERR_HISTORY: usize = 200;

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub program: PathBuf,
    /// Extra arguments, e.g. `["--config", "config.toml"]`.
    pub args: Vec<OsString>,
    /// Coordinate convention of the config file the engine was started with.
    pub coord_mode: CoordMode,
    pub size: u8,
    /// Kill the engine after this long without any output during `handshake`.
    pub handshake_timeout: Duration,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            program: PathBuf::from("rapfi"),
            args: Vec::new(),
            coord_mode: CoordMode::None,
            size: 15,
            handshake_timeout: Duration::from_secs(10),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchOptions {
    pub rule: Rule,
    /// 0 = leave the engine/config default.
    pub threads: u16,
    pub cand_range: u8,
    pub strength: i32,
    pub time_ms: u64,
    pub match_ms: u64,
    /// Remaining time of the match, sent as `INFO TIME_LEFT` before each search.
    pub time_left_ms: u64,
    pub max_depth: i32,
    pub max_nodes: u64,
    pub multipv: u16,
    pub ponder: bool,
    pub swapable: bool,
    pub hash_mb: u64,
    /// `SHOW_DETAIL`: 3 gives us the `INFO` stream we need.
    pub show_detail: u8,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            rule: Rule::Freestyle,
            threads: 0,
            cand_range: 3,
            strength: 100,
            time_ms: 3000,
            match_ms: 9_999_000,
            time_left_ms: 9_999_000,
            max_depth: 64,
            max_nodes: 0,
            multipv: 1,
            ponder: false,
            swapable: true,
            hash_mb: 128,
            show_detail: 3,
        }
    }
}

pub struct Engine {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<EngineEvent>,
    reader: Option<JoinHandle<()>>,
    stderr_log: Arc<Mutex<Vec<String>>>,
    stderr_reader: Option<JoinHandle<()>>,
    coord_mode: CoordMode,
    size: Arc<AtomicU8>,
    about: Option<String>,
}

impl Engine {
    pub fn launch(config: &EngineConfig) -> Result<Self> {
        let mut cmd = Command::new(&config.program);
        cmd.args(&config.args);
        Self::spawn(cmd, config.coord_mode, config.size)
    }

    /// Spawn a prepared command. Useful for tests (fake engine) and custom CLI flags.
    pub fn spawn(mut cmd: Command, coord_mode: CoordMode, size: u8) -> Result<Self> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().ok_or(Error::EngineExited)?;
        let stdout = child.stdout.take().ok_or(Error::EngineExited)?;
        let stderr = child.stderr.take().ok_or(Error::EngineExited)?;

        let size = Arc::new(AtomicU8::new(size));
        let (tx, rx) = mpsc::channel();
        let reader_size = Arc::clone(&size);
        let reader = thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let event = convert(protocol::parse_line(&line), coord_mode, &reader_size);
                if tx.send(event).is_err() {
                    break;
                }
            }
            // Dropping tx closes the channel, which surfaces as EngineExited.
        });

        let stderr_log = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&stderr_log);
        let stderr_reader = thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if let Ok(mut log) = log.lock() {
                    if log.len() >= STDERR_HISTORY {
                        log.remove(0);
                    }
                    log.push(line);
                }
            }
        });

        Ok(Self {
            child,
            stdin,
            rx,
            reader: Some(reader),
            stderr_log,
            stderr_reader: Some(stderr_reader),
            coord_mode,
            size,
            about: None,
        })
    }

    pub fn coord_mode(&self) -> CoordMode {
        self.coord_mode
    }

    pub fn size(&self) -> u8 {
        self.size.load(Ordering::Relaxed)
    }

    pub fn set_size(&mut self, size: u8) {
        self.size.store(size, Ordering::Relaxed);
    }

    pub fn about(&self) -> Option<&str> {
        self.about.as_deref()
    }

    /// Last lines written by the engine to stderr (diagnostics only).
    pub fn diagnostics(&self) -> Vec<String> {
        self.stderr_log.lock().map(|l| l.clone()).unwrap_or_default()
    }

    pub fn send(&mut self, command: &str) -> Result<()> {
        writeln!(self.stdin, "{command}")?;
        self.stdin.flush()?;
        Ok(())
    }

    /// Send `ABOUT` and wait for the engine's identification line.
    pub fn handshake(&mut self, timeout: Duration) -> Result<String> {
        self.send("ABOUT")?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            match self.rx.recv_timeout(left) {
                Ok(EngineEvent::About(text)) => {
                    self.about = Some(text.clone());
                    return Ok(text);
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return Err(Error::Timeout),
                Err(RecvTimeoutError::Disconnected) => return Err(Error::EngineExited),
            }
        }
    }

    /// Send the live `INFO` options (no restart, no board reset).
    pub fn apply_options(&mut self, opts: &SearchOptions) -> Result<()> {
        self.send(&format!("INFO RULE {}", opts.rule.id()))?;
        if opts.threads > 0 {
            self.send(&format!("INFO THREAD_NUM {}", opts.threads))?;
        }
        self.send(&format!("INFO CAUTION_FACTOR {}", opts.cand_range))?;
        self.send(&format!("INFO STRENGTH {}", opts.strength))?;
        self.send(&format!("INFO TIMEOUT_TURN {}", opts.time_ms))?;
        self.send(&format!("INFO TIMEOUT_MATCH {}", opts.match_ms))?;
        self.send(&format!("INFO MAX_DEPTH {}", opts.max_depth))?;
        self.send(&format!("INFO MAX_NODE {}", opts.max_nodes))?;
        self.send(&format!("INFO SHOW_DETAIL {}", opts.show_detail))?;
        self.send(&format!("INFO PONDERING {}", u8::from(opts.ponder)))?;
        self.send(&format!("INFO SWAPABLE {}", u8::from(opts.swapable)))?;
        self.send(&format!("INFO HASH_SIZE {}", opts.hash_mb * 1024))?;
        self.send(&format!("INFO TIME_LEFT {}", opts.time_left_ms.max(1)))?;
        Ok(())
    }

    /// Send `INFO` options and `START` (loads the config and resets the engine board).
    pub fn configure(&mut self, opts: &SearchOptions) -> Result<()> {
        self.apply_options(opts)?;
        self.send(&format!("START {}", self.size()))?;
        Ok(())
    }

    /// Re-send the whole position. The engine always gets the full board before a search.
    pub fn write_board(&mut self, game: &Game) -> Result<()> {
        self.set_size(game.size());
        let mut cmd = String::from("YXBOARD");
        for (i, mv) in game.moves().iter().enumerate() {
            let color = if i % 2 == 0 { 1 } else { 2 };
            let (x, y) = self.coord_mode.ext_to_proto(*mv, self.size());
            cmd.push_str(&format!(" {x},{y},{color}"));
        }
        cmd.push_str(" DONE");
        self.send(&cmd)
    }

    /// Start a search with `multipv` principal variations.
    pub fn analyze(&mut self, multipv: u16) -> Result<()> {
        self.send(&format!("YXNBEST {}", multipv.max(1)))
    }

    /// Ask for the forbidden points of the side to move (Renju only).
    pub fn show_forbid(&mut self) -> Result<()> {
        self.send("YXSHOWFORBID")
    }

    pub fn stop(&mut self) -> Result<()> {
        self.send("YXSTOP")
    }

    pub fn recv_timeout(&mut self, timeout: Duration) -> Result<EngineEvent> {
        match self.rx.recv_timeout(timeout) {
            Ok(event) => Ok(event),
            Err(RecvTimeoutError::Timeout) => Err(Error::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(Error::EngineExited),
        }
    }

    pub fn try_recv(&mut self) -> Option<EngineEvent> {
        self.rx.try_recv().ok()
    }

    /// Take everything the engine has produced so far.
    pub fn drain(&mut self) -> Vec<EngineEvent> {
        std::iter::from_fn(|| self.rx.try_recv().ok()).collect()
    }

    /// True if the child process has already exited.
    pub fn has_exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    pub fn shutdown(&mut self) {
        let _ = writeln!(self.stdin, "YXSTOP");
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr_reader.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Convert a raw protocol line into an event carrying external coordinates.
fn convert(line: ParsedLine, mode: CoordMode, size: &AtomicU8) -> EngineEvent {
    let size = size.load(Ordering::Relaxed);
    let map = |(x, y): (u8, u8)| mode.proto_to_ext(x, y, size);
    let map_all = |v: Vec<(u8, u8)>| v.into_iter().map(map).collect::<Vec<_>>();
    match line {
        ParsedLine::Ok => EngineEvent::Ok,
        ParsedLine::Swap => EngineEvent::Message("SWAP".into()),
        ParsedLine::About(text) => EngineEvent::About(text),
        ParsedLine::BestMove(moves) => EngineEvent::BestMove(map_all(moves)),
        ParsedLine::Info(key, value) => {
            if key == "BESTLINE" {
                EngineEvent::PvLine(
                    protocol::parse_pairs(&value).into_iter().map(map).collect(),
                )
            } else {
                EngineEvent::Info { key, value }
            }
        }
        ParsedLine::Message(text) => EngineEvent::Message(text),
        ParsedLine::Realtime(kind, coord) => EngineEvent::Realtime {
            kind,
            coord: coord.map(map),
        },
        ParsedLine::Forbid(points) => EngineEvent::Forbid(map_all(points)),
        ParsedLine::Error(text) => EngineEvent::Error(text),
        ParsedLine::Empty => EngineEvent::Unknown(String::new()),
        ParsedLine::Unknown(text) => EngineEvent::Unknown(text),
    }
}

/// Convenience: run one analysis and return the result, stopping at `deadline`.
pub fn analyze_blocking(
    engine: &mut Engine,
    game: &Game,
    opts: &SearchOptions,
    grace: Duration,
) -> Result<crate::analysis::AnalysisResult> {
    let mut analysis = crate::analysis::Analysis::new();
    engine.write_board(game)?;
    engine.send(&format!("INFO TIME_LEFT {}", opts.time_left_ms.max(1)))?;
    engine.analyze(opts.multipv)?;
    analysis.begin_search();

    let deadline = Instant::now() + Duration::from_millis(opts.time_ms) + grace;
    let stop_deadline = deadline + Duration::from_secs(2);
    let mut stop_sent = false;
    loop {
        if !stop_sent && Instant::now() >= deadline {
            engine.stop()?;
            stop_sent = true;
        }
        if stop_sent && Instant::now() >= stop_deadline {
            break;
        }
        match engine.recv_timeout(Duration::from_millis(50)) {
            Ok(event) => {
                if let Some(result) = analysis.feed(event) {
                    return Ok(result);
                }
            }
            Err(Error::Timeout) => {
                if engine.has_exited() {
                    return Err(Error::EngineExited);
                }
            }
            Err(e) => return Err(e),
        }
    }
    analysis.result().cloned().ok_or(Error::Timeout)
}
