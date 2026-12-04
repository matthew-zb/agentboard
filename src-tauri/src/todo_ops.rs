//! The dispatcher's 할일 tools (spec 2026-11-30 todo §3·§5; states per the 2026-12-01 할일 상태
//! contract). A todo is the user's list entry and changes only on the user's word:
//! `todo_add` records it as 대기 (the inbox item gets a 「등록」 line, its state stays, nobody is
//! told); `todo_start` (「N번 진행」) makes it 진행, the item in progress, and tells the owner
//! Manager itself with an app message (`bridge::send`, sender `agentboard`), not through the
//! dispatcher; `todo_done` ends it (완료 = 종료) and the owner hears 「완료」 from any state, a
//! waiting one too. Hold / resume / cancel of an underway (진행·보류) todo are told the same way —
//! a waiting one was never sent, so a cancel is silent — and a returned `warning` says when a
//! notice could not be queued. Refusals record nothing. One 진행 at a time
//! (contract §11.1): start / resume refuse while another todo is active ([`START_HOLDS_ACTIVE`]).
//! Locks: `ws` (released) → inbox → todos → bridge, one at a time, never nested.

/// 결정 ① (2026-12-01, 형님 답 대기 — 추천안): todo_start 때 앱이 담당 Manager에게 시작 메시지를 보낸다.
/// false = 앱은 상태만 바꾸고 dispatcher가 SendMessage로 넘긴다.
pub const START_NOTIFIES_MANAGER: bool = true;
/// 결정 ② (2026-12-01, 형님 답 대기 — 추천안): 인박스 완료 확인이 그 항목의 끝나지 않은 할일도 완료로 바꾼다.
pub const CONFIRM_ENDS_TODOS: bool = true;
/// 결정 Q1 (2026-12-02 형님 답 = 거부): 다른 할일이 진행 중이면 todo_start·todo_resume 을 거부한다.
/// true = 진행 중인 것을 먼저 보류(담당 Manager 에 「보류」 알림)하고 새 것을 진행으로.
pub const START_HOLDS_ACTIVE: bool = false;

use crate::todo::{self, NewTodo, Notice, Started, Todo, TodoState};
use crate::{bridge, inbox, AppState};
use chrono::Local;
use serde_json::{json, Value};

/// `warning` = the reasons a notice could not be queued, one per line (none: no key).
fn with_warning(mut v: Value, w: impl IntoIterator<Item = String>) -> Value {
    let w: Vec<String> = w.into_iter().collect();
    if !w.is_empty() {
        v["warning"] = json!(w.join("\n"));
    }
    v
}

/// `{todo, state:"active"}` of a todo that went 진행, `held` = the ones held to make room
/// ([`START_HOLDS_ACTIVE`]), whose owners hear 「보류」 (the reasons it could not be queued go to
/// `warnings`).
fn went_active(state: &AppState, s: &Started, warnings: &mut Vec<String>) -> Value {
    let mut v = json!({"todo": s.todo.id, "state": "active"});
    if !s.held.is_empty() {
        for h in &s.held {
            warnings.extend(tell(state, h, &todo::notice_message(Notice::Hold, h)).map(|w| format!("보류한 {}: {w}", h.id)));
        }
        v["held"] = json!(s.held.iter().map(|h| h.id.as_str()).collect::<Vec<_>>());
    }
    v
}

/// Queue `msg` for `t`'s owner Manager; the Korean reason when it cannot be queued.
fn tell(state: &AppState, t: &Todo, msg: &str) -> Option<String> {
    bridge::manager_pane(state, &t.owner)
        .and_then(|p| bridge::send(state, &p, msg))
        .err()
        .map(|e| format!("담당 Manager에게 알리지 못했습니다 — {e}"))
}

/// 대기로 추가: refused when the owner's Manager tab is missing (its session may be off — nothing
/// is sent), the item is done or another tab's.
pub fn add(state: &AppState, owner: &str, title: &str, text: &str, item: Option<&str>, top: bool) -> Result<Value, String> {
    let title = todo::clean_title(title)?;
    let text = todo::clean_todo_text(text)?;
    bridge::manager_tab(state, owner)?;
    let item_id = match item {
        Some(id) => {
            let it = bridge::open_item(state, id)?;
            if it.owner_name != owner {
                return Err(format!("항목 {id}의 담당은 '{}'입니다 — owner '{owner}'와 다릅니다", it.owner_name));
            }
            id.to_string()
        }
        None => state.inbox.post_todo_item(owner, &title)?,
    };
    state.inbox.todo_added(&item_id, &title, &text)?;
    let new = NewTodo { title, text, owner: owner.to_string(), item: item_id.clone() };
    let (t, position, total) = state.todos.add(new, top, Local::now())?;
    Ok(json!({"todo": t.id, "item": item_id, "state": "waiting", "position": position, "total": total}))
}

/// 대기 → 진행 on the user's word. Checked up front, nothing recorded on a refusal: the todo
/// must be waiting ([`todo::check_start`]), its item not done, no other todo active (one 진행
/// at a time, [`START_HOLDS_ACTIVE`]; the store checks again under its lock) and — when it tells
/// the owner ([`START_NOTIFIES_MANAGER`]) — the owner Manager's session running.
pub fn start(state: &AppState, id: &str) -> Result<Value, String> {
    start_with(state, id, START_HOLDS_ACTIVE)
}

/// [`start`] under either one-active policy (`hold_active` = [`START_HOLDS_ACTIVE`]).
pub(crate) fn start_with(state: &AppState, id: &str, hold_active: bool) -> Result<Value, String> {
    let t = state.todos.get(id).ok_or_else(|| todo::not_found(id))?;
    todo::check_start(&t)?;
    bridge::open_item(state, &t.item)?;
    if let Some(a) = state.todos.active().filter(|_| !hold_active) {
        return Err(todo::busy(&a));
    }
    let pane = if START_NOTIFIES_MANAGER { Some(bridge::manager_pane(state, &t.owner)?) } else { None };
    state.inbox.todo_started(&t.item, &t.title)?;
    let s = state.todos.start(id, Local::now(), hold_active)?;
    let mut warnings = Vec::new();
    let v = went_active(state, &s, &mut warnings);
    let sent = pane.map(|p| bridge::send(state, &p, &todo::start_message(&s.todo, s.position, s.total)));
    if let Some(Err(e)) = sent {
        warnings.push(format!("할일을 시작했지만 담당 Manager에게 알리지 못했습니다 — {e}"));
    }
    Ok(with_warning(v, warnings))
}

/// 대기·진행·보류 → 완료 on the user's word (「완료」·「종료」, Q2 2026-12-02): the owner hears
/// 「완료」 from any state — a waiting one too — and tidies up.
pub fn done(state: &AppState, id: &str) -> Result<Value, String> {
    let t = state.todos.done(id, Local::now())?;
    let warning = tell(state, &t, &todo::notice_message(Notice::Done, &t));
    Ok(with_warning(json!({"todo": t.id, "state": "done"}), warning))
}

/// 「먼저」 goes to the owner only when an active todo newly became the first.
pub fn move_to(state: &AppState, id: &str, position: usize) -> Result<Value, String> {
    let (t, first) = state.todos.move_to(id, position)?;
    let warning = if first && t.state == TodoState::Active { tell(state, &t, &todo::first_message(&t)) } else { None };
    Ok(with_warning(json!({"todo": t.id, "position": state.todos.position(&t.id)}), warning))
}

pub fn hold(state: &AppState, id: &str) -> Result<Value, String> {
    let t = state.todos.hold(id, Local::now())?;
    let warning = tell(state, &t, &todo::notice_message(Notice::Hold, &t));
    Ok(with_warning(json!({"todo": t.id, "state": "held"}), warning))
}

/// 보류 → 진행; refused while another todo is active ([`START_HOLDS_ACTIVE`], checked by the
/// store under its lock — nothing is recorded before it).
pub fn resume(state: &AppState, id: &str) -> Result<Value, String> {
    resume_with(state, id, START_HOLDS_ACTIVE)
}

/// [`resume`] under either one-active policy (`hold_active` = [`START_HOLDS_ACTIVE`]).
pub(crate) fn resume_with(state: &AppState, id: &str, hold_active: bool) -> Result<Value, String> {
    let s = state.todos.resume(id, Local::now(), hold_active)?;
    let mut warnings = Vec::new();
    let v = went_active(state, &s, &mut warnings);
    warnings.extend(tell(state, &s.todo, &todo::notice_message(Notice::Resume, &s.todo)));
    Ok(with_warning(v, warnings))
}

/// The user changes a todo in the 할일 applet (s·b·c or its buttons, `todo_change`, 2026-12-02):
/// the same bodies, rules and notices as the dispatcher's todo_* tools. `start` resumes a held
/// todo and starts any other ([`start`] refuses all but a waiting one), so one key covers both
/// and the app — not the screen's possibly stale list — picks. Only `start`·`hold`·`done`.
pub fn user_change(state: &AppState, id: &str, action: &str) -> Result<Value, String> {
    match action {
        "start" => match state.todos.get(id).ok_or_else(|| todo::not_found(id))?.state {
            TodoState::Held => resume(state, id),
            _ => start(state, id),
        },
        "hold" => hold(state, id),
        "done" => done(state, id),
        _ => Err(format!("알 수 없는 동작입니다: {action}")),
    }
}

pub fn remove(state: &AppState, id: &str) -> Result<Value, String> {
    let t = state.todos.remove(id)?;
    let warning = if t.is_underway() { tell(state, &t, &todo::notice_message(Notice::Cancel, &t)) } else { None };
    Ok(with_warning(json!({"removed": t.id}), warning))
}

/// Every todo out; `cancelled` = the underway ones, each owner told 「취소」.
pub fn clear(state: &AppState) -> Result<Value, String> {
    let all = state.todos.clear()?;
    let underway: Vec<&Todo> = all.iter().filter(|t| t.is_underway()).collect();
    let warnings: Vec<String> =
        underway.iter().filter_map(|t| tell(state, t, &todo::notice_message(Notice::Cancel, t))).collect();
    Ok(json!({"removed": all.len(), "cancelled": underway.len(), "warnings": warnings}))
}

/// 인박스 항목 삭제 (`inbox_delete` tool / Tauri command, 2026-11-30; since 12-02 the record is
/// removed for good, no archive copy): delete the item, take
/// its todos out and — when the item was not done or underway todos went with it — tell the
/// owner Manager once (`cancelled` = the underway ones). The deletion stands even when the todo
/// list or the notice fails (warnings).
pub fn delete_item(state: &AppState, id: &str) -> Result<Value, String> {
    let it = state.inbox.delete(id)?;
    // its ask (결정 대기) goes with the record: drop a ⚠ the focus mode still holds for it
    bridge::ask_answered(state, &it.owner_name, it.ask.clone());
    let mut warnings = Vec::new();
    let removed = state.todos.remove_item(id).unwrap_or_else(|e| {
        warnings.push(format!("항목은 삭제했지만 연결된 할일을 지우지 못했습니다 — {e}"));
        Vec::new()
    });
    let underway: Vec<Todo> = removed.into_iter().filter(|t| t.is_underway()).collect();
    if it.state != inbox::ItemState::Done || !underway.is_empty() {
        let sent = bridge::manager_pane(state, &it.owner_name)
            .and_then(|p| bridge::send(state, &p, &todo::item_deleted_message(&it, &underway)));
        if let Err(e) = sent {
            warnings.push(format!("담당 Manager에게 알리지 못했습니다 — {e}"));
        }
    }
    Ok(json!({"deleted": id, "cancelled": underway.len(), "warnings": warnings}))
}

/// 인박스 「할일로 (i)」 (`inbox_todo_request`): record `todo_requested` and ask the dispatcher
/// to `todo_add`. Refused up front (nothing recorded) for a done item, an unknown owner or a
/// dispatcher that is not running; an empty title is the item's title.
pub fn request(state: &AppState, id: &str, title: &str, text: &str) -> Result<(), String> {
    let it = bridge::open_item(state, id)?;
    bridge::owner_session(state, &it)?;
    let disp = bridge::dispatcher_pane(state)?;
    let title = todo::clean_title(if title.trim().is_empty() { &it.title } else { title })?;
    let text = todo::clean_todo_text(text)?;
    let msg = inbox::todo_request_message(&it, &title, &text);
    let answered = state.inbox.request_todo(id, &title)?;
    bridge::ask_answered(state, &it.owner_name, answered);
    bridge::send(state, &disp, &msg)
}
