//! 할일 목록 (spec 2026-11-30 todo design §4): `<workspaceRoot>/.agentboard/todo.json`, one file
//! whose array order is the priority (positions count open todos only). Changed only by the
//! dispatcher's MCP tools (`todo_ops`); the applet reads `todo_list` again on `todo-changed`.
//! Locks: `inner` is a leaf except `inner -> emit_lock` (as the inbox): a change writes the file
//! and bumps `version` under `inner`, takes `emit_lock`, releases `inner`, then notifies.
//! A file that does not parse is moved to `todo.json.bak` at load (startup error, empty list); if
//! that move fails, the store refuses every change this run (the original is never overwritten).

use crate::inbox::{self, one_line};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

pub const TODO_CHANGED: &str = "todo-changed";
pub const TODO_FILE: &str = ".agentboard/todo.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoState {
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
    pub started: String,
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
}

pub struct NewTodo {
    pub title: String,
    pub text: String,
    pub owner: String,
    pub item: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TodoFile {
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

/// 경과 = (ended or now) − started − heldMs − (held: now − heldSince) (spec §4).
pub fn elapsed_ms(t: &Todo, now: DateTime<Local>) -> u64 {
    let end = t.ended.as_deref().and_then(parse).map(|e| e.with_timezone(&Local)).unwrap_or(now);
    let held_now = match (t.state, t.held_since.as_deref()) {
        (TodoState::Held, Some(h)) => ms_since(h, now),
        _ => 0,
    };
    ms_since(&t.started, end).saturating_sub(t.held_ms).saturating_sub(held_now)
}

fn not_found(id: &str) -> String {
    format!("할일을 찾을 수 없습니다: {id}")
}

fn finished(id: &str) -> String {
    format!("끝난 할일입니다: {id}")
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
    pub fn load(path: PathBuf, notify: Notifier) -> (TodoStore, Vec<String>) {
        let mut errors = Vec::new();
        let mut broken = None;
        let mut file = TodoFile::default();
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
                Ok(f) => file = f,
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

    /// 1-based priority among the open (active·held) todos; `None` for a done or unknown one.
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

    fn publish(&self, mut g: MutexGuard<'_, Inner>) {
        g.version += 1;
        let v = g.version;
        let _emit = self.emit_lock.lock().unwrap();
        drop(g);
        (self.notify)(v);
    }

    /// (the todo, its position, the number of open todos).
    pub fn add(&self, new: NewTodo, top: bool, now: DateTime<Local>) -> Result<(Todo, usize, usize), String> {
        self.mutate(|f| {
            let t = Todo {
                id: format!("t{}", f.next),
                title: new.title,
                text: new.text,
                owner: new.owner,
                item: new.item,
                state: TodoState::Active,
                started: stamp(now),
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
            let open = open_ids(f);
            let pos = open.iter().position(|x| *x == t.id).unwrap() + 1;
            Ok(((t, pos, open.len()), true))
        })
    }

    /// Move an open todo to `position` among the open ones (beyond the end = last). The bool is
    /// true when it newly became the first (the owner hears 「먼저」).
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
                TodoState::Held => Err(format!("이미 보류 중인 할일입니다: {id}")),
                TodoState::Active => {
                    t.state = TodoState::Held;
                    t.held_since = Some(stamp(now));
                    Ok((t.clone(), true))
                }
            }
        })
    }

    pub fn resume(&self, id: &str, now: DateTime<Local>) -> Result<Todo, String> {
        self.mutate(|f| {
            let t = f.todos.iter_mut().find(|t| t.id == id).ok_or_else(|| not_found(id))?;
            match t.state {
                TodoState::Done => Err(finished(id)),
                TodoState::Active => Err(format!("보류 중인 할일이 아닙니다: {id}")),
                TodoState::Held => {
                    settle(t, now);
                    t.state = TodoState::Active;
                    Ok((t.clone(), true))
                }
            }
        })
    }

    pub fn remove(&self, id: &str) -> Result<Todo, String> {
        self.mutate(|f| {
            let idx = f.todos.iter().position(|t| t.id == id).ok_or_else(|| not_found(id))?;
            Ok((f.todos.remove(idx), true))
        })
    }

    /// The inbox item `item` was deleted: all its todos (done ones too) out, in their order.
    pub fn remove_item(&self, item: &str) -> Result<Vec<Todo>, String> {
        self.mutate(|f| {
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

    /// `inbox_propose_close` succeeded on `item`: its active/held todos end now (spec §4).
    pub fn finish_item(&self, item: &str, now: DateTime<Local>) -> Result<Vec<Todo>, String> {
        self.mutate(|f| {
            let mut ended = Vec::new();
            for t in f.todos.iter_mut().filter(|t| t.item == item && t.is_open()) {
                settle(t, now);
                t.state = TodoState::Done;
                t.ended = Some(stamp(now));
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

// ───────────────────────── titles, instructions, messages (spec §5) ─────────────────────────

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

/// `todo_add` → the owner Manager.
pub fn add_message(t: &Todo, position: usize, total: usize) -> String {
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
/// open todos that went with it.
pub fn item_deleted_message(it: &crate::inbox::InboxItem, cancelled: &[Todo]) -> String {
    let mut m = format!(
        "[AgentBoard] 인박스 항목 삭제 — 항목 {} ({}): {}\n사용자가 이 항목을 삭제했다(보관). 이 항목 일은 멈춘다.",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Hold,
    Resume,
    Cancel,
}

/// `todo_hold` / `todo_resume` / `todo_remove`·`todo_clear` of an open todo → the owner Manager.
pub fn notice_message(n: Notice, t: &Todo) -> String {
    let w = match n {
        Notice::Hold => "보류",
        Notice::Resume => "재개",
        Notice::Cancel => "취소",
    };
    format!("[AgentBoard] 할일 {w} — 항목 {}: {}", t.item, one_line(&t.title))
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
        assert_eq!(c.started, stamp(at(9, 2)));
        assert!(last.load(Ordering::SeqCst) >= 3, "todo-changed per change");
        assert!(!d.path().join(".agentboard/todo.json.tmp").exists());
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
        let t = s.add(new("a", "billing", "i1"), false, at(9, 0)).unwrap().0;
        assert_eq!(elapsed_ms(&t, at(10, 0)), 3_600_000);
        let held = s.hold("t1", at(10, 0)).unwrap();
        assert_eq!((held.state, held.held_since.clone()), (TodoState::Held, Some(stamp(at(10, 0)))));
        assert_eq!(elapsed_ms(&held, at(10, 15)), 3_600_000, "stops while held");
        assert!(s.hold("t1", at(10, 5)).unwrap_err().contains("이미 보류"));
        let back = s.resume("t1", at(10, 30)).unwrap();
        assert_eq!((back.state, back.held_ms, back.held_since.clone()), (TodoState::Active, 1_800_000, None));
        assert!(s.resume("t1", at(10, 31)).unwrap_err().contains("보류 중인 할일이 아닙니다"));
        assert_eq!(elapsed_ms(&back, at(11, 0)), 5_400_000);
        // held at the end: the open hold is settled into heldMs
        s.hold("t1", at(11, 0)).unwrap();
        let done = s.finish_item("i1", at(11, 30)).unwrap();
        assert_eq!(done.len(), 1);
        let t = s.get("t1").unwrap();
        assert_eq!((t.state, t.held_ms, t.held_since.clone(), t.ended.clone()), (TodoState::Done, 3_600_000, None, Some(stamp(at(11, 30)))));
        assert_eq!(elapsed_ms(&t, at(15, 0)), 5_400_000, "fixed once done");
        for e in [s.hold("t1", at(12, 0)).unwrap_err(), s.resume("t1", at(12, 0)).unwrap_err()] {
            assert!(e.contains("끝난 할일"), "{e}");
        }
    }

    #[test]
    fn finish_item_ends_only_that_items_open_todos() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        s.add(new("a", "billing", "X"), false, at(9, 0)).unwrap();
        s.add(new("b", "billing", "X"), false, at(9, 0)).unwrap();
        s.add(new("c", "billing", "Y"), false, at(9, 0)).unwrap();
        s.hold("t2", at(9, 30)).unwrap();
        let ended: Vec<String> = s.finish_item("X", at(10, 0)).unwrap().into_iter().map(|t| t.id).collect();
        assert_eq!(ended, ["t1", "t2"]);
        assert_eq!(s.get("t3").unwrap().state, TodoState::Active);
        assert!(s.finish_item("X", at(11, 0)).unwrap().is_empty(), "again: nothing left to end");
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
        let gone: Vec<String> = s.remove_item("X").unwrap().into_iter().map(|t| t.id).collect();
        assert_eq!(gone, ["t1", "t3", "t4"]);
        assert_eq!(s.list().todos.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t2"]);
        assert!(s.remove_item("X").unwrap().is_empty(), "again: nothing");
    }

    #[test]
    fn remove_clear_and_rename() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = store(d.path());
        s.add(new("a", "billing", "X"), false, at(9, 0)).unwrap();
        s.add(new("b", "ops", "Y"), false, at(9, 0)).unwrap();
        s.rename_owner("billing", "billing2").unwrap();
        assert_eq!(s.get("t1").unwrap().owner, "billing2");
        assert_eq!(s.remove("t1").unwrap().id, "t1");
        assert!(s.remove("t1").is_err());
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
    }

    fn sample() -> Todo {
        Todo {
            id: "t3".into(),
            title: "정산\n재실행".into(),
            text: "오늘 안에\n결과 보고".into(),
            owner: "billing".into(),
            item: "20261130-091205-a1b2".into(),
            state: TodoState::Active,
            started: String::new(),
            held_ms: 0,
            held_since: None,
            ended: None,
        }
    }

    #[test]
    fn messages_have_the_exact_format() {
        let t = sample();
        assert_eq!(
            add_message(&t, 2, 5),
            "[AgentBoard] 할일 — 항목 20261130-091205-a1b2 (billing): 정산 재실행\n지시: 오늘 안에\n결과 보고\n우선순위: 2번째(전체 5건)\n진행 메모는 inbox_note, 끝나면 inbox_propose_close."
        );
        let mut empty = sample();
        empty.text.clear();
        assert!(add_message(&empty, 1, 1).contains("\n지시: (없음 — 제목대로)\n"));
        assert_eq!(first_message(&t), "[AgentBoard] 할일 먼저 — 항목 20261130-091205-a1b2: 정산 재실행 — 다른 일보다 먼저 하라.");
        assert_eq!(notice_message(Notice::Hold, &t), "[AgentBoard] 할일 보류 — 항목 20261130-091205-a1b2: 정산 재실행");
        assert_eq!(notice_message(Notice::Resume, &t), "[AgentBoard] 할일 재개 — 항목 20261130-091205-a1b2: 정산 재실행");
        assert_eq!(notice_message(Notice::Cancel, &t), "[AgentBoard] 할일 취소 — 항목 20261130-091205-a1b2: 정산 재실행");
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
        assert_eq!(t["state"], "active");
        for k in ["id", "title", "text", "owner", "item", "started", "heldMs", "heldSince", "ended"] {
            assert!(t.get(k).is_some(), "{k}: {t}");
        }
        assert!(v["version"].is_u64());
    }
}
