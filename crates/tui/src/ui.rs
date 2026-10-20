//! Rendering: header, board, analysis panel, footer, overlays.

use std::collections::HashMap;

use gomocalc_core::{AnalysisSnapshot, Color as StoneColor, Coord, Rule};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Gauge, Paragraph, Row, Sparkline, Table, Wrap};
use ratatui::Frame;

use crate::app::{App, EvalDisplay, GridGeom, Overlay, SETTING_ROWS};

const DIM: Style = Style::new().fg(Color::DarkGray);
/// Wooden board, like the web version's board.
const BOARD_BG: Color = Color::Rgb(196, 160, 82);
const BOARD_LINE: Color = Color::Rgb(104, 80, 34);
const BOARD_STAR: Color = Color::Rgb(78, 58, 24);
const BOARD_LABEL: Color = Color::Rgb(88, 66, 28);
/// Stones: black must look dark on the wooden board, white bright.
const STONE_BLACK: Color = Color::Rgb(18, 16, 14);
const STONE_WHITE: Color = Color::Rgb(252, 250, 244);
const LAST_MOVE: Color = Color::Rgb(190, 30, 30);
const BEST_MARK: Color = Color::Rgb(0, 110, 50);
/// Optional cursor (off by default): a single-cell marker exactly on the
/// intersection, so it can never look offset inside a wide cell.
const CURSOR_BG: Color = Color::Rgb(92, 126, 178);
const ACCENT: Style = Style::new().fg(Color::Cyan);
const WARN: Style = Style::new().fg(Color::LightRed);

pub fn render(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .split(area);

    render_header(frame, rows[0], app);
    render_main(frame, rows[1], app);
    render_footer(frame, rows[2], app);

    match app.overlay {
        Overlay::Help => render_help(frame, area),
        Overlay::Settings => render_settings(frame, area, app),
        Overlay::None => {}
    }
    if let Some(error) = app.error.clone() {
        render_error(frame, area, &error);
    }
}

fn render_header(frame: &mut Frame, area: Rect, app: &App) {
    let side = match app.game.winner() {
        Some(StoneColor::Black) => "黑胜",
        Some(StoneColor::White) => "白胜",
        None => match app.game.side_to_move() {
            StoneColor::Black => "黑方行棋",
            StoneColor::White => "白方行棋",
        },
    };
    let right = format!(
        "{} | {} | {}×{} | {} ",
        short_version(&app.about),
        rule_label(app.opts.rule),
        app.game.size(),
        app.game.size(),
        side
    );
    let right_w = (display_width(&right) as u16).min(area.width);
    let cols = Layout::horizontal([Constraint::Fill(1), Constraint::Length(right_w)]).split(area);

    let left = Line::from(vec![
        Span::styled(
            " 五子棋计算器",
            Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        ),
        Span::styled(" · Gomoku Terminal", DIM),
    ]);
    frame.render_widget(Paragraph::new(left), cols[0]);
    frame.render_widget(
        Paragraph::new(Span::styled(right, DIM)).alignment(Alignment::Right),
        cols[1],
    );
}

fn render_main(frame: &mut Frame, area: Rect, app: &mut App) {
    let size = u16::from(app.game.size());

    // Square cells (a terminal cell is about twice as tall as wide) look best;
    // prefer the biggest one that still leaves room for the analysis panel,
    // then fall back to filling the width alone.
    let candidates = [(6u16, 3u16), (4, 2), (3, 2), (2, 2), (2, 1)];
    let panel_w = 42u16;
    let gap = 2u16;
    let mut chosen = None;
    for with_panel in [true, false] {
        let reserved = if with_panel { panel_w + gap } else { 0 };
        for (cw, ch) in candidates {
            let (bw, bh) = board_size(size, cw, ch);
            if bh <= area.height && bw + reserved <= area.width {
                chosen = Some((cw, ch, with_panel));
                break;
            }
        }
        if chosen.is_some() {
            break;
        }
    }
    let (cell_w, cell_h, with_panel) = chosen.unwrap_or((2, 1, false));
    let (board_w, board_h) = board_size(size, cell_w, cell_h);
    let board_w = board_w.min(area.width);
    let board_h = board_h.min(area.height);

    let panel_w = if with_panel {
        panel_w.min(area.width.saturating_sub(board_w + gap))
    } else {
        0
    };
    let total = board_w + if panel_w >= 18 { gap + panel_w } else { 0 };
    let left = area.x + area.width.saturating_sub(total) / 2;
    let top = area.y + area.height.saturating_sub(board_h) / 2;

    let board_area = Rect {
        x: left,
        y: top,
        width: board_w,
        height: board_h,
    };
    draw_board(frame, board_area, app, cell_w, cell_h);

    if panel_w >= 18 {
        let panel_h = panel_height(app).min(area.height);
        let panel_area = Rect {
            x: left + board_w + gap,
            y: top,
            width: panel_w,
            height: panel_h,
        };
        draw_panel(frame, panel_area, app);
    }
}

/// Outer size of the board box for a given cell size.
fn board_size(size: u16, cell_w: u16, cell_h: u16) -> (u16, u16) {
    let w = (size - 1) * cell_w + (cell_w - 1) / 2 + 9;
    let h = (size - 1) * cell_h + (cell_h - 1) / 2 + 5;
    (w, h)
}

/// Height needed by the analysis panel, so it stays a compact card instead of
/// a full-height empty box.
fn panel_height(app: &App) -> u16 {
    let table_h = app.opts.multipv.clamp(1, 8) + 2;
    // 2 summary + table + 3 pv + 3 position + 3 chart + 2 borders
    13 + table_h
}

fn star_points(size: u8) -> Vec<u8> {
    let s = i32::from(size);
    let mut points = if s >= 9 {
        vec![3u8, (s / 2) as u8, (s - 4) as u8]
    } else {
        vec![(s / 2) as u8]
    };
    points.sort_unstable();
    points.dedup();
    points
}

fn draw_board(frame: &mut Frame, area: Rect, app: &mut App, cell_w: u16, cell_h: u16) {
    let size = app.game.size();
    let title = format!(" 棋盘 · {}×{} ", size, size);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(DIM)
        .title(Span::styled(title, Style::new().fg(Color::Gray)));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let (need_w, need_h) = board_size(u16::from(size), cell_w, cell_h);
    let need_w = need_w - 2;
    let need_h = need_h - 2;
    if inner.width < need_w || inner.height < need_h {
        frame.render_widget(Paragraph::new("终端太小，无法显示棋盘").style(WARN), inner);
        app.grid = GridGeom::default();
        return;
    }

    let x0 = inner.x + 3;
    let y0 = inner.y;
    app.grid = GridGeom {
        x0,
        y0,
        size,
        cell_w,
        cell_h,
    };

    let snapshot = app.analysis.snapshot();
    let best = snapshot
        .best_marker
        .or_else(|| app.last_result.as_ref().and_then(|r| r.best));
    let preview = app.preview_line();
    let mut move_no: HashMap<Coord, usize> = HashMap::new();
    for (i, coord) in app.game.moves().iter().enumerate() {
        move_no.insert(*coord, i + 1);
    }
    let last = app.game.last_move();
    let win = app.game.win_line();
    let stars = star_points(size);
    let cursor = app.cursor;
    let show_cursor = app.show_cursor;
    let show_index = app.show_index;
    let ascii = app.ascii;
    let best_label = best_label_for(app, &snapshot);
    let forbid = &snapshot.forbid;
    // A full grid needs a row for the vertical connectors.
    let grid_lines = cell_h >= 2;

    let (black, white, star, empty) = if ascii {
        if grid_lines {
            ('X', 'O', '*', '+')
        } else {
            ('X', 'O', '+', '.')
        }
    } else if grid_lines {
        ('●', '●', '•', '┼')
    } else {
        ('●', '●', '•', '·')
    };
    let (hline, vline) = if ascii { ('-', '|') } else { ('─', '│') };
    let line_style = Style::new().fg(BOARD_LINE).bg(BOARD_BG);

    struct CellView {
        style: Style,
        glyph: char,
        ann: char,
        ann_style: Style,
        is_best: bool,
    }

    let mut views: Vec<CellView> = Vec::with_capacity(usize::from(size) * usize::from(size));
    for y in 0..size {
        for x in 0..size {
            let coord = Coord::new(x, y);
            let stone = app.game.color_at(coord).ok().flatten();

            let (mut glyph, mut fg) = match stone {
                Some(StoneColor::Black) => (black, STONE_BLACK),
                Some(StoneColor::White) => (white, STONE_WHITE),
                None => {
                    if stars.contains(&x) && stars.contains(&y) {
                        (star, BOARD_STAR)
                    } else {
                        (empty, BOARD_LINE)
                    }
                }
            };


            // Markers (best move / forbid / PV preview) sit on the intersection
            // itself, so they read like ghost stones; move numbers sit next to
            // the stone so they never hide it.
            let mut ann = ' ';
            let mut ann_fg = BOARD_LINE;
            let mut best_here = false;
            // Keep the stone's own colour so the sides stay readable; the last
            // move gets a small red dot (or a red move number) next to it.
            if stone.is_some() && last == Some(coord) {
                ann = '•';
                ann_fg = LAST_MOVE;
            }
            if let Some(idx) = preview.iter().position(|c| *c == coord) {
                if stone.is_none() {
                    glyph = move_glyph(idx + 1);
                    fg = if idx == 0 {
                        LAST_MOVE
                    } else {
                        Color::Rgb(0, 84, 168)
                    };
                } else {
                    ann = move_glyph(idx + 1);
                    ann_fg = Color::LightBlue;
                }
            } else if forbid.contains(&coord) && stone.is_none() {
                glyph = if ascii { 'x' } else { '×' };
                fg = LAST_MOVE;
            } else if best == Some(coord) && stone.is_none() {
                // Green dot marks the point, the label next to it carries the
                // value. No tinted cell.
                glyph = if ascii { '*' } else { '•' };
                fg = BEST_MARK;
                best_here = true;
            } else if show_index {
                if let Some(n) = move_no.get(&coord) {
                    ann = move_glyph(*n);
                    ann_fg = if last == Some(coord) {
                        LAST_MOVE
                    } else {
                        Color::Rgb(56, 44, 20)
                    };
                }
            }

            let mut style = Style::new().fg(fg).bg(BOARD_BG);
            if let Some((a, b)) = win {
                if on_segment(coord, a, b) {
                    style = style.bg(Color::Rgb(92, 132, 184));
                }
            }

            let mut ann_style = style;
            if ann != ' ' {
                ann_style = ann_style.fg(ann_fg);
            }
            views.push(CellView {
                style,
                glyph,
                ann,
                ann_style,
                is_best: best_here,
            });
        }
    }

    let buf = frame.buffer_mut();

    // board background: the whole inside of the frame is wood
    for yy in inner.y..inner.y + inner.height {
        for xx in inner.x..inner.x + inner.width {
            buf[(xx, yy)].set_bg(BOARD_BG);
        }
    }

    // pass 1: cell backgrounds (win highlight / cursor)
    for y in 0..size {
        for x in 0..size {
            let cx = x0 + u16::from(x) * cell_w;
            let cy = y0 + u16::from(y) * cell_h;
            let view = &views[usize::from(y) * usize::from(size) + usize::from(x)];
            for dy in 0..cell_h {
                for dx in 0..cell_w {
                    let cell = &mut buf[(cx + dx, cy + dy)];
                    cell.set_symbol(" ");
                    cell.set_style(view.style);
                }
            }
        }
    }

    // pass 2: grid lines (only when a connector row exists)
    if grid_lines {
        for y in 0..size {
            for x in 0..size {
                let cx = x0 + u16::from(x) * cell_w;
                let cy = y0 + u16::from(y) * cell_h;
                let gx = cx + (cell_w - 1) / 2;
                let gy = cy + (cell_h - 1) / 2;
                if x + 1 < size {
                    for dx in 1..cell_w {
                        // keep whatever background the block already has, so
                        // the cursor highlight is not cut by the grid lines
                        let bg = buf[(gx + dx, gy)].bg;
                        let cell = &mut buf[(gx + dx, gy)];
                        cell.set_symbol(&hline.to_string());
                        cell.set_style(line_style.bg(bg));
                    }
                }
                if y + 1 < size {
                    for dy in 1..cell_h {
                        let bg = buf[(gx, gy + dy)].bg;
                        let cell = &mut buf[(gx, gy + dy)];
                        cell.set_symbol(&vline.to_string());
                        cell.set_style(line_style.bg(bg));
                    }
                }
            }
        }
    }

    // pass 3: stones / intersections and their annotations
    for y in 0..size {
        for x in 0..size {
            let cx = x0 + u16::from(x) * cell_w;
            let cy = y0 + u16::from(y) * cell_h;
            let gx = cx + (cell_w - 1) / 2;
            let gy = cy + (cell_h - 1) / 2;
            let view = &views[usize::from(y) * usize::from(size) + usize::from(x)];

            let mut glyph_style = view.style;
            if show_cursor && Coord::new(x, y) == cursor {
                glyph_style = glyph_style
                    .bg(CURSOR_BG)
                    .add_modifier(Modifier::BOLD);
            }
            let c0 = &mut buf[(gx, gy)];
            c0.set_symbol(&view.glyph.to_string());
            c0.set_style(glyph_style);

            if view.is_best {
                if let Some(label) = &best_label {
                    let len = label.chars().count() as u16;
                    let style = Style::new().fg(BEST_MARK).bg(BOARD_BG);
                    // Right of the dot when it fits, otherwise a small plate on
                    // the connector row below it.
                    let pos = if len < cell_w {
                        Some((gx + 1, gy))
                    } else if cell_h >= 2 && len <= cell_w {
                        Some((cx, cy + 1))
                    } else {
                        None
                    };
                    if let Some((lx, ly)) = pos {
                        for (i, ch) in label.chars().enumerate() {
                            let cell = &mut buf[(lx + i as u16, ly)];
                            cell.set_symbol(&ch.to_string());
                            cell.set_style(style);
                        }
                        continue;
                    }
                }
            }
            if view.ann != ' ' {
                let c1 = &mut buf[(gx + 1, gy)];
                c1.set_symbol(&view.ann.to_string());
                c1.set_style(view.ann_style);
            }
        }
    }

    // rank labels (left and right) and file labels (bottom)
    for y in 0..size {
        let label = format!("{:>2}", u32::from(size) - u32::from(y));
        let gy = y0 + u16::from(y) * cell_h + (cell_h - 1) / 2;
        let label_style = Style::new().fg(BOARD_LABEL).bg(BOARD_BG);
        buf.set_string(inner.x, gy, &label, label_style);
        let right = x0 + u16::from(size - 1) * cell_w + (cell_w - 1) / 2 + 2;
        if right + 1 < inner.x + inner.width {
            buf.set_string(right, gy, &label, label_style);
        }
    }
    let fy = y0 + u16::from(size - 1) * cell_h + (cell_h - 1) / 2 + 2;
    for x in 0..size {
        let label = format!("{}", (b'A' + x) as char);
        let fx = x0 + u16::from(x) * cell_w + (cell_w - 1) / 2;
        buf.set_string(fx, fy, &label, Style::new().fg(BOARD_LABEL));
    }
}

fn on_segment(c: Coord, a: Coord, b: Coord) -> bool {
    let cross = (i32::from(c.y) - i32::from(a.y)) * (i32::from(b.x) - i32::from(a.x))
        - (i32::from(c.x) - i32::from(a.x)) * (i32::from(b.y) - i32::from(a.y));
    if cross != 0 {
        return false;
    }
    let within = |v: u8, l: u8, h: u8| v >= l.min(h) && v <= l.max(h);
    within(c.x, a.x, b.x) && within(c.y, a.y, b.y)
}

/// 1..=9 then a..z for move indices.
fn move_glyph(n: usize) -> char {
    match n {
        1..=9 => (b'0' + n as u8) as char,
        10..=35 => (b'a' + (n - 10) as u8) as char,
        36..=61 => (b'A' + (n - 36) as u8) as char,
        _ => '+',
    }
}

// ------------------------------------------------------------------- panel

fn draw_panel(frame: &mut Frame, area: Rect, app: &App) {
    let title = if app.thinking && app.endless {
        format!(" 分析 · 持续分析 {} ", spinner(app.spinner))
    } else if app.thinking {
        format!(" 分析 · 思考中 {} ", spinner(app.spinner))
    } else {
        " 分析 ".to_string()
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(DIM)
        .title(Span::styled(title, Style::new().fg(Color::Gray)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width < 18 || inner.height < 8 {
        return;
    }

    let snapshot = app.analysis.snapshot();
    let shown = snapshot
        .pvs
        .iter()
        .find(|pv| pv.rank == app.selected_pv)
        .or_else(|| snapshot.pvs.first());

    let table_h = app.opts.multipv.clamp(1, 8) + 2;
    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(table_h),
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Length(3),
        Constraint::Length(3),
    ])
    .split(inner);

    // summary
    let depth = shown.and_then(|p| p.depth);
    let eval = shown.and_then(|p| p.eval.as_ref());
    let winrate = shown.and_then(|p| p.winrate);
    let nodes = shown.and_then(|p| p.nodes).unwrap_or(snapshot.total_nodes);
    let speed = if snapshot.speed > 0 {
        Some(snapshot.speed)
    } else {
        None
    };
    let time = if snapshot.total_time_ms > 0 {
        Some(snapshot.total_time_ms)
    } else {
        None
    };
    let line1 = Line::from(vec![
        kv("深度 ", depth.map(|d| d.to_string()).unwrap_or_else(|| "-".into())),
        kv("评估 ", eval.map(|e| e.raw().to_string()).unwrap_or_else(|| "-".into())),
        kv(
            "胜率 ",
            winrate
                .map(|w| format!("{:.1}%", w * 100.0))
                .unwrap_or_else(|| "-".into()),
        ),
    ]);
    let line2 = Line::from(vec![
        kv("节点 ", format_count(nodes)),
        kv("速度 ", speed.map(format_speed).unwrap_or_else(|| "-".into())),
        kv(
            "用时 ",
            time.map(|t| format!("{:.1}s", t as f64 / 1000.0))
                .unwrap_or_else(|| "-".into()),
        ),
    ]);
    frame.render_widget(Paragraph::new(vec![line1, line2]), rows[0]);

    // multi-PV table
    let header = Row::new(vec!["#", "深度", "评估", "胜率", "节点"]).style(DIM);
    let body: Vec<Row> = snapshot
        .pvs
        .iter()
        .map(|pv| {
            let selected = pv.rank == app.selected_pv;
            let style = if selected {
                Style::new().bg(Color::Rgb(40, 44, 52))
            } else {
                Style::new()
            };
            Row::new(vec![
                Cell::from(format!("{}", pv.rank + 1)),
                Cell::from(
                    pv.depth
                        .map(|d| d.to_string())
                        .unwrap_or_else(|| "-".into()),
                ),
                Cell::from(
                    pv.eval
                        .as_ref()
                        .map(|e| e.raw().to_string())
                        .unwrap_or_else(|| "-".into()),
                ),
                Cell::from(
                    pv.winrate
                        .map(|w| format!("{:.1}%", w * 100.0))
                        .unwrap_or_else(|| "-".into()),
                ),
                Cell::from(
                    pv.nodes
                        .map(format_count)
                        .unwrap_or_else(|| "-".into()),
                ),
            ])
            .style(style)
        })
        .collect();
    let table = Table::new(
        body,
        [
            Constraint::Length(2),
            Constraint::Length(4),
            Constraint::Length(8),
            Constraint::Length(7),
            Constraint::Fill(1),
        ],
    )
    .header(header)
    .column_spacing(1);
    frame.render_widget(table, rows[1]);

    // best line of the selected PV
    let line_text = shown
        .map(|pv| {
            pv.line
                .iter()
                .map(|c| c.notation(app.game.size()))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let bestline = Paragraph::new(vec![
        Line::from(Span::styled("路线", DIM)),
        Line::from(Span::styled(line_text, Style::new().fg(Color::LightBlue))),
    ])
    .wrap(Wrap { trim: true });
    frame.render_widget(bestline, rows[2]);

    // position code
    let position = app.game.position_string();
    let position = if position.is_empty() {
        "—".to_string()
    } else {
        position
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled("局面代码 ", DIM),
                Span::styled(position, ACCENT),
            ]),
            Line::from(Span::styled("y 复制（OSC52）", DIM)),
        ]),
        rows[4],
    );

    // eval history
    let chart = Layout::vertical([Constraint::Length(1), Constraint::Length(2)]).split(rows[5]);
    frame.render_widget(
        Paragraph::new(Span::styled("评估曲线 · 黑胜率", DIM)),
        chart[0],
    );
    let sparkline = Sparkline::default()
        .data(app.history.as_slice())
        .max(100)
        .style(Style::new().fg(Color::Green));
    frame.render_widget(sparkline, chart[1]);
}

fn best_label_for(app: &App, snapshot: &AnalysisSnapshot) -> Option<String> {
    if app.eval_display == EvalDisplay::None {
        return None;
    }
    let pv = snapshot.pvs.iter().find(|pv| pv.rank == 0);
    let eval = pv
        .and_then(|p| p.eval.clone())
        .or_else(|| app.last_result.as_ref().and_then(|r| r.eval.clone()));
    let winrate = pv
        .and_then(|p| p.winrate)
        .or_else(|| app.last_result.as_ref().and_then(|r| r.winrate));
    match app.eval_display {
        EvalDisplay::None => None,
        EvalDisplay::Score => eval.and_then(|e| {
            let raw = e.raw().trim_start_matches('+').to_string();
            if raw.is_empty() || raw.starts_with("VAL") {
                None
            } else {
                Some(raw)
            }
        }),
        EvalDisplay::Winrate => winrate.map(|w| format!("{:.0}%", w * 100.0)),
    }
}

fn kv(label: &'static str, value: String) -> Span<'static> {
    Span::styled(
        format!("{label}{value}   "),
        Style::new().fg(Color::Gray),
    )
}

// ------------------------------------------------------------------ footer

fn render_footer(frame: &mut Frame, area: Rect, app: &App) {
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).split(area);
    let cols = Layout::horizontal([Constraint::Fill(1), Constraint::Length(34)]).split(rows[0]);

    let (text, style) = if let Some((message, _)) = &app.status {
        (message.clone(), Style::new().fg(Color::Yellow))
    } else if let Some(error) = &app.error {
        (error.clone(), WARN)
    } else if app.game.is_over() {
        let who = match app.game.winner() {
            Some(StoneColor::Black) => "黑胜",
            Some(StoneColor::White) => "白胜",
            None => "结束",
        };
        (format!("{who} · 按 n 开新局"), Style::new().fg(Color::LightGreen))
    } else {
        let who = match app.game.side_to_move() {
            StoneColor::Black => "黑方行棋",
            StoneColor::White => "白方行棋",
        };
        (who.to_string(), Style::new().fg(Color::Gray))
    };
    let cursor = app.cursor.notation(app.game.size());
    let mut text = format!("{cursor} · {text}");
    if app.want_forbid() {
        let n = app.analysis.forbid().len();
        if n > 0 {
            text.push_str(&format!(" · 禁手 {n} 点"));
        }
    }
    frame.render_widget(Paragraph::new(Span::styled(text, style)), cols[0]);

    if app.thinking && app.endless {
        let elapsed = app.elapsed_ms() as f64 / 1000.0;
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!("持续 {elapsed:.1}s · s 停止 "),
                Style::new().fg(Color::Cyan),
            ))
            .alignment(Alignment::Right),
            cols[1],
        );
    } else if app.thinking {
        let elapsed = app.elapsed_ms() as f64 / 1000.0;
        let budget = app.opts.time_ms.max(1) as f64 / 1000.0;
        let ratio = (elapsed / budget).clamp(0.0, 1.0);
        let gauge = Gauge::default()
            .ratio(ratio)
            .label(format!(" {elapsed:.1}s / {budget:.1}s "))
            .gauge_style(Style::new().fg(Color::Cyan));
        frame.render_widget(gauge, cols[1]);
    } else if let Some(result) = &app.last_result {
        let best = result
            .best
            .map(|c| c.notation(app.game.size()))
            .unwrap_or_else(|| "-".into());
        let value = best_label_for(app, &app.analysis.snapshot()).unwrap_or_default();
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!("最佳 {best} {value} "),
                Style::new().fg(Color::LightGreen),
            ))
            .alignment(Alignment::Right),
            cols[1],
        );
    }

    let hints = Line::from(vec![
        Span::styled("hjkl/方向", ACCENT),
        Span::styled(" 移动 ", DIM),
        Span::styled("Enter/左键", ACCENT),
        Span::styled(" 落子 ", DIM),
        Span::styled("a", ACCENT),
        Span::styled(" 分析 ", DIM),
        Span::styled("A", ACCENT),
        Span::styled(" 持续 ", DIM),
        Span::styled("s", ACCENT),
        Span::styled(" 停止 ", DIM),
        Span::styled("u", ACCENT),
        Span::styled(" 悔棋 ", DIM),
        Span::styled("n", ACCENT),
        Span::styled(" 新局 ", DIM),
        Span::styled("[/]", ACCENT),
        Span::styled(" PV ", DIM),
        Span::styled("Tab", ACCENT),
        Span::styled(" 预览 ", DIM),
        Span::styled("?", ACCENT),
        Span::styled(" 帮助 ", DIM),
        Span::styled("q", ACCENT),
        Span::styled(" 退出", DIM),
    ]);
    frame.render_widget(Paragraph::new(hints), rows[1]);
}

// ---------------------------------------------------------------- overlays

fn centered(area: Rect, percent_x: u16, height: u16) -> Rect {
    let width = (area.width * percent_x / 100).max(20).min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

const HELP: &[(&str, &str)] = &[
    ("hjkl / 方向键", "移动光标"),
    ("Enter / 空格 / 鼠标左键", "落子"),
    ("鼠标右键", "只移动光标"),
    ("a", "分析当前局面（限时）"),
    ("A", "持续分析，直到按 s 停止"),
    ("s", "停止分析"),
    ("u", "悔棋"),
    ("n", "新局（保留设置）"),
    ("r / f / v", "旋转 90° / 左右翻转 / 上下翻转"),
    ("d", "重新查询禁手点（连珠规则下自动刷新）"),
    ("i", "显示手数"),
    ("e", "最佳点显示：不显示 / 评分 / 胜率"),
    ("c", "光标高亮开关"),
    ("b", "分析完成后光标是否跳到最佳点"),
    ("[ / ] / 滚轮", "选择第几路 PV"),
    ("Tab", "在棋盘上预览所选 PV"),
    ("m", "切换 MultiPV (1/2/3/5/10)"),
    ("t / T", "思考时间减半 / 加倍"),
    ("y", "复制局面代码（OSC52）"),
    ("M", "开关鼠标（关闭后可选中文本）"),
    ("F2 / ,", "设置"),
    ("? / F1", "本帮助"),
    ("q / Ctrl-C", "退出"),
];

fn render_help(frame: &mut Frame, area: Rect) {
    let rect = centered(area, 60, (HELP.len() as u16) + 4);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(Color::Cyan))
        .title(" 快捷键 ");
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let lines: Vec<Line> = HELP
        .iter()
        .map(|(key, desc)| {
            Line::from(vec![
                Span::styled(format!("{key:<26}"), Style::new().fg(Color::Cyan)),
                Span::styled(*desc, Style::new().fg(Color::Gray)),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_settings(frame: &mut Frame, area: Rect, app: &App) {
    let rect = centered(area, 52, (SETTING_ROWS as u16) + 5);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(Color::Cyan))
        .title(" 设置 · Enter 应用 / Esc 取消 ");
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let values = [
        rule_label(app.opts.rule).to_string(),
        app.settings_size_value.to_string(),
        format!("{:.1}s", app.opts.time_ms as f64 / 1000.0),
        app.opts.multipv.to_string(),
        if app.opts.threads == 0 {
            "自动".to_string()
        } else {
            app.opts.threads.to_string()
        },
        format!("{}%", app.opts.strength),
        format!("{} MB", app.opts.hash_mb),
        on_off(app.opts.ponder),
        on_off(app.auto_analyze),
        app.eval_display.label().to_string(),
        on_off(app.show_cursor),
    ];
    let labels = [
        "规则",
        "棋盘尺寸",
        "思考时间",
        "MultiPV",
        "线程数",
        "棋力",
        "置换表",
        "后台思考",
        "自动分析",
        "最佳点显示",
        "光标高亮",
    ];
    let lines: Vec<Line> = labels
        .iter()
        .zip(values.iter())
        .enumerate()
        .map(|(i, (label, value))| {
            let style = if i == app.settings_row {
                Style::new().bg(Color::Rgb(40, 44, 52)).fg(Color::White)
            } else {
                Style::new().fg(Color::Gray)
            };
            let pad = 12usize.saturating_sub(display_width(label));
            Line::from(vec![
                Span::styled(format!(" {label}{} ", " ".repeat(pad)), style),
                Span::styled(format!("{value:<16}"), style),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_error(frame: &mut Frame, area: Rect, error: &str) {
    let rect = centered(area, 60, 5);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(WARN)
        .title(" 错误 ");
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                error.to_string(),
                Style::new().fg(Color::LightRed),
            )),
            Line::from(Span::styled("按任意键关闭", DIM)),
        ])
        .wrap(Wrap { trim: true }),
        inner,
    );
}

// ----------------------------------------------------------------- helpers

fn rule_label(rule: Rule) -> &'static str {
    match rule {
        Rule::Freestyle => "无禁手",
        Rule::Standard => "标准",
        Rule::Renju => "连珠",
        Rule::Swap1 => "一手交换",
        Rule::Swap2 => "swap2",
    }
}

fn on_off(value: bool) -> String {
    if value {
        "开".to_string()
    } else {
        "关".to_string()
    }
}

fn short_version(about: &str) -> String {
    if let Some(index) = about.find("version=\"") {
        let rest = &about[index + 9..];
        let version = rest.split(' ').next().unwrap_or(rest);
        format!("Rapfi {version}")
    } else {
        "Rapfi".to_string()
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

fn format_speed(speed: u64) -> String {
    format!("{}/s", format_count(speed))
}

fn spinner(index: usize) -> &'static str {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    FRAMES[index % FRAMES.len()]
}

/// Display width, treating CJK ideographs and full-width punctuation as 2.
fn display_width(text: &str) -> usize {
    text.chars()
        .map(|c| {
            let cp = c as u32;
            let wide = matches!(cp,
                0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 |
                0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 |
                0xFFE0..=0xFFE6 | 0x20000..=0x3FFFD);
            if wide {
                2
            } else {
                1
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gomocalc_core::protocol::RealtimeKind;
    use gomocalc_core::{CoordMode, Engine, EngineEvent, Game, Rule, SearchOptions};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn segment_detection() {
        let a = Coord::new(3, 5);
        let b = Coord::new(7, 5);
        assert!(on_segment(Coord::new(5, 5), a, b));
        assert!(!on_segment(Coord::new(5, 6), a, b));
        assert!(!on_segment(Coord::new(8, 5), a, b));
        let d1 = Coord::new(2, 2);
        let d2 = Coord::new(5, 5);
        assert!(on_segment(Coord::new(4, 4), d1, d2));
        assert!(!on_segment(Coord::new(4, 5), d1, d2));
    }

    #[test]
    fn move_glyphs() {
        assert_eq!(move_glyph(1), '1');
        assert_eq!(move_glyph(9), '9');
        assert_eq!(move_glyph(10), 'a');
        assert_eq!(move_glyph(35), 'z');
        assert_eq!(move_glyph(36), 'A');
    }

    fn fake_engine(tag: &str) -> Engine {
        use std::io::Write;
        use std::process::Command;
        let path = std::env::temp_dir().join(format!(
            "gomocalc-tui-fake-{}-{tag}.sh",
            std::process::id()
        ));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(
            br#"while IFS= read -r line; do case "$line" in ABOUT*) echo 'name="FakeRapfi", version="0.0"'; ;; esac; done"#,
        )
        .unwrap();
        drop(file);
        let mut cmd = Command::new("sh");
        cmd.arg(&path);
        Engine::spawn(cmd, CoordMode::XFlipY, 15).unwrap()
    }

    fn test_app(tag: &str) -> App {
        let mut game = Game::new(15, Rule::Freestyle).unwrap();
        game.set_moves(&[Coord::new(7, 7), Coord::new(8, 8)]).unwrap();
        let mut app = App::new(
            fake_engine(tag),
            game,
            SearchOptions::default(),
            "name=\"FakeRapfi\", version=\"0.0 (test)\"".to_string(),
            false,
            false,
        );
        app.analysis.begin_search();
        for event in [
            EngineEvent::Info { key: "PV".into(), value: "0".into() },
            EngineEvent::Info { key: "NUMPV".into(), value: "1".into() },
            EngineEvent::Info { key: "DEPTH".into(), value: "18".into() },
            EngineEvent::Info { key: "SELDEPTH".into(), value: "22".into() },
            EngineEvent::Info { key: "EVAL".into(), value: "-M13".into() },
            EngineEvent::Info { key: "WINRATE".into(), value: "0.99".into() },
            EngineEvent::Info { key: "TOTALNODES".into(), value: "1200000".into() },
            EngineEvent::Info { key: "TOTALTIME".into(), value: "1500".into() },
            EngineEvent::Info { key: "SPEED".into(), value: "800000".into() },
            EngineEvent::PvLine(vec![Coord::new(6, 6), Coord::new(7, 6), Coord::new(8, 6)]),
            EngineEvent::Realtime {
                kind: RealtimeKind::Best,
                coord: Some(Coord::new(6, 6)),
            },
        ] {
            app.analysis.feed(event);
        }
        app
    }

    fn buffer_text(buffer: &ratatui::buffer::Buffer) -> String {
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn compact(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace()).collect()
    }

    fn draw_sized(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        buffer_text(terminal.backend().buffer())
    }

    fn draw(app: &mut App) -> String {
        draw_sized(app, 100, 34)
    }

    #[test]
    #[ignore]
    fn dump_layout() {
        let mut app = test_app("dump");
        app.show_index = true;
        app.preview = false;
        println!("=== 100x34 ===");
        println!("{}", draw_sized(&mut app, 100, 34));
        println!("=== 120x40 ===");
        println!("{}", draw_sized(&mut app, 120, 40));
        println!("=== 205x57 ===");
        println!("{}", draw_sized(&mut app, 205, 57));
    }

    #[test]
    fn renders_board_and_panel() {
        let mut app = test_app("main");
        let text = draw(&mut app);
        let flat = compact(&text);
        assert!(flat.contains("五子棋计算器"), "header missing:\n{text}");
        assert!(flat.contains("棋盘"), "board title missing");
        assert!(flat.contains("深度"), "analysis panel missing");
        assert!(flat.contains("●"), "stones missing");
        assert!(text.contains("A B C D"), "file labels missing");
        // the cursor starts in the centre, the click mapping must resolve it
        let grid = app.grid;
        assert!(grid.size == 15);
        assert_eq!(grid.cell_at(grid.x0 + 14, grid.y0 + 7), Some(Coord::new(7, 7)));
    }

    #[test]
    fn renders_preview_and_markers() {
        let mut app = test_app("preview");
        app.preview = true;
        app.selected_pv = 0;
        let text = draw(&mut app);
        let flat = compact(&text);
        assert!(flat.contains("路线"), "pv line missing");
        // PV coords (6,6),(7,6),(8,6) on 15x15 are G9 H9 I9
        assert!(flat.contains("G9H9"), "notation missing:\n{text}");
    }

    #[test]
    fn cursor_marks_only_the_intersection() {
        let mut app = test_app("cursor");
        app.show_cursor = true;
        app.cursor = Coord::new(7, 7);
        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let grid = app.grid;
        let gx = grid.x0 + 7 * grid.cell_w + (grid.cell_w - 1) / 2;
        let gy = grid.y0 + 7 * grid.cell_h + (grid.cell_h - 1) / 2;
        assert_eq!(buffer[(gx, gy)].bg, CURSOR_BG);
        // no other cell of that block is painted
        for dy in 0..grid.cell_h {
            for dx in 0..grid.cell_w {
                let (x, y) = (grid.x0 + 7 * grid.cell_w + dx, grid.y0 + 7 * grid.cell_h + dy);
                if (x, y) != (gx, gy) {
                    assert_ne!(buffer[(x, y)].bg, CURSOR_BG, "cell ({dx},{dy})");
                }
            }
        }
    }

    #[test]
    fn renders_overlays() {
        let mut app = test_app("overlay");
        app.overlay = Overlay::Help;
        let text = draw(&mut app);
        assert!(compact(&text).contains("快捷键"), "help overlay missing");
        app.overlay = Overlay::Settings;
        let text = draw(&mut app);
        let flat = compact(&text);
        assert!(flat.contains("设置"), "settings overlay missing");
        assert!(flat.contains("规则"), "settings rows missing");
    }

    #[test]
    fn version_parsing() {
        let about = "name=\"Rapfi\", version=\"0.43.02 (clang++ 21.1.2 on Linux)\"";
        assert_eq!(short_version(about), "Rapfi 0.43.02");
    }
}
