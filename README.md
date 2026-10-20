# Gomoku Terminal

TUI for Gomoku/Renju analysis, backed by the [Rapfi](https://github.com/dhbloo/rapfi) engine.

Three crates: the backend (`gomocalc-core`), a CLI used to drive and verify it
(`gomocalc-ctl`), and the terminal UI (`gomocalc-tui`). The TUI links the backend
in-process; there is no daemon or IPC layer.

## Layout

```
crates/core/     gomocalc-core  engine process, protocol, analysis, game state
crates/ctl/      gomocalc-ctl   CLI: `best`, `repl`, `about`
crates/tui/      gomocalc-tui   terminal UI (ratatui + crossterm)
```

`core` has no UI and no async runtime: one engine child process, one reader thread,
`std::sync::mpsc` for events. The TUI links `core` directly and drives it from its
event loop (`Engine::try_recv` / `Analysis::feed`); there is no IPC layer.

## Engine requirements

The backend spawns a **native** Rapfi executable. The `build/` directory of the rapfi
repo only contains the WebAssembly build (`rapfi-*.wasm` + `rapfi.data`, which is the
Emscripten preloaded filesystem: `config.toml` followed by the NNUE weights) — that
cannot be spawned as a process.

Build Rapfi natively on the host (clang is recommended upstream):

```bash
cd rapfi/Rapfi
cmake --preset x64-clang-Native
cmake --build build/x64-clang-Native
```

Then put `config.toml` and the weight files next to the binary (or pass `--config`):

```bash
gomocalc-ctl best --engine ./rapfi --config ./config.toml --moves h8 i9
```

The backend reads `coord_conversion_mode` from that config and converts coordinates,
so `X_flipY` (gomoku-calculator), `none` (Piskvork) and `flipY_X` (Yixin-Board) all work
without any changes on the frontend side.

## Build

```bash
cargo build            # debug
cargo test
cargo build --release
```

In the sandbox VM the repository is mounted `noexec`, so build artifacts must live on the
VM disk:

```bash
CARGO_TARGET_DIR=/tmp/gomocalc-target cargo build
```

## Usage

### One-shot analysis

```bash
# empty board: Rapfi answers its opening move (center) without a search
gomocalc-ctl best --engine ./rapfi --config ./config.toml

# position H8 (black), I9 (white); black to move
gomocalc-ctl best --engine ./rapfi --config ./config.toml \
    --moves h8 i9 --time-ms 5000 --multipv 3

# machine readable
gomocalc-ctl best ... --json
```

Text output:

```
best H7  eval 389  winrate 82.6%  depth 23  nodes 1.6M  time 1448ms
pv    H7 G9 I8 J8 K7 H9 J9 K10 I7 J7 J6 I6 I5 H4 F8 H5 K8 K5 I10 H11 E8 G8 F7
```

JSON output:

```json
{"engine":"name=\"Rapfi\", version=\"0.43.02 ...\"","size":15,"rule":0,
 "coord_mode":"X_flipY","moves":["H8","I9"],"best":"H7","best_xy":[7,8],
 "eval":{"kind":"score","value":309,"raw":"309"},"winrate":0.774,
 "depth":15,"seldepth":26,"nodes":155906,"time_ms":135,"num_pv":2,
 "pv":["H7","G8","J9", "..."]}
```

`eval.kind` is `score`, `mate` (`value` = plies, positive = side to move wins),
`mate_unknown` or `none`. `winrate` is from the side to move's perspective.
`best_xy` is `[x, y]` with `y` counted from the top.

### REPL

```bash
gomocalc-ctl repl --engine ./rapfi --config ./config.toml --time-ms 5000
```

* `<move>` (e.g. `h8`, `h8i9`) plays moves for the side to move
* empty line or `b` — analyze and **apply** the engine's move
* `u` undo, `p` print board, `f` forbidden points (Renju), `t <ms>` time, `q` quit

Typical game against an opponent: start with `b` (black's first move is applied),
type the opponent's reply, press Enter, repeat.

### TUI

```bash
cargo run --release -p gomocalc-tui -- \
  --engine engine/rapfi --config engine/config.toml \
  --threads 8 --time-ms 5000 --multipv 3
```

Board on the left (wooden surface, grid lines, coordinates on both sides, star
points, optional move numbers, last move marked with a red dot, winning line
highlighted), analysis panel on the
right: depth / eval / win rate / nodes / speed / time, the MultiPV table, the
best line, the position code and a black-win-rate sparkline.

The board scales with the terminal: cells are 4×2, 3×2, 2×2 or 2×1 characters,
picking the largest size that still leaves room for the analysis panel. A real
grid (`┼───┼` / `│`) is drawn whenever the cell height is 2, which needs at
least **36 terminal rows** for a 15×15 board (`2*size + 3` board rows plus the
header and status line); shorter terminals fall back to the dot layout.

Mouse is enabled by default: **left click plays**, right click only moves the
cursor, the wheel switches PV. Press `M` to release the mouse when you need
terminal text selection (`y` copies the position code through OSC 52).

| Key | Action |
|---|---|
| `hjkl` / arrows | move cursor |
| `Enter` / `Space` / left click | play |
| `a` | analyse current position (time budget) |
| `A` | analyse until you stop it — Rapfi runs with no time limit |
| `s` | stop analysis |
| `u` | undo |
| `n` | new game (keeps settings) |
| `r` / `f` / `v` | rotate 90° / flip horizontally / flip vertically |
| `d` | re-query forbidden points (Renju) |
| `i` | toggle move numbers |
| `e` | best-move label: none / score / win rate |
| `c` | toggle the cursor highlight (off by default) |
| `b` | follow the best move with the cursor |
| `[` `]` / wheel | select PV |
| `Tab` | preview the selected PV on the board |
| `m` | cycle MultiPV (1/2/3/5/10) |
| `t` / `T` | halve / double thinking time |
| `y` | copy position code (OSC 52) |
| `M` | toggle mouse capture |
| `F2` / `,` | settings |
| `?` / `F1` | help |
| `q` / `Ctrl-C` | quit |

The best move is marked with a green dot; `e` cycles what is written next
to it (nothing, the engine score such as `M13`/`321`, or the win rate such
as `92%`). The cursor highlight is off by default (the cursor position is
shown at the start of the status line); `c` turns the highlight back on.

Under `--rule 2` (Renju) the forbidden points for black are requested together
with every search, marked with `×` on the board and counted in the status line;
playing on one is rejected. `d` re-queries them manually.

Start from an existing position with `--moves`:

```bash
cargo run --release -p gomocalc-tui -- ... --rule 2 --moves F10 A15 H8 A14
```

Analysis starts automatically after each move; pass `--no-auto` to disable that.
Press `A` to let the engine think for as long as you like (it keeps deepening
until `s`); `a` goes back to the normal time budget.
`--no-mouse` starts with mouse capture off. `--ascii` switches the board to
`X/O`, `+` intersections, `-`/`|` lines and `.` dots, for terminals that render
ambiguous-width glyphs as double width.

## Options

| Flag | Default | Engine command |
|---|---|---|
| `--engine PATH` | `rapfi` | executable |
| `--config PATH` | – | `--config` |
| `--size N` | 15 | `START N` |
| `--rule N` | 0 | `INFO RULE` (0 freestyle, 1 standard, 2/4 renju, 5 swap1, 6 swap2) |
| `--time-ms N` | 3000 | `INFO TIMEOUT_TURN` |
| `--match-ms N` | 9999000 | `INFO TIMEOUT_MATCH` |
| `--depth N` | 64 | `INFO MAX_DEPTH` |
| `--nodes N` | 0 | `INFO MAX_NODE` |
| `--multipv N` | 1 | `YXNBEST N` |
| `--threads N` | 0 (config) | `INFO THREAD_NUM` |
| `--strength N` | 100 | `INFO STRENGTH` |
| `--cand-range N` | 3 | `INFO CAUTION_FACTOR` |
| `--hash-mb N` | 128 | `INFO HASH_SIZE` (KB) |
| `--ponder` | off | `INFO PONDERING` |
| `--coord-mode` | from config | coordinate conversion override |

`SHOW_DETAIL` is always 3: the backend needs the `INFO` stream.

## Coordinates

External convention everywhere in this crate (same as gomoku-calculator):

* `x` = column from the left, 0-based
* `y` = row from the **top**, 0-based
* `Coord::new(7, 7)` on 15x15 is `H8`; `Coord::new(0, 14)` is `A1`

Conversion to/from Rapfi's protocol coordinates happens inside the engine reader/writer,
based on the config's `coord_conversion_mode`.

## Tests

```bash
cargo test
```

* unit tests: coordinates/notation, all three coord modes, rules and win detection,
  protocol line parsing, PV aggregation and eval parsing
* `tests/fake_engine.rs`: spawns a shell script as a fake engine and checks the whole
  process pipe, including coord conversion
* TUI: grid hit-testing, keyboard/mouse state flow against a fake engine, and headless
  renders with ratatui's `TestBackend` (board, panel, help and settings overlays)

## Environment notes

* **musl / Alpine**: musl's default pthread stack is 128 KiB; Rapfi's search threads
  overflow it and crash in `MovePicker::scoreAllMoves`. This is not a Rapfi bug and does
  not happen on glibc hosts (8 MiB default). For development inside an Alpine VM a
  preload shim that forces 8 MiB stacks is enough.
* The `--verbose` flag prints engine stderr lines after a run.
