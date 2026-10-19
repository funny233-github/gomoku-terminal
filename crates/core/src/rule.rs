//! Game rules as understood by the engine's `INFO RULE` option.

use serde::{Deserialize, Serialize};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rule {
    /// Five or more in a row wins, no restrictions.
    Freestyle,
    /// Exactly five wins, an overline is not a win.
    Standard,
    /// Black may not make overlines, double threes or double fours.
    Renju,
    /// Freestyle with the swap1 opening protocol.
    Swap1,
    /// Freestyle with the swap2 opening protocol.
    Swap2,
}

impl Rule {
    pub fn from_id(id: u8) -> Option<Self> {
        match id {
            0 => Some(Rule::Freestyle),
            1 => Some(Rule::Standard),
            2 | 4 => Some(Rule::Renju),
            5 => Some(Rule::Swap1),
            6 => Some(Rule::Swap2),
            _ => None,
        }
    }

    pub fn id(self) -> u8 {
        match self {
            Rule::Freestyle => 0,
            Rule::Standard => 1,
            Rule::Renju => 2,
            Rule::Swap1 => 5,
            Rule::Swap2 => 6,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Rule::Freestyle => "freestyle",
            Rule::Standard => "standard",
            Rule::Renju => "renju",
            Rule::Swap1 => "swap1",
            Rule::Swap2 => "swap2",
        }
    }

    /// Whether black making six or more in a row loses immediately (Renju foul).
    pub fn black_overline_is_foul(self) -> bool {
        matches!(self, Rule::Renju)
    }

    /// Whether six or more in a row is a win (only freestyle-like rules).
    pub fn overline_wins(self) -> bool {
        matches!(self, Rule::Freestyle | Rule::Swap1 | Rule::Swap2)
    }
}
