//! Coordinates.
//!
//! Two spaces are involved:
//!
//! * **external** (`Coord`): the convention used by gomoku-calculator and by every
//!   consumer of this crate. `x` is the column from the left, `y` is the row from
//!   the **top**. `Coord { x: 7, y: 7 }` on a 15x15 board is `H8`.
//! * **protocol**: the `x,y` pairs written to / read from the engine on stdin and
//!   stdout. Rapfi maps these to its internal board according to the
//!   `coord_conversion_mode` option of its config file.
//!
//! [`CoordMode`] converts between the two, so callers never have to care which
//! config file the engine was started with.

use crate::{Error, Result};
use serde::{Deserialize, Serialize};

/// Largest board we accept. Gomoku notation uses one letter per column.
pub const MAX_SIZE: u8 = 26;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Coord {
    /// Column from the left, 0-based.
    pub x: u8,
    /// Row from the top, 0-based.
    pub y: u8,
}

impl Coord {
    pub const fn new(x: u8, y: u8) -> Self {
        Self { x, y }
    }

    pub fn checked(self, size: u8) -> Result<Self> {
        if self.x < size && self.y < size {
            Ok(self)
        } else {
            Err(Error::Coord(format!(
                "({},{}) outside {}x{} board",
                self.x, self.y, size, size
            )))
        }
    }

    /// `H8` style, 1-based rank counted from the bottom.
    pub fn notation(self, size: u8) -> String {
        debug_assert!(self.x < MAX_SIZE && self.y < size);
        format!("{}{}", (b'A' + self.x) as char, size - self.y)
    }

    /// `h8` style, lowercase, as used in gomoku-calculator position strings.
    pub fn pos_str(self, size: u8) -> String {
        format!("{}{}", (b'a' + self.x) as char, size - self.y)
    }

    pub fn from_notation(text: &str, size: u8) -> Result<Self> {
        let s = text.trim();
        let mut chars = s.chars();
        let first = chars
            .next()
            .ok_or_else(|| Error::Coord("empty coordinate".into()))?;
        if !first.is_ascii_alphabetic() {
            return Err(Error::Coord(format!("expected a letter in {s:?}")));
        }
        let x = first.to_ascii_uppercase() as u8 - b'A';
        if x >= size {
            return Err(Error::Coord(format!(
                "column {} outside 1..={size} in {s:?}",
                first.to_ascii_uppercase()
            )));
        }
        let digits = chars.as_str();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Coord(format!("expected a rank number in {s:?}")));
        }
        let rank: u8 = digits
            .parse()
            .map_err(|_| Error::Coord(format!("bad rank in {s:?}")))?;
        if rank == 0 || rank > size {
            return Err(Error::Coord(format!(
                "rank {rank} outside 1..={size} in {s:?}"
            )));
        }
        let y = size - rank;
        Ok(Self { x, y })
    }
}

/// Parse a gomoku-calculator position string such as `h8i9j10`.
/// Whitespace, commas and semicolons between coordinates are ignored.
pub fn parse_position(text: &str, size: u8) -> Result<Vec<Coord>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' || b == b';' {
            i += 1;
            continue;
        }
        if !b.is_ascii_alphabetic() {
            return Err(Error::Coord(format!(
                "unexpected byte {:?} at offset {i}",
                b as char
            )));
        }
        let start = i;
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start + 1 {
            return Err(Error::Coord(format!(
                "coordinate at offset {start} has no rank"
            )));
        }
        out.push(Coord::from_notation(&text[start..i], size)?);
    }
    Ok(out)
}

/// Format moves as a gomoku-calculator position string (`h8i9j10`).
pub fn format_position(moves: &[Coord], size: u8) -> String {
    moves.iter().map(|c| c.pos_str(size)).collect()
}

/// `coord_conversion_mode` of the Rapfi config.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum CoordMode {
    /// Protocol coordinates are Rapfi's internal ones (`x`, `y` from the bottom).
    #[default]
    None,
    /// What gomoku-calculator's config uses: keep x, flip y.
    XFlipY,
    /// Yixin-Board: swap and flip.
    FlipYX,
}

impl CoordMode {
    pub fn parse(value: &str) -> Option<Self> {
        let v = value.trim().to_ascii_lowercase().replace('-', "_");
        match v.as_str() {
            "none" => Some(CoordMode::None),
            "x_flipy" | "xflipy" => Some(CoordMode::XFlipY),
            "flipy_x" | "flipyx" => Some(CoordMode::FlipYX),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            CoordMode::None => "none",
            CoordMode::XFlipY => "X_flipY",
            CoordMode::FlipYX => "flipY_X",
        }
    }

    /// External (top-down) -> protocol pair.
    pub fn ext_to_proto(self, c: Coord, size: u8) -> (u8, u8) {
        match self {
            CoordMode::XFlipY => (c.x, c.y),
            CoordMode::None => (c.x, size - 1 - c.y),
            CoordMode::FlipYX => (c.y, c.x),
        }
    }

    /// Protocol pair -> external (top-down).
    pub fn proto_to_ext(self, x: u8, y: u8, size: u8) -> Coord {
        match self {
            CoordMode::XFlipY => Coord::new(x, y),
            CoordMode::None => Coord::new(x, size - 1 - y),
            CoordMode::FlipYX => Coord::new(y, x),
        }
    }
}

/// Read `coord_conversion_mode` from a Rapfi config file.
///
/// Missing key or unreadable file means [`CoordMode::None`], which is Rapfi's
/// built-in default.
pub fn coord_mode_from_config(path: &std::path::Path) -> Result<CoordMode> {
    let text = std::fs::read_to_string(path)?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "coord_conversion_mode" {
            continue;
        }
        let value = value.trim().trim_matches(['"', '\'']);
        return CoordMode::parse(value).ok_or_else(|| {
            Error::Config(format!(
                "unknown coord_conversion_mode {value:?} in {}",
                path.display()
            ))
        });
    }
    Ok(CoordMode::None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notation_roundtrip() {
        let c = Coord::new(7, 7);
        assert_eq!(c.notation(15), "H8");
        assert_eq!(c.pos_str(15), "h8");
        assert_eq!(Coord::from_notation("H8", 15).unwrap(), c);
        assert_eq!(Coord::from_notation("h8", 15).unwrap(), c);
    }

    #[test]
    fn notation_edges() {
        assert_eq!(Coord::new(0, 14).notation(15), "A1");
        assert_eq!(Coord::new(14, 0).notation(15), "O15");
        assert!(Coord::from_notation("P1", 15).is_err());
        assert!(Coord::from_notation("A0", 15).is_err());
        assert!(Coord::from_notation("16", 15).is_err());
    }

    #[test]
    fn position_string() {
        let moves = parse_position("h8i9j10", 15).unwrap();
        assert_eq!(
            moves,
            vec![Coord::new(7, 7), Coord::new(8, 6), Coord::new(9, 5)]
        );
        assert_eq!(format_position(&moves, 15), "h8i9j10");
    }

    #[test]
    fn coord_modes_roundtrip() {
        let size = 15;
        for mode in [CoordMode::None, CoordMode::XFlipY, CoordMode::FlipYX] {
            for x in 0..size {
                for y in 0..size {
                    let c = Coord::new(x, y);
                    let (px, py) = mode.ext_to_proto(c, size);
                    assert_eq!(mode.proto_to_ext(px, py, size), c, "{mode:?}");
                }
            }
        }
    }

    #[test]
    fn coord_mode_matches_rapfi_iohelper() {
        // Rapfi internal y counts from the bottom; notation is size - y.
        let size = 15;
        let c = Coord::new(7, 7); // H8
        assert_eq!(CoordMode::XFlipY.ext_to_proto(c, size), (7, 7));
        assert_eq!(CoordMode::None.ext_to_proto(c, size), (7, 7));
        // A1 = x 0, y 14
        let a1 = Coord::new(0, 14);
        assert_eq!(CoordMode::XFlipY.ext_to_proto(a1, size), (0, 14));
        assert_eq!(CoordMode::None.ext_to_proto(a1, size), (0, 0));
    }
}
