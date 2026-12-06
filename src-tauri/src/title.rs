//! Terminal titles of the panes (plan 261204 사이드바 하는일 §3 B): the sidebar's 「하는 일」
//! line of a Claude Code pane is the title the session sets (OSC 0/2) — with
//! `terminalTitleFromRename: false` in a role pane's settings, Claude Code's own topic summary.
//!
//! Read here, in the backend, from every pane's PTY output (not by the frontend's xterm): a
//! remote client or a late attach knows the title without having seen the bytes. Measured with
//! Claude Code 2.1.336 (gate test 12-04): `✳ <글>` idle, `◐ <글>` / `◑ <글>` alternating about
//! once a second while working, `Claude Code` before the first summary, ConPTY's own first
//! titles (the program path, `claude`) at start and an empty title at exit.

use std::collections::HashMap;
use std::sync::Mutex;

/// Longest title kept (characters).
pub const TITLE_MAX: usize = 200;
/// Longest unfinished OSC kept between two output chunks (bytes); longer is dropped (no title
/// is that long, and the carry stays bounded whatever a program prints).
pub const CARRY_MAX: usize = 4096;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// Incremental OSC reader over one PTY byte stream: an OSC cut between two chunks
/// (`ESC ] 0 ; …` in one, `… BEL` in the next — the terminator `ESC \` cut too) is completed
/// with the next chunk. Shared by the titles here and the shells' folders (`shelldir`).
#[derive(Debug, Default)]
pub struct OscReader {
    carry: Vec<u8>,
}

impl OscReader {
    /// Calls `f` with the body (the bytes between `ESC ]` and the terminator BEL or ST `ESC \`)
    /// of every OSC completed by `chunk`, in order.
    pub fn feed_with(&mut self, chunk: &[u8], mut f: impl FnMut(&[u8])) {
        if self.carry.is_empty() && !chunk.contains(&ESC) {
            return;
        }
        let joined;
        let data: &[u8] = if self.carry.is_empty() {
            chunk
        } else {
            let mut d = std::mem::take(&mut self.carry);
            d.extend_from_slice(chunk);
            joined = d;
            &joined
        };
        let mut i = 0;
        while let Some(off) = data[i..].iter().position(|&b| b == ESC) {
            let s = i + off;
            match data.get(s + 1) {
                None => {
                    self.carry = vec![ESC]; // maybe the start of an OSC
                    break;
                }
                Some(b']') => {}
                Some(_) => {
                    i = s + 1;
                    continue;
                }
            }
            let body = s + 2;
            match terminator(&data[body..]) {
                Some((len, skip)) => {
                    f(&data[body..body + len]);
                    i = body + len + skip;
                }
                None => {
                    if data.len() - s <= CARRY_MAX {
                        self.carry = data[s..].to_vec();
                    }
                    break;
                }
            }
        }
    }
}

/// Incremental OSC title parser over one PTY byte stream ([`OscReader`] keeping OSC 0 / 2).
#[derive(Debug, Default)]
pub struct OscTitle {
    reader: OscReader,
}

impl OscTitle {
    /// The OSC 0 / OSC 2 titles completed by `chunk`, in order (raw text, lossy UTF-8). OSC 1
    /// (icon name) and other OSCs are skipped; terminators BEL and ST (`ESC \`).
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        self.reader.feed_with(chunk, |body| {
            if let Some(t) = title_of(body) {
                out.push(t);
            }
        });
        out
    }
}

/// Length of the OSC body and of its terminator (BEL = 1, ST = 2), or None when not ended yet.
fn terminator(b: &[u8]) -> Option<(usize, usize)> {
    let mut k = 0;
    while k < b.len() {
        match b[k] {
            BEL => return Some((k, 1)),
            ESC if b.get(k + 1) == Some(&b'\\') => return Some((k, 2)),
            _ => k += 1,
        }
    }
    None
}

/// `0;<title>` or `2;<title>` → the title.
fn title_of(body: &[u8]) -> Option<String> {
    let semi = body.iter().position(|&b| b == b';')?;
    match &body[..semi] {
        b"0" | b"2" => Some(String::from_utf8_lossy(&body[semi + 1..]).into_owned()),
        _ => None,
    }
}

/// What a title says for the sidebar, or None when it says nothing worth showing. Control
/// characters dropped and whitespace trimmed; one leading activity mark removed — the first
/// character when it is neither a letter nor a digit **and a space follows it** (`✳ `, `◐ `,
/// `◑ `, any spinner frame), so a title that itself starts with a symbol stays whole; at most
/// [`TITLE_MAX`] characters. None: empty, Claude Code's default `Claude Code`, the process name
/// `claude`, a program path (ConPTY's first title, e.g. `C:/…/claude.exe`).
pub fn clean(raw: &str) -> Option<String> {
    let s: String = raw.chars().filter(|c| !c.is_control()).collect();
    let mut s = s.trim_start();
    let mut cs = s.chars();
    if let (Some(first), Some(' ')) = (cs.next(), cs.next()) {
        if !first.is_alphanumeric() {
            s = &s[first.len_utf8() + 1..];
        }
    }
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("Claude Code") || s.eq_ignore_ascii_case("claude") || is_program_path(s) {
        return None;
    }
    Some(s.chars().take(TITLE_MAX).collect())
}

/// `C:\…` / `C:/…`, `\\…`, `/…`, or `….exe`.
fn is_program_path(s: &str) -> bool {
    let b = s.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    drive || s.starts_with('\\') || s.starts_with('/') || s.to_ascii_lowercase().ends_with(".exe")
}

#[derive(Debug)]
struct Slot {
    gen: u64,
    parser: OscTitle,
    text: Option<String>,
}

impl Slot {
    fn new(gen: u64) -> Self {
        Slot { gen, parser: OscTitle::default(), text: None }
    }
}

/// The last meaningful title per pane (`AppState::titles`; leaf lock).
#[derive(Debug, Default)]
pub struct Titles {
    inner: Mutex<HashMap<String, Slot>>,
}

impl Titles {
    /// Output `chunk` of `pane`'s generation `gen`. A new generation starts with no title (the
    /// last session's topic is not the new one's). A title that [`clean`]s to None (empty at
    /// exit, `Claude Code`, a path) keeps the last one: a pane that finished or exited still
    /// shows what it did. Returns true when the pane's title changed (appeared, changed, or
    /// was dropped for a new generation).
    pub fn feed(&self, pane: &str, gen: u64, chunk: &[u8]) -> bool {
        let mut g = self.inner.lock().unwrap();
        let slot = g.entry(pane.to_string()).or_insert_with(|| Slot::new(gen));
        let mut changed = false;
        if slot.gen != gen {
            changed = slot.text.is_some();
            *slot = Slot::new(gen);
        }
        for raw in slot.parser.feed(chunk) {
            if let Some(t) = clean(&raw) {
                if slot.text.as_deref() != Some(t.as_str()) {
                    slot.text = Some(t);
                    changed = true;
                }
            }
        }
        changed
    }

    /// The title of `pane`'s generation `gen` (another generation's is never returned).
    pub fn get(&self, pane: &str, gen: u64) -> Option<String> {
        let g = self.inner.lock().unwrap();
        g.get(pane).filter(|s| s.gen == gen).and_then(|s| s.text.clone())
    }

    /// The pane left the model.
    pub fn forget(&self, pane: &str) {
        self.inner.lock().unwrap().remove(pane);
    }
}

/// A pane's title for the sidebar: None when it only repeats the pane's name or its session
/// name (a session whose settings did not take, or after `/rename`, titles itself by its name).
pub fn shown(title: Option<String>, pane_name: &str, session_name: Option<&str>) -> Option<String> {
    title.filter(|t| t != pane_name && Some(t.as_str()) != session_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn osc(n: u8, t: &str) -> Vec<u8> {
        format!("\x1b]{n};{t}\x07").into_bytes()
    }

    #[test]
    fn osc_0_and_2_with_bel_and_st_osc_1_and_others_skipped() {
        let mut p = OscTitle::default();
        let mut b = b"abc".to_vec();
        b.extend(osc(0, "하나"));
        b.extend(b"\x1b]2;two\x1b\\");
        b.extend(osc(1, "icon"));
        b.extend(b"\x1b]8;;https://x\x07link\x1b]8;;\x07");
        b.extend(b"\x1b[31mred\x1b[0m");
        assert_eq!(p.feed(&b), vec!["하나".to_string(), "two".to_string()]);
        assert!(p.feed(b"plain text, no escape").is_empty());
    }

    #[test]
    fn an_osc_cut_between_chunks_is_completed() {
        // cut inside the body, right after ESC, right after ESC ], and inside the ST terminator
        let whole = "\x1b]0;◑ 사이드바 작업 요약 표시의 장점\x1b\\".as_bytes().to_vec();
        for cut in 1..whole.len() {
            let mut p = OscTitle::default();
            let mut got = p.feed(&[b"before ".as_slice(), &whole[..cut]].concat());
            got.extend(p.feed(&[&whole[cut..], b" after".as_slice()].concat()));
            assert_eq!(got, vec!["◑ 사이드바 작업 요약 표시의 장점".to_string()], "cut at {cut}");
        }
        // BEL terminator, three chunks
        let mut p = OscTitle::default();
        assert!(p.feed(b"\x1b]0;probe").is_empty());
        assert!(p.feed(b"-ti").is_empty());
        assert_eq!(p.feed(b"tle\x07rest"), vec!["probe-title".to_string()]);
    }

    #[test]
    fn an_unfinished_osc_longer_than_the_carry_is_dropped() {
        let mut p = OscTitle::default();
        let mut b = b"\x1b]0;".to_vec();
        b.extend(vec![b'x'; CARRY_MAX + 10]);
        assert!(p.feed(&b).is_empty());
        assert!(p.reader.carry.is_empty(), "nothing kept");
        assert_eq!(p.feed(&osc(0, "next")), vec!["next".to_string()], "the parser goes on");
    }

    #[test]
    fn clean_drops_the_activity_mark_and_the_meaningless_titles() {
        assert_eq!(clean("✳ 사이드바 작업 요약 표시의 장점").as_deref(), Some("사이드바 작업 요약 표시의 장점"));
        assert_eq!(clean("◐ probe-title").as_deref(), Some("probe-title"));
        assert_eq!(clean("◑  두 칸 띄움 ").as_deref(), Some("두 칸 띄움"));
        assert_eq!(clean("⠋ any spinner").as_deref(), Some("any spinner"));
        // a symbol without a space after it, or a letter/digit + space, is part of the title
        assert_eq!(clean("★중요 배포").as_deref(), Some("★중요 배포"));
        assert_eq!(clean("A 계획").as_deref(), Some("A 계획"));
        assert_eq!(clean("1 단계 정리").as_deref(), Some("1 단계 정리"));
        assert_eq!(clean("가 나").as_deref(), Some("가 나"));
        for none in ["", "   ", "✳ ", "Claude Code", "✳ Claude Code", "◐ claude", "claude",
                     "C:/Users/me/.local/bin/claude.exe", "C:\\Program Files\\PowerShell\\7\\pwsh.exe",
                     "/usr/bin/bash", "\\\\server\\share\\x", "pwsh.EXE"] {
            assert_eq!(clean(none), None, "{none:?}");
        }
        assert_eq!(clean("탭\t제목\u{7}").as_deref(), Some("탭제목"), "control characters dropped");
        let long = "가".repeat(TITLE_MAX + 5);
        assert_eq!(clean(&long).unwrap().chars().count(), TITLE_MAX);
    }

    #[test]
    fn titles_change_only_when_the_text_does_and_keep_the_last_on_exit() {
        let t = Titles::default();
        // the gate test's run 2, in order
        assert!(!t.feed("p1", 1, &osc(0, "C:/Users/signaled/.local/bin/claude.exe")));
        assert!(!t.feed("p1", 1, &osc(0, "claude")));
        assert!(!t.feed("p1", 1, &[osc(0, "Claude Code"), osc(0, "✳ Claude Code"), osc(0, "◐ Claude Code")].concat()));
        assert_eq!(t.get("p1", 1), None);
        assert!(t.feed("p1", 1, &osc(0, "◑ 사이드바 작업 요약 표시의 장점")));
        for frame in ["◐", "◑", "◐", "✳"] {
            assert!(!t.feed("p1", 1, &osc(0, &format!("{frame} 사이드바 작업 요약 표시의 장점"))), "{frame}: spinner only");
        }
        assert!(!t.feed("p1", 1, &osc(0, "")), "the empty title at exit keeps the last one");
        assert_eq!(t.get("p1", 1).as_deref(), Some("사이드바 작업 요약 표시의 장점"));
        assert!(t.feed("p1", 1, &osc(2, "✳ 다른 주제")));
        assert_eq!(t.get("p1", 1).as_deref(), Some("다른 주제"));
        // several titles in one chunk: applied in order, the last meaningful one stays
        assert!(t.feed("p1", 1, &[osc(0, "◐ 셋째"), osc(0, "")].concat()));
        assert_eq!(t.get("p1", 1).as_deref(), Some("셋째"));
    }

    #[test]
    fn a_new_generation_starts_without_the_old_title() {
        let t = Titles::default();
        assert!(t.feed("p1", 1, &osc(0, "✳ 지난 세션 주제")));
        assert_eq!(t.get("p1", 2), None, "another generation's title is never returned");
        assert!(t.feed("p1", 2, b"\x1b[2J"), "dropped for the restart: a change");
        assert_eq!((t.get("p1", 1), t.get("p1", 2)), (None, None));
        assert!(!t.feed("p1", 3, b"x"), "nothing to drop: no change");
        assert!(t.feed("p1", 3, &osc(0, "✳ 새 주제")));
        // panes are apart; forget removes one
        assert!(t.feed("p2", 9, &osc(0, "✳ 다른 창")));
        t.forget("p1");
        assert_eq!((t.get("p1", 3), t.get("p2", 9).as_deref()), (None, Some("다른 창")));
    }

    #[test]
    fn shown_hides_a_title_that_only_repeats_the_name() {
        let s = |t: &str| shown(Some(t.to_string()), "pane-1", Some("agentboard-tf-remote-m1"));
        assert_eq!(s("pane-1"), None);
        assert_eq!(s("agentboard-tf-remote-m1"), None);
        assert_eq!(s("사이드바 한 줄").as_deref(), Some("사이드바 한 줄"));
        assert_eq!(shown(Some("x".into()), "p", None).as_deref(), Some("x"));
        assert_eq!(shown(None, "p", None), None);
    }
}
