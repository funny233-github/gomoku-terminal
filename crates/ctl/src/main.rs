//! `gomocalc-ctl` — thin CLI over `gomocalc-core`.
//!
//! Two uses:
//! * `best` — one-shot analysis, for scripting and for the "play black against
//!   the web version" test.
//! * `repl` — interactive best-move helper.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use gomocalc_core::coord::coord_mode_from_config;
use gomocalc_core::{
    analyze_blocking, parse_position, AnalysisResult, Coord, CoordMode, Engine, EngineConfig, Game,
    Rule, SearchOptions,
};

#[derive(Parser)]
#[command(
    name = "gomocalc-ctl",
    version,
    about = "Rapfi backend control tool: best move analysis and a small REPL"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Analyze a position once and print the best move.
    Best(BestArgs),
    /// Interactive best-move REPL.
    Repl(ReplArgs),
    /// Print engine identification and exit.
    About(EngineArgs),
}

#[derive(Args, Clone, Debug)]
struct EngineArgs {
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
    /// Default: read it from --config, else none.
    #[arg(long, value_name = "MODE")]
    coord_mode: Option<String>,

    /// Thinking time per move, milliseconds.
    #[arg(long, default_value_t = 3000)]
    time_ms: u64,

    /// Total match time, milliseconds.
    #[arg(long, default_value_t = 9999000)]
    match_ms: u64,

    /// Maximum search depth.
    #[arg(long, default_value_t = 64)]
    depth: i32,

    /// Maximum nodes (0 = keep the config default).
    #[arg(long, default_value_t = 0)]
    nodes: u64,

    /// Number of principal variations.
    #[arg(long, default_value_t = 1)]
    multipv: u16,

    /// Thread count (0 = keep the config default).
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

    /// Print engine stderr diagnostics at the end.
    #[arg(long)]
    verbose: bool,
}

#[derive(Args)]
struct BestArgs {
    #[command(flatten)]
    eng: EngineArgs,

    /// Position moves: `--moves h8 i9` or `--moves h8i9`.
    #[arg(long = "moves", num_args = 1.., value_name = "MOVE")]
    moves: Vec<String>,

    /// Machine readable output.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct ReplArgs {
    #[command(flatten)]
    eng: EngineArgs,
}

struct Session {
    engine: Engine,
    opts: SearchOptions,
    game: Game,
    about: String,
    mode: CoordMode,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Best(args) => run_best(args),
        Command::Repl(args) => run_repl(args),
        Command::About(args) => run_about(args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn resolve_mode(args: &EngineArgs) -> gomocalc_core::Result<CoordMode> {
    if let Some(value) = &args.coord_mode {
        return CoordMode::parse(value)
            .ok_or_else(|| gomocalc_core::Error::Config(format!("unknown coord mode {value:?}")));
    }
    match &args.config {
        Some(path) => coord_mode_from_config(path),
        None => Ok(CoordMode::None),
    }
}

fn start(args: &EngineArgs) -> gomocalc_core::Result<Session> {
    let rule = Rule::from_id(args.rule).ok_or_else(|| {
        gomocalc_core::Error::Config(format!("unknown rule id {} (use 0,1,2,5,6)", args.rule))
    })?;
    let mode = resolve_mode(args)?;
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

    Ok(Session {
        engine,
        opts,
        game: Game::new(args.size, rule)?,
        about,
        mode,
    })
}

fn run_best(args: BestArgs) -> gomocalc_core::Result<()> {
    let mut session = start(&args.eng)?;
    let rule = session.opts.rule;
    let joined = args.moves.join(" ");
    let mut game = Game::new(args.eng.size, rule)?;
    if !joined.trim().is_empty() {
        game.set_moves(&parse_position(&joined, args.eng.size)?)?;
    }
    session.game = game;

    let result = analyze_blocking(
        &mut session.engine,
        &session.game,
        &session.opts,
        Duration::from_secs(5),
    )?;
    print_result(&session, &result, args.json);

    if args.eng.verbose {
        for line in session.engine.diagnostics() {
            eprintln!("[engine] {line}");
        }
    }
    Ok(())
}

fn run_about(args: EngineArgs) -> gomocalc_core::Result<()> {
    let session = start(&args)?;
    println!("{}", session.about);
    println!(
        "board {}  rule {}  coord_mode {}",
        session.game.size(),
        session.opts.rule.name(),
        session.mode.name()
    );
    if args.verbose {
        for line in session.engine.diagnostics() {
            println!("[engine] {line}");
        }
    }
    Ok(())
}

fn print_result(session: &Session, result: &AnalysisResult, json: bool) {
    let size = session.game.size();
    let notation = |c: Coord| c.notation(size);
    if json {
        let value = serde_json::json!({
            "engine": session.about,
            "size": size,
            "rule": session.opts.rule.id(),
            "coord_mode": session.mode.name(),
            "moves": session.game.moves().iter().map(|c| notation(*c)).collect::<Vec<_>>(),
            "best": result.best.map(notation),
            "best_xy": result.best.map(|c| [c.x, c.y]),
            "eval": result.eval,
            "winrate": result.winrate,
            "depth": result.depth,
            "seldepth": result.seldepth,
            "nodes": result.nodes,
            "time_ms": result.time_ms,
            "num_pv": result.num_pv,
            "pv": result.pv.iter().map(|c| notation(*c)).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string(&value).expect("json"));
    } else {
        let best = result.best.map(notation).unwrap_or_else(|| "?".into());
        let eval = result
            .eval
            .as_ref()
            .map(|e| e.raw().to_string())
            .unwrap_or_else(|| "?".into());
        let winrate = result
            .winrate
            .map(|w| format!("{:.1}%", w * 100.0))
            .unwrap_or_else(|| "?".into());
        println!(
            "best {}  eval {}  winrate {}  depth {}  nodes {}  time {}ms",
            best,
            eval,
            winrate,
            result.depth.map(|d| d.to_string()).unwrap_or_else(|| "?".into()),
            format_count(result.nodes),
            result.time_ms
        );
        if result.eval.is_none() && result.depth.is_none() {
            println!("(no search info: opening/book move)");
        }
        if !result.pv.is_empty() {
            println!(
                "pv    {}",
                result
                    .pv
                    .iter()
                    .map(|c| notation(*c))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
    }
}

fn format_count(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2}G", n as f64 / 1e9)
    } else if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

fn run_repl(args: ReplArgs) -> gomocalc_core::Result<()> {
    let mut session = start(&args.eng)?;
    println!("engine : {}", session.about);
    println!(
        "board  : {}x{}  rule {}  coord {}",
        session.game.size(),
        session.game.size(),
        session.opts.rule.name(),
        session.mode.name()
    );
    println!("commands: <move> | b=analyze | u=undo | p=board | f=forbid | t <ms> | q=quit");
    print_board(&session.game);

    let stdin = std::io::stdin();
    let mut line = String::new();
    loop {
        print!("\n> ");
        std::io::stdout().flush().ok();
        line.clear();
        if stdin.lock().read_line(&mut line)? == 0 {
            break;
        }
        let input = line.trim();
        if input.is_empty() || input == "b" || input == "best" {
            analyze_once(&mut session)?;
        } else if input == "q" || input == "quit" || input == "exit" {
            break;
        } else if input == "u" || input == "undo" {
            if let Some(mv) = session.game.undo() {
                println!("undo {}", mv.notation(session.game.size()));
                print_board(&session.game);
            } else {
                println!("nothing to undo");
            }
        } else if input == "p" || input == "pos" {
            print_board(&session.game);
        } else if input == "f" || input == "forbid" {
            show_forbid(&mut session)?;
        } else if let Some(rest) = input.strip_prefix("t ") {
            match rest.trim().parse::<u64>() {
                Ok(ms) if ms > 0 => {
                    session.opts.time_ms = ms;
                    println!("time {}ms", ms);
                }
                _ => println!("usage: t <milliseconds>"),
            }
        } else {
            match parse_position(input, session.game.size()) {
                Ok(moves) => {
                    for mv in moves {
                        if let Err(e) = session.game.push(mv) {
                            println!("{e}");
                            break;
                        }
                        println!("play {}", mv.notation(session.game.size()));
                    }
                    print_board(&session.game);
                }
                Err(e) => println!("{e}"),
            }
        }
    }
    Ok(())
}

fn analyze_once(session: &mut Session) -> gomocalc_core::Result<()> {
    let result = analyze_blocking(
        &mut session.engine,
        &session.game,
        &session.opts,
        Duration::from_secs(5),
    )?;
    print_result(session, &result, false);
    // Apply the engine's move so the next input is the opponent's reply.
    if let Some(best) = result.best {
        match session.game.push(best) {
            Ok(()) => {}
            Err(e) => println!("(not applied: {e})"),
        }
    }
    Ok(())
}

fn show_forbid(session: &mut Session) -> gomocalc_core::Result<()> {
    session.engine.write_board(&session.game)?;
    session.engine.show_forbid()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match session.engine.recv_timeout(Duration::from_millis(50)) {
            Ok(gomocalc_core::EngineEvent::Forbid(points)) => {
                if points.is_empty() {
                    println!("no forbidden points");
                } else {
                    println!(
                        "forbidden: {}",
                        points
                            .iter()
                            .map(|c| c.notation(session.game.size()))
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                }
                return Ok(());
            }
            Ok(_) => {}
            Err(gomocalc_core::Error::Timeout) => {}
            Err(e) => return Err(e),
        }
    }
    println!("forbid: no answer from engine");
    Ok(())
}

fn print_board(game: &Game) {
    let size = game.size();
    let mut out = String::new();
    out.push_str("   ");
    for x in 0..size {
        out.push_str(&format!("{} ", (b'A' + x) as char));
    }
    out.push('\n');
    for y in 0..size {
        out.push_str(&format!("{:>2} ", size - y));
        for x in 0..size {
            let c = Coord::new(x, y);
            let ch = match game.color_at(c) {
                Ok(Some(gomocalc_core::Color::Black)) => 'X',
                Ok(Some(gomocalc_core::Color::White)) => 'O',
                Ok(None) => '.',
                Err(_) => '?',
            };
            out.push_str(&format!("{ch} "));
        }
        out.push('\n');
    }
    out.push_str("   ");
    for x in 0..size {
        out.push_str(&format!("{} ", (b'A' + x) as char));
    }
    print!("{out}");
    if let Some((a, b)) = game.win_line() {
        println!(
            "winner: {}  line {} - {}",
            game.winner().map(|w| w.name()).unwrap_or("?"),
            a.notation(size),
            b.notation(size)
        );
    }
}
