//! Inbox store (spec §5): Manager review results ("확인할 것 / 리스크") as items with a
//! timeline, one JSON file per item in `<workspaceRoot>/.agentboard/inbox/<id>.json`
//! (atomic tmp + rename; the rename is retried for up to ≈1 s while another process holds the
//! file, e.g. an indexer or sync client — this wait happens under the item lock).
//!
//! # Item lifecycle
//! `new` → `in_progress` → `close_proposed` → `done`. Only the user (Tauri command / dispatcher
//! tool `inbox_confirm_done`, [`Inbox::confirm_done`]) moves an item to `done`, from any open
//! state — a Manager's close proposal is not required (직접 종료, 2026-12-02). Adding a
//! todo (`todo_add`, [`Inbox::todo_added`]) only records it; starting one (`todo_start`,
//! [`Inbox::todo_started`]) moves `new`/`close_proposed` to `in_progress` (from
//! `close_proposed` it records `reopened` first). `done` is final.
//!
//! # Who may do what
//! Agent-facing methods take the MCP [`Caller`]: `post` needs a Manager (owner = caller's tab
//! name); `note`, `propose_close`, `link_issue` and `set_ask` need the owner Manager (role
//! Manager and `item.owner_name == caller.tab_name`). Ownership is keyed on the tab **name**,
//! never the volatile tab id (R29). [`Inbox::list_for`]: Dispatcher sees every item, a Manager
//! its own, other roles none. Agent changes mark the item unread.
//!
//! # 결정 대기 (ask, 2026-12-04)
//! An item may carry an ask (`ask` / `askKind` / `askedAt`): the owner Manager waits for the
//! user's answer or approval. Set with `post` or [`Inbox::set_ask`] (not on a close-proposed
//! item), turned off by the Manager (`set_ask` with none) or by what answers it: the Manager's
//! close proposal, the user's close ([`Inbox::confirm_done_answered`]) and 「할일로」
//! ([`Inbox::request_todo`]); a delete removes the record. Every change is a `note` entry
//! (「결정 대기(질문|승인): …」 / 「결정 답함(…): …」) — no new timeline kind. These methods
//! return the question they turned off so the caller can drop its ⚠ held by the focus mode.
//!
//! # Retries
//! An MCP call that hits the 30 s deadline may still complete, and the agent may retry. So an
//! identical `post` (same owner tab, title, check, risk, source, refs, ask; not done; within 10
//! minutes) returns the existing id, an identical consecutive `note` by the same caller is
//! recorded once, re-proposing with the same opinion, re-linking the same issue and setting the
//! same ask again are no-ops.
//!
//! # Locks
//! `inner` is a leaf except for `inner -> emit_lock` (same pattern as `ws -> emit_lock`, R16):
//! a mutation writes the item file and bumps `version` under `inner`, takes `emit_lock`,
//! releases `inner` and only then notifies (Tauri emit) — `inbox-changed` events leave in
//! version order and never while `inner` is held. Never take `ws`/`loaded` while holding
//! `inner`: callers look up tab data first (released) and call the inbox afterwards. File
//! copies of [`Inbox::add_files`] run with no lock held.

use crate::control::Caller;
use crate::issues;
use crate::roles::Role;
use crate::workspace::TabId;
use chrono::{DateTime, Local, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// Tauri event emitted after every inbox mutation; payload [`InboxChanged`].
pub const INBOX_CHANGED: &str = "inbox-changed";
/// `TimelineEntry::who` of user actions (Tauri commands).
pub const WHO_USER: &str = "user";
/// `TimelineEntry::who` / `InboxItem::source` of app-generated items (nightly refresh).
pub const WHO_APP: &str = "app";
/// `InboxItem::source` of the item `todo_add` makes when the user's todo has none (spec §4).
pub const TODO_SOURCE: &str = "dispatcher — 사용자 지시(할일)";
/// Window in which an identical `post` is treated as a retry.
const POST_RETRY_SECS: i64 = 600;

/// Wire: `"new" | "in_progress" | "close_proposed" | "done"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    New,
    InProgress,
    CloseProposed,
    Done,
}

impl ItemState {
    pub fn parse(s: &str) -> Option<ItemState> {
        serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
    }
}

/// What an item waits for from the user (결정 대기, 2026-12-04). Wire: `"question" | "approval"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AskKind {
    /// An answer or a choice (「[질문 대기]」).
    Question,
    /// Approval of a result — document, PR, install, sending (「[승인 요청]」).
    Approval,
}

impl AskKind {
    pub fn parse(s: &str) -> Option<AskKind> {
        match s {
            "question" => Some(AskKind::Question),
            "approval" => Some(AskKind::Approval),
            _ => None,
        }
    }

    /// Korean word in timeline notes.
    pub fn label(self) -> &'static str {
        match self {
            AskKind::Question => "질문",
            AskKind::Approval => "승인",
        }
    }
}

/// The one-line question of an ask, cleaned like a `need_user` reason
/// ([`crate::workspace::clean_reason`]: no control or format characters, whitespace folded, at
/// most 200 characters). `None` when nothing is left — no ask (turning it off).
pub fn clean_ask(s: &str) -> Option<String> {
    crate::workspace::clean_reason(s)
}

/// Text of the note that records an ask turned on or changed (no new timeline kind: the
/// installed app must still read the file).
fn ask_note(q: &str, kind: AskKind) -> String {
    format!("결정 대기({}): {q}", kind.label())
}

/// [`Inbox::set_ask`]'s outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskChange {
    /// Turned on or changed (text or kind): show the ⚠.
    Set,
    /// The same ask again (a retried call): nothing written.
    Unchanged,
    /// Turned off; the question it had (its ⚠ may still be held back by the focus mode).
    Cleared(String),
    /// Turning off an item that had no ask: nothing written.
    NotSet,
}

/// Wire: `{"type":"posted"}` … `{"type":"close_proposed","opinion":"…"}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TimelineKind {
    Posted,
    Note,
    Instruction,
    FilesAdded,
    IssueLinked,
    /// The user asked (via the dispatcher) the owner Manager to create an issue (Task 10).
    IssueRequested,
    /// The user asked (인박스 「할일로 (i)」) the dispatcher to add a todo; text = its title.
    TodoRequested,
    /// A todo of this item: 「등록: 제목」 + the instruction lines (`todo_add`) or 「시작: 제목」
    /// (`todo_start`). (Entries before 2026-12-01: title, then the instruction lines.)
    Todo,
    CloseProposed { opinion: String },
    Reopened,
    Done,
    /// Deleted (archived): the last entry of an old archive file in `inbox/archive/` (deleted
    /// 2026-11-30 ~ 12-01). No longer written — a delete removes the record since 12-02 — but
    /// kept so those files still read.
    Deleted,
}

/// Sub-folder of the inbox dir with old archive files (`<id>.json`, items deleted 2026-11-30 ~
/// 12-01, before a delete removed the record). Never loaded and never written any more; left as
/// it is (user data). Moving such a file back into the inbox dir restores the item at the next
/// start.
pub const ARCHIVE_DIR: &str = "archive";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEntry {
    /// Local time, RFC 3339 with offset (`2026-10-25T14:03:07+09:00`).
    pub at: String,
    /// Caller's session name, [`WHO_USER`] or [`WHO_APP`].
    pub who: String,
    pub kind: TimelineKind,
    /// Note / instruction text, the opinion (close_proposed), `"input: a.md, b.pdf"`
    /// (files_added), the issue id (issue_linked); empty otherwise.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxItem {
    /// `YYYYMMDD-HHMMSS-xxxx` (local time + 4 random hex) = file stem.
    pub id: String,
    /// Owner tab's name ("담당 업무") — the item's owner identity (R29). Tab names are unique,
    /// stable across restarts and config-backed for role tabs (R27); a RenameTab of a role tab
    /// moves its items ([`Inbox::rename_owner`]). No tab of that name = owner unknown.
    pub owner_name: String,
    /// Legacy only: the owner's tab id, written by pre-R29 builds. Read once for
    /// [`Inbox::migrate_legacy_owners`] and never written again.
    #[serde(default, skip_serializing)]
    pub owner_tab: Option<TabId>,
    pub title: String,
    pub check: Vec<String>,
    pub risk: Vec<String>,
    pub source: String,
    #[serde(default)]
    pub refs: Vec<String>,
    pub state: ItemState,
    pub read: bool,
    /// Linked issue id (`YYYYMMDD-slug[-N]`).
    #[serde(default)]
    pub issue: Option<String>,
    /// Absolute issue folder (`<tab workspace>/issues/<issue>`), recorded when linked so the
    /// folder stays reachable even if the tab is closed later.
    #[serde(default)]
    pub issue_path: Option<PathBuf>,
    pub created: String,
    pub timeline: Vec<TimelineEntry>,
    /// 결정 대기 (2026-12-04): the one-line question or approval the owner Manager waits for
    /// ([`clean_ask`]). The item waits for a decision while this is set and the state is new or
    /// in progress. `ask`, `askKind` and `askedAt` are set and cleared together and left out of
    /// the file when unset, so the installed (older) app still reads the file — and drops the
    /// three if it rewrites it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_kind: Option<AskKind>,
    /// When the ask was turned on or last changed (RFC 3339 local, like `created`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_at: Option<String>,
}

impl InboxItem {
    /// Waiting for the user's decision: an ask on an item that is new or in progress.
    pub fn awaits_decision(&self) -> bool {
        self.ask.is_some() && matches!(self.state, ItemState::New | ItemState::InProgress)
    }

    /// Turn the ask off, if on, recording 「결정 답함(by): question」 by `who` (before the entry
    /// of the action that answered it, so that entry stays last). Returns the question.
    fn clear_ask(&mut self, who: &str, by: &str) -> Option<String> {
        let q = self.ask.take()?;
        self.ask_kind = None;
        self.asked_at = None;
        self.timeline.push(entry(who, TimelineKind::Note, &format!("결정 답함({by}): {q}")));
        Some(q)
    }
}

/// Arguments of `inbox_post`.
#[derive(Debug, Clone, PartialEq)]
pub struct NewItem {
    pub title: String,
    pub check: Vec<String>,
    pub risk: Vec<String>,
    pub source: String,
    pub refs: Vec<String>,
    /// Post it waiting for a decision: the question (already [`clean_ask`]ed) and its kind.
    pub ask: Option<(String, AskKind)>,
}

/// Reply of the `inbox_list` Tauri command.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxList {
    /// Current inbox version (same counter as the `inbox-changed` payload).
    pub version: u64,
    /// Newest first.
    pub items: Vec<InboxItem>,
    /// Owner names of listed items whose owner tab (with a standing agent) no longer exists —
    /// filled by the `inbox_list` command (the inbox itself never looks at the model).
    pub unknown_owners: Vec<String>,
}

/// Payload of `inbox-changed`.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct InboxChanged {
    pub version: u64,
}

/// Issue sub-folder for [`Inbox::add_files`]: received material or what we made. Wire:
/// `"input" | "output"` (the folder itself follows the issue's layout, [`Target::dir_name`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Input,
    Output,
}

impl Target {
    /// The sub-folder of issue folder `issue_dir`: `01.입수자료` / `03.산출물`, or `input` /
    /// `output` in an old-layout folder ([`issues::Layout::of`]).
    pub fn dir_name(self, issue_dir: &Path) -> &'static str {
        let layout = issues::Layout::of(issue_dir);
        match self {
            Target::Input => layout.input(),
            Target::Output => layout.output(),
        }
    }
}

/// Called with the new version after every mutation (production: emit `inbox-changed`).
pub type Notifier = Arc<dyn Fn(u64) + Send + Sync>;

struct Inner {
    items: BTreeMap<String, InboxItem>,
    version: u64,
}

/// [`Inbox::open_count_by_owner`]: unfinished items by state (a closing proposal is unfinished
/// until the user confirms it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpenCounts {
    pub new: usize,
    pub in_progress: usize,
    pub close_proposed: usize,
}

impl OpenCounts {
    pub fn total(&self) -> usize {
        self.new + self.in_progress + self.close_proposed
    }
}

pub struct Inbox {
    dir: PathBuf,
    inner: Mutex<Inner>,
    emit_lock: Mutex<()>,
    notify: Notifier,
}

fn now() -> DateTime<Local> {
    Local::now()
}

fn stamp(t: DateTime<Local>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, false)
}

fn entry(who: &str, kind: TimelineKind, text: &str) -> TimelineEntry {
    TimelineEntry { at: stamp(now()), who: who.to_string(), kind, text: text.to_string() }
}

fn not_found(id: &str) -> String {
    format!("인박스 항목을 찾을 수 없습니다: {id}")
}

fn non_empty(s: &str, what: &str) -> Result<String, String> {
    let t = s.trim();
    if t.is_empty() {
        Err(format!("{what}이(가) 비어 있습니다"))
    } else {
        Ok(t.to_string())
    }
}

fn not_done(item: &InboxItem) -> Result<(), String> {
    if item.state == ItemState::Done {
        Err(format!("완료된 항목입니다: {}", item.id))
    } else {
        Ok(())
    }
}

/// The caller must be the item's owner Manager.
pub fn check_owner(caller: &Caller, item: &InboxItem) -> Result<(), String> {
    if caller.role != Role::Manager {
        return Err(format!("'{}' 역할은 인박스 항목을 바꿀 수 없습니다", caller.role.as_str()));
    }
    if item.owner_name != caller.tab_name {
        return Err(format!("이 항목의 담당 Manager가 아닙니다: {}", item.id));
    }
    Ok(())
}

/// Attempts of [`rename_with_retry`] (with [`RENAME_BACKOFF`] between them: ≈1 s at most).
const RENAME_ATTEMPTS: u32 = 20;
const RENAME_BACKOFF: std::time::Duration = std::time::Duration::from_millis(50);

/// `rename`, retried while Windows reports the target as in use (an indexer, antivirus or
/// sync client holding the item file briefly: sharing / lock violation, access denied) —
/// review #10. Other errors fail at once.
pub(crate) fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempt = 1;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if attempt < RENAME_ATTEMPTS && busy(&e) => {
                attempt += 1;
                std::thread::sleep(RENAME_BACKOFF);
            }
            Err(e) => return Err(e),
        }
    }
}

/// ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33).
fn busy(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

fn file_name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "(이름 없음)".into())
}

/// `name.ext`, `name (2).ext`, `name (3).ext`, …
fn numbered(name: &str, n: u32) -> String {
    if n == 1 {
        return name.to_string();
    }
    let p = Path::new(name);
    match (p.file_stem(), p.extension()) {
        (Some(stem), Some(ext)) => format!("{} ({n}).{}", stem.to_string_lossy(), ext.to_string_lossy()),
        _ => format!("{name} ({n})"),
    }
}

/// Copy `src` into `dest_dir` under a name nobody uses yet (claimed with `create_new`, which
/// also refuses an existing symlink at that name). Returns the new file.
fn copy_unique(src: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let name = file_name_of(src);
    for n in 1..=10_000u32 {
        let dest = dest_dir.join(numbered(&name, n));
        let out = std::fs::OpenOptions::new().write(true).create_new(true).open(&dest);
        let mut out = match out {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("파일을 만들 수 없습니다: {} — {e}", file_name_of(&dest))),
        };
        let copied = std::fs::File::open(src).and_then(|mut i| std::io::copy(&mut i, &mut out)).and_then(|_| out.sync_all());
        return match copied {
            Ok(()) => Ok(dest),
            Err(e) => {
                drop(out);
                let _ = std::fs::remove_file(&dest);
                Err(format!("파일을 복사할 수 없습니다: {name} — {e}"))
            }
        };
    }
    Err(format!("같은 이름의 파일이 너무 많습니다: {name}"))
}

/// Like `copy_unique`, from memory: the first free `numbered` name, claimed with `create_new`
/// (never overwrites a file or follows a link at that name).
fn write_unique(name: &str, bytes: &[u8], dest_dir: &Path) -> Result<PathBuf, String> {
    use std::io::Write;
    for n in 1..=10_000u32 {
        let dest = dest_dir.join(numbered(name, n));
        let mut out = match std::fs::OpenOptions::new().write(true).create_new(true).open(&dest) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("파일을 만들 수 없습니다: {} — {e}", file_name_of(&dest))),
        };
        return match out.write_all(bytes).and_then(|_| out.sync_all()) {
            Ok(()) => Ok(dest),
            Err(e) => {
                drop(out);
                let _ = std::fs::remove_file(&dest);
                Err(format!("파일을 저장할 수 없습니다: {name} — {e}"))
            }
        };
    }
    Err(format!("같은 이름의 파일이 너무 많습니다: {name}"))
}

// ───────────────────────── messages to the dispatcher (Task 10) ─────────────────────────
//
// The applet's actions reach the owner Manager through the dispatcher (spec §5): the backend
// builds the text here and hands it to `bridge::send` (which neutralises `<`/`>`). Item fields
// are written by Managers, so line breaks inside them are flattened: only the instruction itself
// (the user's own text) may span lines, and no field can fake a "지시:" line.

/// Longest accepted user instruction (characters).
pub const INSTRUCT_MAX_CHARS: usize = 4000;

/// The user's instruction as relayed: `\r\n`/`\r` → `\n`, tab → space, every other control
/// character dropped, trimmed. Empty → Err; over [`INSTRUCT_MAX_CHARS`] → Err (never cut).
pub fn clean_instruction(text: &str) -> Result<String, String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let out: String = text
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    let out = out.trim().to_string();
    if out.is_empty() {
        return Err("지시가 비어 있습니다".into());
    }
    let n = out.chars().count();
    if n > INSTRUCT_MAX_CHARS {
        return Err(format!("지시가 너무 깁니다 ({n}자, 최대 {INSTRUCT_MAX_CHARS}자)"));
    }
    Ok(out)
}

/// One line: line breaks and other control characters become spaces, runs collapsed.
pub(crate) fn one_line(s: &str) -> String {
    s.split(|c: char| c.is_control() || c.is_whitespace()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

fn head(kind: &str, it: &InboxItem) -> String {
    format!("[AgentBoard] {kind} — 항목 {} ({}): {}", it.id, one_line(&it.owner_name), one_line(&it.title))
}

/// The instruction line of todo messages: an empty instruction reads "(없음 — 제목대로)".
pub fn todo_text_shown(text: &str) -> String {
    if text.is_empty() {
        "(없음 — 제목대로)".into()
    } else {
        text.to_string()
    }
}

/// `inbox_todo_request` → dispatcher (spec §5).
pub fn todo_request_message(it: &InboxItem, title: &str, text: &str) -> String {
    format!(
        "{}\n제목: {}\n지시: {}\ntodo_add(owner, title, text, item)로 추가하라.",
        head("할일 추가 요청", it),
        one_line(title),
        todo_text_shown(text)
    )
}

/// `inbox_request_issue` → dispatcher.
pub fn issue_request_message(it: &InboxItem, owner_session: &str) -> String {
    format!(
        "{}\n이 항목을 이슈로 등록하라 (issue_create, item: {}).\n담당 Manager(@{})에게 전달하라.",
        head("인박스 이슈 등록 요청", it),
        it.id,
        one_line(owner_session)
    )
}

/// After `inbox_add_files` copied `files` (absolute paths) → dispatcher (spec §5).
pub fn files_saved_message(it: &InboxItem, files: &[String]) -> String {
    let files: Vec<String> = files.iter().map(|f| one_line(f)).collect();
    format!("[AgentBoard] 항목 {}에 자료 저장: {} — 담당 Manager에게 알려라", it.id, files.join(", "))
}

/// After `inbox_confirm_done` → dispatcher (spec §5 "완료로 전환, 담당 Manager에게 알림").
/// `was` = the item's state before it became done: a close the Manager had not proposed yet
/// says so (직접 종료, 2026-12-02).
pub fn done_message(it: &InboxItem, owner_session: &str, was: ItemState) -> String {
    let what = if was == ItemState::CloseProposed {
        "사용자가 종료를 확인했다."
    } else {
        "사용자가 종료 처리했다(종료 제안 전)."
    };
    format!("{}\n{what} 담당 Manager(@{})에게 알려라.", head("인박스 종료 확인", it), one_line(owner_session))
}

impl Inbox {
    /// Load every `<id>.json` in `dir` (a missing dir is an empty inbox). Unreadable or
    /// inconsistent files are skipped (left on disk) and reported as Korean lines naming the
    /// file only.
    pub fn load(dir: PathBuf, notify: Notifier) -> (Inbox, Vec<String>) {
        let mut items = BTreeMap::new();
        let mut errors = Vec::new();
        match std::fs::read_dir(&dir) {
            Ok(rd) => {
                for e in rd.filter_map(|e| e.ok()) {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let Some(stem) = name.strip_suffix(".json") else { continue };
                    let parsed = std::fs::read_to_string(e.path())
                        .map_err(|e| e.to_string())
                        .and_then(|s| serde_json::from_str::<InboxItem>(&s).map_err(|e| e.to_string()));
                    match parsed {
                        Ok(item) if item.issue.as_deref().map_or(false, |i| !issues::is_valid_id(i)) => {
                            errors.push(format!("인박스 항목 파일의 이슈 id가 잘못되어 건너뜁니다: {name}"))
                        }
                        Ok(item) if item.id == stem => {
                            items.insert(item.id.clone(), item);
                        }
                        Ok(_) => errors.push(format!("인박스 항목 파일의 id가 파일 이름과 달라 건너뜁니다: {name}")),
                        Err(err) => errors.push(format!("인박스 항목 파일을 읽을 수 없어 건너뜁니다: {name} — {err}")),
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => errors.push(format!("인박스 폴더를 읽을 수 없습니다 — {e}")),
        }
        let inbox = Inbox { dir, inner: Mutex::new(Inner { items, version: 0 }), emit_lock: Mutex::new(()), notify };
        (inbox, errors)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn version(&self) -> u64 {
        self.inner.lock().unwrap().version
    }

    fn write(&self, item: &InboxItem) -> Result<(), String> {
        write_item(&self.dir, item)
    }

    /// Delete = the record goes for good (2026-12-02; 11-30~12-01 it was archived): remove the
    /// item's file (already missing counts as removed), then drop it from memory and publish. Any
    /// state. No copy is kept and [`ARCHIVE_DIR`] is never touched. Returns the item as it was
    /// (the caller decides on notices from its state). If the file cannot be removed nothing
    /// changes and the item stays.
    pub fn delete(&self, id: &str) -> Result<InboxItem, String> {
        let mut g = self.inner.lock().unwrap();
        if !g.items.contains_key(id) {
            return Err(not_found(id));
        }
        if let Err(e) = std::fs::remove_file(self.dir.join(format!("{id}.json"))) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(format!("인박스 항목을 삭제할 수 없습니다: {id} — {e}"));
            }
        }
        let before = g.items.remove(id).expect("checked above under the same lock");
        self.publish(g);
        Ok(before)
    }
}

/// `<dir>/<id>.json` via `.tmp` + rename (retried while Windows reports it busy).
fn write_item(dir: &Path, item: &InboxItem) -> Result<(), String> {
    {
        use std::io::Write;
        let fail = |e: &dyn std::fmt::Display| format!("인박스 항목을 저장할 수 없습니다: {} — {e}", item.id);
        let json = serde_json::to_vec_pretty(item).map_err(|e| fail(&e))?;
        std::fs::create_dir_all(dir).map_err(|e| fail(&e))?;
        let path = dir.join(format!("{}.json", item.id));
        let tmp = dir.join(format!("{}.json.tmp", item.id));
        let res = (|| -> std::io::Result<()> {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
            drop(f);
            rename_with_retry(&tmp, &path)
        })();
        res.map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            fail(&e)
        })
    }
}

impl Inbox {
    /// Bump the version, then notify outside `inner` (inner -> emit_lock, see module docs).
    fn publish(&self, mut g: MutexGuard<'_, Inner>) {
        g.version += 1;
        let v = g.version;
        let _emit = self.emit_lock.lock().unwrap();
        drop(g);
        (self.notify)(v);
    }

    /// Store a new item (file first, then memory) and publish.
    fn insert(&self, mut g: MutexGuard<'_, Inner>, mut item: InboxItem) -> Result<String, String> {
        let t = now();
        let base = t.format("%Y%m%d-%H%M%S").to_string();
        loop {
            let mut b = [0u8; 2];
            getrandom::fill(&mut b).map_err(|e| format!("항목 id를 만들 수 없습니다 — {e}"))?;
            let id = format!("{base}-{:02x}{:02x}", b[0], b[1]);
            if !g.items.contains_key(&id) && !self.dir.join(format!("{id}.json")).exists() {
                item.id = id;
                break;
            }
        }
        item.created = stamp(t);
        self.write(&item)?;
        let id = item.id.clone();
        g.items.insert(id.clone(), item);
        self.publish(g);
        Ok(id)
    }

    /// Change one item: `f` edits a copy and says whether anything changed; a change is written
    /// to disk, then kept in memory and published (a failed write changes nothing).
    fn update(&self, id: &str, f: impl FnOnce(&mut InboxItem) -> Result<bool, String>) -> Result<(), String> {
        let mut g = self.inner.lock().unwrap();
        let mut next = g.items.get(id).ok_or_else(|| not_found(id))?.clone();
        if !f(&mut next)? {
            return Ok(());
        }
        self.write(&next)?;
        g.items.insert(id.to_string(), next);
        self.publish(g);
        Ok(())
    }

    /// `inbox_post`: a Manager's new item, owned by its tab (name). Returns the item id (an
    /// identical retry returns the earlier id).
    pub fn post(&self, caller: &Caller, new: NewItem) -> Result<String, String> {
        self.post_new(caller, new).map(|(id, _)| id)
    }

    /// [`Inbox::post`], also saying whether the item is new (`false`: an identical retry —
    /// its ask, if any, was shown by the first call).
    pub fn post_new(&self, caller: &Caller, new: NewItem) -> Result<(String, bool), String> {
        let owner_name = caller.tab_name.as_str();
        if caller.role != Role::Manager {
            return Err(format!("'{}' 역할은 인박스 항목을 올릴 수 없습니다", caller.role.as_str()));
        }
        let title = non_empty(&new.title, "제목")?;
        let g = self.inner.lock().unwrap();
        let cutoff = now() - chrono::Duration::seconds(POST_RETRY_SECS);
        let same_ask = |i: &InboxItem| match &new.ask {
            None => i.ask.is_none(),
            Some((q, k)) => i.ask.as_ref() == Some(q) && i.ask_kind == Some(*k),
        };
        let retry = g.items.values().find(|i| {
            i.owner_name == owner_name
                && i.state != ItemState::Done
                && i.title == title
                && i.check == new.check
                && i.risk == new.risk
                && i.source == new.source
                && i.refs == new.refs
                && same_ask(i)
                && DateTime::parse_from_rfc3339(&i.created).map_or(false, |c| c >= cutoff)
        });
        if let Some(i) = retry {
            return Ok((i.id.clone(), false));
        }
        let mut timeline = vec![entry(&caller.session_name, TimelineKind::Posted, "")];
        if let Some((q, k)) = &new.ask {
            timeline.push(entry(&caller.session_name, TimelineKind::Note, &ask_note(q, *k)));
        }
        let asked_at = new.ask.as_ref().map(|_| stamp(now()));
        let (ask, ask_kind) = match new.ask {
            Some((q, k)) => (Some(q), Some(k)),
            None => (None, None),
        };
        let item = InboxItem {
            id: String::new(),
            owner_name: owner_name.to_string(),
            owner_tab: None,
            title,
            check: new.check,
            risk: new.risk,
            source: new.source,
            refs: new.refs,
            state: ItemState::New,
            read: false,
            issue: None,
            issue_path: None,
            created: String::new(),
            timeline,
            ask,
            ask_kind,
            asked_at,
        };
        self.insert(g, item).map(|id| (id, true))
    }

    /// `inbox_ask`: the owner Manager turns the item's ask on, changes it (`Some`, already
    /// [`clean_ask`]ed) or turns it off (`None`, the answer came). Done items are refused, and
    /// so is turning it on for a close-proposed item (it would not count as waiting). Each
    /// change is a note by the caller; the same ask again and turning off an item without one
    /// write nothing.
    pub fn set_ask(&self, caller: &Caller, id: &str, ask: Option<(String, AskKind)>) -> Result<AskChange, String> {
        let mut change = AskChange::Unchanged;
        self.update(id, |it| {
            check_owner(caller, it)?;
            not_done(it)?;
            let Some((q, k)) = ask else {
                change = match it.clear_ask(&caller.session_name, "Manager") {
                    Some(q) => AskChange::Cleared(q),
                    None => AskChange::NotSet,
                };
                if change == AskChange::NotSet {
                    return Ok(false);
                }
                it.read = false;
                return Ok(true);
            };
            if it.state == ItemState::CloseProposed {
                return Err(format!(
                    "종료 제안된 항목은 결정 대기로 둘 수 없습니다: {} — 사용자의 결정이 필요하면 새 항목으로 올리세요",
                    it.id
                ));
            }
            if it.ask.as_ref() == Some(&q) && it.ask_kind == Some(k) {
                return Ok(false); // retried call
            }
            it.timeline.push(entry(&caller.session_name, TimelineKind::Note, &ask_note(&q, k)));
            it.ask = Some(q);
            it.ask_kind = Some(k);
            it.asked_at = Some(stamp(now()));
            it.read = false;
            change = AskChange::Set;
            Ok(true)
        })?;
        Ok(change)
    }

    /// App-generated item (e.g. nightly refresh problems) for the tab named `owner_name`;
    /// source and author are [`WHO_APP`].
    pub fn post_system(
        &self,
        owner_name: &str,
        title: &str,
        check: Vec<String>,
        risk: Vec<String>,
    ) -> Result<String, String> {
        let title = non_empty(title, "제목")?;
        let g = self.inner.lock().unwrap();
        let item = InboxItem {
            id: String::new(),
            owner_name: owner_name.to_string(),
            owner_tab: None,
            title,
            check,
            risk,
            source: WHO_APP.to_string(),
            refs: Vec::new(),
            state: ItemState::New,
            read: false,
            issue: None,
            issue_path: None,
            created: String::new(),
            timeline: vec![entry(WHO_APP, TimelineKind::Posted, "")],
            ask: None,
            ask_kind: None,
            asked_at: None,
        };
        self.insert(g, item)
    }

    /// Like [`Inbox::post_system`] with one check line, but when an open (not done) app item
    /// with the same owner and title exists, the line is appended to its timeline as a note
    /// (item marked unread) instead of making another item — e.g. one "앱 메시지 전달 실패"
    /// item per pane however many messages expire (final review #11). Returns the item id.
    pub fn post_system_coalesced(
        &self,
        owner_name: &str,
        title: &str,
        line: String,
        risk: Vec<String>,
    ) -> Result<String, String> {
        let title = non_empty(title, "제목")?;
        let open = {
            let g = self.inner.lock().unwrap();
            g.items
                .values()
                .rev()
                .find(|i| i.owner_name == owner_name && i.title == title && i.source == WHO_APP && i.state != ItemState::Done)
                .map(|i| i.id.clone())
        };
        match open {
            Some(id) => {
                self.update(&id, |it| {
                    if it.state == ItemState::Done {
                        return Err(format!("완료된 항목입니다: {}", it.id));
                    }
                    it.timeline.push(entry(WHO_APP, TimelineKind::Note, &line));
                    it.read = false;
                    Ok(true)
                })?;
                Ok(id)
            }
            None => self.post_system(owner_name, &title, vec![line], risk),
        }
    }

    /// `inbox_note`: the owner Manager adds a note (state unchanged).
    pub fn note(&self, caller: &Caller, id: &str, text: &str) -> Result<(), String> {
        let text = non_empty(text, "메모")?;
        self.update(id, |it| {
            check_owner(caller, it)?;
            not_done(it)?;
            if let Some(last) = it.timeline.last() {
                if last.kind == TimelineKind::Note && last.who == caller.session_name && last.text == text {
                    return Ok(false); // retried call
                }
            }
            it.timeline.push(entry(&caller.session_name, TimelineKind::Note, &text));
            it.read = false;
            Ok(true)
        })
    }

    /// `inbox_propose_close`: the owner Manager proposes closing with a final opinion. An ask is
    /// turned off (「결정 답함(종료 제안)」); returns its question.
    pub fn propose_close(&self, caller: &Caller, id: &str, opinion: &str) -> Result<Option<String>, String> {
        let opinion = non_empty(opinion, "최종 의견")?;
        let mut answered = None;
        self.update(id, |it| {
            check_owner(caller, it)?;
            not_done(it)?;
            let kind = TimelineKind::CloseProposed { opinion: opinion.clone() };
            if it.state == ItemState::CloseProposed && it.timeline.last().map_or(false, |l| l.kind == kind) {
                return Ok(false); // retried call
            }
            answered = it.clear_ask(&caller.session_name, "종료 제안");
            it.state = ItemState::CloseProposed;
            it.timeline.push(entry(&caller.session_name, kind, &opinion));
            it.read = false;
            Ok(true)
        })?;
        Ok(answered)
    }

    /// `todo_add` without an item: an item for the tab named `owner_name`, made by the app on the
    /// user's word (source [`TODO_SOURCE`], no check/risk, read).
    pub fn post_todo_item(&self, owner_name: &str, title: &str) -> Result<String, String> {
        let title = non_empty(title, "제목")?;
        let g = self.inner.lock().unwrap();
        let item = InboxItem {
            id: String::new(),
            owner_name: owner_name.to_string(),
            owner_tab: None,
            title,
            check: Vec::new(),
            risk: Vec::new(),
            source: TODO_SOURCE.to_string(),
            refs: Vec::new(),
            state: ItemState::New,
            read: true,
            issue: None,
            issue_path: None,
            created: String::new(),
            timeline: vec![entry(WHO_APP, TimelineKind::Posted, "")],
            ask: None,
            ask_kind: None,
            asked_at: None,
        };
        self.insert(g, item)
    }

    /// `todo_add` (contract §1, 대기): recorded as a `todo` entry 「등록: 제목」 with the
    /// instruction on the following lines; the state stays (nothing is sent to the Manager).
    pub fn todo_added(&self, id: &str, title: &str, text: &str) -> Result<(), String> {
        let title = non_empty(title, "제목")?;
        let body =
            if text.trim().is_empty() { format!("등록: {title}") } else { format!("등록: {title}\n{}", text.trim()) };
        self.update(id, |it| {
            not_done(it)?;
            it.timeline.push(entry(WHO_USER, TimelineKind::Todo, &body));
            it.read = true;
            Ok(true)
        })
    }

    /// `todo_start` (contract §1): the instruction transition — `new`/`close_proposed` →
    /// `in_progress` (`reopened` first from close_proposed) — recorded as a `todo` entry
    /// 「시작: 제목」. (No new timeline kind: the installed app must still read the file.)
    pub fn todo_started(&self, id: &str, title: &str) -> Result<(), String> {
        let title = non_empty(title, "제목")?;
        self.update(id, |it| {
            not_done(it)?;
            if it.state == ItemState::CloseProposed {
                it.timeline.push(entry(WHO_USER, TimelineKind::Reopened, ""));
            }
            it.state = ItemState::InProgress;
            it.timeline.push(entry(WHO_USER, TimelineKind::Todo, &format!("시작: {title}")));
            it.read = true;
            Ok(true)
        })
    }

    /// 「할일로 (i)」 saved (the dispatcher is asked to `todo_add`): recorded, state unchanged.
    /// The user's instruction answers an ask (「결정 답함(할일로)」); returns its question.
    pub fn request_todo(&self, id: &str, title: &str) -> Result<Option<String>, String> {
        let mut answered = None;
        self.update(id, |it| {
            not_done(it)?;
            answered = it.clear_ask(WHO_USER, "할일로");
            it.timeline.push(entry(WHO_USER, TimelineKind::TodoRequested, title));
            it.read = true;
            Ok(true)
        })?;
        Ok(answered)
    }

    /// The user asks for an issue (the applet relays it to the dispatcher, Task 10): recorded as
    /// `issue_requested`; refused on done items and items that already have an issue.
    pub fn request_issue(&self, id: &str) -> Result<(), String> {
        self.update(id, |it| {
            not_done(it)?;
            if let Some(cur) = &it.issue {
                return Err(format!("이미 이슈({cur})가 연결된 항목입니다"));
            }
            it.timeline.push(entry(WHO_USER, TimelineKind::IssueRequested, ""));
            it.read = true;
            Ok(true)
        })
    }

    /// The user closes an item (the only way to `done`): any open state — new, in_progress or
    /// close_proposed (직접 종료, 2026-12-02) — becomes `done`; a done item is refused. Returns
    /// the state it had (the notice says whether the Manager had proposed the close).
    pub fn confirm_done(&self, id: &str) -> Result<ItemState, String> {
        self.confirm_done_answered(id).map(|(was, _)| was)
    }

    /// [`Inbox::confirm_done`], also turning an ask off (「결정 답함(종료 확인)」) and returning
    /// its question.
    pub fn confirm_done_answered(&self, id: &str) -> Result<(ItemState, Option<String>), String> {
        let mut was = None;
        let mut answered = None;
        self.update(id, |it| {
            if it.state == ItemState::Done {
                return Err("이미 완료된 항목입니다".into());
            }
            was = Some(it.state);
            answered = it.clear_ask(WHO_USER, "종료 확인");
            it.state = ItemState::Done;
            it.timeline.push(entry(WHO_USER, TimelineKind::Done, ""));
            it.read = true;
            Ok(true)
        })?;
        Ok((was.expect("set by the update"), answered))
    }

    pub fn mark_read(&self, id: &str) -> Result<(), String> {
        self.update(id, |it| {
            let changed = !it.read;
            it.read = true;
            Ok(changed)
        })
    }

    /// The user turns 읽음 off again (inbox Space on a read item): shown bold until read again.
    /// Nothing else changes (no timeline entry; the list order is by created time only).
    pub fn mark_unread(&self, id: &str) -> Result<(), String> {
        self.update(id, |it| {
            let changed = it.read;
            it.read = false;
            Ok(changed)
        })
    }

    /// The owner Manager links an issue folder (made by `issues::create`). Linking the same
    /// issue again is a no-op; another issue is refused.
    pub fn link_issue(&self, caller: &Caller, id: &str, issue: &str, path: &Path) -> Result<(), String> {
        self.update(id, |it| {
            check_owner(caller, it)?;
            if !issues::is_valid_id(issue) {
                return Err(format!("잘못된 이슈 id입니다: {issue}"));
            }
            match &it.issue {
                Some(cur) if cur == issue => return Ok(false),
                Some(cur) => return Err(format!("이미 다른 이슈({cur})에 연결된 항목입니다")),
                None => {}
            }
            not_done(it)?;
            it.issue = Some(issue.to_string());
            it.issue_path = Some(path.to_path_buf());
            it.timeline.push(entry(&caller.session_name, TimelineKind::IssueLinked, issue));
            it.read = false;
            Ok(true)
        })
    }

    /// The user copies files into the linked issue's `01.입수자료/` or `03.산출물/` (`input/` or
    /// `output/` in an old-layout issue, [`Target::dir_name`]): regular files only
    /// (directories and missing paths refused before anything is copied), copies never
    /// overwrite (`name (2).ext`). The issue folder is re-derived from `owner_workspace` (the
    /// owner tab's current workspace, looked up by the caller from `ws`) and validated with
    /// [`issues::resolve`]; the stored `issuePath` is never trusted — it must match, and the
    /// destination must resolve inside the issue folder (junctions refused). Returns the new
    /// files. Copies run with no lock held.
    pub fn add_files(
        &self,
        id: &str,
        paths: &[PathBuf],
        target: Target,
        owner_workspace: &Path,
    ) -> Result<Vec<PathBuf>, String> {
        if paths.is_empty() {
            return Err("복사할 파일이 없습니다".into());
        }
        let (dest, folder) = self.issue_dest(id, target, owner_workspace)?;
        for p in paths {
            match std::fs::metadata(p) {
                Err(_) => return Err(format!("파일을 찾을 수 없습니다: {}", file_name_of(p))),
                Ok(m) if m.is_dir() => return Err(format!("폴더는 복사할 수 없습니다: {}", file_name_of(p))),
                Ok(m) if !m.is_file() => return Err(format!("일반 파일이 아닙니다: {}", file_name_of(p))),
                Ok(_) if p.file_name().is_none() => return Err("파일 이름이 없는 경로입니다".into()),
                Ok(_) => {}
            }
        }
        let mut copied = Vec::new();
        let mut failure = None;
        for p in paths {
            match copy_unique(p, &dest) {
                Ok(d) => copied.push(d),
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        if !copied.is_empty() {
            let names: Vec<String> = copied.iter().map(|d| file_name_of(d)).collect();
            let text = format!("{folder}: {}", names.join(", "));
            self.update(id, |it| {
                it.timeline.push(entry(WHO_USER, TimelineKind::FilesAdded, &text));
                Ok(true)
            })?;
        }
        match failure {
            Some(e) if copied.is_empty() => Err(e),
            Some(e) => Err(format!("{e} (앞의 {}개는 복사됨)", copied.len())),
            None => Ok(copied),
        }
    }

    /// The checked destination folder of [`Inbox::add_files`] / [`Inbox::add_bytes`]: the item's
    /// linked issue re-derived from `owner_workspace` (must match the stored `issuePath`), then
    /// its [`Target::dir_name`] sub-folder — not a link, created if missing, resolving inside the
    /// issue. Returns the folder and its name.
    fn issue_dest(&self, id: &str, target: Target, owner_workspace: &Path) -> Result<(PathBuf, &'static str), String> {
        let item = self.get(id).ok_or_else(|| not_found(id))?;
        let Some(issue) = &item.issue else {
            return Err("이슈 폴더가 연결되지 않은 항목입니다 — 먼저 이슈를 만들어 주세요".into());
        };
        let issue_path = issues::resolve(owner_workspace, issue)?;
        let same = match &item.issue_path {
            None => true,
            Some(stored) => match (std::fs::canonicalize(stored), std::fs::canonicalize(&issue_path)) {
                (Ok(a), Ok(b)) => a == b,
                _ => false,
            },
        };
        if !same {
            return Err(format!("저장된 이슈 경로가 담당 탭의 이슈 폴더와 다릅니다 — 복사하지 않습니다: {issue}"));
        }
        let issue_path = &issue_path;
        let folder = target.dir_name(issue_path);
        let dest = issue_path.join(folder);
        if std::fs::symlink_metadata(&dest).map_or(false, |m| m.file_type().is_symlink()) {
            return Err(format!("이슈 폴더의 {folder} 폴더가 링크입니다 — 복사하지 않습니다"));
        }
        std::fs::create_dir_all(&dest).map_err(|e| format!("{folder} 폴더를 만들 수 없습니다 — {e}"))?;
        let inside = match (std::fs::canonicalize(&dest), std::fs::canonicalize(issue_path)) {
            (Ok(d), Ok(i)) => d.parent() == Some(i.as_path()),
            _ => false,
        };
        if !inside {
            return Err(format!("{folder} 폴더가 이슈 폴더 밖을 가리킵니다 — 복사하지 않습니다"));
        }
        Ok((dest, folder))
    }

    /// Remote upload (spec §10.3): write `bytes` as `name` (already checked by
    /// `remote::upload::sanitize_name`) into the issue's [`Target::dir_name`] sub-folder, never
    /// overwriting (`copy_unique`'s numbering), and note it in the timeline like `add_files`. The
    /// write runs with no lock held.
    pub fn add_bytes(&self, id: &str, name: &str, bytes: &[u8], target: Target, owner_workspace: &Path) -> Result<PathBuf, String> {
        let (dest, folder) = self.issue_dest(id, target, owner_workspace)?;
        let path = write_unique(name, bytes, &dest)?;
        let text = format!("{folder}: {}", file_name_of(&path));
        self.update(id, |it| {
            it.timeline.push(entry(WHO_USER, TimelineKind::FilesAdded, &text));
            Ok(true)
        })?;
        Ok(path)
    }

    /// R29: a role tab renamed from `old` to `new` keeps its items — every item owned by `old`
    /// (done ones too) is rewritten to `new` and published once. All or nothing: a failed write
    /// puts the already-written items back and returns the error. Returns the undo list for
    /// [`Inbox::rename_owner_undo`] (the caller's rollback when the rename itself fails).
    pub fn rename_owner(&self, old: &str, new: &str) -> Result<Vec<(String, String)>, String> {
        let mut g = self.inner.lock().unwrap();
        let ids: Vec<String> = g.items.values().filter(|i| i.owner_name == old).map(|i| i.id.clone()).collect();
        if ids.is_empty() || old == new {
            return Ok(Vec::new());
        }
        let mut done: Vec<(String, String)> = Vec::new();
        for id in &ids {
            let mut next = g.items[id].clone();
            next.owner_name = new.to_string();
            next.owner_tab = None;
            if let Err(e) = self.write(&next) {
                for (id, _) in &done {
                    let _ = self.write(&g.items[id]); // memory still has the old name
                }
                return Err(e);
            }
            done.push((id.clone(), old.to_string()));
        }
        for id in &ids {
            if let Some(it) = g.items.get_mut(id) {
                it.owner_name = new.to_string();
                it.owner_tab = None;
            }
        }
        self.publish(g);
        Ok(done)
    }

    /// Undo of [`Inbox::rename_owner`]: `(item id, previous owner name)` pairs; best effort
    /// (a failed write is logged, memory is restored either way).
    pub fn rename_owner_undo(&self, undo: &[(String, String)]) {
        if undo.is_empty() {
            return;
        }
        let mut g = self.inner.lock().unwrap();
        for (id, prev) in undo {
            let Some(mut it) = g.items.get(id).cloned() else { continue };
            it.owner_name = prev.clone();
            if let Err(e) = self.write(&it) {
                eprintln!("[agentboard] 인박스 담당 이름을 되돌리지 못했습니다: {e}");
            }
            g.items.insert(id.clone(), it);
        }
        self.publish(g);
    }

    /// One-time migration of items written before R29 (they stored the owner's tab id):
    /// `resolve(tab_id, stored_name)` returns the owner tab's current name, or `None` when it
    /// cannot be mapped reliably — then the stored name is kept (owner unknown until a tab of
    /// that name exists; only the dispatcher sees the item). Either way the file is rewritten
    /// without the tab id. Returns Korean error lines.
    pub fn migrate_legacy_owners(&self, mut resolve: impl FnMut(&str, &str) -> Option<String>) -> Vec<String> {
        let mut errors = Vec::new();
        let mut g = self.inner.lock().unwrap();
        let legacy: Vec<(String, String, String)> = g
            .items
            .values()
            .filter_map(|i| i.owner_tab.clone().map(|t| (i.id.clone(), t, i.owner_name.clone())))
            .collect();
        if legacy.is_empty() {
            return errors;
        }
        for (id, tab, name) in legacy {
            let mut next = g.items[&id].clone();
            if let Some(n) = resolve(&tab, &name) {
                next.owner_name = n;
            }
            next.owner_tab = None;
            match self.write(&next) {
                Ok(()) => {
                    g.items.insert(id, next);
                }
                Err(e) => errors.push(e),
            }
        }
        self.publish(g);
        errors
    }

    /// Publish without a change (the set of owner tabs changed, so the applet re-reads).
    pub fn touch(&self) {
        let g = self.inner.lock().unwrap();
        self.publish(g);
    }

    pub fn get(&self, id: &str) -> Option<InboxItem> {
        self.inner.lock().unwrap().items.get(id).cloned()
    }

    /// Every item (done ones only with `show_done`), newest first, plus the current version.
    /// Unfinished items (state ≠ done) owned by the tab named `owner`, by state.
    pub fn open_count_by_owner(&self, owner: &str) -> OpenCounts {
        let g = self.inner.lock().unwrap();
        let mut c = OpenCounts::default();
        for i in g.items.values().filter(|i| i.owner_name == owner) {
            match i.state {
                ItemState::New => c.new += 1,
                ItemState::InProgress => c.in_progress += 1,
                ItemState::CloseProposed => c.close_proposed += 1,
                ItemState::Done => {}
            }
        }
        c
    }

    pub fn list(&self, show_done: bool) -> InboxList {
        let g = self.inner.lock().unwrap();
        let items = g.items.values().rev().filter(|i| show_done || i.state != ItemState::Done).cloned().collect();
        InboxList { version: g.version, items, unknown_owners: Vec::new() }
    }

    /// `inbox_list` for an agent: Dispatcher all items, a Manager its tab's, others none.
    /// `state` filters; without it, done items are left out. Newest first.
    pub fn list_for(&self, caller: &Caller, state: Option<ItemState>) -> Vec<InboxItem> {
        let mine = |i: &InboxItem| match caller.role {
            Role::Dispatcher => true,
            Role::Manager => i.owner_name == caller.tab_name,
            _ => false,
        };
        let g = self.inner.lock().unwrap();
        g.items
            .values()
            .rev()
            .filter(|i| mine(i))
            .filter(|i| match state {
                Some(s) => i.state == s,
                None => i.state != ItemState::Done,
            })
            .cloned()
            .collect()
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::Caller;
    use crate::issues::{INPUT_DIR, OUTPUT_DIR};
    use crate::roles::Role;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    fn caller(role: Role, tab: &str, name: &str) -> Caller {
        let tab_name = tab.strip_prefix("t-").unwrap_or(tab).to_string();
        Caller { pane: format!("p-{name}"), role, tab: tab.into(), tab_name, team: None, session_name: name.into() }
    }
    fn mgr() -> Caller {
        caller(Role::Manager, "t-billing", "billing")
    }
    fn new_item(title: &str) -> NewItem {
        NewItem {
            title: title.into(),
            check: vec!["금액 확인".into()],
            risk: vec!["중복 결제".into()],
            source: "slack #billing".into(),
            refs: vec![],
            ask: None,
        }
    }
    struct Fx {
        inbox: Inbox,
        dir: tempfile::TempDir,
        last: Arc<AtomicU64>,
    }
    fn fx() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let last = Arc::new(AtomicU64::new(0));
        let l = last.clone();
        let (inbox, errs) = Inbox::load(dir.path().join("inbox"), Arc::new(move |v| l.store(v, Ordering::SeqCst)));
        assert!(errs.is_empty(), "{errs:?}");
        Fx { inbox, dir, last }
    }

    /// 삭제 = 기록 완전 삭제 (12-02; 11-30~12-01 it was 보관): the item file is removed — no copy
    /// in `inbox/archive/` — the item leaves the list and memory, and a reload does not bring it
    /// back. Files already in the archive folder (deleted before 12-02) stay exactly as they are.
    /// Any state can be deleted; an unknown id is an error.
    #[test]
    fn delete_removes_the_record_for_good() {
        let f = fx();
        let m = mgr();
        let a = f.inbox.post(&m, new_item("지울 것")).unwrap();
        let b = f.inbox.post(&m, new_item("남길 것")).unwrap();
        let dir = f.dir.path().join("inbox");
        let archive = dir.join(ARCHIVE_DIR);
        std::fs::create_dir_all(&archive).unwrap();
        let old: &[u8] = "{\"id\":\"old\",\"note\":\"12-02 이전에 보관된 파일\"}  ".as_bytes();
        std::fs::write(archive.join("old.json"), old).unwrap();
        let v = f.last.load(Ordering::SeqCst);
        let gone = f.inbox.delete(&a).unwrap();
        assert_eq!((gone.id.as_str(), gone.state), (a.as_str(), ItemState::New), "returns the item as it was");
        assert!(f.last.load(Ordering::SeqCst) > v, "delete emits inbox-changed");
        assert!(f.inbox.get(&a).is_none());
        assert_eq!(f.inbox.list(true).items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), [b.as_str()]);
        assert!(!dir.join(format!("{a}.json")).exists());
        assert!(!archive.join(format!("{a}.json")).exists(), "no archive copy");
        assert_eq!(std::fs::read(archive.join("old.json")).unwrap(), old, "old archive files untouched");
        assert_eq!(std::fs::read_dir(&archive).unwrap().count(), 1, "nothing new in the archive folder");
        // a reload skips the archive folder and does not bring the item back
        let (again, errs) = Inbox::load(dir.clone(), Arc::new(|_| {}));
        assert!(errs.is_empty(), "{errs:?}");
        assert!(again.get(&a).is_none() && again.get(&b).is_some());
        assert!(again.get("old").is_none());
        // unknown id; a done item can be deleted too
        assert!(f.inbox.delete(&a).unwrap_err().contains(&a));
        f.inbox.propose_close(&m, &b, "끝").unwrap();
        f.inbox.confirm_done(&b).unwrap();
        let done = f.inbox.delete(&b).unwrap();
        assert_eq!(done.state, ItemState::Done);
        assert!(f.inbox.list(true).items.is_empty());
        assert!(!dir.join(format!("{b}.json")).exists());
        assert_eq!(std::fs::read(archive.join("old.json")).unwrap(), old);
    }

    /// A delete that cannot remove the file (another program holds it without share-delete)
    /// changes nothing: the item stays in memory and on disk, nothing is published, no archive
    /// copy is made, and the error names the item. Once released, the delete goes through.
    #[cfg(windows)]
    #[test]
    fn delete_that_cannot_remove_the_file_keeps_the_item() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = fx();
        let id = f.inbox.post(&mgr(), new_item("x")).unwrap();
        let dir = f.dir.path().join("inbox");
        let path = dir.join(format!("{id}.json"));
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let v = f.last.load(Ordering::SeqCst);
        let e = f.inbox.delete(&id).unwrap_err();
        assert!(e.contains(&id) && e.contains("삭제할 수 없습니다"), "{e}");
        assert!(f.inbox.get(&id).is_some());
        assert_eq!(f.last.load(Ordering::SeqCst), v, "nothing published");
        drop(lock);
        assert!(path.exists());
        assert!(!dir.join(ARCHIVE_DIR).exists(), "no archive copy either");
        f.inbox.delete(&id).unwrap();
        assert!(!path.exists() && f.inbox.get(&id).is_none());
    }

    #[test]
    fn state_machine_user_only_done() {
        let f = fx();
        let m = mgr();
        let id = f.inbox.post(&m, new_item("결제 실패")).unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!(it.state, ItemState::New);
        assert!(!it.read);
        assert_eq!(it.owner_name, "billing");
        assert_eq!(it.timeline[0].kind, TimelineKind::Posted);
        assert!(f.last.load(Ordering::SeqCst) >= 1, "post emits inbox-changed");
        // id format: YYYYMMDD-HHMMSS-xxxx
        let parts: Vec<&str> = id.split('-').collect();
        assert_eq!((parts.len(), parts[0].len(), parts[1].len(), parts[2].len()), (3, 8, 6, 4), "{id}");

        // done only through the user path (any open state: confirm_done_closes_any_open_state)
        f.inbox.todo_started(&id, "금액").unwrap();
        assert_eq!(f.inbox.get(&id).unwrap().state, ItemState::InProgress);
        f.inbox.propose_close(&m, &id, "환불 완료, 종료해도 됨").unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!(it.state, ItemState::CloseProposed, "a Manager can only propose");
        assert!(!it.read, "agent changes mark the item unread");
        assert!(matches!(&it.timeline.last().unwrap().kind, TimelineKind::CloseProposed { opinion } if opinion.contains("환불")));
        f.inbox.mark_read(&id).unwrap();
        assert!(f.inbox.get(&id).unwrap().read);
        // 읽음 off again (inbox Space, 3f1f): bold until read again; state and timeline stay
        let (n, v) = (f.inbox.get(&id).unwrap().timeline.len(), f.last.load(Ordering::SeqCst));
        f.inbox.mark_unread(&id).unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.read, it.state, it.timeline.len()), (false, ItemState::CloseProposed, n));
        assert!(f.last.load(Ordering::SeqCst) > v, "mark_unread emits inbox-changed");
        let v = f.last.load(Ordering::SeqCst);
        f.inbox.mark_unread(&id).unwrap();
        assert_eq!(f.last.load(Ordering::SeqCst), v, "already unread: nothing written");
        f.inbox.mark_read(&id).unwrap();
        let v_before = f.last.load(Ordering::SeqCst);
        f.inbox.confirm_done(&id).unwrap();
        assert!(f.last.load(Ordering::SeqCst) > v_before, "version increases on every mutation");
        let it = f.inbox.get(&id).unwrap();
        assert_eq!(it.state, ItemState::Done);
        assert_eq!(it.timeline.last().unwrap().kind, TimelineKind::Done);
        assert_eq!(it.timeline.last().unwrap().who, WHO_USER);
        // done is final for agents and instructions
        assert!(f.inbox.propose_close(&m, &id, "x").is_err());
        assert!(f.inbox.note(&m, &id, "x").is_err());
        assert!(f.inbox.todo_added(&id, "x", "").is_err());
        assert!(f.inbox.todo_started(&id, "x").is_err());
        assert_eq!(f.inbox.confirm_done(&id).unwrap_err(), "이미 완료된 항목입니다");
        // list hides done unless asked
        assert!(f.inbox.list(false).items.is_empty());
        assert_eq!(f.inbox.list(true).items.len(), 1);
        // persisted: a fresh load sees the same item
        let (again, errs) = Inbox::load(f.dir.path().join("inbox"), Arc::new(|_| {}));
        assert!(errs.is_empty());
        assert_eq!(again.get(&id).unwrap(), it);
    }

    /// 직접 종료 (12-02): the user closes an item in any open state — new, in_progress or
    /// close_proposed → done (「나 · 완료」, read) — and gets back the state it had (the notice
    /// wording depends on it); a done item is refused with nothing written.
    #[test]
    fn confirm_done_closes_any_open_state() {
        let f = fx();
        let m = mgr();
        let n = f.inbox.post(&m, new_item("새 것")).unwrap();
        let p = f.inbox.post(&m, new_item("진행 중인 것")).unwrap();
        f.inbox.todo_started(&p, "할일").unwrap();
        let c = f.inbox.post(&m, new_item("제안된 것")).unwrap();
        f.inbox.propose_close(&m, &c, "끝").unwrap();
        for (id, was) in [(&n, ItemState::New), (&p, ItemState::InProgress), (&c, ItemState::CloseProposed)] {
            f.inbox.mark_unread(id).unwrap();
            assert_eq!(f.inbox.get(id).unwrap().state, was);
            let v = f.last.load(Ordering::SeqCst);
            assert_eq!(f.inbox.confirm_done(id).unwrap(), was, "returns the state it had");
            assert!(f.last.load(Ordering::SeqCst) > v, "emits inbox-changed");
            let it = f.inbox.get(id).unwrap();
            assert_eq!((it.state, it.read), (ItemState::Done, true), "{was:?}");
            let last = it.timeline.last().unwrap();
            assert_eq!((last.kind.clone(), last.who.as_str()), (TimelineKind::Done, WHO_USER));
            // done already: refused, nothing written or emitted
            let (len, v) = (it.timeline.len(), f.last.load(Ordering::SeqCst));
            assert_eq!(f.inbox.confirm_done(id).unwrap_err(), "이미 완료된 항목입니다");
            assert_eq!(f.inbox.get(id).unwrap().timeline.len(), len);
            assert_eq!(f.last.load(Ordering::SeqCst), v);
        }
        assert!(f.inbox.confirm_done("nope").unwrap_err().contains("nope"));
        // persisted
        let (again, errs) = Inbox::load(f.dir.path().join("inbox"), Arc::new(|_| {}));
        assert!(errs.is_empty(), "{errs:?}");
        for id in [&n, &p, &c] {
            assert_eq!(again.get(id).unwrap().state, ItemState::Done);
        }
    }

    /// Contract §7: adding a todo only records 「등록: …」 (state kept, even close_proposed);
    /// starting one is the instruction transition with 「시작: …」 — both the old `todo` kind.
    #[test]
    fn todo_added_keeps_the_state_and_todo_started_returns_in_progress() {
        let f = fx();
        let m = mgr();
        let id = f.inbox.post(&m, new_item("x")).unwrap();
        f.inbox.propose_close(&m, &id, "끝").unwrap();
        assert!(!f.inbox.get(&id).unwrap().read);
        f.inbox.todo_added(&id, "하나 더", "  확인해 줘\n").unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.state, it.read), (ItemState::CloseProposed, true), "added = 대기: the item's state stays");
        let last = it.timeline.last().unwrap();
        assert_eq!((last.kind.clone(), last.who.as_str(), last.text.as_str()), (TimelineKind::Todo, WHO_USER, "등록: 하나 더\n확인해 줘"));
        f.inbox.todo_added(&id, "둘", "").unwrap();
        assert_eq!(f.inbox.get(&id).unwrap().timeline.last().unwrap().text, "등록: 둘");
        f.inbox.todo_started(&id, "하나 더").unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!(it.state, ItemState::InProgress);
        let kinds: Vec<&TimelineKind> = it.timeline.iter().map(|e| &e.kind).collect();
        assert_eq!(kinds.len(), 6, "{kinds:?}");
        assert_eq!((kinds[4], kinds[5]), (&TimelineKind::Reopened, &TimelineKind::Todo));
        assert_eq!((it.timeline[5].text.as_str(), it.timeline[5].who.as_str()), ("시작: 하나 더", WHO_USER));
        // starting another todo while in progress: recorded, no second reopen
        f.inbox.todo_started(&id, "둘").unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.timeline.len(), it.state), (7, ItemState::InProgress));
        // from new: straight to in progress
        let n = f.inbox.post(&m, new_item("y")).unwrap();
        f.inbox.todo_added(&n, "a", "").unwrap();
        assert_eq!(f.inbox.get(&n).unwrap().state, ItemState::New);
        f.inbox.todo_started(&n, "a").unwrap();
        assert_eq!(f.inbox.get(&n).unwrap().state, ItemState::InProgress);
        // proposing again works and the cycle can repeat; done refuses both
        f.inbox.propose_close(&m, &id, "이제 끝").unwrap();
        f.inbox.confirm_done(&id).unwrap();
        assert!(f.inbox.todo_added(&id, "x", "").unwrap_err().contains("완료"));
        assert!(f.inbox.todo_started(&id, "x").unwrap_err().contains("완료"));
        assert!(f.inbox.todo_added("nope", "x", "").is_err());
        assert!(f.inbox.todo_started("nope", "x").is_err());
        assert!(f.inbox.todo_added(&n, " ", "").is_err() && f.inbox.todo_started(&n, " ").is_err());
    }

    #[test]
    fn todo_items_and_requests() {
        let f = fx();
        let id = f.inbox.post_todo_item("billing", "급한 슬랙 건").unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.owner_name.as_str(), it.source.as_str(), it.state, it.read), ("billing", TODO_SOURCE, ItemState::New, true));
        assert!(it.check.is_empty() && it.risk.is_empty());
        f.inbox.request_todo(&id, "재확인").unwrap();
        let last = f.inbox.get(&id).unwrap().timeline.last().unwrap().clone();
        assert_eq!((last.kind.clone(), last.who.as_str(), last.text.as_str()), (TimelineKind::TodoRequested, WHO_USER, "재확인"));
        assert_eq!(f.inbox.get(&id).unwrap().state, ItemState::New, "a request changes no state");
        f.inbox.todo_started(&id, "재확인").unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.state, it.timeline.last().unwrap().text.as_str()), (ItemState::InProgress, "시작: 재확인"));
        assert_eq!(serde_json::to_value(&TimelineKind::TodoRequested).unwrap(), serde_json::json!({"type": "todo_requested"}));
        assert_eq!(serde_json::to_value(&TimelineKind::Todo).unwrap(), serde_json::json!({"type": "todo"}));
        assert!(f.inbox.post_todo_item("billing", "  ").is_err());
        assert!(f.inbox.request_todo("nope", "x").is_err());
    }

    #[test]
    fn concurrent_notes_are_all_kept() {
        let f = fx();
        let m = mgr();
        let id = f.inbox.post(&m, new_item("x")).unwrap();
        std::thread::scope(|s| {
            for t in 0..8 {
                let (inbox, m, id) = (&f.inbox, &m, &id);
                s.spawn(move || {
                    for i in 0..10 {
                        inbox.note(m, id, &format!("메모 {t}-{i}")).unwrap();
                    }
                });
            }
        });
        let it = f.inbox.get(&id).unwrap();
        assert_eq!(it.timeline.iter().filter(|e| e.kind == TimelineKind::Note).count(), 80);
        // and on disk
        let (again, _) = Inbox::load(f.dir.path().join("inbox"), Arc::new(|_| {}));
        assert_eq!(again.get(&id).unwrap().timeline.len(), 81);
        // a retried (timed-out) identical note is not recorded twice
        f.inbox.note(&m, &id, "같은 메모").unwrap();
        f.inbox.note(&m, &id, "같은 메모").unwrap();
        assert_eq!(f.inbox.get(&id).unwrap().timeline.len(), 82);
        // a retried identical post returns the same item
        let id2 = f.inbox.post(&m, new_item("x")).unwrap();
        assert_eq!(id2, id);
    }

    #[test]
    fn add_files_never_overwrites_or_escapes() {
        let f = fx();
        let m = mgr();
        let id = f.inbox.post(&m, new_item("x")).unwrap();
        let src = f.dir.path().join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.md"), "one").unwrap();
        std::fs::write(src.join("noext"), "n").unwrap();
        let ws = f.dir.path().join("billing");
        std::fs::create_dir(&ws).unwrap();
        // no issue yet → refused
        let err = f.inbox.add_files(&id, &[src.join("a.md")], Target::Input, &ws).unwrap_err();
        assert!(err.contains("이슈"), "{err}");

        let (iid, idir) = crate::issues::create(&ws, "결제", chrono::NaiveDate::from_ymd_opt(2026, 10, 25).unwrap()).unwrap();
        f.inbox.link_issue(&m, &id, &iid, &idir).unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!(it.issue.as_deref(), Some(iid.as_str()));
        assert_eq!(it.timeline.last().unwrap().kind, TimelineKind::IssueLinked);
        // relinking to the same issue is a no-op, to another is refused
        f.inbox.link_issue(&m, &id, &iid, &idir).unwrap();
        assert!(f.inbox.link_issue(&m, &id, "20261025-other", &ws.join("issues/20261025-other")).is_err());

        let out = f.inbox.add_files(&id, &[src.join("a.md"), src.join("noext")], Target::Input, &ws).unwrap();
        assert_eq!(out, vec![idir.join(INPUT_DIR).join("a.md"), idir.join(INPUT_DIR).join("noext")]);
        std::fs::write(src.join("a.md"), "two").unwrap();
        let out = f.inbox.add_files(&id, &[src.join("a.md"), src.join("a.md"), src.join("noext")], Target::Input, &ws).unwrap();
        assert_eq!(
            out,
            vec![idir.join("01.입수자료/a (2).md"), idir.join("01.입수자료/a (3).md"), idir.join("01.입수자료/noext (2)")]
        );
        assert_eq!(std::fs::read_to_string(idir.join("01.입수자료/a.md")).unwrap(), "one", "never overwritten");
        assert_eq!(std::fs::read_to_string(idir.join("01.입수자료/a (2).md")).unwrap(), "two");
        assert!(src.join("a.md").exists(), "copied, not moved");
        let out = f.inbox.add_files(&id, &[src.join("a.md")], Target::Output, &ws).unwrap();
        assert_eq!(out, vec![idir.join("03.산출물/a.md")]);
        let it = f.inbox.get(&id).unwrap();
        assert_eq!(it.timeline.iter().filter(|e| e.kind == TimelineKind::FilesAdded).count(), 3);

        // directories and missing sources are refused (Korean), nothing copied
        let before = std::fs::read_dir(idir.join(INPUT_DIR)).unwrap().count();
        let err = f.inbox.add_files(&id, &[src.join("a.md"), src.join("sub")], Target::Input, &ws).unwrap_err();
        assert!(err.contains("폴더"), "{err}");
        let err = f.inbox.add_files(&id, &[src.join("missing.txt")], Target::Input, &ws).unwrap_err();
        assert!(err.contains("missing.txt"), "{err}");
        assert!(!err.contains(&*src.to_string_lossy()), "file name only: {err}");
        assert!(f.inbox.add_files(&id, &[], Target::Input, &ws).is_err());
        assert_eq!(std::fs::read_dir(idir.join(INPUT_DIR)).unwrap().count(), before);
        // a stored link that does not look like an issue folder is not used
        {
            let mut g = f.inbox.inner.lock().unwrap();
            g.items.get_mut(&id).unwrap().issue_path = Some(f.dir.path().to_path_buf());
        }
        assert!(f.inbox.add_files(&id, &[src.join("a.md")], Target::Input, &ws).is_err());
        // a different (e.g. stale) workspace never matches the stored link either
        assert!(f.inbox.add_files(&id, &[src.join("a.md")], Target::Input, f.dir.path()).is_err());
        // nothing was ever written outside the issue folder
        assert!(!f.dir.path().join(INPUT_DIR).exists() && !ws.join(INPUT_DIR).exists());

        // a junction planted at the issue's 03.산출물/ (pointing outside) is refused
        {
            let mut g = f.inbox.inner.lock().unwrap();
            g.items.get_mut(&id).unwrap().issue_path = Some(idir.clone());
        }
        let outside = f.dir.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::remove_dir_all(idir.join(OUTPUT_DIR)).unwrap();
        if crate::issues::tests::link_dir(&idir.join(OUTPUT_DIR), &outside) {
            let err = f.inbox.add_files(&id, &[src.join("a.md")], Target::Output, &ws).unwrap_err();
            assert!(err.contains(OUTPUT_DIR), "{err}");
            assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing copied outside");
        } else {
            eprintln!("junction/symlink creation refused by the OS — junction part skipped");
        }
    }

    /// An item linked to a fresh issue folder of workspace `billing` (the same steps as
    /// `add_files_never_overwrites_or_escapes`). Returns the fixture, the item id and the workspace.
    fn item_with_issue() -> (Fx, String, PathBuf) {
        let f = fx();
        let id = f.inbox.post(&mgr(), new_item("x")).unwrap();
        let ws = f.dir.path().join("billing");
        std::fs::create_dir(&ws).unwrap();
        let (iid, idir) = crate::issues::create(&ws, "결제", chrono::NaiveDate::from_ymd_opt(2026, 10, 25).unwrap()).unwrap();
        f.inbox.link_issue(&mgr(), &id, &iid, &idir).unwrap();
        (f, id, ws)
    }

    #[test]
    fn add_bytes_writes_into_the_issue_folder_without_overwriting() {
        let (f, id, ws) = item_with_issue();
        let a = f.inbox.add_bytes(&id, "note.md", b"one", Target::Input, &ws).unwrap();
        let b = f.inbox.add_bytes(&id, "note.md", b"two", Target::Input, &ws).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        assert_eq!(std::fs::read(&b).unwrap(), b"two");
        assert_eq!(a.parent(), b.parent());
        assert!(a.parent().unwrap().ends_with(INPUT_DIR));
        assert!(b.ends_with("note (2).md"), "copy_unique's numbering: {b:?}");
        let tl = f.inbox.get(&id).unwrap().timeline;
        assert!(tl.iter().any(|e| e.kind == TimelineKind::FilesAdded && e.text.contains("01.입수자료: note.md")));
        let o = f.inbox.add_bytes(&id, "note.md", b"out", Target::Output, &ws).unwrap();
        assert!(o.parent().unwrap().ends_with(OUTPUT_DIR) && o.ends_with("note.md"));
    }

    /// plan 261206 §4.2: saved material lands in `01.입수자료` / `03.산출물` of a new issue and in
    /// `input` / `output` of an old-layout one; the timeline note names the real folder.
    #[test]
    fn saved_files_follow_the_issue_layout() {
        let (f, id, ws) = item_with_issue();
        let idir = ws.join("issues").join(f.inbox.get(&id).unwrap().issue.unwrap());
        let src = f.dir.path().join("메일.eml");
        std::fs::write(&src, "x").unwrap();
        let out = f.inbox.add_files(&id, &[src.clone()], Target::Input, &ws).unwrap();
        assert_eq!(out, vec![idir.join(INPUT_DIR).join("메일.eml")]);
        let o = f.inbox.add_bytes(&id, "보고.md", b"r", Target::Output, &ws).unwrap();
        assert_eq!(o, idir.join(OUTPUT_DIR).join("보고.md"));
        let notes: Vec<String> = f.inbox.get(&id).unwrap().timeline.into_iter().filter(|e| e.kind == TimelineKind::FilesAdded).map(|e| e.text).collect();
        assert_eq!(notes, ["01.입수자료: 메일.eml", "03.산출물: 보고.md"]);
        assert!(!idir.join("input").exists() && !idir.join("output").exists());

        // an old-layout issue (made before 261206) keeps its input/ and output/
        let old_id = f.inbox.post(&mgr(), new_item("y")).unwrap();
        let old = ws.join("issues").join("20261025-옛-이슈");
        std::fs::create_dir_all(old.join("input")).unwrap();
        std::fs::create_dir_all(old.join("output")).unwrap();
        f.inbox.link_issue(&mgr(), &old_id, "20261025-옛-이슈", &old).unwrap();
        let out = f.inbox.add_files(&old_id, &[src], Target::Input, &ws).unwrap();
        assert_eq!(out, vec![old.join("input").join("메일.eml")]);
        let o = f.inbox.add_bytes(&old_id, "보고.md", b"r", Target::Output, &ws).unwrap();
        assert_eq!(o, old.join("output").join("보고.md"));
        let notes: Vec<String> = f.inbox.get(&old_id).unwrap().timeline.into_iter().filter(|e| e.kind == TimelineKind::FilesAdded).map(|e| e.text).collect();
        assert_eq!(notes, ["input: 메일.eml", "output: 보고.md"]);
        assert!(!old.join(INPUT_DIR).exists() && !old.join(OUTPUT_DIR).exists(), "no new folders in an old issue");
    }

    #[test]
    fn add_bytes_goes_through_the_same_issue_checks() {
        let f = fx();
        let id = f.inbox.post(&mgr(), new_item("x")).unwrap();
        let ws = f.dir.path().join("billing");
        std::fs::create_dir(&ws).unwrap();
        let err = f.inbox.add_bytes(&id, "a.md", b"x", Target::Input, &ws).unwrap_err();
        assert!(err.contains("이슈 폴더가 연결되지 않은"), "{err}");
        assert!(f.inbox.add_bytes("nope", "a.md", b"x", Target::Input, &ws).is_err());
        let (f, id, _ws) = item_with_issue();
        // a different (stale) workspace never matches the stored issue link
        let err = f.inbox.add_bytes(&id, "a.md", b"x", Target::Input, f.dir.path()).unwrap_err();
        assert!(!f.dir.path().join(INPUT_DIR).exists(), "{err}");
    }

    #[test]
    fn tampered_issue_link_is_refused() {
        let f = fx();
        let m = mgr();
        let id = f.inbox.post(&m, new_item("x")).unwrap();
        let ws = f.dir.path().join("billing");
        std::fs::create_dir(&ws).unwrap();
        let src = f.dir.path().join("a.md");
        std::fs::write(&src, "x").unwrap();
        let (iid, idir) = crate::issues::create(&ws, "결제", chrono::NaiveDate::from_ymd_opt(2026, 10, 25).unwrap()).unwrap();
        f.inbox.link_issue(&m, &id, &iid, &idir).unwrap();
        // a hand-edited item: issuePath points at a look-alike folder outside the workspace
        let fake = f.dir.path().join("elsewhere").join("issues").join(&iid);
        std::fs::create_dir_all(fake.join(INPUT_DIR)).unwrap();
        let path = f.dir.path().join("inbox").join(format!("{id}.json"));
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        v["issuePath"] = serde_json::json!(fake);
        std::fs::write(&path, v.to_string()).unwrap();
        let (again, errs) = Inbox::load(f.dir.path().join("inbox"), Arc::new(|_| {}));
        assert!(errs.is_empty(), "{errs:?}");
        let err = again.add_files(&id, &[src.clone()], Target::Input, &ws).unwrap_err();
        assert!(err.contains("다릅니다"), "{err}");
        assert_eq!(std::fs::read_dir(fake.join(INPUT_DIR)).unwrap().count(), 0);
        // a hand-edited issue id that escapes is rejected at load
        v["issue"] = serde_json::json!("../../x");
        std::fs::write(&path, v.to_string()).unwrap();
        let (again, errs) = Inbox::load(f.dir.path().join("inbox"), Arc::new(|_| {}));
        assert!(again.get(&id).is_none());
        assert!(errs.iter().any(|e| e.contains("이슈 id")), "{errs:?}");
    }

    #[test]
    fn only_owner_manager_can_note_or_propose_close() {
        let f = fx();
        let m = mgr();
        let other = caller(Role::Manager, "t-api", "api");
        let disp = caller(Role::Dispatcher, "t-disp", "dispatcher");
        let lead = caller(Role::Lead, "t-billing", "billing-batch-lead");
        let id = f.inbox.post(&m, new_item("x")).unwrap();
        for c in [&other, &disp, &lead] {
            assert!(f.inbox.note(c, &id, "x").is_err(), "{c:?}");
            assert!(f.inbox.propose_close(c, &id, "x").is_err(), "{c:?}");
            assert!(f.inbox.link_issue(c, &id, "20261025-x", std::path::Path::new("x")).is_err(), "{c:?}");
        }
        assert!(f.inbox.post(&disp, new_item("y")).is_err(), "only a Manager posts");
        let err = f.inbox.note(&other, &id, "x").unwrap_err();
        assert!(err.contains("담당"), "{err}");
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.timeline.len(), it.state), (1, ItemState::New));
        f.inbox.note(&m, &id, "확인 중").unwrap();
        assert_eq!(f.inbox.get(&id).unwrap().timeline[1].who, "billing");
        // visibility: dispatcher all, manager own, others nothing
        f.inbox.post(&other, new_item("z")).unwrap();
        assert_eq!(f.inbox.list_for(&disp, None).len(), 2);
        assert_eq!(f.inbox.list_for(&m, None).len(), 1);
        assert_eq!(f.inbox.list_for(&other, None).len(), 1);
        assert!(f.inbox.list_for(&lead, None).is_empty());
        assert_eq!(f.inbox.list_for(&disp, Some(ItemState::New)).len(), 2);
        assert!(f.inbox.list_for(&disp, Some(ItemState::Done)).is_empty());
    }

    /// R29 / final review #3: ownership is the owner tab's name, so a fresh start that
    /// renumbers tab ids neither hands items to another Manager nor locks out the owner.
    #[test]
    fn ownership_follows_the_tab_name_not_the_tab_id() {
        let f = fx();
        let before = Caller { tab: "t5".into(), ..caller(Role::Manager, "t-billing", "billing") };
        let id = f.inbox.post(&before, new_item("x")).unwrap();
        // fresh start: billing is now t2, and t5 belongs to ops
        let billing = Caller { tab: "t2".into(), ..caller(Role::Manager, "t-billing", "billing") };
        let ops = Caller { tab: "t5".into(), ..caller(Role::Manager, "t-ops", "ops") };
        assert!(f.inbox.note(&ops, &id, "x").unwrap_err().contains("담당"));
        assert!(f.inbox.propose_close(&ops, &id, "x").is_err());
        assert!(f.inbox.list_for(&ops, None).is_empty());
        f.inbox.note(&billing, &id, "확인 중").unwrap();
        assert_eq!(f.inbox.list_for(&billing, None).len(), 1);
        // a retried post from the renumbered tab is still recognised as the same item
        assert_eq!(f.inbox.post(&billing, new_item("x")).unwrap(), id);
        // the file carries no tab id
        let text = std::fs::read_to_string(f.dir.path().join("inbox").join(format!("{id}.json"))).unwrap();
        assert!(!text.contains("ownerTab") && !text.contains("t5"), "{text}");
    }

    #[test]
    fn rename_owner_moves_every_item_of_that_name() {
        let f = fx();
        let m = mgr();
        let a = f.inbox.post(&m, new_item("a")).unwrap();
        let b = f.inbox.post(&m, new_item("b")).unwrap();
        f.inbox.propose_close(&m, &b, "끝").unwrap();
        f.inbox.confirm_done(&b).unwrap();
        let other = f.inbox.post(&caller(Role::Manager, "t-api", "api"), new_item("c")).unwrap();
        let v = f.last.load(Ordering::SeqCst);
        let undo = f.inbox.rename_owner("billing", "billing2").unwrap();
        assert_eq!(undo.len(), 2);
        assert!(f.last.load(Ordering::SeqCst) > v, "a rename publishes");
        for id in [&a, &b] {
            assert_eq!(f.inbox.get(id).unwrap().owner_name, "billing2");
        }
        assert_eq!(f.inbox.get(&other).unwrap().owner_name, "api");
        // persisted
        let (again, _) = Inbox::load(f.dir.path().join("inbox"), Arc::new(|_| {}));
        assert_eq!(again.get(&a).unwrap().owner_name, "billing2");
        // the renamed Manager owns them; the old name does not
        let renamed = caller(Role::Manager, "t-billing2", "billing");
        f.inbox.note(&renamed, &a, "x").unwrap();
        assert!(f.inbox.note(&m, &a, "y").is_err());
        // rollback puts the old names back
        f.inbox.rename_owner_undo(&undo);
        assert_eq!(f.inbox.get(&a).unwrap().owner_name, "billing");
        assert_eq!(f.inbox.rename_owner("nobody", "x").unwrap().len(), 0);
    }

    #[test]
    fn legacy_owner_tab_ids_are_migrated_at_load() {
        let dir = tempfile::tempdir().unwrap();
        let inbox_dir = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox_dir).unwrap();
        let mut legacy = serde_json::to_value(sample_item()).unwrap();
        for (id, tab, name) in [("20261025-000000-aaaa", "t5", "billing"), ("20261025-000000-bbbb", "t9", "gone")] {
            legacy["id"] = id.into();
            legacy["ownerTab"] = tab.into();
            legacy["ownerName"] = name.into();
            std::fs::write(inbox_dir.join(format!("{id}.json")), serde_json::to_string(&legacy).unwrap()).unwrap();
        }
        let (inbox, errs) = Inbox::load(inbox_dir.clone(), Arc::new(|_| {}));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(inbox.get("20261025-000000-aaaa").unwrap().owner_tab.as_deref(), Some("t5"));
        let mut seen = Vec::new();
        let errs = inbox.migrate_legacy_owners(|tab, name| {
            seen.push((tab.to_string(), name.to_string()));
            (tab == "t5").then(|| "billing-new".to_string())
        });
        assert!(errs.is_empty(), "{errs:?}");
        seen.sort();
        assert_eq!(seen, [("t5".to_string(), "billing".to_string()), ("t9".to_string(), "gone".to_string())]);
        let a = inbox.get("20261025-000000-aaaa").unwrap();
        assert_eq!((a.owner_name.as_str(), a.owner_tab.as_deref()), ("billing-new", None));
        // unmappable: the name is kept (owner unknown until a tab of that name exists)
        let b = inbox.get("20261025-000000-bbbb").unwrap();
        assert_eq!((b.owner_name.as_str(), b.owner_tab.as_deref()), ("gone", None));
        for f in ["20261025-000000-aaaa.json", "20261025-000000-bbbb.json"] {
            let text = std::fs::read_to_string(inbox_dir.join(f)).unwrap();
            assert!(!text.contains("ownerTab"), "{text}");
        }
        // nothing left to migrate
        let errs = inbox.migrate_legacy_owners(|_, _| panic!("already migrated"));
        assert!(errs.is_empty());
    }

    /// Review #10: an indexer / sync client briefly holding the item file (Windows sharing
    /// violation) must not fail the write — the rename is retried for a short, bounded time.
    #[cfg(windows)]
    #[test]
    fn item_write_retries_a_briefly_locked_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = fx();
        let m = mgr();
        let id = f.inbox.post(&m, new_item("x")).unwrap();
        let path = f.dir.path().join("inbox").join(format!("{id}.json"));
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(250));
            drop(lock);
        });
        f.inbox.note(&m, &id, "잠긴 동안 메모").unwrap();
        t.join().unwrap();
        let (again, _) = Inbox::load(f.dir.path().join("inbox"), Arc::new(|_| {}));
        assert_eq!(again.get(&id).unwrap().timeline.len(), 2);
        assert!(!f.dir.path().join("inbox").join(format!("{id}.json.tmp")).exists());
    }

    #[test]
    fn corrupt_item_file_is_skipped_with_error() {
        let f = fx();
        let id = f.inbox.post(&mgr(), new_item("x")).unwrap();
        let dir = f.dir.path().join("inbox");
        std::fs::write(dir.join("20261025-000000-dead.json"), "{ not json").unwrap();
        std::fs::write(dir.join("20261025-000001-beef.json"), r#"{"id":"other"}"#).unwrap();
        std::fs::write(dir.join("leftover.json.tmp"), "x").unwrap();
        std::fs::write(dir.join("readme.txt"), "x").unwrap();
        let (again, errs) = Inbox::load(dir.clone(), Arc::new(|_| {}));
        assert_eq!(again.list(true).items.len(), 1);
        assert!(again.get(&id).is_some());
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(errs.iter().any(|e| e.contains("20261025-000000-dead.json")));
        assert!(errs.iter().all(|e| e.contains("인박스") && !e.contains(&*dir.to_string_lossy())), "{errs:?}");
        // the corrupt file is left alone
        assert!(dir.join("20261025-000000-dead.json").exists());
        // a missing directory is simply empty
        let (empty, errs) = Inbox::load(f.dir.path().join("none"), Arc::new(|_| {}));
        assert!(errs.is_empty() && empty.list(true).items.is_empty());
    }

    #[test]
    fn post_system_and_list_order() {
        let f = fx();
        let id = f.inbox.post_system("billing", "야간 정리 시간 초과", vec!["확인".into()], vec![]).unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.source.as_str(), it.timeline[0].who.as_str()), (WHO_APP, WHO_APP));
        let id2 = f.inbox.post(&mgr(), new_item("x")).unwrap();
        let l = f.inbox.list(false);
        assert_eq!(l.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>().len(), 2);
        assert!(l.items[0].id >= l.items[1].id, "newest first");
        assert!(l.items.iter().any(|i| i.id == id2));
        assert_eq!(l.version, f.last.load(Ordering::SeqCst));
        assert!(f.inbox.mark_read("nope").is_err());
        assert!(f.inbox.mark_unread("nope").is_err());
    }

    fn sample_item() -> InboxItem {
        InboxItem {
            id: "20261025-140307-a1b2".into(),
            owner_tab: None,
            owner_name: "billing".into(),
            title: "정산 배치 지연".into(),
            check: vec!["재실행 가능 시간".into(), "영향 받는\n거래처".into()],
            risk: vec!["익일 정산 누락".into()],
            source: "slack #ops".into(),
            refs: vec![],
            state: ItemState::New,
            read: false,
            issue: None,
            issue_path: None,
            created: String::new(),
            timeline: vec![],
            ask: None,
            ask_kind: None,
            asked_at: None,
        }
    }

    #[test]
    fn relay_messages_have_the_exact_format() {
        let it = sample_item();
        assert_eq!(
            todo_request_message(&it, "재실행", "오늘 안에\n결과 보고"),
            "[AgentBoard] 할일 추가 요청 — 항목 20261025-140307-a1b2 (billing): 정산 배치 지연\n\
             제목: 재실행\n\
             지시: 오늘 안에\n결과 보고\n\
             todo_add(owner, title, text, item)로 추가하라."
        );
        let mut odd = sample_item();
        odd.title = "줄\n바꿈 제목".into();
        let m = todo_request_message(&odd, "제\n목", "");
        assert!(m.contains("): 줄 바꿈 제목\n제목: 제 목\n지시: (없음 — 제목대로)\n"), "{m}");
        assert_eq!(
            issue_request_message(&it, "billing"),
            "[AgentBoard] 인박스 이슈 등록 요청 — 항목 20261025-140307-a1b2 (billing): 정산 배치 지연\n\
             이 항목을 이슈로 등록하라 (issue_create, item: 20261025-140307-a1b2).\n\
             담당 Manager(@billing)에게 전달하라."
        );
        assert_eq!(
            files_saved_message(&it, &["C:\\w\\issues\\x\\input\\a.md".into(), "C:\\w\\issues\\x\\input\\b.pdf".into()]),
            "[AgentBoard] 항목 20261025-140307-a1b2에 자료 저장: C:\\w\\issues\\x\\input\\a.md, C:\\w\\issues\\x\\input\\b.pdf — 담당 Manager에게 알려라"
        );
        assert_eq!(
            done_message(&it, "billing", ItemState::CloseProposed),
            "[AgentBoard] 인박스 종료 확인 — 항목 20261025-140307-a1b2 (billing): 정산 배치 지연\n\
             사용자가 종료를 확인했다. 담당 Manager(@billing)에게 알려라."
        );
        // 직접 종료 (12-02): closed before the Manager proposed
        for was in [ItemState::New, ItemState::InProgress] {
            assert_eq!(
                done_message(&it, "billing", was),
                "[AgentBoard] 인박스 종료 확인 — 항목 20261025-140307-a1b2 (billing): 정산 배치 지연\n\
                 사용자가 종료 처리했다(종료 제안 전). 담당 Manager(@billing)에게 알려라.",
                "{was:?}"
            );
        }
    }

    #[test]
    fn instruction_text_is_cleaned_and_capped() {
        assert_eq!(clean_instruction("  a\r\nb\rc\td\u{7}e\u{1b}[31m  ").unwrap(), "a\nb\nc de[31m");
        assert!(clean_instruction(" \n\u{7} ").unwrap_err().contains("비어"));
        let max = "가".repeat(INSTRUCT_MAX_CHARS);
        assert_eq!(clean_instruction(&max).unwrap().chars().count(), INSTRUCT_MAX_CHARS);
        assert!(clean_instruction(&format!("{max}a")).unwrap_err().contains(&INSTRUCT_MAX_CHARS.to_string()));
    }

    #[test]
    fn request_issue_records_timeline() {
        let f = fx();
        let m = mgr();
        let id = f.inbox.post(&m, new_item("결제 실패")).unwrap();
        let v = f.last.load(Ordering::SeqCst);
        f.inbox.request_issue(&id).unwrap();
        let it = f.inbox.get(&id).unwrap();
        let last = it.timeline.last().unwrap();
        assert_eq!((last.kind.clone(), last.who.as_str()), (TimelineKind::IssueRequested, WHO_USER));
        assert_eq!(it.state, ItemState::New, "requesting an issue does not change the state");
        assert!(f.last.load(Ordering::SeqCst) > v, "emits inbox-changed");
        // wire name
        assert_eq!(serde_json::to_value(&last.kind).unwrap(), serde_json::json!({"type":"issue_requested"}));
        // a linked item refuses (the issue exists already)
        f.inbox.link_issue(&m, &id, "20261025-결제-실패", Path::new("C:/x/issues/20261025-결제-실패")).unwrap();
        assert!(f.inbox.request_issue(&id).unwrap_err().contains("이미"));
        // a done item refuses
        let id2 = f.inbox.post(&m, new_item("다른 건")).unwrap();
        f.inbox.propose_close(&m, &id2, "끝").unwrap();
        f.inbox.confirm_done(&id2).unwrap();
        assert!(f.inbox.request_issue(&id2).unwrap_err().contains("완료"));
        assert!(f.inbox.request_issue("nope").is_err());
    }

    // ── 결정 대기 (ask, 2026-12-04) ──

    fn ask(q: &str, k: AskKind) -> Option<(String, AskKind)> {
        Some((q.to_string(), k))
    }
    fn asked(title: &str, q: &str) -> NewItem {
        NewItem { ask: ask(q, AskKind::Question), ..new_item(title) }
    }
    /// (who, text) of the last timeline entry.
    fn last(f: &Fx, id: &str) -> (TimelineKind, String, String) {
        let it = f.inbox.get(id).unwrap();
        let e = it.timeline.last().unwrap();
        (e.kind.clone(), e.who.clone(), e.text.clone())
    }

    /// The owner Manager turns an ask on (with the post or later), changes it (text or kind)
    /// and turns it off; each change is one note by the caller and marks the item unread. The
    /// same ask again and turning off an item without one write nothing.
    #[test]
    fn ask_on_change_and_off_are_notes() {
        let f = fx();
        let m = mgr();
        let id = f.inbox.post(&m, asked("배포", "오늘 배포할까요?")).unwrap();
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.ask.as_deref(), it.ask_kind), (Some("오늘 배포할까요?"), Some(AskKind::Question)));
        let at = it.asked_at.clone().expect("askedAt");
        assert!(DateTime::parse_from_rfc3339(&at).is_ok(), "{at}");
        assert!(it.awaits_decision());
        let kinds: Vec<TimelineKind> = it.timeline.iter().map(|e| e.kind.clone()).collect();
        assert_eq!(kinds, [TimelineKind::Posted, TimelineKind::Note]);
        assert_eq!(last(&f, &id), (TimelineKind::Note, "billing".into(), "결정 대기(질문): 오늘 배포할까요?".into()));
        // the same ask again (a retry): nothing written, nothing published
        f.inbox.mark_read(&id).unwrap();
        let (n, v) = (f.inbox.get(&id).unwrap().timeline.len(), f.last.load(Ordering::SeqCst));
        assert_eq!(f.inbox.set_ask(&m, &id, ask("오늘 배포할까요?", AskKind::Question)).unwrap(), AskChange::Unchanged);
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.timeline.len(), it.read, f.last.load(Ordering::SeqCst)), (n, true, v));
        // the kind alone is a change
        assert_eq!(f.inbox.set_ask(&m, &id, ask("오늘 배포할까요?", AskKind::Approval)).unwrap(), AskChange::Set);
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.ask_kind, it.read), (Some(AskKind::Approval), false));
        assert_eq!(last(&f, &id).2, "결정 대기(승인): 오늘 배포할까요?");
        // so is the text
        assert_eq!(f.inbox.set_ask(&m, &id, ask("v2 배포 승인", AskKind::Approval)).unwrap(), AskChange::Set);
        assert_eq!(f.inbox.get(&id).unwrap().ask.as_deref(), Some("v2 배포 승인"));
        // off: the question comes back, the three fields go, one note
        f.inbox.mark_read(&id).unwrap();
        assert_eq!(f.inbox.set_ask(&m, &id, None).unwrap(), AskChange::Cleared("v2 배포 승인".into()));
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.ask.clone(), it.ask_kind, it.asked_at.clone(), it.read), (None, None, None, false));
        assert!(!it.awaits_decision());
        assert_eq!(last(&f, &id), (TimelineKind::Note, "billing".into(), "결정 답함(Manager): v2 배포 승인".into()));
        // off again: nothing
        let (n, v) = (it.timeline.len(), f.last.load(Ordering::SeqCst));
        assert_eq!(f.inbox.set_ask(&m, &id, None).unwrap(), AskChange::NotSet);
        assert_eq!((f.inbox.get(&id).unwrap().timeline.len(), f.last.load(Ordering::SeqCst)), (n, v));
        // on again; an item in progress waits too, and the ask is persisted
        f.inbox.set_ask(&m, &id, ask("다시?", AskKind::Question)).unwrap();
        f.inbox.todo_started(&id, "할일").unwrap();
        assert!(f.inbox.get(&id).unwrap().awaits_decision(), "in progress counts");
        let (again, errs) = Inbox::load(f.dir.path().join("inbox"), Arc::new(|_| {}));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(again.get(&id).unwrap(), f.inbox.get(&id).unwrap());
        assert_eq!(f.inbox.set_ask(&m, "nope", None).unwrap_err(), not_found("nope"));
    }

    /// Only the owner Manager sets or clears an ask; a done item refuses both, a close-proposed
    /// one refuses turning it on (it would not count as waiting) — nothing written either way.
    #[test]
    fn only_the_owner_manager_sets_an_ask_and_never_on_a_closing_item() {
        let f = fx();
        let m = mgr();
        let other = caller(Role::Manager, "t-api", "api");
        let disp = caller(Role::Dispatcher, "t-disp", "dispatcher");
        let lead = caller(Role::Lead, "t-billing", "billing-batch-lead");
        let id = f.inbox.post(&m, new_item("x")).unwrap();
        for c in [&other, &disp, &lead] {
            assert!(f.inbox.set_ask(c, &id, ask("x", AskKind::Question)).is_err(), "{c:?}");
            assert!(f.inbox.set_ask(c, &id, None).is_err(), "{c:?}");
        }
        assert!(f.inbox.set_ask(&other, &id, ask("x", AskKind::Question)).unwrap_err().contains("담당"));
        assert!(f.inbox.post(&disp, asked("y", "y?")).is_err(), "only a Manager posts, ask or not");
        assert_eq!(f.inbox.get(&id).unwrap().timeline.len(), 1);
        // close proposed: on is refused (nothing written), off has nothing to do
        f.inbox.propose_close(&m, &id, "끝").unwrap();
        let n = f.inbox.get(&id).unwrap().timeline.len();
        let err = f.inbox.set_ask(&m, &id, ask("x", AskKind::Approval)).unwrap_err();
        assert!(err.contains("종료 제안") && err.contains(&id), "{err}");
        assert_eq!(f.inbox.set_ask(&m, &id, None).unwrap(), AskChange::NotSet);
        let it = f.inbox.get(&id).unwrap();
        assert_eq!((it.timeline.len(), it.ask.clone()), (n, None));
        // a later instruction reopens it: then it can wait again
        f.inbox.todo_started(&id, "다시").unwrap();
        assert_eq!(f.inbox.set_ask(&m, &id, ask("x", AskKind::Question)).unwrap(), AskChange::Set);
        // done: refused both ways
        f.inbox.confirm_done(&id).unwrap();
        assert!(f.inbox.set_ask(&m, &id, ask("y", AskKind::Question)).unwrap_err().contains("완료"));
        assert!(f.inbox.set_ask(&m, &id, None).unwrap_err().contains("완료"));
    }

    /// The question is cleaned like a `need_user` reason; nothing left = no ask. Wire names.
    #[test]
    fn ask_text_is_cleaned_like_a_need_user_reason() {
        assert_eq!(clean_ask("  배포\u{1b}[2J 승인\n어느 쪽?\u{200b} ").as_deref(), Some("배포[2J 승인 어느 쪽?"));
        assert_eq!(clean_ask(" \n\u{7}\t "), None);
        assert_eq!(clean_ask(&"가".repeat(500)).unwrap().chars().count(), crate::workspace::ATTENTION_REASON_MAX);
        assert_eq!((AskKind::parse("question"), AskKind::parse("approval")), (Some(AskKind::Question), Some(AskKind::Approval)));
        assert_eq!(AskKind::parse("승인"), None);
        assert_eq!(serde_json::to_value(AskKind::Approval).unwrap(), serde_json::json!("approval"));
        assert_eq!((AskKind::Question.label(), AskKind::Approval.label()), ("질문", "승인"));
    }

    /// What answers an ask turns it off, recorded 「결정 답함(…)」 just before the action's own
    /// entry (which stays last): the Manager's close proposal, the user's close and 「할일로」 —
    /// each returns the question. A delete removes the record. Adding or starting a todo does
    /// not answer it.
    #[test]
    fn answering_actions_turn_the_ask_off() {
        let f = fx();
        let m = mgr();
        let entries = |id: &str| -> Vec<(TimelineKind, String, String)> {
            f.inbox.get(id).unwrap().timeline.iter().map(|e| (e.kind.clone(), e.who.clone(), e.text.clone())).collect()
        };
        // the Manager's close proposal
        let a = f.inbox.post(&m, asked("a", "a?")).unwrap();
        assert_eq!(f.inbox.propose_close(&m, &a, "끝").unwrap().as_deref(), Some("a?"));
        let it = f.inbox.get(&a).unwrap();
        assert_eq!((it.ask.clone(), it.ask_kind, it.asked_at.clone(), it.state), (None, None, None, ItemState::CloseProposed));
        let tl = entries(&a);
        assert_eq!(tl[2], (TimelineKind::Note, "billing".into(), "결정 답함(종료 제안): a?".into()));
        assert_eq!(tl[3].0, TimelineKind::CloseProposed { opinion: "끝".into() });
        // a retried proposal is still recognised: nothing more
        assert_eq!(f.inbox.propose_close(&m, &a, "끝").unwrap(), None);
        assert_eq!(entries(&a).len(), 4);
        // the user's close
        let b = f.inbox.post(&m, asked("b", "b?")).unwrap();
        assert_eq!(f.inbox.confirm_done_answered(&b).unwrap(), (ItemState::New, Some("b?".into())));
        let tl = entries(&b);
        assert_eq!(tl[2], (TimelineKind::Note, WHO_USER.into(), "결정 답함(종료 확인): b?".into()));
        assert_eq!((tl[3].0.clone(), tl.len()), (TimelineKind::Done, 4));
        assert_eq!(f.inbox.get(&b).unwrap().ask, None);
        // 「할일로」
        let c = f.inbox.post(&m, asked("c", "c?")).unwrap();
        assert_eq!(f.inbox.request_todo(&c, "할일").unwrap().as_deref(), Some("c?"));
        let it = f.inbox.get(&c).unwrap();
        assert_eq!((it.ask.clone(), it.state), (None, ItemState::New));
        let tl = entries(&c);
        assert_eq!(tl[2], (TimelineKind::Note, WHO_USER.into(), "결정 답함(할일로): c?".into()));
        assert_eq!((tl[3].0.clone(), tl.len()), (TimelineKind::TodoRequested, 4));
        // without an ask: nothing extra recorded, nothing returned
        let d = f.inbox.post(&m, new_item("d")).unwrap();
        assert_eq!(f.inbox.request_todo(&d, "x").unwrap(), None);
        assert_eq!(f.inbox.propose_close(&m, &d, "끝").unwrap(), None);
        assert_eq!(f.inbox.confirm_done_answered(&d).unwrap(), (ItemState::CloseProposed, None));
        assert!(entries(&d).iter().all(|e| e.0 != TimelineKind::Note), "{:?}", entries(&d));
        // delete: the record (with its ask) is gone, nothing waits any more
        let e = f.inbox.post(&m, asked("e", "e?")).unwrap();
        assert_eq!(f.inbox.delete(&e).unwrap().ask.as_deref(), Some("e?"));
        assert!(f.inbox.list(true).items.iter().all(|i| !i.awaits_decision()));
        // a todo added or started does not answer it
        let g = f.inbox.post(&m, asked("g", "g?")).unwrap();
        f.inbox.todo_added(&g, "t", "").unwrap();
        f.inbox.todo_started(&g, "t").unwrap();
        let it = f.inbox.get(&g).unwrap();
        assert_eq!((it.ask.as_deref(), it.state), (Some("g?"), ItemState::InProgress));
        assert!(it.awaits_decision());
    }

    /// The ask fields are in the file only while set, camelCase like the other fields.
    #[test]
    fn ask_fields_are_written_only_while_set() {
        let f = fx();
        let m = mgr();
        let file = |id: &str| -> serde_json::Value {
            let p = f.dir.path().join("inbox").join(format!("{id}.json"));
            serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
        };
        let plain = f.inbox.post(&m, new_item("p")).unwrap();
        let v = file(&plain);
        for k in ["ask", "askKind", "askedAt"] {
            assert!(v.get(k).is_none(), "{k}: {v}");
        }
        let q = f.inbox.post(&m, NewItem { ask: ask("승인해 주세요", AskKind::Approval), ..new_item("q") }).unwrap();
        let v = file(&q);
        assert_eq!((&v["ask"], &v["askKind"]), (&serde_json::json!("승인해 주세요"), &serde_json::json!("approval")));
        assert!(v["askedAt"].as_str().is_some_and(|s| DateTime::parse_from_rfc3339(s).is_ok()), "{v}");
        assert!(v.get("ask_kind").is_none() && v.get("asked_at").is_none(), "{v}");
        f.inbox.set_ask(&m, &q, None).unwrap();
        let v = file(&q);
        for k in ["ask", "askKind", "askedAt"] {
            assert!(v.get(k).is_none(), "{k}: {v}");
        }
    }

    /// The installed (older) app reads a file with an ask — it has no unknown-field refusal and
    /// the notes are the old `note` kind — and, if it rewrites the item, the three fields are
    /// dropped: this build then reads the item as not waiting, history kept. `OldItem` is the
    /// item exactly as c2c0673 (the build before 결정 대기) knew it.
    #[test]
    fn an_old_build_reads_an_asked_item_and_its_rewrite_drops_the_ask() {
        #[derive(Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        #[allow(dead_code)]
        struct OldItem {
            id: String,
            owner_name: String,
            #[serde(default, skip_serializing)]
            owner_tab: Option<TabId>,
            title: String,
            check: Vec<String>,
            risk: Vec<String>,
            source: String,
            #[serde(default)]
            refs: Vec<String>,
            state: ItemState,
            read: bool,
            #[serde(default)]
            issue: Option<String>,
            #[serde(default)]
            issue_path: Option<PathBuf>,
            created: String,
            timeline: Vec<TimelineEntry>,
        }
        let f = fx();
        let m = mgr();
        let id = f.inbox.post(&m, asked("x", "배포할까요?")).unwrap();
        f.inbox.set_ask(&m, &id, ask("v2 배포 승인", AskKind::Approval)).unwrap();
        let dir = f.dir.path().join("inbox");
        let path = dir.join(format!("{id}.json"));
        let old: OldItem = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).expect("the old build reads it");
        assert_eq!(old.timeline.len(), 3);
        // the old build rewrites it (e.g. the user marks it read there)
        std::fs::write(&path, serde_json::to_vec_pretty(&old).unwrap()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("\"ask"), "{text}");
        let (again, errs) = Inbox::load(dir, Arc::new(|_| {}));
        assert!(errs.is_empty(), "{errs:?}");
        let it = again.get(&id).unwrap();
        assert_eq!((it.ask.clone(), it.ask_kind, it.asked_at.clone()), (None, None, None));
        assert!(!it.awaits_decision(), "not waiting for a decision any more");
        assert_eq!(it.timeline.len(), 3, "the history stays");
        assert_eq!(it.timeline[2].text, "결정 대기(승인): v2 배포 승인");
    }

    /// A retried post is recognised only with the same ask (text and kind) too; the first
    /// call says the item is new, the retry that it is not.
    #[test]
    fn a_retried_post_matches_its_ask_too() {
        let f = fx();
        let m = mgr();
        let (a, new) = f.inbox.post_new(&m, asked("x", "q?")).unwrap();
        assert!(new);
        assert_eq!(f.inbox.post_new(&m, asked("x", "q?")).unwrap(), (a.clone(), false), "identical retry");
        let (b, new) = f.inbox.post_new(&m, NewItem { ask: ask("q?", AskKind::Approval), ..new_item("x") }).unwrap();
        assert!(new && b != a, "another kind is another post");
        let (c, new) = f.inbox.post_new(&m, new_item("x")).unwrap();
        assert!(new && c != a && c != b, "no ask is another post");
        assert_eq!(f.inbox.post_new(&m, new_item("x")).unwrap(), (c, false));
    }
}
