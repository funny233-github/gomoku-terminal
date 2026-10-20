//! Application state: game, engine wiring, input handling.

use std::time::{Duration, Instant};

use gomocalc_core::{
    Analysis, AnalysisResult, Color, Coord, Engine, EngineEvent, Game, Rule, SearchOptions,
};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

/// Extra time we allow the engine to deliver its best move after the budget.
const RESULT_GRACE: Duration = Duration::from_secs(5);
/// How long a transient status message stays on screen.
const MESSAGE_TTL: Duration = Duration::from_secs(4);

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct GridGeom {
    pub x0: u16,
    pub y0: u16,
    pub size: u8,
    pub cell_w: u16,
    pub cell_h: u16,
}

impl GridGeom {
    pub fn cell_at(&self, col: u16, row: u16) -> Option<Coord> {
        if self.size == 0 || self.cell_w == 0 || self.cell_h == 0 {
            return None;
        }
        if col < self.x0 || row < self.y0 {
            return None;
        }
        let x = (col - self.x0) / self.cell_w;
        let y = (row - self.y0) / self.cell_h;
        if x < u16::from(self.size) && y < u16::from(self.size) {
            Some(Coord::new(x as u8, y as u8))
        } else {
            None
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    Help,
    Settings,
}

/// How the value of the best move is shown next to it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum EvalDisplay {
    None,
    Score,
    #[default]
    Winrate,
}

impl EvalDisplay {
    pub fn next(self) -> Self {
        match self {
            EvalDisplay::None => EvalDisplay::Score,
            EvalDisplay::Score => EvalDisplay::Winrate,
            EvalDisplay::Winrate => EvalDisplay::None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EvalDisplay::None => "不显示",
            EvalDisplay::Score => "评分",
            EvalDisplay::Winrate => "胜率",
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Transform {
    Rotate,
    FlipH,
    FlipV,
}

pub const SETTING_ROWS: usize = 11;

pub struct App {
    pub engine: Engine,
    pub game: Game,
    pub analysis: Analysis,
    pub opts: SearchOptions,
    pub about: String,

    pub cursor: Coord,
    pub grid: GridGeom,
    pub selected_pv: usize,
    pub preview: bool,
    pub show_index: bool,
    pub show_cursor: bool,
    pub eval_display: EvalDisplay,
    pub ascii: bool,
    pub auto_analyze: bool,
    pub follow_best: bool,
    pub mouse: bool,

    pub thinking: bool,
    /// The current search has no time limit and runs until stopped.
    pub endless: bool,
    /// Started searches whose best move has not arrived yet.
    pending: u32,
    /// The next completion belongs to a cancelled search and must be dropped.
    discard: bool,
    /// Ply of the position the current search was started on.
    search_ply: usize,
    pub last_result: Option<AnalysisResult>,
    /// Black win rate (0..=100) per analysed ply.
    pub history: Vec<u64>,
    pub turn_start: Option<Instant>,

    pub status: Option<(String, Instant)>,
    pub error: Option<String>,
    pub quit: bool,
    pub overlay: Overlay,
    pub settings_row: usize,
    pub settings_orig: (u8, Rule),
    pub settings_size_value: u8,
    pub dirty: bool,
    pub spinner: usize,
}

impl App {
    pub fn new(
        engine: Engine,
        game: Game,
        opts: SearchOptions,
        about: String,
        auto_analyze: bool,
        mouse: bool,
    ) -> Self {
        let size = game.size();
        let cursor = Coord::new(size / 2, size / 2);
        let settings_orig = (size, opts.rule);
        Self {
            engine,
            game,
            analysis: Analysis::new(),
            opts,
            about,
            cursor,
            grid: GridGeom::default(),
            selected_pv: 0,
            preview: false,
            show_index: false,
            show_cursor: false,
            eval_display: EvalDisplay::default(),
            ascii: false,
            auto_analyze,
            follow_best: true,
            mouse,
            thinking: false,
            endless: false,
            pending: 0,
            discard: false,
            search_ply: 0,
            last_result: None,
            history: Vec::new(),
            turn_start: None,
            status: None,
            error: None,
            quit: false,
            overlay: Overlay::None,
            settings_row: 0,
            settings_orig,
            settings_size_value: size,
            dirty: true,
            spinner: 0,
        }
    }

    // ---------------------------------------------------------------- engine

    pub fn tick(&mut self) {
        while let Some(event) = self.engine.try_recv() {
            self.dirty = true;
            let is_best = matches!(event, EngineEvent::BestMove(_));
            if is_best {
                self.pending = self.pending.saturating_sub(1);
                if self.pending > 0 {
                    continue;
                }
                self.thinking = false;
                self.endless = false;
                self.turn_start = None;
                if self.discard {
                    self.discard = false;
                    continue;
                }
            }
            if let Some(result) = self.analysis.feed(event) {
                self.record(result);
            }
        }
        if self.thinking && !self.endless {
            if let Some(start) = self.turn_start {
                if start.elapsed() > Duration::from_millis(self.opts.time_ms) + RESULT_GRACE {
                    self.stop();
                    self.set_status("引擎超时，已停止");
                }
            }
        }
        if self.engine.has_exited() && self.error.is_none() {
            self.error = Some("引擎进程已退出".to_string());
        }
        if let Some((_, at)) = &self.status {
            if at.elapsed() > MESSAGE_TTL {
                self.status = None;
                self.dirty = true;
            }
        }
    }

    pub fn analyze(&mut self) {
        if self.game.is_over() {
            self.set_status("对局已结束，按 n 开新局");
            return;
        }
        if self.thinking {
            self.stop();
        }
        self.endless = false;
        self.start_search();
    }

    /// Analyse until the user stops it (infinite time for the engine).
    pub fn analyze_endless(&mut self) {
        if self.game.is_over() {
            self.set_status("对局已结束，按 n 开新局");
            return;
        }
        if self.thinking && self.endless {
            self.stop();
            self.set_status("持续分析已停止");
            return;
        }
        if self.thinking {
            self.stop();
        }
        self.endless = true;
        self.start_search();
        self.set_status("持续分析中，按 s 停止");
    }

    pub fn stop(&mut self) {
        if self.thinking {
            let _ = self.engine.stop();
            self.thinking = false;
            self.endless = false;
            self.discard = true;
            self.turn_start = None;
            self.dirty = true;
        }
    }

    fn start_search(&mut self) {
        if let Err(e) = self.engine.write_board(&self.game) {
            self.error = Some(e.to_string());
            return;
        }
        // Renju: the engine answers YXSHOWFORBID before it starts the search,
        // so the markers are already fresh when the analysis stream arrives.
        if self.want_forbid() {
            if let Err(e) = self.engine.show_forbid() {
                self.error = Some(e.to_string());
                return;
            }
        } else {
            self.analysis.set_forbid(Vec::new());
        }
        // Rapfi treats TIMEOUT_TURN/MATCH 0 as "no time limit" and searches
        // until YXSTOP; the normal search uses the configured budget.
        let (turn_ms, match_ms) = if self.endless {
            (0, 0)
        } else {
            (self.opts.time_ms, self.opts.match_ms)
        };
        // Order matters: Rapfi only reaches "unlimited" when the second of the
        // two commands sees both times as zero (TIMEOUT_TURN reads the current
        // match time), so MATCH must come first.
        for line in [
            format!("INFO TIMEOUT_MATCH {match_ms}"),
            format!("INFO TIMEOUT_TURN {turn_ms}"),
            format!("INFO TIME_LEFT {}", self.opts.time_left_ms.max(1)),
        ] {
            if let Err(e) = self.engine.send(&line) {
                self.error = Some(e.to_string());
                return;
            }
        }
        self.analysis.begin_search();
        self.search_ply = self.game.moves().len();
        if let Err(e) = self.engine.analyze(self.opts.multipv) {
            self.error = Some(e.to_string());
            return;
        }
        self.pending = self.pending.saturating_add(1);
        self.discard = false;
        self.thinking = true;
        self.turn_start = Some(Instant::now());
        self.selected_pv = 0;
        self.dirty = true;
    }

    fn record(&mut self, result: AnalysisResult) {
        let black_winrate = match (result.winrate, self.game.side_to_move()) {
            (Some(w), Color::Black) => Some(w),
            (Some(w), Color::White) => Some(1.0 - w),
            _ => None,
        };
        if let Some(w) = black_winrate {
            // One entry per played move (the empty board has no evaluation).
            if self.search_ply >= 1 {
                let value = (w * 100.0).round().clamp(0.0, 100.0) as u64;
                let idx = self.search_ply - 1;
                self.history.resize(idx + 1, 0);
                self.history[idx] = value;
            }
        }
        if self.follow_best {
            if let Some(best) = result.best {
                self.cursor = best;
            }
        }
        self.last_result = Some(result);
        self.dirty = true;
    }

    // ----------------------------------------------------------------- board

    pub fn place(&mut self) {
        if self.overlay != Overlay::None {
            return;
        }
        match self.game.color_at(self.cursor) {
            Ok(Some(_)) => {
                self.set_status("该位置已有棋子");
                return;
            }
            Ok(None) => {}
            Err(e) => {
                self.set_status(&e.to_string());
                return;
            }
        }
        if self.game.is_over() {
            self.set_status("对局已结束，按 n 开新局");
            return;
        }
        if self.analysis.forbid().contains(&self.cursor) {
            self.set_status("禁手点：连珠规则下黑棋不能下这里");
            return;
        }
        if self.thinking {
            self.stop();
        }
        let coord = self.cursor;
        if let Err(e) = self.game.push(coord) {
            self.set_status(&e.to_string());
            return;
        }
        self.analysis.set_forbid(Vec::new());
        self.dirty = true;
        if self.game.is_over() {
            let text = match self.game.winner() {
                Some(Color::Black) => "黑胜",
                Some(Color::White) => "白胜",
                None => "对局结束",
            };
            self.set_status(text);
            return;
        }
        if self.auto_analyze {
            self.start_search();
        }
    }

    pub fn undo(&mut self) {
        if self.thinking {
            self.stop();
        }
        if let Some(coord) = self.game.undo() {
            self.cursor = coord;
            self.analysis.clear();
            self.last_result = None;
            self.history.truncate(self.game.moves().len());
            self.refresh_forbid();
            self.dirty = true;
        } else {
            self.set_status("没有可悔的棋");
        }
    }

    pub fn new_game(&mut self) {
        let size = self.game.size();
        let rule = self.opts.rule;
        self.restart(size, rule);
    }

    fn restart(&mut self, size: u8, rule: Rule) {
        self.stop();
        match Game::new(size, rule) {
            Ok(game) => self.game = game,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        }
        self.opts.rule = rule;
        self.engine.set_size(size);
        if let Err(e) = self.engine.configure(&self.opts) {
            self.error = Some(e.to_string());
        }
        self.analysis.clear();
        self.last_result = None;
        self.history.clear();
        self.pending = 0;
        self.thinking = false;
        self.turn_start = None;
        self.selected_pv = 0;
        self.cursor = Coord::new(size / 2, size / 2);
        self.settings_orig = (size, rule);
        self.settings_size_value = size;
        self.refresh_forbid();
        self.dirty = true;
    }

    pub fn transform(&mut self, how: Transform) {
        if self.thinking {
            self.stop();
        }
        let size = self.game.size();
        let rule = self.game.rule();
        let moves: Vec<Coord> = self
            .game
            .moves()
            .iter()
            .map(|c| match how {
                Transform::Rotate => Coord::new(size - 1 - c.y, c.x),
                Transform::FlipH => Coord::new(size - 1 - c.x, c.y),
                Transform::FlipV => Coord::new(c.x, size - 1 - c.y),
            })
            .collect();
        let mut game = match Game::new(size, rule) {
            Ok(g) => g,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        if let Err(e) = game.set_moves(&moves) {
            self.set_status(&e.to_string());
            return;
        }
        self.cursor = match how {
            Transform::Rotate => Coord::new(size - 1 - self.cursor.y, self.cursor.x),
            Transform::FlipH => Coord::new(size - 1 - self.cursor.x, self.cursor.y),
            Transform::FlipV => Coord::new(self.cursor.x, size - 1 - self.cursor.y),
        };
        self.game = game;
        self.analysis.clear();
        self.last_result = None;
        self.history.clear();
        self.refresh_forbid();
        self.dirty = true;
    }

    /// Renju forbidden points only exist for black while the game is running.
    pub fn want_forbid(&self) -> bool {
        self.opts.rule == Rule::Renju
            && !self.game.is_over()
            && self.game.side_to_move() == Color::Black
    }

    /// Refresh the forbidden-point markers when the engine is idle.
    pub fn refresh_forbid(&mut self) {
        if !self.want_forbid() {
            self.analysis.set_forbid(Vec::new());
            return;
        }
        if self.thinking {
            // Never replace the engine board underneath a running search.
            return;
        }
        if let Err(e) = self.engine.write_board(&self.game) {
            self.error = Some(e.to_string());
            return;
        }
        if let Err(e) = self.engine.show_forbid() {
            self.error = Some(e.to_string());
        }
    }

    pub fn show_forbid(&mut self) {
        if self.thinking {
            self.stop();
        }
        if let Err(e) = self.engine.write_board(&self.game) {
            self.error = Some(e.to_string());
            return;
        }
        if let Err(e) = self.engine.show_forbid() {
            self.error = Some(e.to_string());
            return;
        }
        self.set_status("查询禁手…");
    }

    // -------------------------------------------------------------- settings

    pub fn settings_size(&self) -> u8 {
        self.settings_size_value
    }

    pub fn open_settings(&mut self) {
        self.settings_row = 0;
        self.settings_size_value = self.game.size();
        self.settings_orig = (self.game.size(), self.opts.rule);
        self.overlay = Overlay::Settings;
    }

    fn close_settings(&mut self, apply: bool) {
        self.overlay = Overlay::None;
        if !apply {
            self.opts.rule = self.settings_orig.1;
            return;
        }
        let (orig_size, orig_rule) = self.settings_orig;
        if orig_size != self.settings_size_value || orig_rule != self.opts.rule {
            let size = self.settings_size();
            let rule = self.opts.rule;
            self.restart(size, rule);
        } else if let Err(e) = self.engine.apply_options(&self.opts) {
            self.error = Some(e.to_string());
        }
        self.dirty = true;
    }

    fn adjust(&mut self, delta: i32) {
        let rule_cycle = [Rule::Freestyle, Rule::Standard, Rule::Renju];
        match self.settings_row {
            0 => {
                let idx = rule_cycle
                    .iter()
                    .position(|r| *r == self.opts.rule)
                    .unwrap_or(0);
                let next = (idx as i32 + delta).rem_euclid(rule_cycle.len() as i32) as usize;
                self.opts.rule = rule_cycle[next];
            }
            1 => {
                const SIZES: [u8; 4] = [13, 15, 19, 21];
                let cur = self.settings_size();
                let idx = SIZES.iter().position(|s| *s == cur).unwrap_or(1);
                let next = (idx as i32 + delta).rem_euclid(SIZES.len() as i32) as usize;
                self.settings_size_value = SIZES[next];
            }
            2 => {
                let step = 1000i64 * i64::from(delta.signum());
                let v = (self.opts.time_ms as i64 + step).clamp(500, 120_000);
                self.opts.time_ms = v as u64;
            }
            3 => {
                let v = (i32::from(self.opts.multipv) + delta).clamp(1, 10);
                self.opts.multipv = v as u16;
            }
            4 => {
                let max = std::thread::available_parallelism()
                    .map(|n| n.get() as i32)
                    .unwrap_or(8);
                let v = (i32::from(self.opts.threads).max(1) + delta).clamp(1, max);
                self.opts.threads = v as u16;
            }
            5 => {
                self.opts.strength = (self.opts.strength + delta * 10).clamp(0, 100);
            }
            6 => {
                const HASH: [u64; 6] = [32, 64, 128, 256, 512, 1024];
                let idx = HASH.iter().position(|h| *h == self.opts.hash_mb).unwrap_or(2);
                let next = (idx as i32 + delta).rem_euclid(HASH.len() as i32) as usize;
                self.opts.hash_mb = HASH[next];
            }
            7 => self.opts.ponder = !self.opts.ponder,
            8 => self.auto_analyze = !self.auto_analyze,
            9 => {
                self.eval_display = if delta > 0 {
                    self.eval_display.next()
                } else {
                    self.eval_display.next().next()
                }
            }
            10 => self.show_cursor = !self.show_cursor,
            _ => {}
        }
        self.dirty = true;
    }

    fn on_settings_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.close_settings(false),
            KeyCode::Enter => self.close_settings(true),
            KeyCode::Up | KeyCode::Char('k') => {
                self.settings_row = (self.settings_row + SETTING_ROWS - 1) % SETTING_ROWS;
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                self.settings_row = (self.settings_row + 1) % SETTING_ROWS;
            }
            KeyCode::Left | KeyCode::Char('h') => self.adjust(-1),
            KeyCode::Right | KeyCode::Char('l') => self.adjust(1),
            _ => {}
        }
        self.dirty = true;
    }

    // ----------------------------------------------------------------- input

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        self.dirty = true;
        if self.error.is_some() && key.code != KeyCode::Char('q') {
            self.error = None;
            return;
        }
        match self.overlay {
            Overlay::Help => {
                self.overlay = Overlay::None;
                return;
            }
            Overlay::Settings => {
                self.on_settings_key(key);
                return;
            }
            Overlay::None => {}
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Char('h') | KeyCode::Left => self.move_cursor(-1, 0),
            KeyCode::Char('l') | KeyCode::Right => self.move_cursor(1, 0),
            KeyCode::Char('k') | KeyCode::Up => self.move_cursor(0, -1),
            KeyCode::Char('j') | KeyCode::Down => self.move_cursor(0, 1),
            KeyCode::Home => self.cursor = Coord::new(0, self.game.size() - 1),
            KeyCode::End => self.cursor = Coord::new(self.game.size() - 1, 0),
            KeyCode::Enter | KeyCode::Char(' ') => self.place(),
            KeyCode::Char('A') => self.analyze_endless(),
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.analyze_endless()
            }
            KeyCode::Char('a') => self.analyze(),
            KeyCode::Char('s') => self.stop(),
            KeyCode::Char('u') => self.undo(),
            KeyCode::Char('n') => self.new_game(),
            KeyCode::Char('r') => self.transform(Transform::Rotate),
            KeyCode::Char('f') => self.transform(Transform::FlipH),
            KeyCode::Char('v') => self.transform(Transform::FlipV),
            KeyCode::Char('d') => self.show_forbid(),
            KeyCode::Char('i') => {
                self.show_index = !self.show_index;
            }
            KeyCode::Char('e') => {
                self.eval_display = self.eval_display.next();
                self.set_status(&format!("最佳点显示：{}", self.eval_display.label()));
            }
            KeyCode::Char('c') => {
                self.show_cursor = !self.show_cursor;
                self.set_status(if self.show_cursor {
                    "光标高亮：开"
                } else {
                    "光标高亮：关"
                });
            }
            KeyCode::Char('b') => {
                self.follow_best = !self.follow_best;
                self.set_status(if self.follow_best {
                    "自动跟随最佳点：开"
                } else {
                    "自动跟随最佳点：关"
                });
            }
            KeyCode::Char('M') => {
                self.mouse = !self.mouse;
                self.set_status(if self.mouse {
                    "鼠标：开"
                } else {
                    "鼠标：关（可选中文本）"
                });
            }
            KeyCode::Char('m') => {
                const N: [u16; 5] = [1, 2, 3, 5, 10];
                let idx = N.iter().position(|n| *n == self.opts.multipv).unwrap_or(0);
                self.opts.multipv = N[(idx + 1) % N.len()];
                self.set_status(&format!("MultiPV = {}", self.opts.multipv));
            }
            KeyCode::Char('[') => self.select_pv(-1),
            KeyCode::Char(']') => self.select_pv(1),
            KeyCode::Tab => {
                self.preview = !self.preview;
                self.set_status(if self.preview { "PV 预览：开" } else { "PV 预览：关" });
            }
            KeyCode::Char('t') => {
                // t = time / 2, T = time * 2
                self.opts.time_ms = (self.opts.time_ms / 2).max(500);
                self.set_status(&format!("思考时间 {}s", self.opts.time_ms / 1000));
            }
            KeyCode::Char('T') => {
                self.opts.time_ms = (self.opts.time_ms * 2).min(120_000);
                self.set_status(&format!("思考时间 {}s", self.opts.time_ms / 1000));
            }
            KeyCode::Char('?') | KeyCode::F(1) => self.overlay = Overlay::Help,
            KeyCode::Char(',') | KeyCode::F(2) => self.open_settings(),
            KeyCode::Char('y') => self.copy_position(),
            KeyCode::Esc => {}
            _ => {}
        }
    }

    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        self.dirty = true;
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if self.overlay == Overlay::Settings {
                    return;
                }
                if self.overlay != Overlay::None {
                    self.overlay = Overlay::None;
                    return;
                }
                if let Some(coord) = self.grid.cell_at(mouse.column, mouse.row) {
                    self.cursor = coord;
                    self.place();
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                if self.overlay == Overlay::None {
                    if let Some(coord) = self.grid.cell_at(mouse.column, mouse.row) {
                        self.cursor = coord;
                    }
                }
            }
            MouseEventKind::ScrollDown => {
                if self.overlay == Overlay::Settings {
                    self.settings_row = (self.settings_row + 1) % SETTING_ROWS;
                } else {
                    self.select_pv(1);
                }
            }
            MouseEventKind::ScrollUp => {
                if self.overlay == Overlay::Settings {
                    self.settings_row = (self.settings_row + SETTING_ROWS - 1) % SETTING_ROWS;
                } else {
                    self.select_pv(-1);
                }
            }
            _ => {}
        }
    }

    fn move_cursor(&mut self, dx: i32, dy: i32) {
        let size = i32::from(self.game.size());
        let x = (i32::from(self.cursor.x) + dx).clamp(0, size - 1);
        let y = (i32::from(self.cursor.y) + dy).clamp(0, size - 1);
        self.cursor = Coord::new(x as u8, y as u8);
    }

    fn select_pv(&mut self, delta: i32) {
        let count = self.analysis.snapshot().num_pv.max(1) as i32;
        self.selected_pv = (self.selected_pv as i32 + delta).clamp(0, count - 1) as usize;
    }

    fn copy_position(&mut self) {
        let text = self.game.position_string();
        if text.is_empty() {
            self.set_status("局面为空");
            return;
        }
        // OSC 52: works in most modern terminals (kitty, alacritty, foot, wezterm...).
        use std::io::Write;
        let encoded = base64(text.as_bytes());
        let seq = format!("\x1b]52;c;{encoded}\x07");
        let mut out = std::io::stdout();
        let _ = out.write_all(seq.as_bytes());
        let _ = out.flush();
        self.set_status("局面代码已复制（OSC52）");
    }

    pub fn set_status(&mut self, text: &str) {
        self.status = Some((text.to_string(), Instant::now()));
        self.dirty = true;
    }

    /// Position string of the PV that should be previewed on the board.
    pub fn preview_line(&self) -> Vec<Coord> {
        if !self.preview {
            return Vec::new();
        }
        self.analysis
            .snapshot()
            .pvs
            .into_iter()
            .find(|pv| pv.rank == self.selected_pv)
            .map(|pv| pv.line)
            .unwrap_or_default()
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.turn_start
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0)
    }
}

fn base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gomocalc_core::CoordMode;

    #[test]
    fn grid_hit_test() {
        let grid = GridGeom {
            x0: 5,
            y0: 3,
            size: 15,
            cell_w: 2,
            cell_h: 1,
        };
        assert_eq!(grid.cell_at(5, 3), Some(Coord::new(0, 0)));
        assert_eq!(grid.cell_at(6, 3), Some(Coord::new(0, 0)));
        assert_eq!(grid.cell_at(7, 3), Some(Coord::new(1, 0)));
        assert_eq!(grid.cell_at(4, 3), None);
        assert_eq!(grid.cell_at(5, 2), None);
        assert_eq!(grid.cell_at(5 + 29, 3), Some(Coord::new(14, 0)));
        assert_eq!(grid.cell_at(5 + 30, 3), None);
        assert_eq!(grid.cell_at(5, 3 + 14), Some(Coord::new(0, 14)));
        assert_eq!(grid.cell_at(5, 3 + 15), None);

        let big = GridGeom {
            x0: 5,
            y0: 3,
            size: 15,
            cell_w: 4,
            cell_h: 2,
        };
        assert_eq!(big.cell_at(5, 3), Some(Coord::new(0, 0)));
        assert_eq!(big.cell_at(8, 4), Some(Coord::new(0, 0)));
        assert_eq!(big.cell_at(9, 5), Some(Coord::new(1, 1)));
        assert_eq!(big.cell_at(5 + 59, 3 + 29), Some(Coord::new(14, 14)));
    }

    fn fake_engine(tag: &str) -> Engine {
        use std::io::Write;
        use std::process::Command;
        let path = std::env::temp_dir().join(format!(
            "gomocalc-tui-app-{}-{tag}.sh",
            std::process::id()
        ));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(
            br#"while IFS= read -r line; do
    case "$line" in
        ABOUT*) echo 'name="FakeRapfi", version="0.0"';;
        YXNBEST*) echo 'INFO PV 0'; echo 'INFO NUMPV 1'; echo 'INFO DEPTH 12';
                  echo 'INFO EVAL 123'; echo 'INFO WINRATE 0.6';
                  echo 'INFO BESTLINE 6,7 7,8'; echo 'INFO PV DONE'; echo '6,7';;
        YXSHOWFORBID*) echo 'FORBID 0607.';;
        YXSTOP*) ;;
    esac
done"#,
        )
        .unwrap();
        drop(file);
        let mut cmd = Command::new("sh");
        cmd.arg(&path);
        Engine::spawn(cmd, CoordMode::XFlipY, 15).unwrap()
    }

    /// Fake engine that never returns a best move on its own (like an
    /// unlimited search) and logs every command it receives.
    fn fake_engine_endless(tag: &str) -> (Engine, std::path::PathBuf) {
        use std::io::Write;
        use std::process::Command;
        let path = std::env::temp_dir().join(format!(
            "gomocalc-tui-endless-{}-{tag}.sh",
            std::process::id()
        ));
        let log = path.with_extension("log");
        let mut file = std::fs::File::create(&path).unwrap();
        write!(
            file,
            r#"LOG={}
while IFS= read -r line; do
    printf '%s\n' "$line" >> "$LOG"
    case "$line" in
        ABOUT*) echo 'name="FakeRapfi", version="0.0"';;
        YXNBEST*) ;;
        YXSHOWFORBID*) ;;
        YXSTOP*) echo '6,7';;
    esac
done
"#,
            log.display()
        )
        .unwrap();
        drop(file);
        let mut cmd = Command::new("sh");
        cmd.arg(&path);
        (Engine::spawn(cmd, CoordMode::XFlipY, 15).unwrap(), log)
    }

    #[test]
    fn endless_analysis_ignores_the_time_budget() {
        let (engine, log) = fake_engine_endless("budget");
        let game = Game::new(15, Rule::Freestyle).unwrap();
        let mut app = App::new(
            engine,
            game,
            SearchOptions {
                time_ms: 200,
                ..Default::default()
            },
            "name=\"Fake\"".to_string(),
            true,
            false,
        );
        app.analyze_endless();
        assert!(app.thinking);
        assert!(app.endless);

        // the engine is told that there is no time limit
        let mut seen = String::new();
        for _ in 0..100 {
            seen = std::fs::read_to_string(&log).unwrap_or_default();
            if seen.contains("INFO TIMEOUT_TURN 0") && seen.contains("INFO TIMEOUT_MATCH 0") {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen.contains("INFO TIMEOUT_TURN 0"), "commands:\n{seen}");
        assert!(seen.contains("INFO TIMEOUT_MATCH 0"), "commands:\n{seen}");
        assert!(
            seen.find("INFO TIMEOUT_MATCH 0") < seen.find("INFO TIMEOUT_TURN 0"),
            "unlimited time needs MATCH before TURN:\n{seen}"
        );

        // long past the normal budget the search keeps running
        app.turn_start = Some(Instant::now() - Duration::from_secs(3600));
        app.tick();
        assert!(app.thinking, "endless search must not hit the watchdog");

        // s stops it and the next analysis is timed again
        app.stop();
        assert!(!app.thinking);
        assert!(!app.endless);
        app.analyze();
        assert!(!app.endless);
        let mut seen = String::new();
        for _ in 0..100 {
            seen = std::fs::read_to_string(&log).unwrap_or_default();
            if seen.contains("INFO TIMEOUT_TURN 200") {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen.contains("INFO TIMEOUT_TURN 200"), "commands:\n{seen}");
    }

    #[test]
    fn place_starts_search_and_records_result() {
        let engine = fake_engine("flow");
        let game = Game::new(15, Rule::Freestyle).unwrap();
        let mut app = App::new(
            engine,
            game,
            SearchOptions {
                time_ms: 200,
                ..Default::default()
            },
            "name=\"Fake\"".to_string(),
            true,
            false,
        );
        app.cursor = Coord::new(7, 7);
        app.place();
        assert!(app.thinking, "place() should start a search");
        assert_eq!(app.game.moves().len(), 1);

        for _ in 0..200 {
            app.tick();
            if app.last_result.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let result = app.last_result.as_ref().expect("result");
        assert_eq!(result.best, Some(Coord::new(6, 7)));
        assert!(!app.thinking);
        // after black's move it is white to move, so black winrate = 1 - 0.6
        assert_eq!(app.history.last().copied(), Some(40));
        // follow_best moved the cursor to the engine's move
        assert_eq!(app.cursor, Coord::new(6, 7));
    }

    #[test]
    fn renju_forbid_points_are_fetched_and_block_moves() {
        let engine = fake_engine("forbid");
        let game = Game::new(15, Rule::Renju).unwrap();
        let mut app = App::new(
            engine,
            game,
            SearchOptions {
                rule: Rule::Renju,
                ..Default::default()
            },
            "x".to_string(),
            false,
            false,
        );
        app.refresh_forbid();
        for _ in 0..100 {
            app.tick();
            if !app.analysis.forbid().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(app.analysis.forbid(), &[Coord::new(6, 7)]);

        app.cursor = Coord::new(6, 7);
        app.place();
        assert_eq!(app.game.moves().len(), 0, "forbidden move must be rejected");
        assert!(app.status.is_some());
    }

    #[test]
    fn undo_clears_analysis() {
        let engine = fake_engine("undo");
        let game = Game::new(15, Rule::Freestyle).unwrap();
        let mut app = App::new(
            engine,
            game,
            SearchOptions::default(),
            "x".to_string(),
            false,
            false,
        );
        app.cursor = Coord::new(7, 7);
        app.place();
        assert_eq!(app.game.moves().len(), 1);
        app.undo();
        assert_eq!(app.game.moves().len(), 0);
        assert!(app.last_result.is_none());
    }

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"h8i9"), "aDhpOQ==");
    }
}
