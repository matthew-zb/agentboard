//! Binary WebSocket frames for terminals (spec §6.3). Mirrored by `src/remote-frames.js`; both
//! are checked against `tests/fixtures/remote-frames.json`.
pub const OUT: u8 = 0x01;
pub const SNAP: u8 = 0x02;
pub const IN: u8 = 0x11;
pub const RAW: u8 = 0x12;
pub const PANE_MAX: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub pane: String,
    pub call: Option<u32>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    Short,
    Kind(u8),
    Pane,
}

impl FrameError {
    pub fn code(self) -> &'static str {
        match self {
            FrameError::Short => "short",
            FrameError::Kind(_) => "kind",
            FrameError::Pane => "pane",
        }
    }
}

fn has_call(kind: u8) -> bool {
    matches!(kind, SNAP | IN | RAW)
}

fn pane_ok(p: &[u8]) -> bool {
    !p.is_empty() && p.len() <= PANE_MAX && p.iter().all(|c| c.is_ascii_graphic())
}

/// `pane` must be 1..=64 visible ASCII characters (pane ids are); `call` is present exactly
/// for SNAP/IN/RAW.
pub fn encode(kind: u8, pane: &str, call: Option<u32>, body: &[u8]) -> Vec<u8> {
    debug_assert!(pane_ok(pane.as_bytes()), "pane id {pane:?}");
    debug_assert_eq!(has_call(kind), call.is_some());
    let mut v = Vec::with_capacity(6 + pane.len() + body.len());
    v.push(kind);
    v.push(pane.len() as u8);
    v.extend_from_slice(pane.as_bytes());
    if let Some(c) = call {
        v.extend_from_slice(&c.to_be_bytes());
    }
    v.extend_from_slice(body);
    v
}

pub fn out(pane: &str, bytes: &[u8]) -> Vec<u8> {
    encode(OUT, pane, None, bytes)
}

pub fn snap(pane: &str, call: u32, bytes: &[u8]) -> Vec<u8> {
    encode(SNAP, pane, Some(call), bytes)
}

pub fn decode(buf: &[u8]) -> Result<Frame, FrameError> {
    let (&kind, rest) = buf.split_first().ok_or(FrameError::Short)?;
    if !matches!(kind, OUT | SNAP | IN | RAW) {
        return Err(FrameError::Kind(kind));
    }
    let (&n, rest) = rest.split_first().ok_or(FrameError::Short)?;
    let n = n as usize;
    if n == 0 || n > PANE_MAX {
        return Err(FrameError::Pane);
    }
    if rest.len() < n {
        return Err(FrameError::Short);
    }
    let (pane, rest) = rest.split_at(n);
    if !pane_ok(pane) {
        return Err(FrameError::Pane);
    }
    let (call, body) = if has_call(kind) {
        if rest.len() < 4 {
            return Err(FrameError::Short);
        }
        let (c, b) = rest.split_at(4);
        (Some(u32::from_be_bytes([c[0], c[1], c[2], c[3]])), b)
    } else {
        (None, rest)
    };
    Ok(Frame { kind, pane: String::from_utf8_lossy(pane).into_owned(), call, body: body.to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }
    fn vectors() -> Value {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/remote-frames.json");
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn shared_vectors_encode_and_decode() {
        let v = vectors();
        for c in v["valid"].as_array().unwrap() {
            let (kind, pane) = (c["kind"].as_u64().unwrap() as u8, c["pane"].as_str().unwrap());
            let call = c["call"].as_u64().map(|n| n as u32);
            let body = unhex(c["body"].as_str().unwrap());
            let bytes = unhex(c["hex"].as_str().unwrap());
            assert_eq!(encode(kind, pane, call, &body), bytes, "{}", c["name"]);
            assert_eq!(decode(&bytes), Ok(Frame { kind, pane: pane.into(), call, body }), "{}", c["name"]);
        }
        for c in v["invalid"].as_array().unwrap() {
            let e = decode(&unhex(c["hex"].as_str().unwrap())).unwrap_err();
            assert_eq!(e.code(), c["error"].as_str().unwrap(), "{}", c["name"]);
        }
    }

    #[test]
    fn pane_longer_than_64_is_refused() {
        let mut b = vec![OUT, 65];
        b.extend(std::iter::repeat(b'a').take(65));
        assert_eq!(decode(&b), Err(FrameError::Pane));
        let mut ok = vec![OUT, 64];
        ok.extend(std::iter::repeat(b'a').take(64));
        assert!(decode(&ok).is_ok());
    }

    #[test]
    fn helpers_match_encode() {
        assert_eq!(out("p1", b"x"), encode(OUT, "p1", None, b"x"));
        assert_eq!(snap("p1", 9, b"y"), encode(SNAP, "p1", Some(9), b"y"));
    }
}
