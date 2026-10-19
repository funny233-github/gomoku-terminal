//! `gomocalc-tui` — terminal UI for Gomoku/Renju analysis.

mod app;
mod ui;

use std::io::stdout;
use std::process::ExitCode;
use std::path::PathBuf;
use std::time::Duration;

use clap::Parser;
use gomocalc_core::coord::coord_mode_from_config;
use gomocalc_core::{CoordMode, Engine, EngineConfig, Game, Rule, SearchOptions};
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event,
};
use ratatui::crossterm::execute;

use app::App;

#[derive(Parser, Clone, Debug)]
#[command(
    name = "gomocalc-tui",
    version,
    about = "Terminal Gomoku Calculator (Rapfi backend)"
)]
struct Args {
    /// Path to the Rapfi executable.
    #[arg(long, default_value = "rapfi", value_name = "PATH")]
    engine: PathBuf,

    /// Rapfi config file (passed as `--config`).
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Board size.
    #[arg(long, default_value_t = 15)]
    size: u8,

    /// Rule id: 0 freestyle, 1 standard, 2/4 renju, 5 swap1, 6 swap2.
    #[arg(long, default_value_t = 0)]
    rule: u8,

    /// Override the config's coord_conversion_mode (none, X_flipY, flipY_X).
    #[arg(long, value_name = "MODE")]
    coord_mode: Option<String>,

    /// Thinking time per move, milliseconds.
    #[arg(long, default_value_t = 5000)]
    time_ms: u64,

    /// Total match time, milliseconds.
    #[arg(long, default_value_t = 9999000)]
    match_ms: u64,

    /// Maximum search depth.
    #[arg(long, default_value_t = 64)]
    depth: i32,

    /// Maximum nodes (0 = unlimited).
    #[arg(long, default_value_t = 0)]
    nodes: u64,

    /// Number of principal variations.
    #[arg(long, default_value_t = 1)]
    multipv: u16,

    /// Thread count (0 = config default).
    #[arg(long, default_value_t = 0)]
    threads: u16,

    /// Strength limit, 0..=100.
    #[arg(long, default_value_t = 100)]
    strength: i32,

    /// Candidate range, 0..=5.
    #[arg(long, default_value_t = 3)]
    cand_range: u8,

    /// Transposition table size in MiB.
    #[arg(long, default_value_t = 128)]
    hash_mb: u64,

    /// Enable pondering.
    #[arg(long)]
    ponder: bool,

    /// Do not start analysis automatically after a move.
    #[arg(long)]
    no_auto: bool,

    /// Do not capture the mouse (terminal text selection stays usable).
    #[arg(long)]
    no_mouse: bool,

    /// Use ASCII board glyphs (X/O/+/.) instead of ●○•·.
    #[arg(long)]
    ascii: bool,

    /// Start from a position: `--moves h8 i9` or `--moves h8i9`.
    #[arg(long = "moves", num_args = 1.., value_name = "MOVE")]
    moves: Vec<String>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn resolve_mode(args: &Args) -> Result<CoordMode, Box<dyn std::error::Error>> {
    if let Some(value) = &args.coord_mode {
        return CoordMode::parse(value).ok_or_else(|| {
            format!("unknown coord mode {value:?} (use none, X_flipY or flipY_X)").into()
        });
    }
    match &args.config {
        Some(path) => Ok(coord_mode_from_config(path)?),
        None => Ok(CoordMode::None),
    }
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let rule = Rule::from_id(args.rule).ok_or_else(|| {
        format!("unknown rule id {} (use 0,1,2,5,6)", args.rule)
    })?;
    let mode = resolve_mode(&args)?;
    let mut config = EngineConfig {
        program: args.engine.clone(),
        coord_mode: mode,
        size: args.size,
        ..Default::default()
    };
    if let Some(path) = &args.config {
        config.args.push("--config".into());
        config.args.push(path.into());
    }

    let mut engine = Engine::launch(&config)?;
    let about = engine.handshake(config.handshake_timeout)?;
    let opts = SearchOptions {
        rule,
        threads: args.threads,
        cand_range: args.cand_range,
        strength: args.strength,
        time_ms: args.time_ms,
        match_ms: args.match_ms,
        time_left_ms: args.match_ms,
        max_depth: args.depth,
        max_nodes: args.nodes,
        multipv: args.multipv,
        ponder: args.ponder,
        hash_mb: args.hash_mb,
        ..Default::default()
    };
    engine.configure(&opts)?;

    let mut game = Game::new(args.size, rule)?;
    if !args.moves.is_empty() {
        let text = args.moves.join(" ");
        game.set_moves(&gomocalc_core::parse_position(&text, args.size)?)?;
    }
    let mut app = App::new(
        engine,
        game,
        opts,
        about,
        !args.no_auto,
        !args.no_mouse,
    );
    app.ascii = args.ascii;
    app.refresh_forbid();

    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(stdout(), DisableMouseCapture);
        ratatui::restore();
        hook(info);
    }));

    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut app);
    let _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
    app.engine.shutdown();
    result
}

fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut mouse_on = false;
    if app.mouse {
        execute!(stdout(), EnableMouseCapture)?;
        mouse_on = true;
    }

    loop {
        app.tick();
        if app.dirty || app.thinking {
            if app.thinking {
                app.spinner = app.spinner.wrapping_add(1);
            }
            terminal.draw(|frame| ui::render(frame, app))?;
            app.dirty = false;
        }

        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(key) => app.on_key(key),
                Event::Mouse(mouse) => app.on_mouse(mouse),
                Event::Resize(_, _) => app.dirty = true,
                _ => {}
            }
        }

        if app.mouse != mouse_on {
            mouse_on = app.mouse;
            if mouse_on {
                execute!(stdout(), EnableMouseCapture)?;
            } else {
                execute!(stdout(), DisableMouseCapture)?;
            }
            app.dirty = true;
        }

        if app.quit {
            break;
        }
    }
    Ok(())
}
