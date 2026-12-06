//! Per-pane session status for the work-status dashboard (③, dashboard spec §2) and the tab
//! status icons (plan 261202_탭상태아이콘): fed by the role sessions' hooks — SessionStart
//! (idle, transcript path), UserPromptSubmit (busy, last prompt), Stop (idle, last reply),
//! StopFailure (idle, API error) and PreToolUse / PostToolUse of the question window
//! (`AskUserQuestion`: asking). Hooks reach the app only from role panes, so only they have
//! entries. The board wraps the bridge/attention handlers of the same events: those run first,
//! unchanged, then the entry is updated. Esc (ending a turn, closing a window) sends no hook:
//! the session-file poll corrects a role pane's entry from its `~/.claude/sessions` file when
//! that is newer than the last hook ([`poll_session_files`]).
//!
//! **Generations** (as in the bridge): a hook belongs to the pane's current PTY generation (its
//! token is the latest spawn's); none (no process) = ignored. A hook of a newer generation, or
//! any SessionStart, starts a fresh entry, and [`panes`] leaves out entries of an older
//! generation (a restarted pane shows nothing until its new session reports). The launcher's
//! removal path drops the entry with the pane.
//!
//! The board lock is a leaf: nothing else is taken while it is held.

use crate::control::{Caller, HookRouter};
use crate::nightly::Phase;
use crate::workspace::PaneId;
use crate::AppState;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Characters kept of a prompt / reply.
pub const SNIPPET_MAX: usize = 200;
/// Start of a peer or app message as UserPromptSubmit reports it (spikes.md P1).
const PEER_PREFIX: &str = "<cross-session-message";
/// `asking` of the question window ([`HookKind::Ask`]); `: <first question>` follows when the
/// tool input has one.
pub const QUESTION_LABEL: &str = "선택지 질문";
/// Characters of the first question kept after [`QUESTION_LABEL`] (one line, then `…`).
pub const QUESTION_SHOW: usize = 60;
/// `error` of a StopFailure without a readable `error` value.
pub const UNKNOWN_ERROR: &str = "알 수 없음";
/// `asking` of an MCP server's input request (Notification `elicitation_dialog` /
/// `elicitation_url_dialog`).
pub const MCP_INPUT_LABEL: &str = "MCP 입력 요청";
/// `asking` from a role pane's session file (`waiting` / `input needed`) when no hook set one.
pub const INPUT_LABEL: &str = "입력 대기";

/// Where an entry's `asking` came from — which hooks end it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskFrom {
    /// The question window (`AskUserQuestion` PreToolUse): its PostToolUse, or the end of the
    /// turn (Stop / StopFailure — closing it with Esc sends no hook), ends it.
    Window,
    /// An MCP server's input dialog (elicitation): its `elicitation_complete` /
    /// `elicitation_response` Notification, or the end of the turn, ends it.
    Mcp,
    /// `need_user(reason)`: usually "ask, then Stop" — only the answer (the next prompt, the
    /// user's or a peer/app message) ends it.
    User,
}

/// One pane's status (wire shape: `{idle, lastPrompt, lastReply, contextTokens, updatedAt,
/// model, asking?, error?}` — `asking` / `error` only when set).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardEntry {
    /// Stop seen and no prompt since.
    pub idle: bool,
    /// First [`SNIPPET_MAX`] characters of the last prompt; a peer message as "메시지: <name>".
    pub last_prompt: Option<String>,
    /// First [`SNIPPET_MAX`] characters of the last assistant message (Stop).
    pub last_reply: Option<String>,
    /// Context size from the transcript tail's last usage, read on Stop ([`Board::context_for`]).
    pub context_tokens: Option<u64>,
    /// Epoch milliseconds of the last hook.
    pub updated_at: u64,
    /// PTY generation the entry belongs to.
    #[serde(skip)]
    pub gen: u64,
    /// The session's transcript (`transcript_path` of its hooks).
    #[serde(skip)]
    pub transcript: Option<PathBuf>,
    /// The session's id (`session_id` of SessionStart; D3a — kept in the app, not on the wire).
    #[serde(skip)]
    pub session_id: Option<String>,
    /// Model of the session: SessionStart's `model`, then the transcript's last assistant model.
    pub model: Option<String>,
    /// Made by the session-file poll (a plain pane), not by hooks.
    #[serde(skip)]
    pub polled: bool,
    /// What the session waits for the user to answer (tab status ?): the question window's
    /// "선택지 질문: …", need_user's reason, or [`MCP_INPUT_LABEL`]. None = not asking.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asking: Option<String>,
    /// Where `asking` came from (set with it).
    #[serde(skip)]
    pub asking_from: Option<AskFrom>,
    /// The API error that ended the last turn (StopFailure's `error`, tab status ⚠); the next
    /// prompt or a new session clears it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Epoch milliseconds of the last hook (or need_user) — what a role pane's session file must
    /// be newer than to correct the entry ([`Board::correct_from_file`]).
    #[serde(skip)]
    pub hook_at: u64,
}

impl BoardEntry {
    fn fresh(gen: u64) -> Self {
        BoardEntry {
            idle: false,
            last_prompt: None,
            last_reply: None,
            context_tokens: None,
            updated_at: 0,
            gen,
            transcript: None,
            session_id: None,
            model: None,
            polled: false,
            asking: None,
            asking_from: None,
            error: None,
            hook_at: 0,
        }
    }

    fn ask(&mut self, from: AskFrom, text: String) {
        self.asking = Some(text);
        self.asking_from = Some(from);
    }

    /// End the asking if it came from one of `from`.
    fn end_asking(&mut self, from: &[AskFrom]) {
        if self.asking_from.is_some_and(|f| from.contains(&f)) {
            self.asking = None;
            self.asking_from = None;
        }
    }
}

/// Which hook updates an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookKind {
    SessionStart,
    Prompt,
    Stop,
    /// StopFailure: an API error ended the turn.
    Failure,
    /// PreToolUse of the question window.
    Ask,
    /// PostToolUse of the question window (answered).
    Answered,
    /// Notification: an MCP server's input dialog opened.
    Elicit,
    /// Notification: that dialog was answered / closed.
    ElicitDone,
    /// `need_user` (not a hook: [`ask_user`]); stdin `{"reason": …}`.
    NeedUser,
}

/// Entries per pane (`AppState::board`; leaf lock).
#[derive(Default)]
pub struct Board {
    inner: Mutex<HashMap<PaneId, BoardEntry>>,
    /// Context sizes per transcript ([`Board::context_for`]; leaf lock).
    ctx: Mutex<HashMap<PathBuf, CtxCached>>,
}

impl Board {
    /// The pane's entry, whatever its generation.
    pub fn get(&self, pane: &str) -> Option<BoardEntry> {
        self.inner.lock().unwrap().get(pane).cloned()
    }

    /// The pane left the model.
    pub fn forget(&self, pane: &str) {
        self.inner.lock().unwrap().remove(pane);
    }

    /// Apply hook `kind` of generation `gen` (its `stdin` JSON) at `now_ms`.
    pub fn apply(&self, pane: &str, gen: u64, kind: HookKind, stdin: &Value, now_ms: u64) {
        let text = |key: &str| stdin.get(key).and_then(Value::as_str);
        let mut g = self.inner.lock().unwrap();
        let e = g.entry(pane.to_string()).or_insert_with(|| BoardEntry::fresh(gen));
        // the session's idle state, for a compaction (same generation only)
        let kept_idle = (e.gen == gen).then_some(e.idle);
        if kind == HookKind::SessionStart || e.gen != gen {
            *e = BoardEntry::fresh(gen);
        }
        if let Some(t) = text("transcript_path").filter(|t| !t.is_empty()) {
            e.transcript = Some(PathBuf::from(t));
        }
        if let Some(id) = text("session_id").filter(|t| !t.is_empty()) {
            e.session_id = Some(id.to_string());
        }
        match kind {
            HookKind::SessionStart => {
                // a new / resumed / cleared / forked session waits for its first prompt (a role
                // pane's start prompt follows at once); a compaction happens inside the
                // session's life (mid-turn, or /compact) and keeps its state
                e.idle = if text("source") == Some("compact") { kept_idle.unwrap_or(false) } else { true };
                if let Some(m) = text("model").filter(|t| !t.is_empty()) {
                    e.model = Some(m.to_string());
                }
            }
            HookKind::Prompt => {
                e.idle = false;
                e.last_prompt = text("prompt").map(summarize_prompt);
                e.asking = None;
                e.asking_from = None;
                e.error = None;
            }
            HookKind::Stop => {
                e.idle = true;
                if let Some(r) = text("last_assistant_message") {
                    e.last_reply = Some(snippet(r));
                }
                e.end_asking(&[AskFrom::Window, AskFrom::Mcp]);
            }
            HookKind::Failure => {
                e.idle = true;
                let err = text("error").map(snippet).filter(|t| !t.is_empty());
                e.error = Some(err.unwrap_or_else(|| UNKNOWN_ERROR.to_string()));
                e.end_asking(&[AskFrom::Window, AskFrom::Mcp]);
            }
            HookKind::Ask => e.ask(AskFrom::Window, question_label(stdin)),
            HookKind::Answered => e.end_asking(&[AskFrom::Window]),
            HookKind::Elicit => e.ask(AskFrom::Mcp, MCP_INPUT_LABEL.to_string()),
            HookKind::ElicitDone => e.end_asking(&[AskFrom::Mcp]),
            HookKind::NeedUser => {
                if let Some(r) = text("reason").filter(|t| !t.is_empty()) {
                    e.ask(AskFrom::User, r.to_string());
                }
            }
        }
        e.updated_at = now_ms;
        e.hook_at = now_ms;
    }

    /// A role pane's session file `f` for generation `gen` (manual checks 1-3): followed only
    /// when its `statusUpdatedAt` is newer than the entry's last hook, and only for a hook
    /// entry of that generation. `idle` → idle, the window's / MCP asking ends (Esc sends no
    /// hook); `busy` → busy, the window's asking ends (answered — the file is busy before
    /// PostToolUse; approved permission: no hook at all); `waiting` + `input needed` →
    /// [`INPUT_LABEL`] unless something is asked already; `permission prompt` and anything else
    /// → nothing (the Notification path). Whether the entry changed.
    fn correct_from_file(&self, pane: &str, gen: u64, f: &SessionFile) -> bool {
        let Some(at) = f.status_at else { return false };
        let mut g = self.inner.lock().unwrap();
        let Some(e) = g.get_mut(pane).filter(|e| e.gen == gen && !e.polled && at > e.hook_at) else { return false };
        let before = e.clone();
        match (f.status.as_deref(), f.waiting_for.as_deref()) {
            (Some("idle"), _) => {
                e.idle = true;
                e.end_asking(&[AskFrom::Window, AskFrom::Mcp]);
            }
            (Some("busy"), _) => {
                e.idle = false;
                e.end_asking(&[AskFrom::Window]);
            }
            (Some("waiting"), Some("input needed")) if e.asking.is_none() => e.ask(AskFrom::Window, INPUT_LABEL.to_string()),
            _ => {}
        }
        if *e == before {
            return false;
        }
        e.updated_at = at;
        true
    }

    /// A plain pane's polled entry: store `next` (or remove the old polled entry for `None`);
    /// whether anything but the time changed.
    fn set_polled(&self, pane: &str, next: Option<BoardEntry>, now_ms: u64) -> bool {
        let mut g = self.inner.lock().unwrap();
        match next {
            None => g.get(pane).is_some_and(|e| e.polled) && g.remove(pane).is_some(),
            Some(mut n) => {
                if g.get(pane).is_some_and(|old| BoardEntry { updated_at: 0, ..old.clone() } == n) {
                    return false;
                }
                n.updated_at = now_ms;
                g.insert(pane.to_string(), n);
                true
            }
        }
    }

    /// Remove polled entries of panes not in `keep`; whether any went.
    fn drop_polled_except(&self, keep: &std::collections::HashSet<&PaneId>) -> bool {
        let mut g = self.inner.lock().unwrap();
        let before = g.len();
        g.retain(|pane, e| !e.polled || keep.contains(pane));
        g.len() != before
    }

    fn all(&self) -> Vec<(PaneId, BoardEntry)> {
        self.inner.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }
}

/// Register the board's handlers; call after `bridge::register_hooks` and
/// `attention::register_hooks` (each runs the handler it replaces first).
pub fn register_hooks(hooks: &HookRouter) {
    hooks.register("SessionStart", on_session_start);
    hooks.register("UserPromptSubmit", on_prompt_submit);
    hooks.register("Stop", on_stop);
    hooks.register("StopFailure", on_stop_failure);
    hooks.register("PreToolUse", on_pre_tool_use);
    hooks.register("PostToolUse", on_post_tool_use);
    hooks.register("Notification", on_notification);
}

/// SessionStart: attention (which runs the bridge's) first, then a fresh entry.
pub fn on_session_start(state: &AppState, caller: &Caller, body: &Value) {
    crate::attention::on_session_start(state, caller, body);
    note(state, caller, body, HookKind::SessionStart);
}

/// UserPromptSubmit: the bridge first, then the last prompt.
pub fn on_prompt_submit(state: &AppState, caller: &Caller, body: &Value) {
    crate::bridge::on_prompt_submit(state, caller, body);
    note(state, caller, body, HookKind::Prompt);
}

/// Stop: the bridge first, then idle and the last reply.
pub fn on_stop(state: &AppState, caller: &Caller, body: &Value) {
    crate::bridge::on_stop(state, caller, body);
    note(state, caller, body, HookKind::Stop);
}

/// StopFailure (an API error ended the turn): the debug logger it replaces, then idle with the
/// error. (The bridge does not take it as idle: it only knows Stop.)
pub fn on_stop_failure(state: &AppState, caller: &Caller, body: &Value) {
    crate::control::log_hook(state, caller, body);
    note(state, caller, body, HookKind::Failure);
}

/// PreToolUse: the debug logger, then the question window's asking. Only `AskUserQuestion`
/// (the settings' matcher); another tool's call changes nothing.
pub fn on_pre_tool_use(state: &AppState, caller: &Caller, body: &Value) {
    crate::control::log_hook(state, caller, body);
    if is_question_tool(body) {
        note(state, caller, body, HookKind::Ask);
    }
}

/// PostToolUse: the debug logger, then the question window was answered (as PreToolUse).
pub fn on_post_tool_use(state: &AppState, caller: &Caller, body: &Value) {
    crate::control::log_hook(state, caller, body);
    if is_question_tool(body) {
        note(state, caller, body, HookKind::Answered);
    }
}

/// Notification: attention's handler first, then an MCP server's input dialog (asking, an
/// icon only) or its end. Other notifications leave the board alone.
pub fn on_notification(state: &AppState, caller: &Caller, body: &Value) {
    crate::attention::on_notification(state, caller, body);
    let kind = match body.pointer("/stdin/notification_type").and_then(Value::as_str) {
        Some("elicitation_dialog" | "elicitation_url_dialog") => HookKind::Elicit,
        Some("elicitation_complete" | "elicitation_response") => HookKind::ElicitDone,
        _ => return,
    };
    note(state, caller, body, kind);
}

/// need_user's question (`attention::raise_question`): asking = `reason` (already cleaned)
/// for the pane's current generation. No process: nothing.
pub fn ask_user(state: &AppState, pane: &str, reason: &str) {
    let Some(gen) = state.pty.current_gen(pane) else { return };
    state.board.apply(pane, gen, HookKind::NeedUser, &serde_json::json!({ "reason": reason }), now_ms());
    state.ui.board_changed();
}

/// Whether the pane's current session has its question window open (`attention`'s
/// permission_prompt check). The board lock, then the PtyManager `panes` map, one at a time.
pub fn question_window_open(state: &AppState, pane: &str) -> bool {
    let Some(e) = state.board.get(pane) else { return false };
    e.asking_from == Some(AskFrom::Window) && state.pty.current_gen(pane) == Some(e.gen)
}

fn is_question_tool(body: &Value) -> bool {
    body.pointer("/stdin/tool_name").and_then(Value::as_str) == Some(crate::agentcfg::QUESTION_TOOL)
}

/// The question window's asking: [`QUESTION_LABEL`], then its first question on one line
/// (first [`QUESTION_SHOW`] characters, `…` when cut).
fn question_label(stdin: &Value) -> String {
    let q = stdin.pointer("/tool_input/questions/0/question").and_then(Value::as_str).unwrap_or_default();
    let q = q.split_whitespace().collect::<Vec<_>>().join(" ");
    if q.is_empty() {
        return QUESTION_LABEL.to_string();
    }
    let mut shown: String = q.chars().take(QUESTION_SHOW).collect();
    if q.chars().count() > QUESTION_SHOW {
        shown.push('…');
    }
    format!("{QUESTION_LABEL}: {shown}")
}

fn note(state: &AppState, caller: &Caller, body: &Value, kind: HookKind) {
    let Some(gen) = state.pty.current_gen(&caller.pane) else { return }; // no process
    let stdin = body.get("stdin").unwrap_or(&Value::Null);
    state.board.apply(&caller.pane, gen, kind, stdin, now_ms());
    // the turn ended: its context size, from the transcript tail (no board lock held while reading)
    if kind == HookKind::Stop {
        if let Some(t) = state.board.get(&caller.pane).and_then(|e| e.transcript) {
            let info = state.board.transcript_for(&t);
            state.board.set_transcript_fields(&caller.pane, gen, info);
        }
    }
    state.ui.board_changed();
}

/// Entries of the panes' current generations (the board lock, then the PtyManager `panes`
/// map, one at a time).
pub fn panes(state: &AppState) -> BTreeMap<PaneId, BoardEntry> {
    state.board.all().into_iter().filter(|(pane, e)| state.pty.current_gen(pane) == Some(e.gen)).collect()
}

/// A prompt for display: a peer/app message → "메시지: <from-name>" (its body can be long and
/// is not the user's words), anything else its first [`SNIPPET_MAX`] characters.
pub(crate) fn summarize_prompt(p: &str) -> String {
    let t = p.trim_start();
    if let Some(rest) = t.strip_prefix(PEER_PREFIX) {
        let tag = rest.split('>').next().unwrap_or_default();
        let from = tag.split("from-name=\"").nth(1).and_then(|s| s.split('"').next()).filter(|s| !s.is_empty());
        return snippet(&format!("메시지: {}", from.unwrap_or("?")));
    }
    snippet(p)
}

fn snippet(s: &str) -> String {
    s.trim().chars().take(SNIPPET_MAX).collect()
}

// ───────── context size ─────────

/// Bytes read from the end of a transcript (as session-board did): the last turn is near the end.
pub const TAIL_BYTES: u64 = 512 * 1024;
/// Transcripts remembered by the context cache (sessions restart nightly: old paths go away).
const CTX_CACHE_MAX: usize = 64;

/// The session's context size from its transcript (`path`): the `usage` of the last assistant
/// message in the tail — input + cache-read + cache-creation tokens, i.e. what the next turn
/// sends. `None` without a readable file or usage in the tail.
/// What the dashboard reads from a transcript's tail (session-board's reading, see
/// [`transcript_info_of`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TranscriptInfo {
    /// The last assistant `usage`: input + cache-read + cache-creation tokens.
    pub context_tokens: Option<u64>,
    /// `message.model` of that same assistant record.
    pub model: Option<String>,
    /// The last `last-prompt` record's `lastPrompt`, else the last user message with plain
    /// text content (tool results are not prompts); summarized like hook prompts.
    pub last_prompt: Option<String>,
    /// The last assistant text block (trimmed, first [`SNIPPET_MAX`] characters).
    pub last_reply: Option<String>,
}

/// Read the last [`TAIL_BYTES`] of a transcript (`None` if unreadable) and pick, walking back
/// from the end, the fields of [`TranscriptInfo`]. Unparsable lines are skipped; the first line
/// of a cut tail is dropped.
pub(crate) fn transcript_info_of(path: &Path) -> Option<TranscriptInfo> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let start = f.metadata().ok()?.len().saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let skip = usize::from(start > 0); // the first line of a tail is cut
    let mut info = TranscriptInfo::default();
    let (mut usage_seen, mut prompt_from_record) = (false, false);
    for line in text.lines().skip(skip).collect::<Vec<_>>().into_iter().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        match v.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                let m = v.get("message");
                if !usage_seen {
                    if let Some(u) = m.and_then(|m| m.get("usage")) {
                        let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
                        info.context_tokens = Some(n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens"));
                        info.model = m.and_then(|m| m.get("model")).and_then(Value::as_str).map(str::to_string);
                        usage_seen = true;
                    }
                }
                if info.last_reply.is_none() {
                    let blocks = m.and_then(|m| m.get("content")).and_then(Value::as_array);
                    let text = blocks.into_iter().flatten().find_map(|b| {
                        (b.get("type").and_then(Value::as_str) == Some("text"))
                            .then(|| b.get("text").and_then(Value::as_str))
                            .flatten()
                            .filter(|t| !t.trim().is_empty())
                    });
                    info.last_reply = text.map(snippet);
                }
            }
            Some("last-prompt") if !prompt_from_record => {
                if let Some(p) = v.get("lastPrompt").and_then(Value::as_str) {
                    info.last_prompt = Some(summarize_prompt(p));
                    prompt_from_record = true;
                }
            }
            Some("user") if info.last_prompt.is_none() => {
                if let Some(p) = v.pointer("/message/content").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                    info.last_prompt = Some(summarize_prompt(p));
                }
            }
            _ => {}
        }
        if usage_seen && info.last_reply.is_some() && prompt_from_record {
            break;
        }
    }
    Some(info)
}

/// Context size only (see [`transcript_info_of`]).
#[cfg(test)]
pub(crate) fn context_tokens_of(path: &Path) -> Option<u64> {
    transcript_info_of(path)?.context_tokens
}

/// A transcript's context size as of its (mtime, size).
struct CtxCached {
    mtime: SystemTime,
    size: u64,
    info: Option<TranscriptInfo>,
}

impl Board {
    /// [`transcript_info_of`], cached by (path, mtime, size): an unchanged transcript is not read
    /// again. The cache lock is a leaf held across the tail read.
    pub(crate) fn transcript_for(&self, path: &Path) -> Option<TranscriptInfo> {
        let meta = std::fs::metadata(path).ok()?;
        let (mtime, size) = (meta.modified().ok()?, meta.len());
        let mut cache = self.ctx.lock().unwrap();
        if let Some(c) = cache.get(path).filter(|c| c.mtime == mtime && c.size == size) {
            return c.info.clone();
        }
        let info = transcript_info_of(path);
        if cache.len() >= CTX_CACHE_MAX {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), CtxCached { mtime, size, info: info.clone() });
        info
    }

    /// The cached context size ([`Board::transcript_for`]).
    pub fn context_for(&self, path: &Path) -> Option<u64> {
        self.transcript_for(path)?.context_tokens
    }

    /// Set the pane's context size and model from its transcript, if its entry is still
    /// generation `gen` (a missing model keeps the one SessionStart reported).
    fn set_transcript_fields(&self, pane: &str, gen: u64, info: Option<TranscriptInfo>) {
        if let Some(e) = self.inner.lock().unwrap().get_mut(pane).filter(|e| e.gen == gen) {
            let info = info.unwrap_or_default();
            e.context_tokens = info.context_tokens;
            if info.model.is_some() {
                e.model = info.model;
            }
        }
    }
}

// ───────── board_status ─────────

/// Event emitted after a hook was applied and after the nightly state changed (no payload);
/// the frontend then calls `board_status`.
pub const BOARD_CHANGED: &str = "board-changed";

/// `board_status().nightly`: `{lastRun: "YYYY-MM-DD"|null, phase, pending, held}`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NightlyStatus {
    pub last_run: Option<String>,
    /// `idle` | `notifying` | `waiting` | `restarting`.
    pub phase: &'static str,
    /// Targets that have not called `handoff_done` yet (waiting phase).
    pub pending: Vec<PaneId>,
    /// Panes whose restart waits for the user to stop typing.
    pub held: Vec<PaneId>,
}

/// The `board_status` reply (IPC contract of the dashboard plan).
#[derive(Debug, Serialize)]
pub struct BoardStatus {
    pub panes: BTreeMap<PaneId, BoardEntry>,
    pub nightly: NightlyStatus,
    /// The sidebar's 「하는 일」 from the terminal title, per terminal pane that has one
    /// ([`titles`]).
    pub titles: BTreeMap<PaneId, String>,
    /// The Claude theme each Claude pane's current generation started with ([`claude_themes`]):
    /// the screen raises the contrast of one that no longer matches its terminal.
    #[serde(rename = "claudeThemes")]
    pub claude_themes: BTreeMap<PaneId, crate::termtheme::TermTheme>,
}

/// Panes of their current generation, plus the nightly machine's view (board lock, PtyManager
/// `panes` map, nightly machine lock — one at a time).
pub fn status(state: &AppState) -> BoardStatus {
    let (last_run, phase, held) = state.nightly.view();
    let (name, pending) = match phase {
        Phase::Idle => ("idle", Vec::new()),
        Phase::Notifying => ("notifying", Vec::new()),
        Phase::Waiting { pending, .. } => ("waiting", pending.into_iter().collect()),
        Phase::Restarting => ("restarting", Vec::new()),
    };
    BoardStatus {
        panes: panes(state),
        nightly: NightlyStatus { last_run: last_run.map(|d| d.format("%Y-%m-%d").to_string()), phase: name, pending, held },
        titles: titles(state),
        claude_themes: claude_themes(state),
    }
}

/// Panes whose current generation the app started with a Claude theme (`termtheme`, plan 261202
/// 상태바버튼 §5). `ws`, then the PtyManager `panes` map, then the theme lock — one at a time.
pub fn claude_themes(state: &AppState) -> BTreeMap<PaneId, crate::termtheme::TermTheme> {
    let ids: Vec<PaneId> = state.ws.lock().unwrap().panes.values().filter(|p| !p.kind.is_applet()).map(|p| p.id.clone()).collect();
    ids.into_iter()
        .filter_map(|id| {
            let gen = state.pty.current_gen(&id)?;
            let t = state.term_theme.launched(&id, gen)?;
            Some((id, t))
        })
        .collect()
}

/// Terminal panes' titles of their current generation, without the ones that only repeat the
/// pane's name or session name ([`crate::title::shown`]). `ws`, then the PtyManager `panes`
/// map, then the titles lock — one at a time.
pub fn titles(state: &AppState) -> BTreeMap<PaneId, String> {
    let names: Vec<(PaneId, String, Option<String>)> = {
        let ws = state.ws.lock().unwrap();
        ws.panes.values().filter(|p| !p.kind.is_applet()).map(|p| (p.id.clone(), p.name.clone(), p.session_name.clone())).collect()
    };
    names
        .into_iter()
        .filter_map(|(id, name, session)| {
            let gen = state.pty.current_gen(&id)?;
            let t = crate::title::shown(state.titles.get(&id, gen), &name, session.as_deref())?;
            Some((id, t))
        })
        .collect()
}

// ───────── plain claude panes: their own session files (D3b) ─────────
//
// A pane started without a role gets no hooks. If it runs Claude Code — started by its profile
// (the PTY child is claude) or typed into its shell (a descendant is) — Claude Code's own
// session file `~/.claude/sessions/<pid>.json` names the session, and its transcript gives the
// rest. Only pids of the pane's own process tree are looked up: no other session file is ever
// opened, and the folder is never listed (AgentBoard shows its own panes only). Fields: pid,
// sessionId, cwd, status idle|busy, procStart — checked against this PC's real session files;
// procStart equals the process creation time (GetProcessTimes FILETIME), measured.

/// Interval of [`start_session_poll`].
pub const SESSION_POLL: std::time::Duration = std::time::Duration::from_secs(3);

/// Where Claude Code keeps live sessions and transcripts.
pub struct SessionDirs {
    pub sessions: PathBuf,
    pub projects: PathBuf,
}

impl SessionDirs {
    /// `~/.claude/sessions` and `~/.claude/projects`.
    pub fn home() -> Option<SessionDirs> {
        let c = dirs::home_dir()?.join(".claude");
        Some(SessionDirs { sessions: c.join("sessions"), projects: c.join("projects") })
    }
}

/// The part of `sessions/<pid>.json` the board uses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SessionFile {
    pub pid: u32,
    pub session_id: String,
    pub cwd: String,
    /// `status`: `idle` → true, `busy` → false, anything else unknown.
    pub idle: Option<bool>,
    /// `status` as written (`idle` · `busy` · `waiting`; absent the first ~0.4 s).
    pub status: Option<String>,
    /// `waitingFor` while `waiting`: `input needed` (question window) or `permission prompt`.
    pub waiting_for: Option<String>,
    /// `statusUpdatedAt`: epoch milliseconds of the last status change.
    pub status_at: Option<u64>,
    /// `procStart` as text (the process creation FILETIME; a number or a string).
    pub proc_start: Option<String>,
}

/// `<dir>/<pid>.json`, if it exists, parses, names a session and describes process `pid`.
pub(crate) fn read_session_file(dir: &Path, pid: u32) -> Option<SessionFile> {
    let text = std::fs::read_to_string(dir.join(format!("{pid}.json"))).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    if v.get("pid").and_then(Value::as_u64) != Some(u64::from(pid)) {
        return None;
    }
    let session_id = v.get("sessionId").and_then(Value::as_str).filter(|s| !s.is_empty())?.to_string();
    let cwd = v.get("cwd").and_then(Value::as_str).unwrap_or_default().to_string();
    let status = v.get("status").and_then(Value::as_str).map(str::to_string);
    let idle = match status.as_deref() {
        Some("idle") => Some(true),
        Some("busy") => Some(false),
        _ => None,
    };
    let waiting_for = v.get("waitingFor").and_then(Value::as_str).map(str::to_string);
    let status_at = v.get("statusUpdatedAt").and_then(|t| t.as_u64().or_else(|| t.as_f64().map(|f| f as u64)));
    let proc_start = match v.get("procStart") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    Some(SessionFile { pid, session_id, cwd, idle, status, waiting_for, status_at, proc_start })
}

/// A session's transcript: `<projects>/<slug>/<id>.jsonl`, where the slug is the cwd with every
/// char that is not an ASCII letter or digit as '-' (Hangul, '.', '_', spaces too — as the
/// folders in ~/.claude/projects show). 「추정」 Claude Code may shorten very long slugs; that
/// rule is not checked, such a pane just shows no transcript details.
pub(crate) fn transcript_path(projects: &Path, cwd: &str, id: &str) -> PathBuf {
    let slug: String = cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    projects.join(slug).join(format!("{id}.jsonl"))
}

/// The first of `pids` (the pane's process tree, root first) with a session file of its own: a
/// file whose `procStart` differs from the live process's creation time was left by an earlier
/// process with the same id and is skipped.
pub(crate) fn session_for(dirs: &SessionDirs, pids: &[u32], created: &dyn Fn(u32) -> Option<u64>) -> Option<SessionFile> {
    pids.iter().find_map(|&pid| {
        let f = read_session_file(&dirs.sessions, pid)?;
        match (&f.proc_start, created(pid)) {
            (Some(s), Some(c)) if *s != c.to_string() => None,
            _ => Some(f),
        }
    })
}

/// Running terminal panes without a role (`roles` false) or with one (true), with their
/// generation and PTY child pid (`ws`, then the PtyManager `panes` map, one at a time).
fn running_panes(state: &AppState, roles: bool) -> Vec<(PaneId, u64, u32)> {
    let ids: Vec<PaneId> = {
        let ws = state.ws.lock().unwrap();
        ws.panes
            .values()
            .filter(|p| p.role.is_some() == roles && !p.kind.is_applet() && p.status == crate::workspace::PaneStatus::Running)
            .map(|p| p.id.clone())
            .collect()
    };
    ids.into_iter().filter_map(|id| Some((id.clone(), state.pty.current_gen(&id)?, state.pty.pid(&id)?))).collect()
}

/// One round for the plain panes: each pane's entry follows its session file (none → no entry)
/// and transcript (cached by mtime/size). Entries of panes that stopped being plain running
/// panes go too. Role panes keep their hook entries; their session file only corrects them
/// ([`Board::correct_from_file`]: Esc sends no hook). `board-changed` once if anything
/// changed; returns whether it did.
/// `tree`/`created`: [`crate::proctree`] in the app, fakes in tests.
pub fn poll_session_files(
    state: &AppState,
    dirs: &SessionDirs,
    tree: &dyn Fn(u32) -> Vec<u32>,
    created: &dyn Fn(u32) -> Option<u64>,
) -> bool {
    let candidates = running_panes(state, false);
    let mut changed = false;
    for (pane, gen, child) in &candidates {
        let next = session_for(dirs, &tree(*child), created).map(|f| {
            let path = transcript_path(&dirs.projects, &f.cwd, &f.session_id);
            let info = state.board.transcript_for(&path).unwrap_or_default();
            BoardEntry {
                idle: f.idle.unwrap_or(false),
                last_prompt: info.last_prompt,
                last_reply: info.last_reply,
                context_tokens: info.context_tokens,
                updated_at: 0,
                gen: *gen,
                transcript: Some(path),
                session_id: Some(f.session_id),
                model: info.model,
                polled: true,
                asking: None,
                asking_from: None,
                error: None,
                hook_at: 0,
            }
        });
        changed |= state.board.set_polled(pane, next, now_ms());
    }
    let keep: std::collections::HashSet<&PaneId> = candidates.iter().map(|(p, _, _)| p).collect();
    changed |= state.board.drop_polled_except(&keep);
    for (pane, gen, child) in running_panes(state, true) {
        if let Some(f) = session_for(dirs, &tree(child), created) {
            changed |= state.board.correct_from_file(&pane, gen, &f);
        }
    }
    if changed {
        state.ui.board_changed();
    }
    changed
}

/// The poll thread for plain panes ([`SESSION_POLL`]); lives as long as the app.
pub fn start_session_poll<H: crate::control::StateHost>(host: H) {
    let spawned = std::thread::Builder::new().name("agentboard-sessions".into()).spawn(move || loop {
        std::thread::sleep(SESSION_POLL);
        let (Some(state), Some(dirs)) = (host.get(), SessionDirs::home()) else { continue };
        poll_session_files(state, &dirs, &crate::proctree::self_and_descendants, &crate::proctree::creation_time);
    });
    if let Err(e) = spawned {
        eprintln!("[agentboard] 세션 파일 확인 스레드를 시작할 수 없습니다: {e}");
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ensure_dotdir, load_all};
    use crate::pty::{PtyManager, PtySink, SpawnSpec};
    use crate::roles::Role;
    use crate::workspace::{Effects, Workspace};
    use crate::{Snapshot, Ui};
    use serde_json::json;
    use std::sync::{mpsc, Arc};

    struct NullSink;
    impl PtySink for NullSink {
        fn output(&self, _: &str, _: u64, _: &[u8]) {}
        fn exited(&self, _: &str, _: u64, _: i32) {}
    }
    /// Counts `board-changed` emits.
    #[derive(Default)]
    struct CountUi {
        board: std::sync::atomic::AtomicUsize,
    }
    impl Ui for CountUi {
        fn workspace_changed(&self, _: &Snapshot) {}
        fn drop_channel(&self, _: &str) {}
        fn board_changed(&self) {
            self.board.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Manager tab "billing"; `pane` = its role pane.
    struct Fx {
        state: AppState,
        pane: String,
        ui: Arc<CountUi>,
        _rx: mpsc::Receiver<Effects>,
        _keep: (tempfile::TempDir, tempfile::TempDir),
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            self.state.pty.remove(&self.pane);
        }
    }

    impl Fx {
        fn caller(&self) -> Caller {
            let ws = self.state.ws.lock().unwrap();
            let p = ws.pane_by_id(&self.pane).unwrap();
            Caller {
                pane: p.id.clone(),
                role: p.role.unwrap(),
                tab: p.tab.clone(),
                tab_name: ws.tabs[&p.tab].name.clone(),
                team: None,
                session_name: p.session_name.clone().unwrap(),
            }
        }
        /// (Re)start the pane's process: a fresh generation.
        fn spawn(&self) -> u64 {
            self.state.pty.remove(&self.pane);
            let spec = SpawnSpec {
                cmd: "cmd.exe".into(),
                args: vec!["/q".into(), "/k".into(), "prompt $G".into()],
                env: vec![],
                env_remove: vec![],
                cwd: std::env::temp_dir(),
                cols: 120,
                rows: 30,
            };
            self.state.pty.spawn(&self.pane, spec).unwrap()
        }
        /// Deliver a hook the way the control server does: through the router.
        fn hook(&self, event: &str, stdin: Value) {
            let h = self.state.hooks.get(event).unwrap_or_else(|| panic!("no handler for {event}"));
            h(&self.state, &self.caller(), &json!({"event": event, "stdin": stdin, "socket": null, "msgToken": null, "cwd": "."}));
        }
        fn board_events(&self) -> usize {
            self.ui.board.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn entry(&self) -> BoardEntry {
            panes(&self.state).get(&self.pane).cloned().expect("board entry")
        }
    }

    fn fixture() -> Fx {
        let root = tempfile::tempdir().unwrap();
        let appdata = tempfile::tempdir().unwrap();
        let s = json!({ "workspaceRoot": root.path().to_string_lossy() });
        std::fs::write(appdata.path().join("settings.json"), s.to_string()).unwrap();
        ensure_dotdir(root.path()).unwrap();
        std::fs::write(root.path().join(".agentboard/config.json"), r#"{"tabs":[{"name":"billing","role":"manager","dir":"billing"},{"name":"api","dir":"api"}]}"#)
            .unwrap();
        let loaded = load_all(appdata.path());
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let ws = Workspace::from_config(&loaded);
        let pane = ws.panes.values().find(|p| p.role == Some(Role::Manager)).expect("manager pane").id.clone();
        let (tx, rx) = mpsc::channel();
        let pty = PtyManager::new_per_child_job(Arc::new(NullSink));
        let ui = Arc::new(CountUi::default());
        let state =
            AppState::new(ws, loaded, pty, ui.clone(), tx, crate::persist::Saver::disabled(), Vec::new(), appdata.path().join("run"));
        Fx { state, pane, ui, _rx: rx, _keep: (root, appdata) }
    }

    #[test]
    fn board_tracks_idle_prompt_and_reply_from_hooks() {
        let f = fixture();
        f.spawn();
        f.hook("SessionStart", json!({"hook_event_name": "SessionStart", "source": "startup", "transcript_path": r"C:\t\a.jsonl"}));
        let e = f.entry();
        assert!(e.idle, "a started session waits for its first prompt (tab status ○)");
        assert_eq!(e.transcript.as_deref(), Some(std::path::Path::new(r"C:\t\a.jsonl")));
        assert_eq!((e.last_prompt.as_deref(), e.last_reply.as_deref()), (None, None));
        assert!(e.updated_at > 1_700_000_000_000, "epoch ms");
        f.hook("UserPromptSubmit", json!({"prompt": "결제 오류 회신 확인해줘"}));
        let e = f.entry();
        assert_eq!((e.idle, e.last_prompt.as_deref()), (false, Some("결제 오류 회신 확인해줘")));
        f.hook("Stop", json!({"last_assistant_message": "가".repeat(300)}));
        let e = f.entry();
        assert!(e.idle);
        assert_eq!(e.last_reply.as_deref(), Some("가".repeat(SNIPPET_MAX).as_str()), "first 200 characters");
        assert_eq!(e.last_prompt.as_deref(), Some("결제 오류 회신 확인해줘"), "kept across the turn");
        // the bridge still sees the same hooks (board wraps, does not replace)
        assert!(f.state.bridge.reg(&f.pane).is_some_and(|r| r.idle));
        // the wire shape of one entry (IPC contract)
        let v = serde_json::to_value(&e).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["contextTokens", "idle", "lastPrompt", "lastReply", "model", "updatedAt"]);
    }

    #[test]
    fn board_summarizes_peer_message_prompts() {
        assert_eq!(summarize_prompt("<cross-session-message from-name=\"agentboard\">\n[AgentBoard] 인박스 지시\n</cross-session-message>"), "메시지: agentboard");
        assert_eq!(
            summarize_prompt("<cross-session-message from=\"uds:\\\\.\\pipe\\x\" from-name=\"billing-batch-lead\" from-mode=\"prompting\">\n보고\n</cross-session-message>"),
            "메시지: billing-batch-lead"
        );
        assert_eq!(summarize_prompt("<cross-session-message>\nx\n</cross-session-message>"), "메시지: ?");
        assert_eq!(summarize_prompt("  할 일 정리\n둘째 줄"), "할 일 정리\n둘째 줄");
        let f = fixture();
        f.spawn();
        f.hook("UserPromptSubmit", json!({"prompt": "<cross-session-message from-name=\"agentboard\">\n긴 본문\n</cross-session-message>"}));
        assert_eq!(f.entry().last_prompt.as_deref(), Some("메시지: agentboard"));
    }

    #[test]
    fn board_entry_is_dropped_with_the_pane() {
        let f = fixture();
        f.spawn();
        f.hook("Stop", json!({"last_assistant_message": "끝"}));
        assert!(f.state.board.get(&f.pane).is_some());
        // the pane leaves the model: the launcher's removal path forgets it
        f.state.ws.lock().unwrap().panes.remove(&f.pane);
        crate::launcher::run_effects(&f.state, Effects { spawn: vec![], kill: vec![f.pane.clone()] });
        assert_eq!(f.state.board.get(&f.pane), None);
    }

    /// Same rule as the bridge: a hook belongs to the pane's current generation (its token is
    /// the latest spawn's); a new generation starts a fresh entry, and an entry of an older
    /// generation is not reported.
    #[test]
    fn board_ignores_stale_generation() {
        let f = fixture();
        f.spawn();
        f.hook("UserPromptSubmit", json!({"prompt": "old"}));
        f.hook("Stop", json!({"last_assistant_message": "r1"}));
        f.spawn(); // restart: generation 2, no hook yet
        assert!(!panes(&f.state).contains_key(&f.pane), "the old session's status is not shown for the new one");
        f.hook("Stop", json!({"last_assistant_message": "r2"}));
        let e = f.entry();
        assert_eq!((e.idle, e.last_prompt.as_deref(), e.last_reply.as_deref()), (true, None, Some("r2")));
        // no process (removed from the PtyManager): a late hook changes nothing
        f.state.pty.remove(&f.pane);
        f.hook("UserPromptSubmit", json!({"prompt": "late"}));
        assert_eq!(f.state.board.get(&f.pane).unwrap().last_prompt, None);
    }

    // ---- tab status (1e8d C2): idle / asking / error, the plan's backend rule table ----

    fn ask_stdin(q: &str) -> Value {
        json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [{"question": q, "header": "h", "options": [], "multiSelect": false}]}})
    }

    /// One block per row of 「판정 규칙 — 백엔드」 (plan 261202_탭상태아이콘) the hooks own:
    /// SessionStart (startup·resume·clear·fork / compact), UserPromptSubmit, Stop, StopFailure,
    /// PreToolUse / PostToolUse of the question window.
    #[test]
    fn apply_follows_the_tab_status_rule_table() {
        let b = Board::default();
        let at = |b: &Board| b.get("p").unwrap();
        // SessionStart startup·resume·clear·fork: a fresh entry — idle, nothing asked, no error
        for source in ["startup", "resume", "clear", "fork"] {
            b.apply("p", 1, HookKind::Prompt, &json!({"prompt": "x"}), 1);
            b.apply("p", 1, HookKind::Ask, &ask_stdin("q"), 2);
            b.apply("p", 1, HookKind::Failure, &json!({"error": "rate_limit"}), 3);
            b.apply("p", 1, HookKind::SessionStart, &json!({"source": source}), 4);
            let e = at(&b);
            assert!(e.idle, "{source}");
            assert_eq!((e.asking.as_deref(), e.error.as_deref(), e.last_prompt.as_deref()), (None, None, None), "{source}");
        }
        // compact (auto-compaction mid-turn, or /compact): a fresh entry that keeps the idle state
        b.apply("p", 1, HookKind::Prompt, &json!({"prompt": "x"}), 5);
        b.apply("p", 1, HookKind::SessionStart, &json!({"source": "compact"}), 6);
        assert!(!at(&b).idle, "compact mid-turn: still busy");
        b.apply("p", 1, HookKind::Stop, &json!({}), 7);
        b.apply("p", 1, HookKind::SessionStart, &json!({"source": "compact"}), 8);
        assert!(at(&b).idle, "compact while idle: still idle");
        b.apply("p", 2, HookKind::SessionStart, &json!({"source": "compact"}), 9);
        assert!(!at(&b).idle, "nothing to keep from another generation: busy, as a fresh entry");

        // UserPromptSubmit: busy; asking (any source) and error go
        b.apply("p", 2, HookKind::Failure, &json!({"error": "overloaded"}), 10);
        b.apply("p", 2, HookKind::Ask, &ask_stdin("q"), 11);
        b.apply("p", 2, HookKind::Prompt, &json!({"prompt": "답"}), 12);
        let e = at(&b);
        assert_eq!((e.idle, e.asking.as_deref(), e.error.as_deref()), (false, None, None));

        // StopFailure: idle, error = its `error` (no readable `error` still counts as one)
        b.apply("p", 2, HookKind::Failure, &json!({"error": "rate_limit", "error_details": "429 Too Many Requests"}), 13);
        let e = at(&b);
        assert_eq!((e.idle, e.error.as_deref()), (true, Some("rate_limit")));
        b.apply("p", 2, HookKind::Failure, &json!({"error": "  "}), 14);
        assert_eq!(at(&b).error.as_deref(), Some(UNKNOWN_ERROR));

        // PreToolUse AskUserQuestion: asking = 「선택지 질문」 + the first question (one line,
        // 60 characters); the session is still in its turn
        b.apply("p", 2, HookKind::Prompt, &json!({"prompt": "x"}), 15);
        b.apply("p", 2, HookKind::Ask, &ask_stdin("배포를 지금 할까요,\n  내일 할까요?"), 16);
        let e = at(&b);
        assert_eq!((e.idle, e.asking.as_deref()), (false, Some("선택지 질문: 배포를 지금 할까요, 내일 할까요?")));
        b.apply("p", 2, HookKind::Ask, &ask_stdin(&"가".repeat(80)), 17);
        assert_eq!(at(&b).asking, Some(format!("선택지 질문: {}…", "가".repeat(QUESTION_SHOW))));
        b.apply("p", 2, HookKind::Ask, &json!({"tool_name": "AskUserQuestion", "tool_input": {}}), 18);
        assert_eq!(at(&b).asking.as_deref(), Some(QUESTION_LABEL), "no readable question: the label alone");

        // PostToolUse AskUserQuestion: the question window's asking goes
        b.apply("p", 2, HookKind::Answered, &json!({"tool_name": "AskUserQuestion"}), 19);
        assert_eq!(at(&b).asking, None);

        // Stop: idle; the question window's asking goes too (closed with Esc: no PostToolUse)
        b.apply("p", 2, HookKind::Ask, &ask_stdin("q"), 20);
        b.apply("p", 2, HookKind::Stop, &json!({"last_assistant_message": "끝"}), 21);
        let e = at(&b);
        assert_eq!((e.idle, e.asking.as_deref(), e.updated_at), (true, None, 21));
        // StopFailure also ends the turn: an open question window goes with it
        b.apply("p", 2, HookKind::Prompt, &json!({"prompt": "x"}), 22);
        b.apply("p", 2, HookKind::Ask, &ask_stdin("q"), 23);
        b.apply("p", 2, HookKind::Failure, &json!({"error": "server_error"}), 24);
        assert_eq!(at(&b).asking, None);
    }

    /// The new hooks go through the router to the board; another tool's Pre/PostToolUse is not
    /// the question window; asking/error are on the wire only when set; a restart (new
    /// generation) or a hook without a process leaves the new session's status alone.
    #[test]
    fn question_window_and_api_error_hooks_reach_the_board() {
        let f = fixture();
        f.spawn();
        f.hook("SessionStart", json!({"source": "startup"}));
        f.hook("UserPromptSubmit", json!({"prompt": "일 해"}));
        let n = f.board_events();
        f.hook("PreToolUse", json!({"hook_event_name": "PreToolUse", "tool_name": "AskUserQuestion",
            "tool_input": {"questions": [{"question": "어느 쪽?", "header": "h", "options": [], "multiSelect": false}]}}));
        assert_eq!(f.entry().asking.as_deref(), Some("선택지 질문: 어느 쪽?"));
        assert_eq!(f.board_events(), n + 1);
        f.hook("PostToolUse", json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}));
        f.hook("PreToolUse", json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}));
        assert_eq!(f.entry().asking.as_deref(), Some("선택지 질문: 어느 쪽?"), "another tool changes nothing");
        assert_eq!(f.board_events(), n + 1, "and emits nothing");
        f.hook("PostToolUse", json!({"tool_name": "AskUserQuestion", "tool_response": {}}));
        assert_eq!(f.entry().asking, None);
        f.hook("StopFailure", json!({"hook_event_name": "StopFailure", "error": "rate_limit", "last_assistant_message": "x"}));
        let e = f.entry();
        assert_eq!((e.idle, e.error.as_deref()), (true, Some("rate_limit")));
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["error"], "rate_limit");
        assert!(v.get("asking").is_none(), "no asking: not on the wire");
        f.hook("UserPromptSubmit", json!({"prompt": "다시"}));
        f.hook("PreToolUse", json!({"tool_name": "AskUserQuestion"}));
        let v = serde_json::to_value(f.entry()).unwrap();
        assert_eq!(v["asking"], QUESTION_LABEL);
        assert!(v.get("error").is_none(), "no error: not on the wire");
        // restart: the old session's question is not the new one's
        f.spawn();
        assert!(!panes(&f.state).contains_key(&f.pane));
        f.hook("Stop", json!({}));
        let e = f.entry();
        assert_eq!((e.asking.as_deref(), e.error.as_deref()), (None, None));
        // no process: a late hook changes nothing
        f.state.pty.remove(&f.pane);
        f.hook("StopFailure", json!({"error": "late"}));
        f.hook("PreToolUse", json!({"tool_name": "AskUserQuestion"}));
        let e = f.state.board.get(&f.pane).unwrap();
        assert_eq!((e.asking.as_deref(), e.error.as_deref()), (None, None));
    }

    /// need_user and an MCP server's input request (1e8d C3): asking without the question
    /// window — need_user's survives the turn's end (asked, then Stop) until an answer comes
    /// (the user's prompt or a peer/app message); the MCP one is an icon only and ends with
    /// its dialog or the turn.
    #[test]
    fn need_user_and_mcp_input_ask_until_answered() {
        let f = fixture();
        f.spawn();
        f.hook("UserPromptSubmit", json!({"prompt": "일 해"}));
        crate::mcp_tools::call(&f.state, &f.caller(), "need_user", json!({"reason": "배포 승인\n필요"})).unwrap();
        assert_eq!(f.entry().asking.as_deref(), Some("배포 승인 필요"), "the cleaned reason");
        let att = |f: &Fx| {
            let ws = f.state.ws.lock().unwrap();
            let p = ws.pane_by_id(&f.pane).unwrap();
            (p.attention, p.attention_kind)
        };
        assert_eq!(att(&f), (true, Some(crate::workspace::AttentionKind::Question)));
        f.hook("Stop", json!({"last_assistant_message": "승인해 주세요"}));
        f.hook("PostToolUse", json!({"tool_name": "AskUserQuestion"}));
        assert_eq!(f.entry().asking.as_deref(), Some("배포 승인 필요"), "not the question window's: it stays");
        f.hook("UserPromptSubmit", json!({"prompt": "<cross-session-message from-name=\"agentboard\">\n승인\n</cross-session-message>"}));
        assert_eq!(f.entry().asking, None);
        // an MCP server asks for input: asking, no attention
        launcher_off(&f);
        let n = |t: &str| json!({"hook_event_name": "Notification", "message": "m", "notification_type": t});
        f.hook("Notification", n("elicitation_dialog"));
        assert_eq!(f.entry().asking.as_deref(), Some(MCP_INPUT_LABEL));
        assert_eq!(att(&f), (false, None), "an icon only");
        f.hook("Notification", n("elicitation_complete"));
        assert_eq!(f.entry().asking, None);
        f.hook("Notification", n("elicitation_url_dialog"));
        f.hook("Stop", json!({}));
        assert_eq!(f.entry().asking, None, "the turn's end closes it");
        f.hook("Notification", n("elicitation_dialog"));
        f.hook("Notification", n("elicitation_response"));
        assert_eq!(f.entry().asking, None);
        // other notifications leave the board alone
        let before = f.board_events();
        f.hook("Notification", n("idle_prompt"));
        assert_eq!(f.board_events(), before);
    }

    fn launcher_off(f: &Fx) {
        let cmd = crate::workspace::WsCommand::SetAttention { pane: f.pane.clone(), on: false, reason: None, kind: None };
        crate::launcher::execute(&f.state, cmd).unwrap();
    }

    // ---- BC2: context size, nightly phase, board_status, board-changed ----

    fn assistant(input: u64, read: u64, created: u64) -> String {
        json!({"type": "assistant", "message": {"role": "assistant", "model": "m",
            "usage": {"input_tokens": input, "cache_read_input_tokens": read, "cache_creation_input_tokens": created, "output_tokens": 9}}})
        .to_string()
    }

    #[test]
    fn context_from_transcript_tail_uses_last_usage() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("s.jsonl");
        let lines = [
            json!({"type": "user", "message": {"role": "user", "content": "a"}}).to_string(),
            assistant(10, 100, 5),
            assistant(3, 40_000, 200),
            json!({"type": "assistant", "message": {"role": "assistant", "content": []}}).to_string(), // no usage
            "not json".to_string(),
            json!({"type": "user", "message": {"role": "user", "content": "b"}}).to_string(),
        ];
        std::fs::write(&t, lines.join("\n") + "\n").unwrap();
        assert_eq!(context_tokens_of(&t), Some(3 + 40_000 + 200), "the last assistant usage: input + cache read + cache creation");
        assert_eq!(context_tokens_of(&d.path().join("missing.jsonl")), None);
        // only the tail is read: a usage before the last TAIL_BYTES does not count
        let big = d.path().join("big.jsonl");
        let filler = json!({"type": "user", "message": {"content": "x".repeat(1000)}}).to_string();
        let mut text = assistant(1, 1, 1) + "\n";
        while text.len() < TAIL_BYTES as usize + 4096 {
            text.push_str(&filler);
            text.push('\n');
        }
        std::fs::write(&big, &text).unwrap();
        assert_eq!(context_tokens_of(&big), None);
        // Stop fills the entry from the session's transcript
        let f = fixture();
        f.spawn();
        f.hook("SessionStart", json!({"transcript_path": t.to_string_lossy()}));
        assert_eq!(f.entry().context_tokens, None, "read on Stop");
        f.hook("Stop", json!({"last_assistant_message": "끝", "transcript_path": t.to_string_lossy()}));
        assert_eq!(f.entry().context_tokens, Some(40_203));
    }

    /// (path, mtime, size) cache: an unchanged file is not read again.
    #[test]
    fn context_cache_reuses_unchanged_file() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("s.jsonl");
        std::fs::write(&t, assistant(100, 0, 0) + "\n").unwrap();
        let board = Board::default();
        assert_eq!(board.context_for(&t), Some(100));
        let mtime = std::fs::metadata(&t).unwrap().modified().unwrap();
        // same size, same mtime, different content: the cached value is used
        std::fs::write(&t, assistant(200, 0, 0) + "\n").unwrap();
        std::fs::File::options().write(true).open(&t).unwrap().set_modified(mtime).unwrap();
        assert_eq!(board.context_for(&t), Some(100));
        // a real change (size) is read again
        std::fs::write(&t, assistant(2000, 0, 0) + "\n").unwrap();
        assert_eq!(board.context_for(&t), Some(2000));
    }

    #[test]
    fn nightly_phase_is_reported() {
        let f = fixture();
        let empty = serde_json::to_value(status(&f.state)).unwrap();
        assert_eq!(empty["nightly"], json!({"lastRun": null, "phase": "idle", "pending": [], "held": []}));
        assert!(empty["panes"].as_object().unwrap().is_empty());
        // the standing panes (dispatcher, billing's Manager) run: tonight's run starts at 03:00
        let ids: Vec<PaneId> = f.state.ws.lock().unwrap().panes.keys().cloned().collect();
        for id in &ids {
            f.state.ws.lock().unwrap().set_status(id, crate::workspace::PaneStatus::Running);
        }
        let before = f.board_events();
        let local = chrono::NaiveDateTime::parse_from_str("2026-10-25 03:00", "%Y-%m-%d %H:%M").unwrap();
        crate::nightly::tick(&f.state, None, local, std::time::Instant::now());
        let s = serde_json::to_value(status(&f.state)).unwrap();
        assert_eq!(s["nightly"]["lastRun"], "2026-10-25");
        assert_eq!(s["nightly"]["phase"], "waiting");
        let mut pending: Vec<String> = serde_json::from_value(s["nightly"]["pending"].clone()).unwrap();
        pending.sort();
        let mut standing: Vec<PaneId> = {
            let ws = f.state.ws.lock().unwrap();
            ws.panes.values().filter(|p| p.role.is_some()).map(|p| p.id.clone()).collect()
        };
        standing.sort();
        assert_eq!(pending, standing);
        assert_eq!(s["nightly"]["held"], json!([]));
        assert!(f.board_events() > before, "a phase change emits board-changed");
        // a tick without a phase change emits nothing
        let quiet = f.board_events();
        crate::nightly::tick(&f.state, None, local, std::time::Instant::now());
        assert_eq!(f.board_events(), quiet);
    }

    #[test]
    fn board_changed_follows_hooks() {
        let f = fixture();
        f.spawn();
        let n = f.board_events();
        f.hook("UserPromptSubmit", json!({"prompt": "a"}));
        f.hook("Stop", json!({"last_assistant_message": "b"}));
        assert_eq!(f.board_events(), n + 2);
        let s = serde_json::to_value(status(&f.state)).unwrap();
        assert_eq!(s["panes"][&f.pane]["lastReply"], "b");
    }

    // ---- ③ D3a: session id / transcript / model per pane ----

    /// One transcript tail gives what the dashboard shows: context size and model from the last
    /// assistant usage, the last reply from the last assistant text, the last prompt from the
    /// last `last-prompt` record (else the last plain user message) — session-board's reading.
    #[test]
    fn transcript_tail_gives_context_model_last_prompt_and_reply() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("s.jsonl");
        let lines = [
            json!({"type": "user", "message": {"role": "user", "content": "첫 지시"}}).to_string(),
            json!({"type": "assistant", "message": {"role": "assistant", "model": "claude-a",
                "content": [{"type": "text", "text": "  답 하나  "}],
                "usage": {"input_tokens": 1, "cache_read_input_tokens": 2, "cache_creation_input_tokens": 3}}}).to_string(),
            json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "content": "x"}]}}).to_string(),
            json!({"type": "assistant", "message": {"role": "assistant", "model": "claude-b",
                "content": [{"type": "tool_use", "name": "Read"}],
                "usage": {"input_tokens": 10, "cache_read_input_tokens": 20, "cache_creation_input_tokens": 30}}}).to_string(),
        ];
        std::fs::write(&t, lines.join("\n") + "\n").unwrap();
        let i = transcript_info_of(&t).unwrap();
        assert_eq!(i.context_tokens, Some(60), "the last usage, even without text");
        assert_eq!(i.model.as_deref(), Some("claude-b"));
        assert_eq!(i.last_reply.as_deref(), Some("답 하나"), "the last assistant text");
        assert_eq!(i.last_prompt.as_deref(), Some("첫 지시"), "tool results are not prompts");
        // a last-prompt record wins over earlier user messages; peer messages are summarized
        let mut more = lines.join("\n") + "\n";
        more.push_str(&json!({"type": "last-prompt", "lastPrompt": "<cross-session-message from-name=\"agentboard\">\n본문\n</cross-session-message>"}).to_string());
        more.push('\n');
        std::fs::write(&t, more).unwrap();
        assert_eq!(transcript_info_of(&t).unwrap().last_prompt.as_deref(), Some("메시지: agentboard"));
        assert_eq!(transcript_info_of(&d.path().join("missing.jsonl")), None);
    }

    #[test]
    fn session_start_stores_session_id_transcript_and_model() {
        let f = fixture();
        f.spawn();
        f.hook(
            "SessionStart",
            json!({"session_id": "9887ea82-aaaa", "transcript_path": r"C:\t\9887ea82-aaaa.jsonl", "model": "claude-haiku-5-5", "source": "startup"}),
        );
        let e = f.entry();
        assert_eq!(e.session_id.as_deref(), Some("9887ea82-aaaa"));
        assert_eq!(e.transcript.as_deref(), Some(std::path::Path::new(r"C:\t\9887ea82-aaaa.jsonl")));
        assert_eq!(e.model.as_deref(), Some("claude-haiku-5-5"));
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["model"], "claude-haiku-5-5", "model is on the wire");
        assert!(v.get("sessionId").is_none() && v.get("transcript").is_none(), "ids and paths stay in the app");
        // Stop: the transcript's model (and size) replace it
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("s.jsonl");
        std::fs::write(&t, assistant(5, 0, 0) + "\n").unwrap();
        f.hook("Stop", json!({"last_assistant_message": "끝", "transcript_path": t.to_string_lossy()}));
        let e = f.entry();
        assert_eq!((e.context_tokens, e.model.as_deref()), (Some(5), Some("m")));
        assert_eq!(e.session_id.as_deref(), Some("9887ea82-aaaa"), "kept through the turn");
    }

    // ---- ③ D3b: plain claude panes through their own session files ----

    /// A pane without a role (no hooks): its PTY child's id is that of the claude process it
    /// runs (or one of its descendants does — a shell where the user typed `claude`).
    struct Sess {
        dirs: SessionDirs,
        _d: tempfile::TempDir,
    }

    fn sess() -> Sess {
        let d = tempfile::tempdir().unwrap();
        let dirs = SessionDirs { sessions: d.path().join("sessions"), projects: d.path().join("projects") };
        std::fs::create_dir_all(&dirs.sessions).unwrap();
        Sess { dirs, _d: d }
    }

    impl Sess {
        fn file(&self, pid: u32, body: Value) {
            std::fs::write(self.dirs.sessions.join(format!("{pid}.json")), body.to_string()).unwrap();
        }
        fn transcript(&self, cwd: &str, id: &str, lines: &[String]) {
            let p = transcript_path(&self.dirs.projects, cwd, id);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, lines.join("\n") + "\n").unwrap();
        }
    }

    fn session(pid: u32, id: &str, status: &str) -> Value {
        json!({"pid": pid, "sessionId": id, "cwd": r"C:\proj\a", "status": status, "procStart": "1330", "kind": "interactive", "name": "x"})
    }

    #[test]
    fn session_files_and_transcript_paths() {
        let s = sess();
        s.file(4242, session(4242, "s1", "busy"));
        let f = read_session_file(&s.dirs.sessions, 4242).unwrap();
        assert_eq!((f.pid, f.session_id.as_str(), f.cwd.as_str(), f.idle), (4242, "s1", r"C:\proj\a", Some(false)));
        assert_eq!(f.proc_start.as_deref(), Some("1330"));
        s.file(4243, json!({"pid": 4243, "sessionId": "s2", "cwd": "C:/x", "status": "idle", "procStart": 1331}));
        let g = read_session_file(&s.dirs.sessions, 4243).unwrap();
        assert_eq!((g.idle, g.proc_start.as_deref()), (Some(true), Some("1331")), "a numeric procStart compares as text");
        // tab status C4: the waiting reason and the time of the status (epoch ms)
        s.file(4246, json!({"pid": 4246, "sessionId": "s4", "status": "waiting", "waitingFor": "input needed", "statusUpdatedAt": 1764662677670u64}));
        let w = read_session_file(&s.dirs.sessions, 4246).unwrap();
        assert_eq!((w.status.as_deref(), w.waiting_for.as_deref(), w.status_at), (Some("waiting"), Some("input needed"), Some(1764662677670)));
        assert_eq!((f.waiting_for.as_deref(), f.status_at), (None, None));
        // the file must describe the process it is named after
        s.file(4244, session(9999, "s3", "busy"));
        assert!(read_session_file(&s.dirs.sessions, 4244).is_none());
        assert!(read_session_file(&s.dirs.sessions, 4245).is_none());
        // Claude Code's project folder: every char that is not an ASCII letter or digit becomes
        // '-' (seen in ~/.claude/projects: `C--workspace-------` for C:\workspace\회사청구자료,
        // `C--workspace-i-mx8mp-…` for C:\workspace\i.mx8mp\…)
        let slug = |cwd: &str| transcript_path(&s.dirs.projects, cwd, "s1");
        assert_eq!(slug(r"C:\proj\a"), s.dirs.projects.join("C--proj-a").join("s1.jsonl"));
        assert_eq!(slug(r"C:\workspace\회사청구자료"), s.dirs.projects.join("C--workspace-------").join("s1.jsonl"));
        assert_eq!(slug(r"C:\workspace\i.mx8mp\my_app 2"), s.dirs.projects.join("C--workspace-i-mx8mp-my-app-2").join("s1.jsonl"));
    }

    /// AgentBoard only looks at its own processes: the session file of a pid outside the pane's
    /// process tree is never opened, and a file left by an earlier process with the same pid
    /// (procStart differs) is ignored.
    #[test]
    fn session_lookup_opens_only_own_pids() {
        let s = sess();
        s.file(4242, session(4242, "mine", "busy"));
        s.file(5555, session(5555, "someone-else", "busy"));
        let created = |pid: u32| (pid == 4242).then_some(1330u64);
        assert_eq!(session_for(&s.dirs, &[100, 4242], &created).unwrap().session_id, "mine");
        assert!(session_for(&s.dirs, &[100, 101], &created).is_none(), "5555 is not ours: never used");
        let reused = |pid: u32| (pid == 4242).then_some(7777u64);
        assert!(session_for(&s.dirs, &[4242], &reused).is_none(), "stale file of an earlier process");
    }

    fn plain_pane(f: &Fx) -> String {
        let ws = f.state.ws.lock().unwrap();
        ws.panes.values().find(|p| p.role.is_none() && !p.kind.is_applet()).expect("plain terminal pane").id.clone()
    }

    #[test]
    fn poll_fills_a_plain_claude_pane_from_its_session_file() {
        let f = fixture();
        let plain = plain_pane(&f);
        let spec = SpawnSpec {
            cmd: "cmd.exe".into(),
            args: vec!["/q".into(), "/k".into()],
            env: vec![],
            env_remove: vec![],
            cwd: std::env::temp_dir(),
            cols: 80,
            rows: 24,
        };
        f.state.pty.spawn(&plain, spec).unwrap();
        f.state.ws.lock().unwrap().set_status(&plain, crate::workspace::PaneStatus::Running);
        let child = f.state.pty.pid(&plain).unwrap();
        f.spawn(); // the Manager pane runs too: role panes are left to their hooks
        let s = sess();
        // the user typed `claude` in the pane's shell: the claude process is a grandchild
        let tree = move |pid: u32| if pid == child { vec![child, 7001, 4242] } else { vec![pid] };
        let created = |pid: u32| (pid == 4242).then_some(1330u64);
        assert!(!poll_session_files(&f.state, &s.dirs, &tree, &created), "no session file yet");
        assert!(!panes(&f.state).contains_key(&plain));
        s.file(4242, session(4242, "s1", "busy"));
        s.transcript(r"C:\proj\a", "s1", &[
            json!({"type": "user", "message": {"role": "user", "content": "보고서 정리"}}).to_string(),
            json!({"type": "assistant", "message": {"role": "assistant", "model": "claude-x",
                "content": [{"type": "text", "text": "정리했습니다"}],
                "usage": {"input_tokens": 1, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 0}}}).to_string(),
        ]);
        let before = f.board_events();
        assert!(poll_session_files(&f.state, &s.dirs, &tree, &created));
        let e = panes(&f.state).get(&plain).cloned().expect("entry for the plain pane");
        assert_eq!((e.idle, e.context_tokens, e.model.as_deref()), (false, Some(101), Some("claude-x")));
        assert_eq!((e.last_prompt.as_deref(), e.last_reply.as_deref()), (Some("보고서 정리"), Some("정리했습니다")));
        assert_eq!(f.board_events(), before + 1, "a change emits board-changed");
        assert!(!panes(&f.state).contains_key(&f.pane), "the role pane is not polled");
        // nothing changed: no event
        assert!(!poll_session_files(&f.state, &s.dirs, &tree, &created));
        assert_eq!(f.board_events(), before + 1);
        // the session goes idle
        s.file(4242, session(4242, "s1", "idle"));
        assert!(poll_session_files(&f.state, &s.dirs, &tree, &created));
        assert!(panes(&f.state)[&plain].idle);
        // claude exits (its session file goes): the entry goes too
        std::fs::remove_file(s.dirs.sessions.join("4242.json")).unwrap();
        assert!(poll_session_files(&f.state, &s.dirs, &tree, &created));
        assert!(!panes(&f.state).contains_key(&plain));
        f.state.pty.remove(&plain);
    }

    // ---- tab status C4: a role pane's session file sees what the hooks cannot ----

    /// Manual checks 1-3 (manual-checks.md): Esc — ending a turn, closing the question or the
    /// permission window — sends no hook; only the session file changes (~0.1 s later). The
    /// file is followed only when its `statusUpdatedAt` is newer than the pane's last hook
    /// (the file is still busy ~2 s after Stop, and busy ~0.2 s before UserPromptSubmit); no
    /// hook entry, no file or no status → the hooks as they are.
    #[test]
    fn role_pane_session_file_corrects_the_hooks() {
        let f = fixture();
        f.spawn();
        f.state.ws.lock().unwrap().set_status(&f.pane, crate::workspace::PaneStatus::Running);
        let child = f.state.pty.pid(&f.pane).unwrap();
        let s = sess();
        let tree = move |pid: u32| if pid == child { vec![child, 5151] } else { vec![pid] };
        let created = |pid: u32| (pid == 5151).then_some(1330u64);
        let file = |status: Option<&str>, waiting: Option<&str>, at: u64| {
            let mut v = session(5151, "r1", "idle");
            match status {
                Some(st) => v["status"] = json!(st),
                None => {
                    v.as_object_mut().unwrap().remove("status");
                }
            }
            if let Some(w) = waiting {
                v["waitingFor"] = json!(w);
            }
            v["statusUpdatedAt"] = json!(at);
            s.file(5151, v);
        };
        let poll = || poll_session_files(&f.state, &s.dirs, &tree, &created);
        // no hook entry yet (SessionStart not seen): the file is not used
        file(Some("idle"), None, now_ms() + 60_000);
        assert!(!poll());
        assert!(!panes(&f.state).contains_key(&f.pane));
        f.hook("SessionStart", json!({"source": "startup"}));
        f.hook("UserPromptSubmit", json!({"prompt": "긴 일"}));
        let at = f.entry().updated_at;
        // older than the last hook: the hooks win
        file(Some("idle"), None, at - 1);
        assert!(!poll());
        assert!(!f.entry().idle);
        // Esc mid-turn: the file goes idle after the last hook → idle, at the file's time
        let before = f.board_events();
        file(Some("idle"), None, at + 100);
        assert!(poll());
        assert_eq!((f.entry().idle, f.entry().updated_at), (true, at + 100));
        assert_eq!(f.board_events(), before + 1);
        assert!(!poll(), "the same file again: no change, no event");
        assert_eq!(f.board_events(), before + 1);

        // the question window: the file's "input needed" with the hook's asking keeps it
        f.hook("UserPromptSubmit", json!({"prompt": "골라"}));
        f.hook("PreToolUse", json!({"tool_name": "AskUserQuestion"}));
        let at = f.entry().updated_at;
        file(Some("waiting"), Some("input needed"), at + 50);
        assert!(!poll());
        assert_eq!(f.entry().asking.as_deref(), Some(QUESTION_LABEL));
        // closed with Esc: idle, the window's asking goes
        file(Some("idle"), None, at + 200);
        assert!(poll());
        assert_eq!((f.entry().idle, f.entry().asking.as_deref()), (true, None));
        // "input needed" with nothing asked: 「입력 대기」; answered (file busy): it goes
        f.hook("UserPromptSubmit", json!({"prompt": "다시"}));
        let at = f.entry().updated_at;
        file(Some("waiting"), Some("input needed"), at + 50);
        assert!(poll());
        assert_eq!(f.entry().asking.as_deref(), Some(INPUT_LABEL));
        file(Some("busy"), None, at + 100);
        assert!(poll());
        assert_eq!((f.entry().idle, f.entry().asking.as_deref()), (false, None));
        // a permission window is the Notification path's: nothing here
        file(Some("waiting"), Some("permission prompt"), at + 150);
        assert!(!poll());
        assert_eq!((f.entry().idle, f.entry().asking.as_deref()), (false, None));
        // Esc on it → idle; approved (no hook at all) → busy again when the file is newer
        file(Some("idle"), None, at + 200);
        assert!(poll());
        file(Some("busy"), None, at + 300);
        assert!(poll());
        assert!(!f.entry().idle);

        // need_user's question is not the window's: the file's idle keeps it
        crate::mcp_tools::call(&f.state, &f.caller(), "need_user", json!({"reason": "승인할까요?"})).unwrap();
        let at = f.entry().updated_at;
        file(Some("idle"), None, at + 100);
        assert!(poll());
        assert_eq!((f.entry().idle, f.entry().asking.as_deref()), (true, Some("승인할까요?")));

        // no status (the first ~0.4 s) or no file (/exit): the hooks as they are
        f.hook("UserPromptSubmit", json!({"prompt": "또"}));
        let at = f.entry().updated_at;
        file(None, None, at + 100);
        assert!(!poll());
        std::fs::remove_file(s.dirs.sessions.join("5151.json")).unwrap();
        assert!(!poll());
        assert!(!f.entry().idle);
        assert!(panes(&f.state).contains_key(&f.pane), "a role pane's entry is the hooks', never dropped by the poll");
    }

    #[test]
    fn terminal_titles_reach_board_status_with_an_event_only_on_change() {
        let f = fixture();
        let gen = f.spawn();
        let out = |g: u64, t: &str| crate::launcher::on_output(&f.state, &f.pane, g, format!("\x1b]0;{t}\x07").as_bytes());
        let session = f.caller().session_name;
        assert!(out(gen, "Claude Code"));
        assert_eq!((f.board_events(), status(&f.state).titles.get(&f.pane)), (0, None), "a default title: no line, no event");
        assert!(out(gen, "◑ 결제 오류 회신 정리"));
        assert_eq!(f.board_events(), 1);
        assert_eq!(status(&f.state).titles.get(&f.pane).map(String::as_str), Some("결제 오류 회신 정리"));
        out(gen, "◐ 결제 오류 회신 정리");
        out(gen, "✳ 결제 오류 회신 정리");
        out(gen, "");
        assert_eq!(f.board_events(), 1, "spinner frames and the exit title: no event");
        assert_eq!(status(&f.state).titles.get(&f.pane).map(String::as_str), Some("결제 오류 회신 정리"), "kept");
        // a title that only repeats the session name (settings not taken, /rename) is no line
        out(gen, &format!("✳ {session}"));
        assert_eq!(status(&f.state).titles.get(&f.pane), None);
        // the wire: `titles` beside `panes` and `nightly`
        let v = serde_json::to_value(status(&f.state)).unwrap();
        assert!(v["titles"].is_object(), "{v}");
        // a stale generation is ignored; a restart drops the old title
        assert!(!out(gen + 1000, "✳ 다른 세대"));
        out(gen, "✳ 지난 세션 주제");
        let events = f.board_events();
        let gen2 = f.spawn();
        assert_eq!(status(&f.state).titles.get(&f.pane), None, "the new generation has none yet");
        assert!(crate::launcher::on_output(&f.state, &f.pane, gen2, b"plain output"));
        assert_eq!(f.board_events(), events + 1, "dropping the old title is a change");
    }

    #[test]
    fn claude_themes_follow_the_current_generation() {
        use crate::termtheme::TermTheme;
        let f = fixture();
        let gen = f.spawn();
        assert!(status(&f.state).claude_themes.is_empty(), "not started by the launcher: unknown");
        f.state.term_theme.note_spawn(&f.pane, gen, Some(TermTheme::Light));
        assert_eq!(status(&f.state).claude_themes.get(&f.pane), Some(&TermTheme::Light));
        let v = serde_json::to_value(status(&f.state)).unwrap();
        assert_eq!(v["claudeThemes"][&f.pane], "light", "{v}");
        let gen2 = f.spawn();
        assert_eq!(status(&f.state).claude_themes.get(&f.pane), None, "another generation: not that theme");
        f.state.term_theme.note_spawn(&f.pane, gen2, Some(TermTheme::Dark));
        assert_eq!(status(&f.state).claude_themes.get(&f.pane), Some(&TermTheme::Dark));
    }

    #[cfg(windows)]
    #[test]
    fn process_tree_lists_real_descendants() {
        let mut c = std::process::Command::new("cmd.exe")
            .args(["/c", "ping -n 6 127.0.0.1 >nul"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut d = Vec::new();
        while d.len() < 2 && std::time::Instant::now() < end {
            d = crate::proctree::self_and_descendants(c.id());
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(d.first(), Some(&c.id()), "the root first");
        assert!(d.len() >= 2, "ping is a descendant: {d:?}");
        assert!(d.iter().all(|p| crate::proctree::creation_time(*p).is_some()));
        assert!(crate::proctree::self_and_descendants(u32::MAX - 7).is_empty(), "no such process");
        let _ = c.kill();
        let _ = c.wait();
    }
}
