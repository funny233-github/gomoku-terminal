//! Board state, legality and win detection.
//!
//! The backend keeps its own copy of the position because it must know when the
//! game is over and which moves are legal; the engine is told the whole position
//! again before every search.

use crate::coord::{parse_position, Coord};
use crate::rule::Rule;
use crate::{Error, Result};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Color {
    Black,
    White,
}

impl Color {
    pub fn other(self) -> Self {
        match self {
            Color::Black => Color::White,
            Color::White => Color::Black,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Color::Black => "black",
            Color::White => "white",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Game {
    size: u8,
    rule: Rule,
    moves: Vec<Coord>,
    board: Vec<Option<Color>>,
    winner: Option<Color>,
    /// Endpoints of the winning/foul line, for rendering.
    win_line: Option<(Coord, Coord)>,
}

impl Game {
    pub fn new(size: u8, rule: Rule) -> Result<Self> {
        if !(5..=crate::coord::MAX_SIZE).contains(&size) {
            return Err(Error::Config(format!(
                "board size must be 5..={}, got {size}",
                crate::coord::MAX_SIZE
            )));
        }
        Ok(Self {
            size,
            rule,
            moves: Vec::new(),
            board: vec![None; usize::from(size) * usize::from(size)],
            winner: None,
            win_line: None,
        })
    }

    pub fn size(&self) -> u8 {
        self.size
    }

    pub fn rule(&self) -> Rule {
        self.rule
    }

    pub fn moves(&self) -> &[Coord] {
        &self.moves
    }

    pub fn last_move(&self) -> Option<Coord> {
        self.moves.last().copied()
    }

    pub fn side_to_move(&self) -> Color {
        if self.moves.len() % 2 == 0 {
            Color::Black
        } else {
            Color::White
        }
    }

    pub fn winner(&self) -> Option<Color> {
        self.winner
    }

    pub fn win_line(&self) -> Option<(Coord, Coord)> {
        self.win_line
    }

    pub fn is_over(&self) -> bool {
        self.winner.is_some()
    }

    pub fn color_at(&self, c: Coord) -> Result<Option<Color>> {
        let c = c.checked(self.size)?;
        Ok(self.board[self.index(c)])
    }

    pub fn position_string(&self) -> String {
        crate::coord::format_position(&self.moves, self.size)
    }

    /// Replace the position with `moves`, re-validating every move.
    pub fn set_moves(&mut self, moves: &[Coord]) -> Result<()> {
        self.reset();
        for m in moves {
            self.push(*m)?;
        }
        Ok(())
    }

    pub fn from_position_string(text: &str, size: u8, rule: Rule) -> Result<Self> {
        let mut game = Self::new(size, rule)?;
        game.set_moves(&parse_position(text, size)?)?;
        Ok(game)
    }

    pub fn reset(&mut self) {
        self.moves.clear();
        self.board.fill(None);
        self.winner = None;
        self.win_line = None;
    }

    pub fn push(&mut self, c: Coord) -> Result<()> {
        let c = c.checked(self.size)?;
        if let Some(w) = self.winner {
            return Err(Error::IllegalMove(format!(
                "game already won by {}",
                w.name()
            )));
        }
        let idx = self.index(c);
        if self.board[idx].is_some() {
            return Err(Error::IllegalMove(format!("{} is occupied", c.notation(self.size))));
        }
        let color = self.side_to_move();
        self.board[idx] = Some(color);
        self.moves.push(c);
        self.judge(c, color);
        Ok(())
    }

    pub fn undo(&mut self) -> Option<Coord> {
        let c = self.moves.pop()?;
        let idx = self.index(c);
        self.board[idx] = None;
        self.winner = None;
        self.win_line = None;
        Some(c)
    }

    fn index(&self, c: Coord) -> usize {
        usize::from(c.y) * usize::from(self.size) + usize::from(c.x)
    }

    /// Number of same-colored stones before / after `c` along `(dx, dy)`.
    fn run_len(&self, c: Coord, color: Color, dx: i16, dy: i16) -> (u8, u8) {
        let size = i16::from(self.size);
        let count = |sign: i16| -> u8 {
            let mut n = 0u8;
            let mut x = i16::from(c.x) + sign * dx;
            let mut y = i16::from(c.y) + sign * dy;
            while (0..size).contains(&x) && (0..size).contains(&y) {
                let idx = usize::from(y as u8) * usize::from(self.size) + usize::from(x as u8);
                if self.board[idx] == Some(color) {
                    n += 1;
                    x += sign * dx;
                    y += sign * dy;
                } else {
                    break;
                }
            }
            n
        };
        (count(-1), count(1))
    }

    fn judge(&mut self, c: Coord, color: Color) {
        const DIRS: [(i16, i16); 4] = [(1, 0), (0, 1), (1, 1), (1, -1)];
        let mut longest = 0u8;
        let mut best: Option<(i16, i16, u8, u8)> = None;
        for (dx, dy) in DIRS {
            let (before, after) = self.run_len(c, color, dx, dy);
            let total = before + after + 1;
            if total > longest {
                longest = total;
                best = Some((dx, dy, before, after));
            }
        }
        let Some((dx, dy, before, after)) = best else {
            return;
        };
        let line = || {
            let start = Coord::new(
                (i16::from(c.x) - i16::from(before) * dx) as u8,
                (i16::from(c.y) - i16::from(before) * dy) as u8,
            );
            let end = Coord::new(
                (i16::from(c.x) + i16::from(after) * dx) as u8,
                (i16::from(c.y) + i16::from(after) * dy) as u8,
            );
            (start, end)
        };

        if color == Color::Black && self.rule.black_overline_is_foul() && longest > 5 {
            // Renju: black overline is a foul and loses the game.
            self.winner = Some(Color::White);
            self.win_line = Some(line());
            return;
        }

        let wins = match self.rule {
            Rule::Standard | Rule::Renju => longest == 5,
            Rule::Freestyle | Rule::Swap1 | Rule::Swap2 => longest >= 5,
        };
        if wins {
            self.winner = Some(color);
            self.win_line = Some(line());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(x: u8, y: u8) -> Coord {
        Coord::new(x, y)
    }

    #[test]
    fn rejects_occupied_and_out_of_board() {
        let mut g = Game::new(15, Rule::Freestyle).unwrap();
        g.push(c(7, 7)).unwrap();
        assert!(g.push(c(7, 7)).is_err());
        assert!(g.push(c(15, 0)).is_err());
        assert_eq!(g.side_to_move(), Color::White);
        assert_eq!(g.undo(), Some(c(7, 7)));
        assert_eq!(g.side_to_move(), Color::Black);
    }

    /// Black gets 3,4,5,7,8 on row 5, then fills x=6 to make six in a row.
    fn six_in_a_row(rule: Rule) -> Game {
        let mut g = Game::new(15, rule).unwrap();
        let black = [(3, 5), (4, 5), (5, 5), (7, 5), (8, 5), (6, 5)];
        let white = [(0, 10), (1, 12), (2, 10), (3, 12), (4, 10)];
        for (i, (x, y)) in black.iter().enumerate() {
            g.push(c(*x, *y)).unwrap();
            if let Some((wx, wy)) = white.get(i) {
                g.push(c(*wx, *wy)).unwrap();
            }
        }
        g
    }

    #[test]
    fn freestyle_six_wins() {
        assert_eq!(six_in_a_row(Rule::Freestyle).winner(), Some(Color::Black));
    }

    #[test]
    fn standard_over_line_is_not_win() {
        assert_eq!(six_in_a_row(Rule::Standard).winner(), None);
    }

    #[test]
    fn standard_exactly_five_wins() {
        let mut g = Game::new(15, Rule::Standard).unwrap();
        for x in 3..8 {
            g.push(c(x, 5)).unwrap();
            if x < 7 {
                g.push(c(x, 6)).unwrap();
            }
        }
        assert_eq!(g.winner(), Some(Color::Black));
    }

    #[test]
    fn renju_black_overline_loses() {
        assert_eq!(six_in_a_row(Rule::Renju).winner(), Some(Color::White));
    }

    #[test]
    fn win_line_endpoints() {
        let mut g = Game::new(15, Rule::Freestyle).unwrap();
        for x in 3..8 {
            g.push(c(x, 5)).unwrap();
            if x < 7 {
                g.push(c(x, 6)).unwrap();
            }
        }
        assert_eq!(g.win_line(), Some((c(3, 5), c(7, 5))));
    }

    #[test]
    fn position_string_roundtrip() {
        let mut g = Game::new(15, Rule::Freestyle).unwrap();
        g.set_moves(&[c(7, 7), c(8, 6)]).unwrap();
        assert_eq!(g.position_string(), "h8i9");
        let g2 = Game::from_position_string("h8i9", 15, Rule::Freestyle).unwrap();
        assert_eq!(g2.moves(), g.moves());
    }
}
