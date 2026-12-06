//! 할일 목록 (spec 2026-11-30 todo design §4; states per the 2026-12-01 할일 상태 contract):
//! `<workspaceRoot>/.agentboard/todo.json`, one file whose array order is the priority
//! (positions count open todos only). A todo is the user's list entry: added as 대기
//! (`waiting`), and only the user's word (the dispatcher's MCP tools, `todo_ops`) starts,
//! holds, resumes or ends it; the inbox's 완료 확인 may end an item's todos
//! (`bridge::confirm_done`). The applet reads `todo_list` again on `todo-changed`.
//! When the 진행 todo ends or leaves the list (done, removed, its item closed or deleted), the
//! 보류 one held last goes 진행 again under the same lock (자동 재개, 2026-12-06 — [`resume_after`]).
//! A todo without an owner is 「개인」 ([`Todo::is_personal`]): no inbox item, nobody told.
//! Locks: `inner` is a leaf except `inner -> emit_lock` (as the inbox): a change writes the file
//! and bumps `version` under `inner`, takes `emit_lock`, releases `inner`, then notifies.
//! A file that does not parse is moved to `todo.json.bak` at load (startup error, empty list); if
//! that move fails, the store refuses every change this run (the original is never overwritten).
//! A file of an older [`TODO_FORMAT`] is migrated at load (see [`TodoStore::load`]).

use crate::inbox::{self, one_line};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

pub const TODO_CHANGED: &str = "todo-changed";
pub const TODO_FILE: &str = ".agentboard/todo.json";
/// `todo.json`'s `"format"`: 2 = 대기 state, `added`, `started` null until the todo starts
/// (2026-12-01). A file without it (the v1 of the installed app) is migrated at load.
pub const TODO_FORMAT: u32 = 2;
/// The v1 original kept by the migration (never overwritten).
const V1_BAK: &str = "todo.json.v1.bak";

/// 대기 → 진행 ⇄ 보류 → 완료 (대기·진행·보류 → 완료).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoState {
    Waiting,
    Active,
    Held,
    Done,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Todo {
    pub id: String,
    pub title: String,
    pub text: String,
    pub owner: String,
    pub item: String,
    pub state: TodoState,
    /// 등록 시각 (RFC 3339).
    #[serde(default)]
    pub added: String,
    /// The first `todo_start`; `None` while waiting (and for one done straight from waiting).
    #[serde(default)]
    pub started: Option<String>,
    #[serde(default)]
    pub held_ms: u64,
    #[serde(default)]
    pub held_since: Option<String>,
    #[serde(default)]
    pub ended: Option<String>,
}

impl Todo {
    pub fn is_open(&self) -> bool {
        self.state != TodoState::Done
    }

    /// 진행·보류: the owner Manager was told to do it, so it hears 「취소」 when it leaves the
    /// list (a waiting todo was never sent). 「완료」 goes from any state (`todo_ops::done`).
    pub fn is_underway(&self) -> bool {
        matches!(self.state, TodoState::Active | TodoState::Held)
    }

    /// 「개인」 (2026-12-06): added without an owner (`owner` and `item` empty) — the user's own
    /// work, so no inbox item, no Manager check and no notice (`todo_ops`).
    pub fn is_personal(&self) -> bool {
        self.owner.trim().is_empty()
    }
}

/// A todo that went 진행 (`start` / `resume`): its position among the open todos, their
/// number, and the ones held to make room (only with `hold_active`).
#[derive(Debug, Clone)]
pub struct Started {
    pub todo: Todo,
    pub position: usize,
    pub total: usize,
    pub held: Vec<Todo>,
}

pub struct NewTodo {
    pub title: String,
    pub text: String,
    pub owner: String,
    pub item: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TodoFile {
    /// [`TODO_FORMAT`]; missing (0) = v1.
    #[serde(default)]
    format: u32,
    #[serde(default)]
    next: u64,
    #[serde(default)]
    todos: Vec<Todo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoList {
    pub version: u64,
    pub todos: Vec<Todo>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct TodoChanged {
    pub version: u64,
}

pub type Notifier = Arc<dyn Fn(u64) + Send + Sync>;

struct Inner {
    file: TodoFile,
    version: u64,
    broken: Option<String>,
}

pub struct TodoStore {
    path: PathBuf,
    inner: Mutex<Inner>,
    emit_lock: Mutex<()>,
    notify: Notifier,
}

pub fn stamp(t: DateTime<Local>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, false)
}

fn parse(s: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(s).ok()
}

/// ms from `from` (RFC 3339) to `to`; 0 when malformed or negative.
fn ms_since(from: &str, to: DateTime<Local>) -> u64 {
    parse(from).map_or(0, |f| (to.timestamp_millis() - f.timestamp_millis()).max(0) as u64)
}

/// 경과 = (ended or now) − started − heldMs − (held: now − heldSince) (spec §4); 0 when the
/// todo never started (경과 = 진행부터).
pub fn elapsed_ms(t: &Todo, now: DateTime<Local>) -> u64 {
    let Some(started) = t.started.as_deref() else { return 0 };
    let end = t.ended.as_deref().and_then(parse).map(|e| e.with_timezone(&Local)).unwrap_or(now);
    let held_now = match (t.state, t.held_since.as_deref()) {
        (TodoState::Held, Some(h)) => ms_since(h, now),
        _ => 0,
    };
    ms_since(started, end).saturating_sub(t.held_ms).saturating_sub(held_now)
}

pub fn not_found(id: &str) -> String {
    format!("할일을 찾을 수 없습니다: {id}")
}

fn finished(id: &str) -> String {
    format!("끝난 할일입니다: {id}")
}

/// `todo_start` refusals (contract §1): only a waiting todo starts.
pub fn check_start(t: &Todo) -> Result<(), String> {
    match t.state {
        TodoState::Waiting => Ok(()),
        TodoState::Active => Err(format!("이미 진행 중인 할일입니다: {}", t.id)),
        TodoState::Held => Err(format!("보류 중인 할일입니다 — todo_resume으로 재개하세요: {}", t.id)),
        TodoState::Done => Err(finished(&t.id)),
    }
}

/// Another todo is 진행 (contract §11.1, Q1 = 거부): `먼저 {N}번을 보류나 완료하세요` — N = its
/// head number ([`title_number`]), its id when the title has none — and which one it is.
pub fn busy(active: &Todo) -> String {
    let which = match title_number(&active.title) {
        Some(n) => format!("{n}번을"),
        None => format!("{} 할일을", active.id),
    };
    format!("먼저 {which} 보류나 완료하세요 (진행 중: {} {})", active.id, one_line(&active.title))
}

/// A v1 file (contract §4: every todo `active` from `todo_add`, `started` = the add time), in
/// memory: `added` = the old `started`; active → waiting, not started, no held time; held and
/// done keep their state and `started`.
fn migrate_v1(f: &mut TodoFile) {
    for t in &mut f.todos {
        if t.added.is_empty() {
            t.added = t.started.clone().unwrap_or_default();
        }
        if t.state == TodoState::Active {
            t.state = TodoState::Waiting;
            t.started = None;
            t.held_ms = 0;
            t.held_since = None;
        }
    }
    f.format = TODO_FORMAT;
}

/// Migrate a file older than [`TODO_FORMAT`] (`original` = its text): copy it to
/// [`V1_BAK`] (an existing one is kept), then write the new form. `Err((message, broken))`:
/// the copy failed (broken — nothing changes this run, the original stays) or the write failed
/// (not broken — the next change writes the file again). `f` is migrated either way.
fn migrate(path: &Path, original: &str, f: &mut TodoFile) -> Result<(), (String, bool)> {
    migrate_v1(f);
    let bak = path.with_file_name(V1_BAK);
    if !bak.exists() {
        crate::memo::write_atomic(&bak, original).map_err(|e| {
            (format!("이전 형식의 할일 목록을 {V1_BAK}로 복사하지 못해 이번 실행에서는 할일을 바꾸지 않습니다 — {e}"), true)
        })?;
    }
    let json = serde_json::to_string_pretty(f).map_err(|e| (e.to_string(), false))?;
    crate::memo::write_atomic(path, &json)
        .map_err(|e| (format!("할일 목록을 새 형식으로 쓰지 못했습니다(다음 변경 때 다시 씁니다) — {e}"), false))?;
    eprintln!("[agentboard] 할일 목록을 새 형식(format {TODO_FORMAT})으로 바꿨습니다 — 원본은 .agentboard/{V1_BAK}");
    Ok(())
}

fn open_ids(f: &TodoFile) -> Vec<String> {
    f.todos.iter().filter(|t| t.is_open()).map(|t| t.id.clone()).collect()
}

fn validate(f: &TodoFile) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for t in &f.todos {
        if !seen.insert(t.id.as_str()) {
            return Err(format!("같은 할일 id가 두 번 있습니다: {}", t.id));
        }
    }
    Ok(())
}

/// The next free number: at least the stored `next` and above every `t<N>` id in the file.
fn next_number(f: &TodoFile) -> u64 {
    let max = f.todos.iter().filter_map(|t| t.id.strip_prefix('t')?.parse::<u64>().ok()).max().unwrap_or(0);
    f.next.max(max + 1).max(1)
}

impl TodoStore {
    /// Read `todo.json` (missing = empty). Corrupt (unparseable, a duplicate id) → moved to
    /// `todo.json.bak`, empty list. Older than [`TODO_FORMAT`] → migrated (contract §4): the
    /// original copied to `todo.json.v1.bak`, the new form written; a successful migration is
    /// not a startup error.
    pub fn load(path: PathBuf, notify: Notifier) -> (TodoStore, Vec<String>) {
        let mut errors = Vec::new();
        let mut broken = None;
        let mut file = TodoFile { format: TODO_FORMAT, ..TodoFile::default() };
        match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                let m = format!("할일 목록 파일을 읽을 수 없어 이번 실행에서는 할일을 바꾸지 않습니다 — {e}");
                errors.push(m.clone());
                broken = Some(m);
            }
            Ok(text) => match serde_json::from_str::<TodoFile>(&text)
                .map_err(|e| e.to_string())
                .and_then(|f| validate(&f).map(|_| f))
            {
                Ok(mut f) => {
                    if f.format < TODO_FORMAT {
                        if let Err((m, stop)) = migrate(&path, &text, &mut f) {
                            errors.push(m.clone());
                            if stop {
                                broken = Some(m);
                            }
                        }
                    }
                    file = f;
                }
                Err(e) => {
                    let bak = path.with_file_name("todo.json.bak");
                    match std::fs::rename(&path, &bak) {
                        Ok(()) => errors.push(format!(
                            "할일 목록 파일이 손상되어 빈 목록으로 시작했습니다(원본은 .agentboard/todo.json.bak) — {e}"
                        )),
                        Err(re) => {
                            let m = format!(
                                "할일 목록 파일이 손상되었고 옮기지도 못해 이번 실행에서는 할일을 바꾸지 않습니다 — {e} ({re})"
                            );
                            errors.push(m.clone());
                            broken = Some(m);
                        }
                    }
                }
            },
        }
        file.next = next_number(&file);
        let store = TodoStore {
            path,
            inner: Mutex::new(Inner { file, version: 0, broken }),
            emit_lock: Mutex::new(()),
            notify,
        };
        (store, errors)
    }

    pub fn list(&self) -> TodoList {
        let g = self.inner.lock().unwrap();
        TodoList { version: g.version, todos: g.file.todos.clone() }
    }

    pub fn get(&self, id: &str) -> Option<Todo> {
        self.inner.lock().unwrap().file.todos.iter().find(|t| t.id == id).cloned()
    }

    /// 1-based priority among the open (waiting·active·held) todos; `None` for a done or unknown one.
    pub fn position(&self, id: &str) -> Option<usize> {
        open_ids(&self.inner.lock().unwrap().file).iter().position(|x| x == id).map(|i| i + 1)
    }

    /// Edit a copy; when `f` says it changed, write it, keep it and publish (a failed write
    /// changes nothing). Refused while the store is broken.
    fn mutate<R>(&self, f: impl FnOnce(&mut TodoFile) -> Result<(R, bool), String>) -> Result<R, String> {
        let mut g = self.inner.lock().unwrap();
        if let Some(b) = &g.broken {
            return Err(b.clone());
        }
        let mut next = g.file.clone();
        let (r, changed) = f(&mut next)?;
        if changed {
            let json = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
            crate::memo::write_atomic(&self.path, &json)?;
            g.file = next;
            self.publish(g);
        }
        Ok(r)
    }

    /// [`Self::mutate`] for a change that may end or take out the 진행 todo (done, remove, its
    /// inbox item closed or deleted): afterwards, under the same lock, [`resume_after`] — the one
    /// place of the 자동 재개 rule (T1, 2026-12-06). The second value is the todo it resumed.
    fn mutate_ending<R>(
        &self,
        now: DateTime<Local>,
        f: impl FnOnce(&mut TodoFile) -> Result<(R, bool), String>,
    ) -> Result<(R, Option<Todo>), String> {
        self.mutate(|file| {
            let was = file.todos.iter().find(|t| t.state == TodoState::Active).map(|t| t.id.clone());
            let (r, changed) = f(file)?;
            let resumed = if changed { resume_after(file, was.as_deref(), now) } else { None };
            Ok(((r, resumed), changed))
        })
    }

    fn publish(&self, mut g: MutexGuard<'_, Inner>) {
        g.version += 1;
        let v = g.version;
        let _emit = self.emit_lock.lock().unwrap();
        drop(g);
        (self.notify)(v);
    }

    /// A new todo, waiting (`added` = now, not started). (the todo, its position, the number of
    /// open todos).
    pub fn add(&self, new: NewTodo, top: bool, now: DateTime<Local>) -> Result<(Todo, usize, usize), String> {
        self.mutate(|f| {
            let t = Todo {
                id: format!("t{}", f.next),
                title: new.title,
                text: new.text,
                owner: new.owner,
                item: new.item,
                state: TodoState::Waiting,
                added: stamp(now),
                started: None,
                held_ms: 0,
                held_since: None,
                ended: None,
            };
            f.next += 1;
            if top {
                f.todos.insert(0, t.clone())
            } else {
                f.todos.push(t.clone())
            }
            Ok((with_position(f, t), true))
        })
    }

    /// The 진행 todo (the first in list order, should the file hold more).
    pub fn active(&self) -> Option<Todo> {
        self.inner.lock().unwrap().file.todos.iter().find(|t| t.state == TodoState::Active).cloned()
    }

    /// 대기 → 진행 (`todo_start`): `started` = now; refused per [`check_start`], and — one 진행
    /// at a time, checked here under the lock — while another todo is active, unless
    /// `hold_active` holds that one first ([`make_room`]).
    pub fn start(&self, id: &str, now: DateTime<Local>, hold_active: bool) -> Result<Started, String> {
        self.mutate(|f| {
            let idx = f.todos.iter().position(|t| t.id == id).ok_or_else(|| not_found(id))?;
            check_start(&f.todos[idx])?;
            let held = make_room(f, id, now, hold_active)?;
            let t = &mut f.todos[idx];
            t.state = TodoState::Active;
            t.started = Some(stamp(now));
            let t = t.clone();
            Ok((started(f, t, held), true))
        })
    }

    /// 대기·진행·보류 → 완료 (`todo_done`): an open hold is settled, `ended` = now. The second
    /// value: the 보류 todo that went 진행 because this one was the 진행 one ([`resume_after`]).
    pub fn done(&self, id: &str, now: DateTime<Local>) -> Result<(Todo, Option<Todo>), String> {
        self.mutate_ending(now, |f| {
            let t = f.todos.iter_mut().find(|t| t.id == id).ok_or_else(|| not_found(id))?;
            if t.state == TodoState::Done {
                return Err(finished(id));
            }
            end(t, now);
            Ok((t.clone(), true))
        })
    }

    /// Move an open todo to `position` among the open ones (beyond the end = last). The bool is
    /// true when it newly became the first (`todo_ops` tells the owner 「먼저」 for an active one).
    pub fn move_to(&self, id: &str, position: usize) -> Result<(Todo, bool), String> {
        if position == 0 {
            return Err("position은 1 이상이어야 합니다".into());
        }
        self.mutate(|f| {
            let idx = f.todos.iter().position(|t| t.id == id).ok_or_else(|| not_found(id))?;
            if !f.todos[idx].is_open() {
                return Err(finished(id));
            }
            let before: Vec<String> = f.todos.iter().map(|t| t.id.clone()).collect();
            let was_first = open_ids(f).first().map(String::as_str) == Some(id);
            let t = f.todos.remove(idx);
            let open_at: Vec<usize> =
                f.todos.iter().enumerate().filter(|(_, t)| t.is_open()).map(|(i, _)| i).collect();
            let at = open_at.get(position - 1).copied().unwrap_or(f.todos.len());
            f.todos.insert(at, t.clone());
            let changed = f.todos.iter().map(|t| &t.id).ne(before.iter());
            Ok(((t, position == 1 && !was_first), changed))
        })
    }

    pub fn hold(&self, id: &str, now: DateTime<Local>) -> Result<Todo, String> {
        self.mutate(|f| {
            let t = f.todos.iter_mut().find(|t| t.id == id).ok_or_else(|| not_found(id))?;
            match t.state {
                TodoState::Done => Err(finished(id)),
                TodoState::Waiting => Err(format!("대기 중인 할일입니다 — 보류는 진행 중인 할일만: {id}")),
                TodoState::Held => Err(format!("이미 보류 중인 할일입니다: {id}")),
                TodoState::Active => {
                    t.state = TodoState::Held;
                    t.held_since = Some(stamp(now));
                    Ok((t.clone(), true))
                }
            }
        })
    }

    /// 보류 → 진행 (`todo_resume`): the hold settles; the one-active rule as [`Self::start`].
    pub fn resume(&self, id: &str, now: DateTime<Local>, hold_active: bool) -> Result<Started, String> {
        self.mutate(|f| {
            let idx = f.todos.iter().position(|t| t.id == id).ok_or_else(|| not_found(id))?;
            match f.todos[idx].state {
                TodoState::Done => return Err(finished(id)),
                TodoState::Waiting | TodoState::Active => return Err(format!("보류 중인 할일이 아닙니다: {id}")),
                TodoState::Held => {}
            }
            let held = make_room(f, id, now, hold_active)?;
            let t = &mut f.todos[idx];
            settle(t, now);
            t.state = TodoState::Active;
            let t = t.clone();
            Ok((started(f, t, held), true))
        })
    }

    /// Out of the list (`todo_remove`); the second value as [`Self::done`].
    pub fn remove(&self, id: &str, now: DateTime<Local>) -> Result<(Todo, Option<Todo>), String> {
        self.mutate_ending(now, |f| {
            let idx = f.todos.iter().position(|t| t.id == id).ok_or_else(|| not_found(id))?;
            Ok((f.todos.remove(idx), true))
        })
    }

    /// The inbox item `item` was deleted: all its todos (done ones too) out, in their order; the
    /// second value as [`Self::done`].
    pub fn remove_item(&self, item: &str, now: DateTime<Local>) -> Result<(Vec<Todo>, Option<Todo>), String> {
        self.mutate_ending(now, |f| {
            let (gone, keep): (Vec<Todo>, Vec<Todo>) = std::mem::take(&mut f.todos).into_iter().partition(|t| t.item == item);
            f.todos = keep;
            let changed = !gone.is_empty();
            Ok((gone, changed))
        })
    }

    /// Every todo out (done ones too); the removed ones in their order.
    pub fn clear(&self) -> Result<Vec<Todo>, String> {
        self.mutate(|f| {
            let all = std::mem::take(&mut f.todos);
            let changed = !all.is_empty();
            Ok((all, changed))
        })
    }

    /// The user confirmed `item` done in the inbox (`bridge::confirm_done`, policy
    /// `todo_ops::CONFIRM_ENDS_TODOS` — its only caller): every open todo of the item, waiting
    /// ones too, ends now. A Manager's close proposal changes no todo. The second value as
    /// [`Self::done`] (another item's 보류 todo, when this item's 진행 one ended).
    pub fn finish_item(&self, item: &str, now: DateTime<Local>) -> Result<(Vec<Todo>, Option<Todo>), String> {
        self.mutate_ending(now, |f| {
            let mut ended = Vec::new();
            for t in f.todos.iter_mut().filter(|t| t.item == item && t.is_open()) {
                end(t, now);
                ended.push(t.clone());
            }
            let changed = !ended.is_empty();
            Ok((ended, changed))
        })
    }

    /// A role tab was renamed (R29): its todos follow the new name.
    pub fn rename_owner(&self, old: &str, new: &str) -> Result<(), String> {
        self.mutate(|f| {
            let mut changed = false;
            for t in f.todos.iter_mut().filter(|t| t.owner == old) {
                t.owner = new.to_string();
                changed = true;
            }
            Ok(((), changed))
        })
    }
}

/// A held todo's open hold goes into `held_ms` (resume / finish).
fn settle(t: &mut Todo, now: DateTime<Local>) {
    if let Some(h) = t.held_since.take() {
        t.held_ms += ms_since(&h, now);
    }
}

/// → 완료 now (the hold settled; a waiting one stays without `started`).
fn end(t: &mut Todo, now: DateTime<Local>) {
    settle(t, now);
    t.state = TodoState::Done;
    t.ended = Some(stamp(now));
}

/// 자동 재개 (T1, 2026-12-06 — the user's 「끼어든 일을 끝내면 하던 일로 돌아간다」): `was`, the
/// todo that was 진행 before a change, is now done or gone and nothing else is 진행 → the 보류
/// todo held last (latest `heldSince`; equal ones: the first in list order) goes 진행 again, its
/// hold settled. Nothing when `was` is still open (it was held, not ended) or none is held. Under
/// the store lock; nobody is told (보류·재개 are the user's own record).
fn resume_after(f: &mut TodoFile, was: Option<&str>, now: DateTime<Local>) -> Option<Todo> {
    let was = was?;
    if f.todos.iter().any(|t| t.state == TodoState::Active || (t.id == was && t.is_open())) {
        return None;
    }
    let held_at = |t: &Todo| t.held_since.as_deref().and_then(parse).map(|d| d.timestamp_millis());
    let mut pick: Option<(usize, Option<i64>)> = None;
    for (i, t) in f.todos.iter().enumerate().filter(|(_, t)| t.state == TodoState::Held) {
        let at = held_at(t);
        if pick.is_none_or(|(_, best)| at > best) {
            pick = Some((i, at));
        }
    }
    let t = &mut f.todos[pick?.0];
    settle(t, now);
    t.state = TodoState::Active;
    Some(t.clone())
}

/// (`t`, its position among the open todos, their number) — `t` must be open and in `f`.
fn with_position(f: &TodoFile, t: Todo) -> (Todo, usize, usize) {
    let open = open_ids(f);
    let pos = open.iter().position(|x| *x == t.id).map_or(0, |i| i + 1);
    (t, pos, open.len())
}

fn started(f: &TodoFile, t: Todo, held: Vec<Todo>) -> Started {
    let (todo, position, total) = with_position(f, t);
    Started { todo, position, total, held }
}

/// The one-active rule (contract §11.1), under the lock: another active todo refuses the
/// change ([`busy`]) or — with `hold_active` — is held now and returned.
fn make_room(f: &mut TodoFile, id: &str, now: DateTime<Local>, hold_active: bool) -> Result<Vec<Todo>, String> {
    let mut held = Vec::new();
    for t in f.todos.iter_mut().filter(|t| t.state == TodoState::Active && t.id != id) {
        if !hold_active {
            return Err(busy(t));
        }
        t.state = TodoState::Held;
        t.held_since = Some(stamp(now));
        held.push(t.clone());
    }
    Ok(held)
}

// ───────────────────────── titles, instructions, messages (spec §5) ─────────────────────────

/// The head number of a title — the user's 「N번」 (contract §8: `6. Keep` → `6`, `23) LCD` →
/// `23`, `c54e-1. keep` → `c54e-1`; `1.5V 측정`, `OTA 정리` → none): digits, or letters/digits
/// joined by hyphens, then `.`/`)`, whitespace and more title. The same rule as `titleNumber` in
/// src/todo-logic.js (change both together).
pub fn title_number(title: &str) -> Option<&str> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*([0-9]+|[A-Za-z0-9]+(?:-[A-Za-z0-9]+)+)[.)]\s+\S").expect("title number regex"));
    RE.captures(title).and_then(|c| c.get(1)).map(|m| m.as_str())
}

/// One line, 1..=[`crate::mcp_tools::TITLE_MAX`] characters.
pub fn clean_title(s: &str) -> Result<String, String> {
    let t = one_line(s);
    if t.is_empty() {
        return Err("제목이 비어 있습니다".into());
    }
    let max = crate::mcp_tools::TITLE_MAX;
    if t.chars().count() > max {
        return Err(format!("제목이 너무 깁니다(최대 {max}자)"));
    }
    Ok(t)
}

/// The instruction as relayed (`inbox::clean_instruction`), but an empty one is allowed.
pub fn clean_todo_text(s: &str) -> Result<String, String> {
    match inbox::clean_instruction(s) {
        Ok(t) => Ok(t),
        Err(_) if s.chars().all(|c| c.is_whitespace() || c.is_control()) => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// `todo_start` → the owner Manager (the old `todo_add` message, same form — the installed
/// manager role reads 「[AgentBoard] 할일 — 항목 …」 as the user's instruction).
pub fn start_message(t: &Todo, position: usize, total: usize) -> String {
    format!(
        "[AgentBoard] 할일 — 항목 {} ({}): {}\n지시: {}\n우선순위: {position}번째(전체 {total}건)\n진행 메모는 inbox_note, 끝나면 inbox_propose_close.",
        t.item,
        one_line(&t.owner),
        one_line(&t.title),
        inbox::todo_text_shown(&t.text)
    )
}

/// `todo_move` to the top → the owner Manager.
pub fn first_message(t: &Todo) -> String {
    format!("[AgentBoard] 할일 먼저 — 항목 {}: {} — 다른 일보다 먼저 하라.", t.item, one_line(&t.title))
}

/// An inbox item was deleted (`inbox_delete`) → its owner Manager, once; `cancelled` = the
/// underway (진행·보류) todos that went with it — waiting ones were never sent.
pub fn item_deleted_message(it: &crate::inbox::InboxItem, cancelled: &[Todo]) -> String {
    let mut m = format!(
        "[AgentBoard] 인박스 항목 삭제 — 항목 {} ({}): {}\n사용자가 이 항목을 삭제했다(기록 삭제). 이 항목 일은 멈춘다.",
        it.id,
        one_line(&it.owner_name),
        one_line(&it.title)
    );
    if !cancelled.is_empty() {
        let list: Vec<String> = cancelled.iter().map(|t| format!("{} {}", t.id, one_line(&t.title))).collect();
        m.push_str(&format!("\n함께 취소된 할일: {}", list.join(", ")));
    }
    m
}

/// What the owner Manager hears besides the start and 「먼저」. Hold and resume are not told
/// (2026-12-06): they are the user's own focus record and the Manager keeps working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Cancel,
    Done,
}

/// → the owner Manager: `todo_remove`·`todo_clear` of an underway (진행·보류) todo, one line;
/// `todo_done` from any state (완료 = 종료, Q2), with a second line that tells it to tidy up.
pub fn notice_message(n: Notice, t: &Todo) -> String {
    let w = match n {
        Notice::Cancel => "취소",
        Notice::Done => "완료",
    };
    let head = format!("[AgentBoard] 할일 {w} — 항목 {}: {}", t.item, one_line(&t.title));
    match n {
        Notice::Done => format!("{head}\n사용자가 이 할일을 완료로 처리했다. 마무리 정리하고, 항목 전체가 끝났으면 inbox_propose_close."),
        Notice::Cancel => head,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn at(h: u32, m: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 11, 30, h, m, 0).unwrap()
    }
    fn store(dir: &Path) -> (TodoStore, Arc<AtomicU64>) {
        let last = Arc::new(AtomicU64::new(0));
        let l = last.clone();
        let (s, errs) = TodoStore::load(dir.join(TODO_FILE), Arc::new(move |v| l.store(v, Ordering::SeqCst)));
        assert!(errs.is_empty(), "{errs:?}");
        (s, last)
    }
    fn new(title: &str, owner: &str, item: &str) -> NewTodo {
        NewTodo { title: title.into(), text: String::new(), owner: owner.into(), item: item.into() }
    }
    fn ids(s: &TodoStore) -> Vec<String> {
        s.list().todos.into_iter().map(|t| t.id).collect()
    }

    #[test]
    fn order_is_kept_on_disk_and_top_goes_first() {
        let d = tempfile::tempdir().unwrap();
        let (s, last) = store(d.path());
        assert_eq!(s.add(new("a", "billing", "i1"), false, at(9, 0)).unwrap().1, 1);
        s.add(new("b", "billing", "i1"), false, at(9, 1)).unwrap();
        let (c, pos, total) = s.add(new("c", "ops", "i2"), true, at(9, 2)).unwrap();
        assert_eq!((c.id.as_str(), pos, total), ("t3", 1, 3));
        assert_eq!(ids(&s), ["t3", "t1", "t2"]);
        assert_eq!((c.state, c.added.clone(), c.started.clone()), (TodoState::Waiting, stamp(at(9, 2)), None), "added = 대기");
        assert!(last.load(Ordering::SeqCst) >= 3, "todo-changed per change");
        assert!(!d.path().join(".agentboard/todo.json.tmp").exists());
        let disk: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(d.path().join(TODO_FILE)).unwrap()).unwrap();
        assert_eq!((disk["format"].as_u64(), disk["todos"][0]["started"].is_null()), (Some(2), true), "{disk}");
        // reload: same order, the id counter goes on
        let (again, _) = store(d.path());
        assert_eq!(ids(&again), ["t3", "t1", "t2"]);
        assert_eq!(again.add(new("d", "ops", "i2"), false, at(9, 3)).unwrap().0.id, "t4");
    }

    #[test]
    fn positions_count_open_todos_only() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        for (t, item) in [("a", "i1"), ("b", "i2"), ("c", "i1"), ("d", "i3")] {
            s.add(new(t, "billing", item), false, at(9, 0)).unwrap();
        }
        s.finish_item("i2", at(10, 0)).unwrap(); // t2 done
        assert_eq!(s.position("t2"), None);
        assert_eq!((s.position("t3"), s.position("t4")), (Some(2), Some(3)));
        let (t, first) = s.move_to("t4", 1).unwrap();
        assert!(first && t.id == "t4");
        assert_eq!(s.position("t4"), Some(1));
        assert!(!s.move_to("t4", 1).unwrap().1, "already first: no 「먼저」");
        assert!(!s.move_to("t1", 99).unwrap().1, "beyond the end = last");
        assert_eq!(s.position("t1"), Some(3));
        assert!(s.move_to("t1", 0).unwrap_err().contains("1 이상"));
        assert!(s.move_to("t2", 1).unwrap_err().contains("끝난 할일"));
        assert!(s.move_to("nope", 1).unwrap_err().contains("찾을 수 없습니다"));
    }

    #[test]
    fn held_time_is_settled_and_elapsed_matches_the_spec() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        let t = s.add(new("a", "billing", "i1"), false, at(8, 0)).unwrap().0;
        assert_eq!(elapsed_ms(&t, at(10, 0)), 0, "경과 = 진행부터: a waiting todo has none");
        let t = s.start("t1", at(9, 0), false).unwrap().todo;
        assert_eq!(elapsed_ms(&t, at(10, 0)), 3_600_000);
        let held = s.hold("t1", at(10, 0)).unwrap();
        assert_eq!((held.state, held.held_since.clone()), (TodoState::Held, Some(stamp(at(10, 0)))));
        assert_eq!(elapsed_ms(&held, at(10, 15)), 3_600_000, "stops while held");
        assert!(s.hold("t1", at(10, 5)).unwrap_err().contains("이미 보류"));
        let back = s.resume("t1", at(10, 30), false).unwrap().todo;
        assert_eq!((back.state, back.held_ms, back.held_since.clone()), (TodoState::Active, 1_800_000, None));
        assert!(s.resume("t1", at(10, 31), false).unwrap_err().contains("보류 중인 할일이 아닙니다"));
        assert_eq!(elapsed_ms(&back, at(11, 0)), 5_400_000);
        // held at the end: the open hold is settled into heldMs
        s.hold("t1", at(11, 0)).unwrap();
        let (done, resumed) = s.finish_item("i1", at(11, 30)).unwrap();
        assert_eq!((done.len(), resumed), (1, None), "held, not 진행: nothing to resume");
        let t = s.get("t1").unwrap();
        assert_eq!((t.state, t.held_ms, t.held_since.clone(), t.ended.clone()), (TodoState::Done, 3_600_000, None, Some(stamp(at(11, 30)))));
        assert_eq!(elapsed_ms(&t, at(15, 0)), 5_400_000, "fixed once done");
        for e in [s.hold("t1", at(12, 0)).unwrap_err(), s.resume("t1", at(12, 0), false).unwrap_err()] {
            assert!(e.contains("끝난 할일"), "{e}");
        }
    }

    /// 인박스 완료 확인 (CONFIRM_ENDS_TODOS): every open todo of the item ends, waiting ones too.
    #[test]
    fn finish_item_ends_only_that_items_open_todos() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        s.add(new("a", "billing", "X"), false, at(9, 0)).unwrap();
        s.add(new("b", "billing", "X"), false, at(9, 0)).unwrap();
        s.add(new("c", "billing", "Y"), false, at(9, 0)).unwrap();
        s.add(new("d", "billing", "X"), false, at(9, 0)).unwrap();
        s.start("t2", at(9, 10), false).unwrap();
        s.hold("t2", at(9, 20)).unwrap();
        s.start("t1", at(9, 30), false).unwrap();
        let ended: Vec<String> = s.finish_item("X", at(10, 0)).unwrap().0.into_iter().map(|t| t.id).collect();
        assert_eq!(ended, ["t1", "t2", "t4"]);
        let t4 = s.get("t4").unwrap();
        assert_eq!((t4.state, t4.started.clone(), t4.ended.clone()), (TodoState::Done, None, Some(stamp(at(10, 0)))));
        assert_eq!(elapsed_ms(&t4, at(11, 0)), 0);
        assert_eq!(s.get("t3").unwrap().state, TodoState::Waiting);
        assert!(s.finish_item("X", at(11, 0)).unwrap().0.is_empty(), "again: nothing left to end");
    }

    /// Contract §1: 대기 → 진행 (todo_start) ⇄ 보류 → 완료 (todo_done), refusals change nothing.
    #[test]
    fn start_hold_done_transitions_and_refusals() {
        let d = tempfile::tempdir().unwrap();
        let (s, last) = store(d.path());
        for t in ["a", "b", "c"] {
            s.add(new(t, "billing", "X"), false, at(8, 0)).unwrap();
        }
        // a waiting todo cannot be held or resumed
        let v = last.load(Ordering::SeqCst);
        assert_eq!(s.hold("t1", at(9, 0)).unwrap_err(), "대기 중인 할일입니다 — 보류는 진행 중인 할일만: t1");
        assert_eq!(s.resume("t1", at(9, 0), false).unwrap_err(), "보류 중인 할일이 아닙니다: t1");
        assert_eq!(last.load(Ordering::SeqCst), v, "a refusal publishes nothing");
        // start: position among the open todos
        let Started { todo: t, position: pos, total, .. } = s.start("t2", at(9, 0), false).unwrap();
        assert_eq!((t.state, t.started.clone(), t.added.clone(), pos, total), (TodoState::Active, Some(stamp(at(9, 0))), stamp(at(8, 0)), 2, 3));
        assert_eq!(s.start("t2", at(9, 1), false).unwrap_err(), "이미 진행 중인 할일입니다: t2");
        s.hold("t2", at(9, 30)).unwrap();
        assert_eq!(s.start("t2", at(9, 31), false).unwrap_err(), "보류 중인 할일입니다 — todo_resume으로 재개하세요: t2");
        assert!(s.start("nope", at(9, 31), false).unwrap_err().contains("찾을 수 없습니다"));
        // done from held: the hold settles, elapsed fixed
        let t = s.done("t2", at(10, 0)).unwrap().0;
        assert_eq!((t.state, t.held_ms, t.held_since.clone(), t.ended.clone()), (TodoState::Done, 1_800_000, None, Some(stamp(at(10, 0)))));
        assert_eq!(elapsed_ms(&t, at(12, 0)), 1_800_000);
        // done straight from waiting: no start, elapsed 0
        let t = s.done("t1", at(10, 0)).unwrap().0;
        assert_eq!((t.state, t.started.clone()), (TodoState::Done, None));
        // done from active
        s.start("t3", at(10, 0), false).unwrap();
        assert_eq!(s.done("t3", at(11, 0)).unwrap().0.ended, Some(stamp(at(11, 0))));
        // a done todo refuses everything
        for e in [s.start("t1", at(12, 0), false).unwrap_err(), s.done("t1", at(12, 0)).unwrap_err(), s.hold("t1", at(12, 0)).unwrap_err()] {
            assert_eq!(e, "끝난 할일입니다: t1");
        }
        assert!(s.done("nope", at(12, 0)).unwrap_err().contains("찾을 수 없습니다"));
        // on disk after a reload
        let (again, _) = store(d.path());
        assert_eq!(again.list().todos, s.list().todos);
    }

    /// Contract §11.1 (Q1 = 거부): one 진행 at a time — start and resume refuse while another
    /// todo is active, naming it by its head number (else its id); nothing changes.
    #[test]
    fn only_one_todo_is_active_at_a_time() {
        let d = tempfile::tempdir().unwrap();
        let (s, last) = store(d.path());
        for t in ["6. Keep-alive", "OTA 정리", "c"] {
            s.add(new(t, "billing", "X"), false, at(8, 0)).unwrap();
        }
        assert!(s.start("t1", at(9, 0), false).unwrap().held.is_empty());
        let v = last.load(Ordering::SeqCst);
        let before = s.list().todos;
        assert_eq!(s.start("t2", at(9, 1), false).unwrap_err(), "먼저 6번을 보류나 완료하세요 (진행 중: t1 6. Keep-alive)");
        assert_eq!((s.list().todos, last.load(Ordering::SeqCst)), (before, v), "a refusal changes and publishes nothing");
        // held: another may start; the held one cannot resume while that one runs
        s.hold("t1", at(9, 10)).unwrap();
        s.start("t2", at(9, 11), false).unwrap();
        let before = s.list().todos;
        assert_eq!(s.resume("t1", at(9, 20), false).unwrap_err(), "먼저 t2 할일을 보류나 완료하세요 (진행 중: t2 OTA 정리)", "no head number: the id");
        assert_eq!(s.start("t3", at(9, 20), false).unwrap_err(), "먼저 t2 할일을 보류나 완료하세요 (진행 중: t2 OTA 정리)");
        assert_eq!(s.list().todos, before);
        // its own state is refused first (이미 진행 중 / 보류 중 …)
        assert_eq!(s.start("t2", at(9, 21), false).unwrap_err(), "이미 진행 중인 할일입니다: t2");
        assert_eq!(s.start("t1", at(9, 21), false).unwrap_err(), "보류 중인 할일입니다 — todo_resume으로 재개하세요: t1");
        // once it is done, the held one comes back by itself (자동 재개, held 9:10 → 9:30)
        let r = s.done("t2", at(9, 30)).unwrap().1.expect("t1 resumed");
        assert_eq!((r.id.as_str(), r.state, r.held_ms, r.held_since.clone()), ("t1", TodoState::Active, 1_200_000, None));
        assert_eq!(s.active().map(|t| t.id), Some("t1".into()));
    }

    /// `hold_active` (the START_HOLDS_ACTIVE = true path): the active one is held first and
    /// comes back in `held`; the new one starts.
    #[test]
    fn hold_active_holds_the_running_todo_first() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        for t in ["a", "b"] {
            s.add(new(t, "billing", "X"), false, at(8, 0)).unwrap();
        }
        s.start("t1", at(9, 0), true).unwrap();
        let r = s.start("t2", at(9, 30), true).unwrap();
        assert_eq!((r.todo.id.as_str(), r.todo.state, r.position, r.total), ("t2", TodoState::Active, 2, 2));
        let held: Vec<(String, TodoState, Option<String>)> = r.held.into_iter().map(|t| (t.id, t.state, t.held_since)).collect();
        assert_eq!(held, [("t1".to_string(), TodoState::Held, Some(stamp(at(9, 30))))]);
        assert_eq!(s.get("t1").unwrap().state, TodoState::Held, "kept on the list");
        // resume the other way round
        let r = s.resume("t1", at(10, 0), true).unwrap();
        assert_eq!((r.todo.state, r.todo.held_ms), (TodoState::Active, 1_800_000));
        assert_eq!(r.held.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t2"]);
        assert_eq!(s.get("t2").unwrap().state, TodoState::Held);
    }

    /// 자동 재개 (T1, 2026-12-06): when the 진행 todo is done, the 보류 one held last (latest
    /// heldSince) goes 진행 — its hold settled — and the others stay held; one at a time.
    #[test]
    fn done_of_the_active_todo_resumes_the_one_held_last() {
        let d = tempfile::tempdir().unwrap();
        let (s, last) = store(d.path());
        for t in ["a", "b", "c"] {
            s.add(new(t, "billing", "X"), false, at(8, 0)).unwrap();
        }
        s.start("t1", at(9, 0), false).unwrap();
        s.hold("t1", at(9, 10)).unwrap();
        s.start("t2", at(9, 20), false).unwrap();
        s.hold("t2", at(9, 30)).unwrap();
        s.start("t3", at(9, 40), false).unwrap();
        let v = last.load(Ordering::SeqCst);
        let (t3, resumed) = s.done("t3", at(10, 0)).unwrap();
        assert_eq!(t3.state, TodoState::Done);
        let r = resumed.expect("t2 was held last");
        assert_eq!((r.id.as_str(), r.state, r.held_ms, r.held_since.clone()), ("t2", TodoState::Active, 1_800_000, None));
        assert_eq!(last.load(Ordering::SeqCst), v + 1, "one change, one todo-changed");
        assert_eq!(s.get("t1").unwrap().state, TodoState::Held, "the older hold stays");
        // on disk as well
        let (again, _) = store(d.path());
        assert_eq!(again.get("t2").unwrap().state, TodoState::Active);
        // the next one: t2 done → t1 (held 9:10 → 10:30)
        let r = s.done("t2", at(10, 30)).unwrap().1.expect("t1");
        assert_eq!((r.id.as_str(), r.held_ms), ("t1", 4_800_000));
        // nothing held any more: nothing resumes
        assert_eq!(s.done("t1", at(11, 0)).unwrap().1, None);
        assert_eq!(s.active(), None);
    }

    /// Only the 진행 todo ending starts it: a waiting or held one done, a hold, a waiting one
    /// removed change nothing else; removing the 진행 one and an inbox item closed or deleted
    /// with it do resume; equal hold times go to the first in list order.
    #[test]
    fn only_the_active_todo_ending_resumes_and_every_way_counts() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        for (t, item) in [("a", "X"), ("b", "Y"), ("c", "Z"), ("w", "W"), ("w2", "W")] {
            s.add(new(t, "billing", item), false, at(8, 0)).unwrap();
        }
        // t1, t2 held at the same minute; t3 active
        s.start("t1", at(9, 0), false).unwrap();
        s.hold("t1", at(9, 10)).unwrap();
        s.start("t2", at(9, 11), false).unwrap();
        s.hold("t2", at(9, 10)).unwrap();
        // a hold of the 진행 one is not an end: nothing resumes, t2 stays held
        assert_eq!(s.get("t2").unwrap().state, TodoState::Held);
        s.start("t3", at(9, 20), false).unwrap();
        assert_eq!(s.done("t4", at(9, 30)).unwrap().1, None, "a waiting one done");
        assert_eq!(s.remove("t5", at(9, 30)).unwrap().1, None, "a waiting one removed");
        assert_eq!(s.active().map(|t| t.id), Some("t3".into()));
        // removing the 진행 one: the tie goes to t1 (first in list order)
        assert_eq!(s.remove("t3", at(9, 40)).unwrap().1.map(|t| t.id), Some("t1".into()));
        // a held one done: nothing resumes (t1 still 진행)
        assert_eq!(s.done("t2", at(9, 45)).unwrap().1, None);
        // the inbox item of the 진행 one closed: another item's held todo comes back
        s.add(new("e", "billing", "E"), false, at(9, 50)).unwrap(); // t6
        s.hold("t1", at(9, 50)).unwrap();
        s.start("t6", at(9, 51), false).unwrap();
        let (ended, resumed) = s.finish_item("E", at(10, 0)).unwrap();
        assert_eq!((ended.len(), resumed.map(|t| t.id)), (1, Some("t1".to_string())));
        // … and deleted
        s.add(new("f", "billing", "F"), false, at(10, 5)).unwrap(); // t7
        s.hold("t1", at(10, 5)).unwrap();
        s.start("t7", at(10, 6), false).unwrap();
        let (gone, resumed) = s.remove_item("F", at(10, 10)).unwrap();
        assert_eq!((gone.len(), resumed.map(|t| t.id)), (1, Some("t1".to_string())));
        // a failed change resumes nothing
        assert!(s.done("nope", at(10, 20)).is_err());
        assert_eq!(s.active().map(|t| t.id), Some("t1".into()));
    }

    #[test]
    fn a_todo_without_an_owner_is_personal() {
        let mut t = sample();
        assert!(!t.is_personal());
        for owner in ["", "  "] {
            t.owner = owner.into();
            assert!(t.is_personal(), "{owner:?}");
        }
    }

    /// The installed v1 shape (contract §4 sample): no `format`, no `added`, every todo had
    /// `started`; some lack `heldSince`/`ended`.
    const V1: &str = r#"{"next":4,"todos":[{"id":"t1","title":"a","text":"","owner":"RTCmod","item":"20261130-154114-9992","state":"done","started":"2026-11-30T15:42:18+09:00","heldMs":0,"ended":"2026-11-30T16:00:00+09:00"},{"id":"t2","title":"6. Keep-alive","text":"x","owner":"RTCmod","item":"20261130-154114-9992","state":"active","started":"2026-11-30T15:42:19+09:00","heldMs":600000},{"id":"t3","title":"c","text":"","owner":"RTCmod","item":"i2","state":"held","started":"2026-11-30T15:43:00+09:00","heldMs":0,"heldSince":"2026-11-30T16:10:00+09:00","ended":null}]}"#;

    fn write_v1(dir: &Path) -> PathBuf {
        let path = dir.join(TODO_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, V1).unwrap();
        path
    }

    #[test]
    fn a_v1_file_is_migrated_once_and_its_original_kept() {
        let d = tempfile::tempdir().unwrap();
        let path = write_v1(d.path());
        let (s, errs) = TodoStore::load(path.clone(), Arc::new(|_| {}));
        assert!(errs.is_empty(), "a migration is no error: {errs:?}");
        let get = |id: &str| s.get(id).unwrap();
        let t1 = get("t1");
        assert_eq!((t1.state, t1.added.as_str(), t1.started.as_deref()), (TodoState::Done, "2026-11-30T15:42:18+09:00", Some("2026-11-30T15:42:18+09:00")));
        let t2 = get("t2");
        assert_eq!(
            (t2.state, t2.added.as_str(), t2.started.clone(), t2.held_ms, t2.held_since.clone()),
            (TodoState::Waiting, "2026-11-30T15:42:19+09:00", None, 0, None),
            "active → 대기, the add time kept"
        );
        let t3 = get("t3");
        assert_eq!((t3.state, t3.added.as_str(), t3.started.as_deref(), t3.held_since.as_deref()), (TodoState::Held, "2026-11-30T15:43:00+09:00", Some("2026-11-30T15:43:00+09:00"), Some("2026-11-30T16:10:00+09:00")));
        let bak = d.path().join(".agentboard/todo.json.v1.bak");
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), V1, "the original, byte for byte");
        let disk: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!((disk["format"].as_u64(), disk["next"].as_u64()), (Some(2), Some(4)));
        assert_eq!((disk["todos"][1]["state"].as_str(), disk["todos"][1]["started"].is_null()), (Some("waiting"), true));
        assert!(!d.path().join(".agentboard/todo.json.bak").exists());
        // the next load: format 2, nothing migrated again (the start stays), the backup untouched
        s.start("t2", at(9, 0), false).unwrap();
        let (again, errs) = TodoStore::load(path.clone(), Arc::new(|_| {}));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(again.get("t2").unwrap().state, TodoState::Active);
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), V1);
        assert_eq!(again.add(new("d", "RTCmod", "i2"), false, at(9, 0)).unwrap().0.id, "t4");
        // an older file again (e.g. the old app wrote it back): migrated, the first backup kept
        std::fs::write(&path, r#"{"next":1,"todos":[]}"#).unwrap();
        let (_, errs) = TodoStore::load(path.clone(), Arc::new(|_| {}));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), V1, "an existing v1.bak is never overwritten");
    }

    #[test]
    fn a_migration_that_cannot_copy_the_original_changes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let path = write_v1(d.path());
        // the copy goes through todo.json.v1.bak.tmp: a directory there makes it fail
        std::fs::create_dir_all(d.path().join(".agentboard/todo.json.v1.bak.tmp")).unwrap();
        let (s, errs) = TodoStore::load(path.clone(), Arc::new(|_| {}));
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("todo.json.v1.bak") && errs[0].contains("바꾸지 않습니다"), "{errs:?}");
        assert_eq!(s.get("t2").unwrap().state, TodoState::Waiting, "the list shows the migrated form");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), V1, "the original stays");
        assert!(s.start("t2", at(9, 0), false).unwrap_err().contains("todo.json.v1.bak"), "broken: every change refused");
        assert!(s.add(new("x", "RTCmod", "i2"), false, at(9, 0)).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), V1);
    }

    #[test]
    fn a_migration_that_cannot_write_is_written_by_the_next_change() {
        let d = tempfile::tempdir().unwrap();
        let path = write_v1(d.path());
        let tmp = d.path().join(".agentboard/todo.json.tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let (s, errs) = TodoStore::load(path.clone(), Arc::new(|_| {}));
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("새 형식으로 쓰지 못했습니다"), "{errs:?}");
        assert_eq!(std::fs::read_to_string(d.path().join(".agentboard/todo.json.v1.bak")).unwrap(), V1);
        assert_eq!(s.get("t2").unwrap().state, TodoState::Waiting);
        std::fs::remove_dir(&tmp).unwrap();
        s.start("t2", at(9, 0), false).unwrap();
        let disk: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!((disk["format"].as_u64(), disk["todos"][1]["state"].as_str()), (Some(2), Some("active")));
        assert_eq!(disk["todos"][1]["added"], "2026-11-30T15:42:19+09:00");
    }

    /// An inbox item was deleted (2026-11-30): every todo on it leaves the list (done ones
    /// too, so no card points at a missing item); the removed ones come back in order.
    #[test]
    fn remove_item_takes_all_todos_of_the_item() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        s.add(new("a", "billing", "X"), false, at(9, 0)).unwrap();
        s.add(new("b", "ops", "Y"), false, at(9, 0)).unwrap();
        s.add(new("c", "billing", "X"), false, at(9, 0)).unwrap();
        s.finish_item("X", at(10, 0)).unwrap();
        s.add(new("d", "billing", "X"), false, at(10, 5)).unwrap();
        let gone: Vec<String> = s.remove_item("X", at(11, 0)).unwrap().0.into_iter().map(|t| t.id).collect();
        assert_eq!(gone, ["t1", "t3", "t4"]);
        assert_eq!(s.list().todos.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t2"]);
        assert!(s.remove_item("X", at(11, 0)).unwrap().0.is_empty(), "again: nothing");
    }

    #[test]
    fn remove_clear_and_rename() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        s.add(new("a", "billing", "X"), false, at(9, 0)).unwrap();
        s.add(new("b", "ops", "Y"), false, at(9, 0)).unwrap();
        s.rename_owner("billing", "billing2").unwrap();
        assert_eq!(s.get("t1").unwrap().owner, "billing2");
        assert_eq!(s.remove("t1", at(9, 5)).unwrap().0.id, "t1");
        assert!(s.remove("t1", at(9, 5)).is_err());
        assert_eq!(s.clear().unwrap().len(), 1);
        assert!(s.list().todos.is_empty());
        assert_eq!(s.add(new("c", "ops", "Y"), false, at(9, 0)).unwrap().0.id, "t3", "ids are never reused");
    }

    #[test]
    fn corrupt_file_is_moved_aside_and_the_list_starts_empty() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(TODO_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        let (s, errs) = TodoStore::load(path.clone(), Arc::new(|_| {}));
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("손상") && errs[0].contains("todo.json.bak"), "{errs:?}");
        assert_eq!(std::fs::read_to_string(d.path().join(".agentboard/todo.json.bak")).unwrap(), "{ not json");
        assert!(s.list().todos.is_empty());
        s.add(new("a", "billing", "X"), false, at(9, 0)).unwrap(); // writable again
        // duplicate ids are corrupt too
        std::fs::write(&path, r#"{"next":3,"todos":[{"id":"t1","title":"a","text":"","owner":"o","item":"i","state":"active","started":"2026-11-30T09:00:00+09:00","heldMs":0},{"id":"t1","title":"b","text":"","owner":"o","item":"i","state":"active","started":"2026-11-30T09:00:00+09:00","heldMs":0}]}"#).unwrap();
        let (_, errs) = TodoStore::load(path, Arc::new(|_| {}));
        assert!(errs[0].contains("손상"), "{errs:?}");
        assert!(!d.path().join(".agentboard/todo.json.v1.bak").exists(), "corrupt is judged before any migration");
    }

    fn sample() -> Todo {
        Todo {
            id: "t3".into(),
            title: "정산\n재실행".into(),
            text: "오늘 안에\n결과 보고".into(),
            owner: "billing".into(),
            item: "20261130-091205-a1b2".into(),
            state: TodoState::Active,
            added: String::new(),
            started: None,
            held_ms: 0,
            held_since: None,
            ended: None,
        }
    }

    #[test]
    fn messages_have_the_exact_format() {
        let t = sample();
        assert_eq!(
            start_message(&t, 2, 5),
            "[AgentBoard] 할일 — 항목 20261130-091205-a1b2 (billing): 정산 재실행\n지시: 오늘 안에\n결과 보고\n우선순위: 2번째(전체 5건)\n진행 메모는 inbox_note, 끝나면 inbox_propose_close."
        );
        let mut empty = sample();
        empty.text.clear();
        assert!(start_message(&empty, 1, 1).contains("\n지시: (없음 — 제목대로)\n"));
        assert_eq!(
            notice_message(Notice::Done, &t),
            "[AgentBoard] 할일 완료 — 항목 20261130-091205-a1b2: 정산 재실행\n사용자가 이 할일을 완료로 처리했다. 마무리 정리하고, 항목 전체가 끝났으면 inbox_propose_close.",
            "완료 = 종료 (Q2): two lines, the owner tidies up"
        );
        assert_eq!(first_message(&t), "[AgentBoard] 할일 먼저 — 항목 20261130-091205-a1b2: 정산 재실행 — 다른 일보다 먼저 하라.");
        assert_eq!(notice_message(Notice::Cancel, &t), "[AgentBoard] 할일 취소 — 항목 20261130-091205-a1b2: 정산 재실행");
    }

    /// The same table as `titleNumber` in tests/js/todo.test.mjs (contract §8, §11.1).
    #[test]
    fn title_number_is_the_head_number_of_a_title() {
        let rows = [
            ("6. Keep-alive 점검", Some("6")),
            ("c54e-1. keep", Some("c54e-1")),
            ("23) LCD", Some("23")),
            ("G1-DS-3) 회로", Some("G1-DS-3")),
            ("  7.   앞 공백", Some("7")),
            ("1.5V 측정", None),
            ("OTA 정리", None),
            ("Fix. 글자만", None),
            ("12.붙음", None),
            ("6.", None),
            ("6. ", None),
            ("", None),
        ];
        for (title, no) in rows {
            assert_eq!(title_number(title), no, "{title:?}");
        }
    }

    #[test]
    fn titles_and_texts_are_cleaned() {
        assert_eq!(clean_title("  a\nb\t c ").unwrap(), "a b c");
        assert!(clean_title(" \n ").unwrap_err().contains("비어"));
        assert!(clean_title(&"가".repeat(201)).unwrap_err().contains("200"));
        assert_eq!(clean_title(&"가".repeat(200)).unwrap().chars().count(), 200);
        assert_eq!(clean_todo_text("").unwrap(), "");
        assert_eq!(clean_todo_text(" \n\u{7} ").unwrap(), "");
        assert_eq!(clean_todo_text(" a\r\nb ").unwrap(), "a\nb");
        assert!(clean_todo_text(&"가".repeat(crate::inbox::INSTRUCT_MAX_CHARS + 1)).is_err());
    }

    #[test]
    fn wire_shape_is_camel_case() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        s.add(new("a", "billing", "X"), false, at(9, 0)).unwrap();
        let v = serde_json::to_value(s.list()).unwrap();
        let t = &v["todos"][0];
        assert_eq!(t["state"], "waiting");
        for k in ["id", "title", "text", "owner", "item", "added", "started", "heldMs", "heldSince", "ended"] {
            assert!(t.get(k).is_some(), "{k}: {t}");
        }
        assert!(t["started"].is_null() && t["heldSince"].is_null() && t["ended"].is_null(), "{t}");
        assert!(t["added"].is_string());
        assert!(v["version"].is_u64());
        assert!(v.get("format").is_none(), "the wire stays {{version, todos}}");
        s.start("t1", at(9, 5), false).unwrap();
        assert_eq!(serde_json::to_value(s.list()).unwrap()["todos"][0]["state"], "active");
        s.hold("t1", at(9, 6)).unwrap();
        assert_eq!(serde_json::to_value(s.list()).unwrap()["todos"][0]["state"], "held");
        s.done("t1", at(9, 7)).unwrap();
        assert_eq!(serde_json::to_value(s.list()).unwrap()["todos"][0]["state"], "done");
    }
}
