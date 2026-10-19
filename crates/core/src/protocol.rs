//! Line-level parser for the Rapfi / Piskvork + Yixin-Board protocol.
//!
//! Only the subset the backend needs is interpreted; everything else is kept as
//! [`ParsedLine::Unknown`] so a newer engine cannot break us.

/// Raw protocol coordinates, not yet converted to the external convention.
pub type ProtoCoord = (u8, u8);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RealtimeKind {
    Refresh,
    Best,
    Lost,
    Pos,
    Done,
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedLine {
    /// `OK`
    Ok,
    /// `SWAP`
    Swap,
    /// `name="Rapfi", version="..."`
    About(String),
    /// A final best move: one coordinate, or two for swap2 openings.
    BestMove(Vec<ProtoCoord>),
    /// `INFO <key> <value>`
    Info(String, String),
    /// `MESSAGE <text>` that is not a realtime marker.
    Message(String),
    /// `MESSAGE REALTIME <kind> [x,y]`
    Realtime(RealtimeKind, Option<ProtoCoord>),
    /// `FORBID xxyyxxyy.`
    Forbid(Vec<ProtoCoord>),
    /// `ERROR <text>`
    Error(String),
    Empty,
    Unknown(String),
}

/// Parse a whitespace separated list of `x,y` pairs (`INFO BESTLINE`).
pub fn parse_pairs(text: &str) -> Vec<ProtoCoord> {
    text.split_whitespace().filter_map(parse_pair).collect()
}

fn parse_pair(text: &str) -> Option<ProtoCoord> {
    let (x, y) = text.trim().split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

fn parse_forbid(text: &str) -> Vec<ProtoCoord> {
    let mut out = Vec::new();
    let bytes = text.trim().as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let chunk = &bytes[i..i + 4];
        if chunk == b"...." || chunk[0] == b'.' {
            break;
        }
        let digits = std::str::from_utf8(chunk).ok();
        if let Some(d) = digits {
            if let (Ok(x), Ok(y)) = (d[0..2].parse::<u8>(), d[2..4].parse::<u8>()) {
                out.push((x, y));
            }
        }
        i += 4;
    }
    out
}

pub fn parse_line(line: &str) -> ParsedLine {
    let line = line.trim_end_matches(['\r', '\n']).trim();
    if line.is_empty() {
        return ParsedLine::Empty;
    }
    if line == "OK" {
        return ParsedLine::Ok;
    }
    if line == "SWAP" {
        return ParsedLine::Swap;
    }
    if line.starts_with("name=") {
        // Keep the whole identification line: `name="Rapfi", version="..."`.
        return ParsedLine::About(line.to_string());
    }
    if let Some(rest) = line.strip_prefix("INFO ") {
        return match rest.split_once(' ') {
            Some((k, v)) => ParsedLine::Info(k.to_string(), v.trim().to_string()),
            None => ParsedLine::Info(rest.to_string(), String::new()),
        };
    }
    if let Some(rest) = line.strip_prefix("MESSAGE ") {
        if let Some(rt) = rest.strip_prefix("REALTIME") {
            let rt = rt.trim();
            if rt.is_empty() {
                return ParsedLine::Realtime(RealtimeKind::Other(String::new()), None);
            }
            let (kind, coord) = match rt.split_once(' ') {
                Some((k, c)) => (k, parse_pair(c)),
                None => (rt, None),
            };
            let kind = match kind {
                "REFRESH" => RealtimeKind::Refresh,
                "BEST" => RealtimeKind::Best,
                "LOST" => RealtimeKind::Lost,
                "POS" => RealtimeKind::Pos,
                "DONE" => RealtimeKind::Done,
                other => RealtimeKind::Other(other.to_string()),
            };
            return ParsedLine::Realtime(kind, coord);
        }
        return ParsedLine::Message(rest.to_string());
    }
    if let Some(rest) = line.strip_prefix("FORBID") {
        return ParsedLine::Forbid(parse_forbid(rest));
    }
    if let Some(rest) = line.strip_prefix("ERROR") {
        return ParsedLine::Error(rest.trim().to_string());
    }
    if line.contains(',') {
        let moves = parse_pairs(line);
        if !moves.is_empty() {
            return ParsedLine::BestMove(moves);
        }
    }
    ParsedLine::Unknown(line.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_info() {
        assert_eq!(
            parse_line("INFO DEPTH 18"),
            ParsedLine::Info("DEPTH".into(), "18".into())
        );
        assert_eq!(
            parse_line("INFO BESTLINE 7,8 7,6 6,7"),
            ParsedLine::Info("BESTLINE".into(), "7,8 7,6 6,7".into())
        );
        assert_eq!(
            parse_line("INFO PV DONE"),
            ParsedLine::Info("PV".into(), "DONE".into())
        );
    }

    #[test]
    fn parses_moves() {
        assert_eq!(parse_line("6,7"), ParsedLine::BestMove(vec![(6, 7)]));
        assert_eq!(
            parse_line("6,7 8,8"),
            ParsedLine::BestMove(vec![(6, 7), (8, 8)])
        );
    }

    #[test]
    fn parses_realtime() {
        assert_eq!(
            parse_line("MESSAGE REALTIME REFRESH"),
            ParsedLine::Realtime(RealtimeKind::Refresh, None)
        );
        assert_eq!(
            parse_line("MESSAGE REALTIME BEST 6,7"),
            ParsedLine::Realtime(RealtimeKind::Best, Some((6, 7)))
        );
        assert_eq!(
            parse_line("MESSAGE (1) 133 | 9-15 | G8 H6"),
            ParsedLine::Message("(1) 133 | 9-15 | G8 H6".into())
        );
    }

    #[test]
    fn parses_forbid() {
        assert_eq!(
            parse_line("FORBID 07070808."),
            ParsedLine::Forbid(vec![(7, 7), (8, 8)])
        );
        assert_eq!(parse_line("FORBID ."), ParsedLine::Forbid(vec![]));
        // zero padded single point
        assert_eq!(parse_line("FORBID 0304."), ParsedLine::Forbid(vec![(3, 4)]));
    }

    #[test]
    fn parses_misc() {
        assert_eq!(parse_line("OK"), ParsedLine::Ok);
        assert_eq!(parse_line("SWAP"), ParsedLine::Swap);
        assert_eq!(
            parse_line("ERROR Illegal move"),
            ParsedLine::Error("Illegal move".into())
        );
        assert!(matches!(parse_line("garbage"), ParsedLine::Unknown(_)));
    }
}
