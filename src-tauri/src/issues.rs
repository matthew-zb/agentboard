//! Issue folders, laid out like the workspace issue rule (plan 261206 §4.2, F5 = A):
//! `<tab workspace>/issues/<YYMMDD_요약>/{01.입수자료,03.산출물}` plus one row in
//! `issues/README.md`'s `| 디렉토리 | 이슈 | 상태 |` table. Folders of the old layout
//! (`<YYYYMMDD-slug>/{input,output}`) are still read: [`Layout::of`] picks the sub-folder names.
//!
//! The folder name never holds a path separator, `..`, a Windows-forbidden character, a control
//! or format character, and does not end in a dot or space, so joining it under `issues/` can
//! never leave the tab workspace; the `issues` directory itself is checked (canonicalized) to
//! still be inside the workspace, so a junction planted there is refused. A clash gets `_2`,
//! `_3`, … — claimed with `create_dir` (not `_all`), so two concurrent creations never share a
//! folder.
//!
//! The sidebar reads the same table back ([`read_list`], cached by modification time and size):
//! the issue count of a tab, its issue list, and the files of one listed issue ([`view_files`],
//! folder opened with [`resolve_listed`], which also takes hand-made folder names).

use chrono::NaiveDate;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// Maximum summary length in characters.
pub const SUMMARY_MAX: usize = 60;
/// Summary used when the title has no usable character.
pub const EMPTY_SUMMARY: &str = "issue";
/// Received material (sub-folder of a new-layout issue).
pub const INPUT_DIR: &str = "01.입수자료";
/// What we made (sub-folder of a new-layout issue).
pub const OUTPUT_DIR: &str = "03.산출물";
/// Sub-folders of an old-layout issue (`YYYYMMDD-slug/{input,output}`), still read.
pub const OLD_INPUT_DIR: &str = "input";
pub const OLD_OUTPUT_DIR: &str = "output";
/// The issue list in `issues/`.
pub const README: &str = "README.md";
/// Rule line of a README made by [`add_to_readme`] (no path: the app is public).
pub const README_RULE: &str = "규칙 = 작업공간 CLAUDE.md 의 이슈 절";
/// Table head of the issue list.
pub const TABLE_HEAD: &str = "| 디렉토리 | 이슈 | 상태 |";
const TABLE_RULE: &str = "|---|---|---|";
/// Status of a new row.
pub const NEW_STATUS: &str = "⏳ 진행";
/// Characters Windows refuses in a file name.
const FORBIDDEN: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Unicode format characters (general category Cf): invisible, so never part of a name.
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{0600}'..='\u{0605}' | '\u{061C}' | '\u{06DD}' | '\u{070F}' | '\u{0890}'..='\u{0891}'
        | '\u{08E2}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}'
        | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0001}'
        | '\u{E0020}'..='\u{E007F}')
}

/// A character that may never be part of an issue folder name.
fn is_banned(c: char) -> bool {
    FORBIDDEN.contains(&c) || c.is_control() || is_format(c)
}

/// Summary of `title` for the folder name: forbidden, control and format characters removed,
/// every run of white space one `_`, at most [`SUMMARY_MAX`] characters, no dot, space or `_`
/// at the end; [`EMPTY_SUMMARY`] when nothing is left.
pub fn summary(title: &str) -> String {
    let kept: String = title.chars().filter(|&c| c.is_whitespace() || !is_banned(c)).collect();
    let joined = kept.split_whitespace().collect::<Vec<_>>().join("_");
    let cut: String = joined.chars().take(SUMMARY_MAX).collect();
    let s = cut.trim_end_matches(|c: char| c == '.' || c == '_' || c.is_whitespace());
    if s.is_empty() {
        EMPTY_SUMMARY.to_string()
    } else {
        s.to_string()
    }
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}')
}

/// Whether `id` is an issue folder name this module makes or still reads (used to validate
/// stored links): new `YYMMDD_<summary>[_N]` (no forbidden / control / format character, no
/// leading or trailing space, no trailing dot) or old `YYYYMMDD-<slug>[-N]` (ASCII
/// alphanumerics, Hangul and `-`). Never a path: no separator, never `.` or `..`.
pub fn is_valid_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 64 * 4 {
        return false;
    }
    // `n` ASCII digits, then `sep`: the rest (`get`, so a multi-byte id never panics)
    let after_date = |n: usize, sep: char| -> Option<&str> {
        let date = id.get(..n)?;
        let rest = id.get(n..)?.strip_prefix(sep)?;
        date.bytes().all(|b| b.is_ascii_digit()).then_some(rest)
    };
    if let Some(rest) = after_date(6, '_') {
        return !rest.is_empty() && !rest.chars().any(is_banned) && rest.trim() == rest && !rest.ends_with('.');
    }
    if let Some(rest) = after_date(8, '-') {
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || is_hangul(c) || c == '-');
    }
    false
}

/// Sub-folder layout of one issue folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// `01.입수자료` / `03.산출물` (made by [`create`]).
    Current,
    /// `input` / `output` (made before plan 261206).
    Old,
}

impl Layout {
    /// The old names when the folder has `input` or `output` and neither new folder; the new
    /// names otherwise (also for a folder that has none yet). A link counts as present (users
    /// of the folder refuse it), so a planted link never switches the layout.
    pub fn of(issue_dir: &Path) -> Layout {
        let has = |name: &str| std::fs::symlink_metadata(issue_dir.join(name)).is_ok();
        if (has(OLD_INPUT_DIR) || has(OLD_OUTPUT_DIR)) && !has(INPUT_DIR) && !has(OUTPUT_DIR) {
            Layout::Old
        } else {
            Layout::Current
        }
    }

    /// Folder for received material.
    pub fn input(self) -> &'static str {
        match self {
            Layout::Current => INPUT_DIR,
            Layout::Old => OLD_INPUT_DIR,
        }
    }

    /// Folder for what we made.
    pub fn output(self) -> &'static str {
        match self {
            Layout::Current => OUTPUT_DIR,
            Layout::Old => OLD_OUTPUT_DIR,
        }
    }
}

/// Canonical `<tab_workspace>/issues`, which must exist and lie inside the canonical
/// workspace (a junction/symlink at `issues` pointing elsewhere is refused). Returns
/// `(canonical workspace, canonical issues)`.
fn checked_issues_root(tab_workspace: &Path) -> Result<(PathBuf, PathBuf), String> {
    let ws_real = std::fs::canonicalize(tab_workspace)
        .map_err(|_| "담당 탭의 작업 폴더를 찾을 수 없습니다".to_string())?;
    let issues_real = std::fs::canonicalize(tab_workspace.join("issues"))
        .map_err(|_| "담당 탭의 issues 폴더를 찾을 수 없습니다".to_string())?;
    if !issues_real.starts_with(&ws_real) || issues_real == ws_real {
        return Err("issues 폴더가 작업 폴더 밖을 가리킵니다 — 사용하지 않습니다".into());
    }
    Ok((ws_real, issues_real))
}

/// The folder of issue `issue` in `tab_workspace`, validated at use time: `issue` must be a
/// valid id, `issues/` must be inside the workspace and `issues/<issue>` must resolve to a
/// direct child of it (a junction/symlink planted there is refused). Returns the plain
/// (non-canonical) path `<tab_workspace>/issues/<issue>`.
pub fn resolve(tab_workspace: &Path, issue: &str) -> Result<PathBuf, String> {
    if !is_valid_id(issue) {
        return Err(format!("잘못된 이슈 id입니다: {issue}"));
    }
    let (_, issues_real) = checked_issues_root(tab_workspace)?;
    let dir = tab_workspace.join("issues").join(issue);
    let dir_real = std::fs::canonicalize(&dir).map_err(|_| format!("이슈 폴더를 찾을 수 없습니다: {issue}"))?;
    if dir_real.parent() != Some(issues_real.as_path()) || !dir_real.is_dir() {
        return Err(format!("이슈 폴더가 issues 폴더 밖을 가리킵니다 — 사용하지 않습니다: {issue}"));
    }
    Ok(dir)
}

/// Create `<tab_workspace>/issues/<YYMMDD_요약>[_N]/{01.입수자료,03.산출물}` (YYMMDD = `today`);
/// returns the id (the folder name) and the issue folder. The tab workspace must exist.
/// `02.회의` is made by people when needed. The README row is [`add_to_readme`]'s job.
pub fn create(tab_workspace: &Path, title: &str, today: NaiveDate) -> Result<(String, PathBuf), String> {
    if !tab_workspace.is_dir() {
        return Err("담당 탭의 작업 폴더가 없어 이슈 폴더를 만들 수 없습니다".into());
    }
    let issues = tab_workspace.join("issues");
    std::fs::create_dir_all(&issues).map_err(|e| format!("issues 폴더를 만들 수 없습니다 — {e}"))?;
    checked_issues_root(tab_workspace)?;
    let base = format!("{}_{}", today.format("%y%m%d"), summary(title));
    for n in 1..=1000u32 {
        let id = if n == 1 { base.clone() } else { format!("{base}_{n}") };
        let dir = issues.join(&id);
        match std::fs::create_dir(&dir) {
            Ok(()) => {
                for sub in [INPUT_DIR, OUTPUT_DIR] {
                    std::fs::create_dir(dir.join(sub))
                        .map_err(|e| format!("이슈 폴더의 {sub} 폴더를 만들 수 없습니다 — {e}"))?;
                }
                return Ok((id, dir));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("이슈 폴더를 만들 수 없습니다: {id} — {e}")),
        }
    }
    Err(format!("같은 이름의 이슈 폴더가 너무 많습니다: {base}"))
}

/// One README table cell: no line break, `|` escaped.
fn cell(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "\\|")
}

/// Whether `line` is a table row whose first cell is `디렉토리` (the issue list head).
fn is_list_head(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t[1..].split('|').next().map(str::trim) == Some("디렉토리")
}

/// `text` (README without BOM) with `row` added: after the last row of the first table whose
/// head starts with `| 디렉토리 |`, else a new table at the end. Line breaks follow the file
/// (`\r\n` when its first line break is one).
fn with_row(text: &str, row: &str) -> String {
    let eol = match text.find('\n') {
        Some(i) if i > 0 && text.as_bytes()[i - 1] == b'\r' => "\r\n",
        _ => "\n",
    };
    // (start, end without the line break, end with it) of every line
    let mut lines = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let end = text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
        let body = text[at..end].trim_end_matches(['\n', '\r']);
        lines.push((at, at + body.len(), end));
        at = end;
    }
    let head = lines.iter().position(|&(s, e, _)| is_list_head(&text[s..e]));
    if let Some(h) = head {
        let mut last = h;
        while last + 1 < lines.len() && text[lines[last + 1].0..lines[last + 1].1].trim_start().starts_with('|') {
            last += 1;
        }
        let (_, body_end, end) = lines[last];
        return if end == body_end {
            // the table's last row ends the file with no line break: keep it that way
            format!("{text}{eol}{row}")
        } else {
            format!("{}{row}{eol}{}", &text[..end], &text[end..])
        };
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    if !out.is_empty() {
        out.push_str(eol);
    }
    out.push_str(&format!("{TABLE_HEAD}{eol}{TABLE_RULE}{eol}{row}{eol}"));
    out
}

/// One README update at a time (read-modify-write).
static README_LOCK: Mutex<()> = Mutex::new(());

/// Add `` | `<id>/` | <title> | ⏳ 진행 | `` to `<tab_workspace>/issues/README.md` (see
/// [`with_row`]); a missing README is made with the table head and [`README_RULE`]. The file's
/// BOM and line breaks stay as they were. A README that is a link, not UTF-8 or not a file is
/// left alone (error). Returns the README path.
pub fn add_to_readme(tab_workspace: &Path, id: &str, title: &str) -> Result<PathBuf, String> {
    if !is_valid_id(id) {
        return Err(format!("잘못된 이슈 id입니다: {id}"));
    }
    checked_issues_root(tab_workspace)?;
    let path = tab_workspace.join("issues").join(README);
    let row = format!("| `{id}/` | {} | {NEW_STATUS} |", cell(title));
    let _g = README_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("issues/{README}를 읽을 수 없습니다 — {e}")),
        Ok(m) if m.file_type().is_symlink() => return Err(format!("issues/{README}가 링크입니다 — 고치지 않습니다")),
        Ok(m) if !m.is_file() => return Err(format!("issues/{README}가 파일이 아닙니다 — 고치지 않습니다")),
        Ok(_) => Some(std::fs::read(&path).map_err(|e| format!("issues/{README}를 읽을 수 없습니다 — {e}"))?),
    };
    let out = match bytes {
        None => format!("{README_RULE}\n\n{TABLE_HEAD}\n{TABLE_RULE}\n{row}\n").into_bytes(),
        Some(b) => {
            let (bom, body) = match b.strip_prefix(b"\xEF\xBB\xBF") {
                Some(rest) => (true, rest),
                None => (false, b.as_slice()),
            };
            let text = std::str::from_utf8(body)
                .map_err(|_| format!("issues/{README}가 UTF-8이 아닙니다 — 고치지 않습니다"))?;
            let mut out = if bom { b"\xEF\xBB\xBF".to_vec() } else { Vec::new() };
            out.extend_from_slice(with_row(text, &row).as_bytes());
            out
        }
    };
    std::fs::write(&path, out).map_err(|e| format!("issues/{README}에 쓸 수 없습니다 — {e}"))?;
    Ok(path)
}

// ───────── the issue list for the sidebar (plan 261206 사이드바 이슈 §I3·I5·I7·I8) ─────────
//
// `issues/README.md` is written by people as well as by [`add_to_readme`], so it is data: the
// table is read (never run), and a folder named in it is opened only through [`resolve_listed`].

/// Largest `issues/README.md` the list reads (bytes); a bigger one shows nothing.
pub const LIST_README_MAX: u64 = 1024 * 1024;
/// Most rows the list keeps.
pub const LIST_ROWS_MAX: usize = 500;
/// Most files [`view_files`] returns.
pub const VIEW_FILES_MAX: usize = 50;
/// Meeting notes: an issue sub-folder people make when needed (between output and input).
pub const MEETING_DIR: &str = "02.회의";
/// Longest folder name [`resolve_listed`] takes (characters).
const LISTED_NAME_MAX: usize = 255;

/// What the 「상태」 cell starts with: ⏳ open, ⏸ on hold, ✅ done, anything else other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IssueState {
    Open,
    Hold,
    Done,
    Other,
}

impl IssueState {
    /// The state of a status cell (leading spaces and markdown `*` ignored).
    pub fn of(status: &str) -> IssueState {
        let s = status.trim_start_matches(|c: char| c.is_whitespace() || c == '*');
        if s.starts_with('⏳') {
            IssueState::Open
        } else if s.starts_with('⏸') {
            IssueState::Hold
        } else if s.starts_with('✅') {
            IssueState::Done
        } else {
            IssueState::Other
        }
    }
}

/// One row of the issue list: `id` = the folder name from the 「디렉토리」 cell, `title` = the
/// 「이슈」 cell, `status` = the 「상태」 cell (all as written, trimmed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IssueRow {
    pub id: String,
    pub title: String,
    pub status: String,
    pub state: IssueState,
}

/// `issue_counts` value of one tab: rows that are open (⏳) and on hold (⏸).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub struct IssueCount {
    pub open: usize,
    pub hold: usize,
}

impl IssueCount {
    pub fn of(rows: &[IssueRow]) -> IssueCount {
        let n = |s: IssueState| rows.iter().filter(|r| r.state == s).count();
        IssueCount { open: n(IssueState::Open), hold: n(IssueState::Hold) }
    }
}

/// Cells of a table row: the leading `|` and a closing `|` dropped, `\|` read as a `|` inside
/// the cell, every cell trimmed.
fn split_cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                chars.next();
                cur.push('|');
            }
            '|' => cells.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    // text after the last `|` is one more cell (a row may leave out the closing `|`)
    if !cur.trim().is_empty() {
        cells.push(cur.trim().to_string());
    }
    cells
}

/// The `|---|:--:|` line under a table head.
fn is_rule_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
        && cells.iter().any(|c| c.contains('-'))
}

/// The folder name in a 「디렉토리」 cell: a markdown link `[text](target)` gives its text, then
/// backticks and a trailing `/` (or `\`) are dropped.
fn listed_id(cell: &str) -> String {
    let mut s = cell.trim();
    if let (Some(rest), true) = (s.strip_prefix('['), s.ends_with(')')) {
        if let Some(close) = rest.find("](") {
            s = &rest[..close];
        }
    }
    s.trim().trim_matches('`').trim().trim_end_matches(['/', '\\']).trim().to_string()
}

/// The issue list of a README text (§I3): the first table whose head's first cell is
/// `디렉토리`; the 「이슈」 and 「상태」 columns are found by their head names (else the 2nd and
/// the last column). A BOM and CRLF are fine, the rule line is skipped, a row without a folder
/// name is skipped, and the table ends at the first line that does not start with `|`. At most
/// [`LIST_ROWS_MAX`] rows, in README order. No such table → empty.
pub fn parse_list(text: &str) -> Vec<IssueRow> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    let Some(head) = lines.by_ref().find(|l| is_list_head(l)) else { return Vec::new() };
    let head = split_cells(head);
    let col = |name: &str| head.iter().position(|c| c.trim_matches(|ch: char| ch == '*' || ch.is_whitespace()) == name);
    let wide = head.len() >= 2;
    let title_col = col("이슈").or(wide.then_some(1));
    let status_col = col("상태").or(wide.then(|| head.len() - 1));
    let mut rows = Vec::new();
    for line in lines {
        if !line.trim_start().starts_with('|') {
            break;
        }
        let cells = split_cells(line);
        if is_rule_row(&cells) {
            continue;
        }
        let id = cells.first().map(|c| listed_id(c)).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let get = |i: Option<usize>| i.and_then(|i| cells.get(i)).cloned().unwrap_or_default();
        let status = get(status_col);
        rows.push(IssueRow { id, title: get(title_col), state: IssueState::of(&status), status });
        if rows.len() >= LIST_ROWS_MAX {
            break;
        }
    }
    rows
}

/// What the list cache keeps for one README: the metadata it was read with and the result.
struct Cached {
    mtime: SystemTime,
    len: u64,
    rows: Result<Vec<IssueRow>, String>,
}

/// README lists keyed by the README path, re-read only when its modification time or size
/// changed (§I7). Every call still checks the `issues` folder and the README itself (link,
/// size), so the cache never hides a change of those.
pub struct ListCache {
    map: Mutex<BTreeMap<PathBuf, Cached>>,
}

impl ListCache {
    pub const fn new() -> ListCache {
        ListCache { map: Mutex::new(BTreeMap::new()) }
    }

    /// The issue list of `<tab_workspace>/issues/README.md`. Error (Korean) when `issues` is
    /// missing or leaves the workspace, or the README is missing, a link, not a file, larger than
    /// [`LIST_README_MAX`] or not UTF-8 — the sidebar then shows nothing for the tab.
    pub fn read(&self, tab_workspace: &Path) -> Result<Vec<IssueRow>, String> {
        checked_issues_root(tab_workspace)?;
        let path = tab_workspace.join("issues").join(README);
        let meta = std::fs::symlink_metadata(&path).map_err(|_| format!("issues/{README}가 없습니다"))?;
        if meta.file_type().is_symlink() {
            return Err(format!("issues/{README}가 링크입니다 — 읽지 않습니다"));
        }
        if !meta.is_file() {
            return Err(format!("issues/{README}가 파일이 아닙니다"));
        }
        if meta.len() > LIST_README_MAX {
            return Err(format!("issues/{README}가 1 MiB보다 커서 읽지 않습니다"));
        }
        let mtime = meta.modified().ok();
        if let Some(mtime) = mtime {
            let map = self.map.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = map.get(&path).filter(|c| c.mtime == mtime && c.len == meta.len()) {
                return c.rows.clone();
            }
        }
        // read with no lock held; keyed by the metadata taken before reading, so a change made
        // meanwhile has a newer time and is read again next time
        let rows = match std::fs::read(&path) {
            Err(e) => return Err(format!("issues/{README}를 읽을 수 없습니다 — {e}")),
            Ok(b) if b.len() as u64 > LIST_README_MAX => Err(format!("issues/{README}가 1 MiB보다 커서 읽지 않습니다")),
            Ok(b) => std::str::from_utf8(&b).map(parse_list).map_err(|_| format!("issues/{README}가 UTF-8이 아닙니다")),
        };
        if let Some(mtime) = mtime {
            let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(path, Cached { mtime, len: meta.len(), rows: rows.clone() });
        }
        rows
    }
}

/// The app's one list cache (tabs that share a workspace share an entry).
static LIST_CACHE: ListCache = ListCache::new();

/// The issue list of a tab workspace's `issues/README.md` ([`ListCache::read`], cached).
pub fn read_list(tab_workspace: &Path) -> Result<Vec<IssueRow>, String> {
    LIST_CACHE.read(tab_workspace)
}

/// The folder of a listed issue (§I8): `name` comes from a README, so it is not required to be a
/// valid id (hand-made folders such as `ABC-123` open too) but holds no path separator, no
/// Windows-forbidden, control or format character and is not only dots and spaces; the folder
/// must not be a link, and must resolve to a direct child of the workspace's `issues` (itself
/// inside the workspace). Returns the plain path `<tab_workspace>/issues/<name>`.
pub fn resolve_listed(tab_workspace: &Path, name: &str) -> Result<PathBuf, String> {
    let bad = name.is_empty()
        || name.chars().count() > LISTED_NAME_MAX
        || name.chars().all(|c| c == '.' || c == ' ')
        || name.chars().any(is_banned);
    if bad {
        return Err(format!("잘못된 이슈 폴더 이름입니다: {}", name.escape_debug()));
    }
    let (_, issues_real) = checked_issues_root(tab_workspace)?;
    let dir = tab_workspace.join("issues").join(name);
    let meta = std::fs::symlink_metadata(&dir).map_err(|_| format!("이슈 폴더를 찾을 수 없습니다: {name}"))?;
    if meta.file_type().is_symlink() {
        return Err(format!("이슈 폴더가 링크입니다 — 사용하지 않습니다: {name}"));
    }
    let dir_real = std::fs::canonicalize(&dir).map_err(|_| format!("이슈 폴더를 찾을 수 없습니다: {name}"))?;
    if dir_real.parent() != Some(issues_real.as_path()) {
        return Err(format!("이슈 폴더가 issues 폴더 밖을 가리킵니다 — 사용하지 않습니다: {name}"));
    }
    if !dir_real.is_dir() {
        return Err(format!("이슈 폴더가 아닙니다: {name}"));
    }
    Ok(dir)
}

/// One file `issue_view_files` offers: `sub` = the issue sub-folder it is in, `name` = its path
/// under that sub-folder (`/` separators).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ViewFile {
    pub path: PathBuf,
    pub sub: String,
    pub name: String,
}

/// `issue_view_files` result: the issue list itself (`issues/README.md`, the first line of the
/// picker) and the files that can be shown in a preview pane.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ViewFiles {
    pub readme: PathBuf,
    pub files: Vec<ViewFile>,
}

/// What can be previewed of listed issue `name` (§I5): md · txt · image files of
/// `03.산출물` (names in reverse = latest date first), then `02.회의`, then `01.입수자료` (both in
/// name order); an old-layout folder has `output` (reverse) then `input`. Links are skipped and
/// the walk has the same budget as [`crate::docs::issue_files`]; at most [`VIEW_FILES_MAX`]
/// files. The folder is opened with [`resolve_listed`].
pub fn view_files(tab_workspace: &Path, name: &str) -> Result<ViewFiles, String> {
    let dir = resolve_listed(tab_workspace, name)?;
    let real = std::fs::canonicalize(&dir).map_err(|_| format!("이슈 폴더를 찾을 수 없습니다: {name}"))?;
    // (sub-folder, latest first)
    let subs: &[(&str, bool)] = match Layout::of(&dir) {
        Layout::Current => &[(OUTPUT_DIR, true), (MEETING_DIR, false), (INPUT_DIR, false)],
        Layout::Old => &[(OLD_OUTPUT_DIR, true), (OLD_INPUT_DIR, false)],
    };
    let viewable = |p: &Path| crate::docs::view_kind(p).is_some();
    let mut files = Vec::new();
    for &(sub, latest_first) in subs {
        let left = VIEW_FILES_MAX - files.len();
        if left == 0 {
            break;
        }
        let got = if latest_first {
            let mut all = crate::docs::issue_sub_files(&dir, &real, sub, crate::docs::ISSUE_FILES_MAX, &viewable);
            all.sort_by(|a, b| b.name.cmp(&a.name));
            all.truncate(left);
            all
        } else {
            crate::docs::issue_sub_files(&dir, &real, sub, left, &viewable)
        };
        files.extend(got.into_iter().map(|f| ViewFile { path: f.path, sub: sub.to_string(), name: f.name }));
    }
    Ok(ViewFiles { readme: tab_workspace.join("issues").join(README), files })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 25).unwrap()
    }

    #[test]
    fn summary_cleans_the_title() {
        assert_eq!(summary("Billing 오류: 결제 실패!"), "Billing_오류_결제_실패!");
        assert_eq!(summary("  ../..\\evil/  "), "....evil");
        assert_eq!(summary("a<b>c:d\"e/f\\g|h?i*j"), "abcdefghij");
        assert_eq!(summary("탭\t과   줄\n바꿈\u{3000}전각"), "탭_과_줄_바꿈_전각");
        assert_eq!(summary("제어\u{0007}·서식\u{200B}\u{202E}\u{FEFF}글자"), "제어·서식글자");
        assert_eq!(summary("끝의 점과 공백 . . "), "끝의_점과_공백");
        assert_eq!(summary("???"), EMPTY_SUMMARY);
        assert_eq!(summary(" \u{200B} "), EMPTY_SUMMARY);
        assert_eq!(summary("..."), EMPTY_SUMMARY);
        let long = "가".repeat(80);
        assert_eq!(summary(&long).chars().count(), SUMMARY_MAX);
        // the cut never leaves a trailing `_` or dot
        assert!(!summary(&format!("{} x", "a".repeat(59))).ends_with('_'));
        assert!(!summary(&format!("{}.x", "a".repeat(59))).ends_with('.'));
        for t in ["a/b", "..", "C:\\x", "\u{202E}gpj.exe", "x\u{0000}y"] {
            let s = summary(t);
            assert!(!s.chars().any(is_banned) && s != ".." && s != ".", "{t:?} → {s:?}");
        }
    }

    #[test]
    fn ids_new_and_old_shapes() {
        for ok in ["261025_결제_실패", "261025_결제_실패_2", "261025_a.b", "261025_SVOC 845", "20261025-결제-실패-x-3", "20261025-x"] {
            assert!(is_valid_id(ok), "{ok:?}");
        }
        for bad in [
            "", ".", "..", "x", "a/b", "261025_", "261025_a/b", "261025_a\\b", "261025_..\\x", "261025_a.", "261025_a ",
            "261025_ a", "261025_a:b", "261025_a\u{0007}", "261025_a\u{202E}", "2610_x", "26102a_x", "20261025-", "20261025-a_b",
            "20261025-a.b", "20261025-../x", "2026102-x", "a가나", "가나다라", "26102가_x", "2026102가-x",
        ] {
            assert!(!is_valid_id(bad), "{bad:?}");
        }
        assert!(!is_valid_id(&format!("261025_{}", "가".repeat(100))), "too long");
        assert!(is_valid_id(&format!("261025_{}_1000", "가".repeat(SUMMARY_MAX))), "the longest name create can make");
    }

    #[test]
    fn create_names_dedupes_and_makes_the_sub_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("billing");
        std::fs::create_dir(&ws).unwrap();
        let (id, dir) = create(&ws, "결제 실패 / ../x", day()).unwrap();
        assert_eq!(id, "261025_결제_실패_..x");
        assert!(is_valid_id(&id));
        assert_eq!(dir, ws.join("issues").join(&id));
        assert!(dir.join(INPUT_DIR).is_dir() && dir.join(OUTPUT_DIR).is_dir());
        assert!(!dir.join("02.회의").exists() && !dir.join("input").exists() && !dir.join("output").exists());
        assert_eq!(Layout::of(&dir), Layout::Current);
        let (id2, dir2) = create(&ws, "결제 실패 ..x", day()).unwrap();
        assert_eq!(id2, "261025_결제_실패_..x_2");
        assert!(dir2.join(OUTPUT_DIR).is_dir());
        let (id3, _) = create(&ws, "결제  실패\t..x", day()).unwrap();
        assert_eq!(id3, "261025_결제_실패_..x_3");
        assert!(is_valid_id(&id3) && !is_valid_id("a/b") && !is_valid_id("..") && !is_valid_id(""));
        // never escapes: everything created lives under <ws>/issues
        for e in std::fs::read_dir(tmp.path()).unwrap() {
            assert_eq!(e.unwrap().file_name(), "billing");
        }
        let (id4, _) = create(&ws, "..", day()).unwrap();
        assert_eq!(id4, "261025_issue");
        // a missing workspace is an error (Korean), nothing is created
        let err = create(&tmp.path().join("nope"), "x", day()).unwrap_err();
        assert!(err.contains("작업 폴더"), "{err}");
        assert!(!tmp.path().join("nope").exists());

        // resolve: valid ids inside the workspace only
        assert_eq!(resolve(&ws, &id).unwrap(), dir);
        assert!(resolve(&ws, "..").is_err());
        assert!(resolve(&ws, "261025_..\\..\\x").unwrap_err().contains("잘못된"));
        assert!(resolve(&ws, "261025_none").is_err());
        assert!(resolve(&tmp.path().join("nope"), &id).is_err());
    }

    #[test]
    fn old_layout_folders_are_still_read() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("e2e");
        let old = ws.join("issues").join("20261025-결제-실패");
        std::fs::create_dir_all(old.join("input")).unwrap();
        std::fs::create_dir_all(old.join("output")).unwrap();
        assert_eq!(resolve(&ws, "20261025-결제-실패").unwrap(), old);
        assert_eq!(Layout::of(&old), Layout::Old);
        assert_eq!((Layout::Old.input(), Layout::Old.output()), ("input", "output"));
        // one old folder is enough; a new folder next to it means the new layout
        std::fs::remove_dir(old.join("output")).unwrap();
        assert_eq!(Layout::of(&old), Layout::Old);
        std::fs::create_dir(old.join(OUTPUT_DIR)).unwrap();
        assert_eq!(Layout::of(&old), Layout::Current);
        // an empty folder (nothing yet) takes the new names
        let empty = ws.join("issues").join("261025_x");
        std::fs::create_dir(&empty).unwrap();
        assert_eq!((Layout::of(&empty).input(), Layout::of(&empty).output()), (INPUT_DIR, OUTPUT_DIR));
    }

    #[test]
    fn readme_is_made_with_the_table_and_rule() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("billing");
        std::fs::create_dir(&ws).unwrap();
        let (id, _) = create(&ws, "결제 실패", day()).unwrap();
        let p = add_to_readme(&ws, &id, "결제 | 실패\n둘째 줄").unwrap();
        assert_eq!(p, ws.join("issues").join(README));
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(
            text,
            format!("{README_RULE}\n\n| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `261025_결제_실패/` | 결제 \\| 실패 둘째 줄 | ⏳ 진행 |\n")
        );
        assert!(!text.contains(":\\") && !text.contains(":/"), "no path in the rule line");
        let (id2, _) = create(&ws, "결제 실패", day()).unwrap();
        add_to_readme(&ws, &id2, "결제 실패").unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.ends_with("| ⏳ 진행 |\n| `261025_결제_실패_2/` | 결제 실패 | ⏳ 진행 |\n"), "{text}");
        // refused ids and a workspace without issues/ change nothing
        assert!(add_to_readme(&ws, "../x", "x").is_err());
        let bare = tmp.path().join("bare");
        std::fs::create_dir(&bare).unwrap();
        assert!(add_to_readme(&bare, &id, "x").is_err());
        assert!(!bare.join("issues").exists());
    }

    /// Existing README: BOM and CRLF / LF kept, row after the first `| 디렉토리 |` table's last
    /// row (text after the table untouched), or a new table at the end.
    #[test]
    fn readme_row_keeps_bom_and_line_breaks() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ha");
        std::fs::create_dir_all(ws.join("issues")).unwrap();
        let p = ws.join("issues").join(README);
        let id = "261025_새_이슈";
        let row = "| `261025_새_이슈/` | 새 이슈 | ⏳ 진행 |";
        // (before, after); `\u{feff}` = the UTF-8 BOM bytes
        let cases: [(&str, String); 6] = [
            // CRLF + BOM, table then more text (and a second table with the same head)
            (
                "\u{feff}# HA\r\n\r\n|  디렉토리 | 이슈 | 상태 |\r\n|----|----|----|\r\n| `a/` | A | ✅ |\r\n\r\n끝\r\n| 디렉토리 | x | y |\r\n|---|---|---|\r\n",
                format!("\u{feff}# HA\r\n\r\n|  디렉토리 | 이슈 | 상태 |\r\n|----|----|----|\r\n| `a/` | A | ✅ |\r\n{row}\r\n\r\n끝\r\n| 디렉토리 | x | y |\r\n|---|---|---|\r\n"),
            ),
            // LF, no BOM, the table ends the file without a line break
            (
                "# x\n\n| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | A | ⏳ |",
                format!("# x\n\n| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | A | ⏳ |\n{row}"),
            ),
            // only the head and rule so far
            ("| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n", format!("| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n{row}\n")),
            // no issue table: a new one at the end (CRLF, BOM kept)
            (
                "\u{feff}# x\r\n\r\n| a | b |\r\n|---|---|\r\n",
                format!("\u{feff}# x\r\n\r\n| a | b |\r\n|---|---|\r\n\r\n| 디렉토리 | 이슈 | 상태 |\r\n|---|---|---|\r\n{row}\r\n"),
            ),
            // no table, no final line break
            ("# x", format!("# x\n\n| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n{row}\n")),
            // empty file
            ("", format!("| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n{row}\n")),
        ];
        for (before, after) in cases {
            std::fs::write(&p, before).unwrap();
            add_to_readme(&ws, id, "새 이슈").unwrap();
            let got = std::fs::read(&p).unwrap();
            assert_eq!(got.starts_with(b"\xEF\xBB\xBF"), before.starts_with('\u{feff}'), "BOM kept as it was");
            assert_eq!(String::from_utf8(got).unwrap(), after);
        }
        // not UTF-8: left alone
        std::fs::write(&p, b"\xFF\xFE# x\n").unwrap();
        assert!(add_to_readme(&ws, id, "x").unwrap_err().contains("UTF-8"));
        assert_eq!(std::fs::read(&p).unwrap(), b"\xFF\xFE# x\n");
    }

    /// Junction (no privilege needed) or else a directory symlink; `false` if neither works.
    pub(crate) fn link_dir(link: &Path, target: &Path) -> bool {
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map_or(false, |o| o.status.success());
        #[cfg(windows)]
        let ok = ok || std::os::windows::fs::symlink_dir(target, link).is_ok();
        ok && link.exists()
    }

    #[test]
    fn junctions_out_of_the_workspace_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("billing");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(outside.join("x")).unwrap();
        std::fs::create_dir(&ws).unwrap();
        // issues/<id> is a junction to a folder outside the workspace
        std::fs::create_dir(ws.join("issues")).unwrap();
        if !link_dir(&ws.join("issues").join("261025_x"), &outside.join("x")) {
            eprintln!("junction/symlink creation refused by the OS — skipping");
            return;
        }
        let err = resolve(&ws, "261025_x").unwrap_err();
        assert!(err.contains("밖"), "{err}");
        // issues itself is a junction to outside
        let ws2 = tmp.path().join("api");
        std::fs::create_dir(&ws2).unwrap();
        assert!(link_dir(&ws2.join("issues"), &outside));
        assert!(resolve(&ws2, "261025_x").unwrap_err().contains("밖"));
        let err = create(&ws2, "y", day()).unwrap_err();
        assert!(err.contains("밖"), "{err}");
        assert!(!outside.join("261025_y").exists(), "nothing created outside");
        assert!(add_to_readme(&ws2, "261025_y", "y").unwrap_err().contains("밖"));
        assert!(!outside.join(README).exists(), "no README written outside");
    }

    // ───────── the issue list (plan 261206 사이드바 이슈 §3 Rust) ─────────

    fn row(id: &str, title: &str, status: &str, state: IssueState) -> IssueRow {
        IssueRow { id: id.into(), title: title.into(), status: status.into(), state }
    }

    fn ids(rows: &[IssueRow]) -> Vec<&str> {
        rows.iter().map(|r| r.id.as_str()).collect()
    }

    /// Three columns, BOM + CRLF, backticks and a trailing slash, `\|` inside a cell, a status
    /// without an emoji, a row without its closing `|`, a second table (not read).
    #[test]
    fn parse_list_three_columns_bom_crlf_and_first_table_only() {
        let text = "\u{feff}# 이슈 목록\r\n규칙 = …\r\n\r\n| a | b |\r\n|---|---|\r\n| x | y |\r\n\r\n\
            | 디렉토리 | 이슈 | 상태 |\r\n|----------|:-----|-----:|\r\n\
            | `260608_카메라_해상도/` | 해상도 리스트 — A \\| B 대조 | ⏳ 업체 재질의 대기 |\r\n\
            | `260626_듀얼카메라/` | 보광 부족 | ⏸ 보류 (시험 대기) |\r\n\
            | `250910_환기_연동/` | 연동 실패 | ✅ **종료** |\r\n\
            | `ABC-845/` | 손으로 만든 폴더 | 진행 중 |\r\n\
            | `261001_닫는_칸_없음/` | 끝 칸 | ⏳ 진행\r\n\
            |  | 폴더 칸 없음 | ⏳ |\r\n\
            \r\n끝\r\n| 디렉토리 | 이슈 | 상태 |\r\n|---|---|---|\r\n| `999999_둘째_표/` | x | ⏳ |\r\n";
        assert_eq!(
            parse_list(text),
            vec![
                row("260608_카메라_해상도", "해상도 리스트 — A | B 대조", "⏳ 업체 재질의 대기", IssueState::Open),
                row("260626_듀얼카메라", "보광 부족", "⏸ 보류 (시험 대기)", IssueState::Hold),
                row("250910_환기_연동", "연동 실패", "✅ **종료**", IssueState::Done),
                row("ABC-845", "손으로 만든 폴더", "진행 중", IssueState::Other),
                row("261001_닫는_칸_없음", "끝 칸", "⏳ 진행", IssueState::Open),
            ]
        );
        assert_eq!(IssueCount::of(&parse_list(text)), IssueCount { open: 2, hold: 1 });
    }

    /// Four columns (a Jira column before 「이슈」) and markdown-link folder cells: the columns are
    /// found by their head names.
    #[test]
    fn parse_list_four_columns_and_link_cells() {
        let four = "| 디렉토리 | Jira | 이슈 | 상태 |\n|---|---|---|---|\n\
            | `260625_얼굴_오인식/` | ABC-902 | 오인식 | ⏳ 확인 대기 |\n\
            | `261013_임계값_0/` | — | 임계값 0 보고 | ⏸️ 답변 대기 |\n";
        assert_eq!(
            parse_list(four),
            vec![
                row("260625_얼굴_오인식", "오인식", "⏳ 확인 대기", IssueState::Open),
                row("261013_임계값_0", "임계값 0 보고", "⏸️ 답변 대기", IssueState::Hold),
            ]
        );
        // columns in another order are still found by name
        let swapped = "| 디렉토리 | 상태 | 비고 | 이슈 |\n|---|---|---|---|\n| `a/` | ✅ 끝 | - | 제목 |\n";
        assert_eq!(parse_list(swapped), vec![row("a", "제목", "✅ 끝", IssueState::Done)]);
        let links = "| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n\
            | [`260826_배터리_급방전`](260826_배터리_급방전/) | 급방전 | ⏳ 원인 규명 |\n\
            | [ABC-1397](ABC-1397/) | 손 폴더 | ⏸ 보류 |\n\
            | `old-style\\` | 역슬래시 | ⏳ |\n";
        assert_eq!(ids(&parse_list(links)), ["260826_배터리_급방전", "ABC-1397", "old-style"]);
    }

    /// No 「상태」 column → the last column; no 「이슈」 column → the 2nd; no issue table → empty;
    /// at most LIST_ROWS_MAX rows.
    #[test]
    fn parse_list_fallback_columns_no_table_and_row_cap() {
        let no_status = "| 디렉토리 | 이슈 | 비고 |\n|---|---|---|\n| `a/` | 제목 | ⏳ 진행 |\n";
        assert_eq!(parse_list(no_status), vec![row("a", "제목", "⏳ 진행", IssueState::Open)]);
        let no_names = "| 디렉토리 | 내용 | 메모 | 진행 |\n|---|---|---|---|\n| `a/` | 내용 | 메모 | ⏸ |\n";
        assert_eq!(parse_list(no_names), vec![row("a", "내용", "⏸", IssueState::Hold)]);
        // a one-column table has no title or status
        assert_eq!(parse_list("| 디렉토리 |\n|---|\n| `a/` |\n"), vec![row("a", "", "", IssueState::Other)]);
        for none in ["", "# 이슈\n\n없음\n", "| 폴더 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | x | ⏳ |\n", "| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n"] {
            assert!(parse_list(none).is_empty(), "{none:?}");
        }
        let mut many = String::from("| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n");
        for i in 0..LIST_ROWS_MAX + 20 {
            many.push_str(&format!("| `{i}/` | t | ⏳ |\n"));
        }
        let rows = parse_list(&many);
        assert_eq!(rows.len(), LIST_ROWS_MAX);
        assert_eq!(rows.last().unwrap().id, (LIST_ROWS_MAX - 1).to_string());
    }

    /// The JSON the front reads (spec: `{id, title, status, state}`, state lowercase;
    /// `{open, hold}`; `{readme, files: [{path, sub, name}]}`).
    #[test]
    fn list_json_shapes() {
        let r = row("a", "제목", "⏳ 진행", IssueState::Open);
        assert_eq!(serde_json::to_value(&r).unwrap(), serde_json::json!({"id": "a", "title": "제목", "status": "⏳ 진행", "state": "open"}));
        for (s, want) in [(IssueState::Hold, "hold"), (IssueState::Done, "done"), (IssueState::Other, "other")] {
            assert_eq!(serde_json::to_value(s).unwrap(), want);
        }
        assert_eq!(serde_json::to_value(IssueCount { open: 28, hold: 2 }).unwrap(), serde_json::json!({"open": 28, "hold": 2}));
        let v = ViewFiles { readme: PathBuf::from("r"), files: vec![ViewFile { path: PathBuf::from("p"), sub: OUTPUT_DIR.into(), name: "n.md".into() }] };
        assert_eq!(serde_json::to_value(&v).unwrap(), serde_json::json!({"readme": "r", "files": [{"path": "p", "sub": "03.산출물", "name": "n.md"}]}));
    }

    /// Set a file's modification time (the cache key) explicitly.
    fn set_mtime(p: &Path, t: SystemTime) {
        std::fs::OpenOptions::new().write(true).open(p).unwrap().set_modified(t).unwrap();
    }

    /// §I7: the README is re-read only when its modification time or size changed.
    #[test]
    fn list_cache_rereads_when_the_modification_time_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("billing");
        std::fs::create_dir_all(ws.join("issues")).unwrap();
        let p = ws.join("issues").join(README);
        let cache = ListCache::new();
        let t0 = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        std::fs::write(&p, "| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | A | ⏳ 진행 |\n").unwrap();
        set_mtime(&p, t0);
        assert_eq!(IssueCount::of(&cache.read(&ws).unwrap()), IssueCount { open: 1, hold: 0 });
        // same size, same time: the cached list (the file is not read again)
        std::fs::write(&p, "| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | A | ✅ 종료 |\n").unwrap();
        set_mtime(&p, t0);
        assert_eq!(cache.read(&ws).unwrap()[0].state, IssueState::Open, "served from the cache");
        // a newer time: read again
        set_mtime(&p, t0 + std::time::Duration::from_secs(5));
        assert_eq!(cache.read(&ws).unwrap()[0].state, IssueState::Done);
        // another size with the same time: read again
        std::fs::write(&p, "| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | A | ⏸ 보류 |\n| `b/` | B | ⏳ |\n").unwrap();
        set_mtime(&p, t0 + std::time::Duration::from_secs(5));
        assert_eq!(IssueCount::of(&cache.read(&ws).unwrap()), IssueCount { open: 1, hold: 1 });
        // removed: an error, not the cached list
        std::fs::remove_file(&p).unwrap();
        assert!(cache.read(&ws).unwrap_err().contains("없습니다"));
        // the app-wide read_list reads the same way
        std::fs::write(&p, "| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `c/` | C | ⏳ |\n").unwrap();
        assert_eq!(ids(&read_list(&ws).unwrap()), ["c"]);
    }

    /// §I8: a README that is too big or not UTF-8, a missing README or issues folder, and an
    /// issues folder pointing out of the workspace show nothing (error).
    #[test]
    fn list_refuses_big_non_utf8_missing_and_outside_readmes() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("billing");
        std::fs::create_dir(&ws).unwrap();
        let cache = ListCache::new();
        assert!(cache.read(&ws).unwrap_err().contains("issues"), "no issues folder");
        std::fs::create_dir(ws.join("issues")).unwrap();
        assert!(cache.read(&ws).unwrap_err().contains("없습니다"), "no README");
        let p = ws.join("issues").join(README);
        std::fs::write(&p, b"\xFF\xFE| \xEB\x94 |\n").unwrap();
        assert!(cache.read(&ws).unwrap_err().contains("UTF-8"));
        let mut big = String::from("| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | A | ⏳ |\n");
        big.push_str(&"x".repeat(LIST_README_MAX as usize));
        std::fs::write(&p, &big).unwrap();
        assert!(cache.read(&ws).unwrap_err().contains("1 MiB"));
        std::fs::remove_file(&p).unwrap();
        std::fs::create_dir(&p).unwrap();
        assert!(cache.read(&ws).unwrap_err().contains("파일이 아닙니다"));
        // issues is a junction to a folder outside holding a README
        let outside = tmp.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join(README), "| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | A | ⏳ |\n").unwrap();
        let ws2 = tmp.path().join("api");
        std::fs::create_dir(&ws2).unwrap();
        if !link_dir(&ws2.join("issues"), &outside) {
            eprintln!("junction/symlink creation refused by the OS — skipping");
            return;
        }
        assert!(cache.read(&ws2).unwrap_err().contains("밖"));
    }

    /// §I8: hand-made names open; separators, `..`, forbidden / control characters and links
    /// (junctions) are refused.
    #[test]
    fn resolve_listed_takes_hand_made_names_and_refuses_paths_and_links() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ha");
        let issues = ws.join("issues");
        for d in ["ABC-845", "260608_카메라", "261025_결제_..x", "a"] {
            std::fs::create_dir_all(issues.join(d)).unwrap();
        }
        assert!(!is_valid_id("ABC-845"), "not a valid id, yet listed folders open");
        for ok in ["ABC-845", "260608_카메라", "261025_결제_..x"] {
            assert_eq!(resolve_listed(&ws, ok).unwrap(), issues.join(ok), "{ok}");
        }
        for bad in ["", ".", "..", "...", ". .", "a/b", "a\\b", "..\\a", "../a", "C:a", "a\u{0007}", "a\u{202E}", "a\nb", "a*", "a?"] {
            let err = resolve_listed(&ws, bad).unwrap_err();
            assert!(err.contains("잘못된"), "{bad:?}: {err}");
        }
        assert!(resolve_listed(&ws, &"가".repeat(LISTED_NAME_MAX + 1)).unwrap_err().contains("잘못된"));
        assert!(resolve_listed(&ws, "없는_폴더").unwrap_err().contains("찾을 수 없습니다"));
        // a file named like an issue is not a folder
        std::fs::write(issues.join("file.md"), "x").unwrap();
        assert!(resolve_listed(&ws, "file.md").unwrap_err().contains("폴더가 아닙니다"));
        assert!(resolve_listed(&tmp.path().join("nope"), "a").is_err());
        // links: to a folder outside, and to another issue folder inside issues
        let outside = tmp.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        if !link_dir(&issues.join("ABC-1"), &outside) {
            eprintln!("junction/symlink creation refused by the OS — skipping");
            return;
        }
        assert!(resolve_listed(&ws, "ABC-1").unwrap_err().contains("링크"));
        assert!(link_dir(&issues.join("ABC-2"), &issues.join("a")));
        assert!(resolve_listed(&ws, "ABC-2").unwrap_err().contains("링크"));
        // issues itself pointing outside
        let ws2 = tmp.path().join("api");
        std::fs::create_dir(&ws2).unwrap();
        std::fs::create_dir(outside.join("ABC-845")).unwrap();
        assert!(link_dir(&ws2.join("issues"), &outside));
        assert!(resolve_listed(&ws2, "ABC-845").unwrap_err().contains("밖"));
    }

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
    }

    fn view_names(v: &ViewFiles) -> Vec<String> {
        v.files.iter().map(|f| format!("{}/{}", f.sub, f.name)).collect()
    }

    /// §I5 order: 03.산출물 names in reverse, then 02.회의, then 01.입수자료 (name order); md · txt ·
    /// images only; links skipped; old layout output (reverse) then input; at most 50.
    #[test]
    fn view_files_order_kinds_and_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("billing");
        let dir = ws.join("issues").join("ABC-845");
        for f in [
            "03.산출물/260801_분석.md", "03.산출물/261022_기록.md", "03.산출물/261101_확인표.txt", "03.산출물/그림.png", "03.산출물/빌드.bin",
            "03.산출물/sub/261201_하위.md", "02.회의/260901_회의록.md", "02.회의/판서.jpg", "01.입수자료/a_원본.md", "01.입수자료/b_로그.zip",
            "01.입수자료/c_사진.JPG", "01.입수자료/d/깊은.txt", "기타/밖.md",
        ] {
            touch(&dir.join(f));
        }
        let v = view_files(&ws, "ABC-845").unwrap();
        assert_eq!(v.readme, ws.join("issues").join(README));
        assert_eq!(
            view_names(&v),
            [
                "03.산출물/그림.png", "03.산출물/sub/261201_하위.md", "03.산출물/261101_확인표.txt", "03.산출물/261022_기록.md",
                "03.산출물/260801_분석.md", "02.회의/260901_회의록.md", "02.회의/판서.jpg", "01.입수자료/a_원본.md",
                "01.입수자료/c_사진.JPG", "01.입수자료/d/깊은.txt",
            ]
        );
        assert_eq!(v.files[0].path, dir.join("03.산출물").join("그림.png"));
        assert!(v.files.iter().all(|f| f.path.starts_with(&dir)));
        // a linked sub-folder (to outside) lists nothing, and a link inside a sub-folder is skipped
        let outside = tmp.path().join("outside");
        touch(&outside.join("비밀.md"));
        std::fs::remove_dir_all(dir.join("02.회의")).unwrap();
        if link_dir(&dir.join("02.회의"), &outside) && link_dir(&dir.join("01.입수자료").join("링크"), &outside) {
            let v = view_files(&ws, "ABC-845").unwrap();
            assert!(view_names(&v).iter().all(|n| !n.contains("비밀") && !n.starts_with("02.회의")), "{:?}", view_names(&v));
        } else {
            eprintln!("junction/symlink creation refused by the OS — link part skipped");
        }
        // old layout: output (reverse) then input
        let old = ws.join("issues").join("20261025-old");
        for f in ["output/1.md", "output/2.md", "input/a.md", "input/b.txt"] {
            touch(&old.join(f));
        }
        assert_eq!(view_names(&view_files(&ws, "20261025-old").unwrap()), ["output/2.md", "output/1.md", "input/a.md", "input/b.txt"]);
        // nothing viewable: no files, the README is still offered
        let bare = ws.join("issues").join("261025_빈");
        touch(&bare.join("01.입수자료").join("x.zip"));
        let v = view_files(&ws, "261025_빈").unwrap();
        assert!(v.files.is_empty() && v.readme.ends_with(README));
        // cap: the newest outputs fill it first
        let many = ws.join("issues").join("261025_많음");
        for i in 0..40 {
            touch(&many.join(OUTPUT_DIR).join(format!("{i:02}.md")));
            touch(&many.join(INPUT_DIR).join(format!("{i:02}.md")));
        }
        let v = view_files(&ws, "261025_많음").unwrap();
        assert_eq!(v.files.len(), VIEW_FILES_MAX);
        assert_eq!((v.files[0].name.as_str(), v.files[39].name.as_str()), ("39.md", "00.md"));
        assert_eq!((v.files[40].sub.as_str(), v.files[40].name.as_str(), v.files[49].name.as_str()), (INPUT_DIR, "00.md", "09.md"));
        // refused names never reach the file system
        assert!(view_files(&ws, "..").unwrap_err().contains("잘못된"));
    }

    /// Real issue lists, read only (plan §3): `AGENTBOARD_ISSUES_REAL_ROOT=<folder holding the
    /// workspaces> cargo test real_issue_lists -- --ignored --nocapture`. Prints, for every
    /// sub-folder with an `issues/README.md`, the counts per state and how many listed folders
    /// open; the expected counts live in the plan, not here.
    #[test]
    #[ignore]
    fn real_issue_lists() {
        let Ok(root) = std::env::var("AGENTBOARD_ISSUES_REAL_ROOT") else {
            eprintln!("AGENTBOARD_ISSUES_REAL_ROOT is not set — skipping");
            return;
        };
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for ws in dirs {
            if !ws.join("issues").join(README).is_file() {
                continue;
            }
            let name = ws.file_name().unwrap().to_string_lossy().into_owned();
            match read_list(&ws) {
                Ok(rows) => {
                    let n = |s: IssueState| rows.iter().filter(|r| r.state == s).count();
                    let opened = rows.iter().filter(|r| resolve_listed(&ws, &r.id).is_ok()).count();
                    let viewable: usize = rows.iter().filter_map(|r| view_files(&ws, &r.id).ok()).map(|v| v.files.len()).sum();
                    println!(
                        "{name}: rows {} · ⏳ {} · ⏸ {} · ✅ {} · other {} · folders opened {opened}/{} · viewable files {viewable}",
                        rows.len(),
                        n(IssueState::Open),
                        n(IssueState::Hold),
                        n(IssueState::Done),
                        n(IssueState::Other),
                        rows.len()
                    );
                    for r in rows.iter().filter(|r| resolve_listed(&ws, &r.id).is_err()) {
                        println!("  not opened: {} — {}", r.id, resolve_listed(&ws, &r.id).unwrap_err());
                    }
                }
                Err(e) => println!("{name}: {e}"),
            }
        }
    }
}
