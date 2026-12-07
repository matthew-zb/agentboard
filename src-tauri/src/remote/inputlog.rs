//! Input record (plan 261204 §4.5): when, which pane and from where terminal input and remote
//! change commands came — never what. No keystroke, no command argument is kept anywhere.
//!
//! - Merge: the same (source, login, pane, kind, command) again within [`MERGE`] of that line's
//!   last time only moves its last time and count (a typed sentence is one line).
//! - Memory: the newest [`MEM_MAX`] lines. File: one JSON line per new line (start, source, pane,
//!   kind — not the count) appended to `input-log.jsonl`; over [`FILE_MAX`] it becomes
//!   `input-log.1.jsonl` (one kept). A write failure only skips the file — input never waits on it.
//! - Cost per keystroke: one lock and a short backward scan; the file only on a new line.
use super::hub::{now_rfc3339, Source};
use serde::Serialize;
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const FILE: &str = "input-log.jsonl";
pub const OLD_FILE: &str = "input-log.1.jsonl";
pub const MEM_MAX: usize = 200;
pub const MERGE: Duration = Duration::from_secs(60);
pub const FILE_MAX: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Terminal input (keystrokes, paste) into `pane`.
    Input,
    /// A remote change command (`command` = its name only).
    Command,
}

/// One line (JSON camelCase, what `remote_input_log` returns).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub first: String,
    pub last: String,
    pub source: Source,
    pub login: Option<String>,
    pub pane: Option<String>,
    /// The pane as this PC shows it (tab/pane), looked up once when the line starts.
    pub pane_name: Option<String>,
    pub kind: Kind,
    pub command: Option<String>,
    pub count: u32,
}

impl Entry {
    fn same(&self, source: Source, login: Option<&str>, pane: Option<&str>, kind: Kind, command: Option<&str>) -> bool {
        self.source == source && self.login.as_deref() == login && self.pane.as_deref() == pane && self.kind == kind && self.command.as_deref() == command
    }
}

/// The file line: no count or last time (those change while the line merges).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FileLine<'a> {
    first: &'a str,
    source: Source,
    login: Option<&'a str>,
    pane: Option<&'a str>,
    pane_name: Option<&'a str>,
    kind: Kind,
    command: Option<&'a str>,
}

#[derive(Default)]
pub struct InputLog {
    /// (line, when it last grew) — oldest first.
    lines: Mutex<VecDeque<(Entry, Instant)>>,
    /// Where new lines are appended; None = memory only (tests, before setup).
    file: Mutex<Option<PathBuf>>,
}

impl InputLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_file(&self, path: PathBuf) {
        *self.file.lock().unwrap() = Some(path);
    }

    /// One input. `name` (the pane's shown name) is asked only when a new line starts.
    pub fn record(
        &self,
        source: Source,
        login: Option<&str>,
        pane: Option<&str>,
        kind: Kind,
        command: Option<&str>,
        name: impl FnOnce() -> Option<String>,
    ) {
        self.record_at(Instant::now(), source, login, pane, kind, command, name);
    }

    #[allow(clippy::too_many_arguments)]
    fn record_at(
        &self,
        now: Instant,
        source: Source,
        login: Option<&str>,
        pane: Option<&str>,
        kind: Kind,
        command: Option<&str>,
        name: impl FnOnce() -> Option<String>,
    ) {
        {
            let mut g = self.lines.lock().unwrap();
            if let Some((e, at)) = g.iter_mut().rev().find(|(e, _)| e.same(source, login, pane, kind, command)) {
                if now.duration_since(*at) <= MERGE {
                    e.last = now_rfc3339();
                    e.count = e.count.saturating_add(1);
                    *at = now;
                    return;
                }
            }
        }
        // a new line: the name lookup and the file write happen outside the lock
        let t = now_rfc3339();
        let e = Entry {
            first: t.clone(),
            last: t,
            source,
            login: login.map(str::to_string),
            pane: pane.map(str::to_string),
            pane_name: name(),
            kind,
            command: command.map(str::to_string),
            count: 1,
        };
        let line = serde_json::to_string(&FileLine {
            first: &e.first,
            source,
            login,
            pane,
            pane_name: e.pane_name.as_deref(),
            kind,
            command,
        })
        .expect("input line serialize");
        {
            let mut g = self.lines.lock().unwrap();
            g.push_back((e, now));
            while g.len() > MEM_MAX {
                g.pop_front();
            }
        }
        self.append(&line);
    }

    /// Append one line (rotating first when the file is over [`FILE_MAX`]). Failures are ignored.
    fn append(&self, line: &str) {
        let file = self.file.lock().unwrap(); // serializes appends and rotation
        let Some(path) = file.as_ref() else { return };
        if std::fs::metadata(path).is_ok_and(|m| m.len() > FILE_MAX) {
            let _ = std::fs::rename(path, path.with_file_name(OLD_FILE));
        }
        let r = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| writeln!(f, "{line}"));
        if r.is_err() {
            eprintln!("[agentboard] input record: file write skipped");
        }
    }

    /// Newest first (by start).
    pub fn recent(&self) -> Vec<Entry> {
        self.lines.lock().unwrap().iter().rev().map(|(e, _)| e.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(log: &InputLog, at: Instant, source: Source, pane: &str) {
        log.record_at(at, source, None, Some(pane), Kind::Input, None, || Some(format!("tab/{pane}")));
    }

    #[test]
    fn merges_within_a_minute_per_source_pane_and_kind() {
        let log = InputLog::new();
        let t0 = Instant::now();
        for i in 0..5 {
            input(&log, t0 + Duration::from_secs(i * 10), Source::Tunnel, "p1");
        }
        input(&log, t0 + Duration::from_secs(45), Source::App, "p1"); // another source
        input(&log, t0 + Duration::from_secs(46), Source::Tunnel, "p2"); // another pane
        input(&log, t0 + Duration::from_secs(50), Source::Tunnel, "p1"); // back: still merges
        log.record_at(t0 + Duration::from_secs(51), Source::Tunnel, None, None, Kind::Command, Some("inbox_mark_read"), || None);
        log.record_at(t0 + Duration::from_secs(52), Source::Tunnel, None, None, Kind::Command, Some("todo_change"), || None);
        let r = log.recent();
        let shape: Vec<(Source, Option<&str>, Kind, Option<&str>, u32)> =
            r.iter().map(|e| (e.source, e.pane.as_deref(), e.kind, e.command.as_deref(), e.count)).collect();
        assert_eq!(
            shape,
            [
                (Source::Tunnel, None, Kind::Command, Some("todo_change"), 1),
                (Source::Tunnel, None, Kind::Command, Some("inbox_mark_read"), 1),
                (Source::Tunnel, Some("p2"), Kind::Input, None, 1),
                (Source::App, Some("p1"), Kind::Input, None, 1),
                (Source::Tunnel, Some("p1"), Kind::Input, None, 6),
            ]
        );
        assert_eq!(r[4].pane_name.as_deref(), Some("tab/p1"), "the name is looked up for a new line");
        // over a minute after that line's last input: a new line
        input(&log, t0 + Duration::from_secs(50 + 61), Source::Tunnel, "p1");
        assert_eq!(log.recent()[0].count, 1);
        assert_eq!(log.recent().len(), 6);
    }

    #[test]
    fn the_name_is_asked_only_for_a_new_line() {
        let log = InputLog::new();
        let asked = std::cell::Cell::new(0);
        for _ in 0..3 {
            log.record(Source::Local, None, Some("p1"), Kind::Input, None, || {
                asked.set(asked.get() + 1);
                None
            });
        }
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn memory_keeps_the_newest_200() {
        let log = InputLog::new();
        let t0 = Instant::now();
        for i in 0..(MEM_MAX + 5) {
            input(&log, t0, Source::Local, &format!("p{i}"));
        }
        let r = log.recent();
        assert_eq!(r.len(), MEM_MAX);
        assert_eq!(r[0].pane.as_deref(), Some(&*format!("p{}", MEM_MAX + 4)));
        assert_eq!(r[MEM_MAX - 1].pane.as_deref(), Some("p5"));
    }

    #[test]
    fn file_gets_one_line_per_new_line_and_rotates_over_a_megabyte() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(FILE);
        let log = InputLog::new();
        log.set_file(f.clone());
        let t0 = Instant::now();
        input(&log, t0, Source::Tunnel, "p1");
        input(&log, t0 + Duration::from_secs(1), Source::Tunnel, "p1"); // merged: no new file line
        log.record_at(t0, Source::Local, None, None, Kind::Command, Some("memo_save"), || None);
        let text = std::fs::read_to_string(&f).unwrap();
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["source"], "tunnel");
        assert_eq!(lines[0]["paneName"], "tab/p1");
        assert_eq!(lines[1]["command"], "memo_save");
        assert_eq!(lines[1]["source"], "local");
        assert!(lines[1]["login"].is_null());
        assert!(lines[0].get("count").is_none(), "the count lives in memory only");
        std::fs::write(&f, vec![b'x'; FILE_MAX as usize + 1]).unwrap();
        input(&log, t0, Source::Local, "p9");
        assert_eq!(std::fs::metadata(d.path().join(OLD_FILE)).unwrap().len(), FILE_MAX + 1);
        assert_eq!(std::fs::read_to_string(&f).unwrap().lines().count(), 1, "a new file after the rotation");
    }

    /// plan 261207 §4.3: an input-log.jsonl from before has `"source":"tailnet"` lines. The record
    /// never reads its file back (「최근 입력」 is memory only), so such a line stays as written,
    /// new lines append after it, and nothing fails.
    #[test]
    fn an_old_tailnet_line_in_the_file_stays_as_written() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(FILE);
        let old = r#"{"first":"2026-12-04T07:41:00+09:00","source":"tailnet","login":"me@example.com","pane":"p1","paneName":"tab/p1","kind":"input","command":null}"#;
        std::fs::write(&f, format!("{old}\n")).unwrap();
        let log = InputLog::new();
        log.set_file(f.clone());
        input(&log, Instant::now(), Source::Tunnel, "p2");
        let text = std::fs::read_to_string(&f).unwrap();
        assert_eq!(text.lines().collect::<Vec<_>>().len(), 2);
        assert_eq!(text.lines().next(), Some(old));
        let r = log.recent();
        assert_eq!((r.len(), r[0].source), (1, Source::Tunnel), "memory only: the old line is not read back");
    }

    #[test]
    fn a_file_that_cannot_be_written_never_stops_the_record() {
        let d = tempfile::tempdir().unwrap();
        let log = InputLog::new();
        log.set_file(d.path().join("missing-folder").join(FILE));
        input(&log, Instant::now(), Source::App, "p1");
        assert_eq!(log.recent().len(), 1);
    }
}
