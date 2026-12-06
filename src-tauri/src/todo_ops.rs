//! The dispatcher's 할일 tools (spec 2026-11-30 todo §3·§5; states per the 2026-12-01 할일 상태
//! contract). A todo is the user's list entry and changes only on the user's word:
//! `todo_add` records it as 대기 (the inbox item gets a 「등록」 line, its state stays, nobody is
//! told); `todo_start` (「N번 진행」) makes it 진행, the item in progress, and tells the owner
//! Manager itself with an app message (`bridge::send`, sender `agentboard`), not through the
//! dispatcher; `todo_done` ends it (완료 = 종료) and the owner hears 「완료」 from any state, a
//! waiting one too. A cancel of an underway (진행·보류) todo is told the same way — a waiting one
//! was never sent, so its cancel is silent — and a returned `warning` says when a notice could not
//! be queued. Hold and resume tell nobody (2026-12-06: the user's own focus record, the Manager
//! keeps working). When the 진행 todo ends or leaves, the 보류 one held last goes 진행 again
//! (자동 재개, `todo::resume_after`), silently; results name it in `resumed`. A todo without an
//! owner is 「개인」: no inbox item, no Manager check, no notice. Refusals record nothing. One 진행
//! at a time (contract §11.1): start / resume refuse while another todo is active
//! ([`START_HOLDS_ACTIVE`]). Locks: `ws` (released) → inbox → todos → bridge, one at a time,
//! never nested.

/// 결정 ① (2026-12-01, 형님 답 대기 — 추천안): todo_start 때 앱이 담당 Manager에게 시작 메시지를 보낸다.
/// false = 앱은 상태만 바꾸고 dispatcher가 SendMessage로 넘긴다.
pub const START_NOTIFIES_MANAGER: bool = true;
/// 결정 ② (2026-12-01, 형님 답 대기 — 추천안): 인박스 완료 확인이 그 항목의 끝나지 않은 할일도 완료로 바꾼다.
pub const CONFIRM_ENDS_TODOS: bool = true;
/// 결정 Q1 (2026-12-02 답 = 거부): 다른 할일이 진행 중이면 todo_start·todo_resume 을 거부한다.
/// true = 진행 중인 것을 먼저 보류(알림 없음)하고 새 것을 진행으로.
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

/// `resumed` = the todo that went 진행 again by itself (자동 재개); no key when none did.
fn with_resumed(mut v: Value, resumed: Option<&Todo>) -> Value {
    if let Some(r) = resumed {
        v["resumed"] = json!(r.id);
    }
    v
}

/// `{todo, state:"active"}` of a todo that went 진행, `held` = the ones held to make room
/// ([`START_HOLDS_ACTIVE`]; nobody is told).
fn went_active(s: &Started) -> Value {
    let mut v = json!({"todo": s.todo.id, "state": "active"});
    if !s.held.is_empty() {
        v["held"] = json!(s.held.iter().map(|h| h.id.as_str()).collect::<Vec<_>>());
    }
    v
}

/// Queue `msg` for `t`'s owner Manager; the Korean reason when it cannot be queued. A personal
/// todo has nobody to tell.
fn tell(state: &AppState, t: &Todo, msg: &str) -> Option<String> {
    if t.is_personal() {
        return None;
    }
    bridge::manager_pane(state, &t.owner)
        .and_then(|p| bridge::send(state, &p, msg))
        .err()
        .map(|e| format!("담당 Manager에게 알리지 못했습니다 — {e}"))
}

/// 대기로 추가: refused when the owner's Manager tab is missing (its session may be off — nothing
/// is sent), the item is done or another tab's. No owner (empty or blank) = 「개인」: no tab
/// check, no inbox item (`item` is refused), `item` null in the result.
pub fn add(state: &AppState, owner: &str, title: &str, text: &str, item: Option<&str>, top: bool) -> Result<Value, String> {
    let title = todo::clean_title(title)?;
    let text = todo::clean_todo_text(text)?;
    if owner.trim().is_empty() {
        if item.is_some() {
            return Err("개인 할일(owner 없음)은 인박스 항목에 붙이지 않습니다 — item을 빼거나 owner를 주세요".into());
        }
        let new = NewTodo { title, text, owner: String::new(), item: String::new() };
        let (t, position, total) = state.todos.add(new, top, Local::now())?;
        return Ok(json!({"todo": t.id, "item": null, "state": "waiting", "position": position, "total": total}));
    }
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
/// the owner ([`START_NOTIFIES_MANAGER`]) — the owner Manager's session running. A personal todo
/// skips the item and the Manager (the one-active rule still holds).
pub fn start(state: &AppState, id: &str) -> Result<Value, String> {
    start_with(state, id, START_HOLDS_ACTIVE)
}

/// [`start`] under either one-active policy (`hold_active` = [`START_HOLDS_ACTIVE`]).
pub(crate) fn start_with(state: &AppState, id: &str, hold_active: bool) -> Result<Value, String> {
    let t = state.todos.get(id).ok_or_else(|| todo::not_found(id))?;
    todo::check_start(&t)?;
    let personal = t.is_personal();
    if !personal {
        bridge::open_item(state, &t.item)?;
    }
    if let Some(a) = state.todos.active().filter(|_| !hold_active) {
        return Err(todo::busy(&a));
    }
    let pane = if START_NOTIFIES_MANAGER && !personal { Some(bridge::manager_pane(state, &t.owner)?) } else { None };
    if !personal {
        state.inbox.todo_started(&t.item, &t.title)?;
    }
    let s = state.todos.start(id, Local::now(), hold_active)?;
    let mut warnings = Vec::new();
    let v = went_active(&s);
    let sent = pane.map(|p| bridge::send(state, &p, &todo::start_message(&s.todo, s.position, s.total)));
    if let Some(Err(e)) = sent {
        warnings.push(format!("할일을 시작했지만 담당 Manager에게 알리지 못했습니다 — {e}"));
    }
    Ok(with_warning(v, warnings))
}

/// 대기·진행·보류 → 완료 on the user's word (「완료」·「종료」, Q2 2026-12-02): the owner hears
/// 「완료」 from any state — a waiting one too — and tidies up. The 진행 one done: the 보류 one
/// held last goes 진행 again (`resumed`, nobody told).
pub fn done(state: &AppState, id: &str) -> Result<Value, String> {
    let (t, resumed) = state.todos.done(id, Local::now())?;
    let warning = tell(state, &t, &todo::notice_message(Notice::Done, &t));
    Ok(with_warning(with_resumed(json!({"todo": t.id, "state": "done"}), resumed.as_ref()), warning))
}

/// 「먼저」 goes to the owner only when an active todo newly became the first.
pub fn move_to(state: &AppState, id: &str, position: usize) -> Result<Value, String> {
    let (t, first) = state.todos.move_to(id, position)?;
    let warning = if first && t.state == TodoState::Active { tell(state, &t, &todo::first_message(&t)) } else { None };
    Ok(with_warning(json!({"todo": t.id, "position": state.todos.position(&t.id)}), warning))
}

/// 진행 → 보류: nobody is told (the user's own focus record; the Manager keeps working).
pub fn hold(state: &AppState, id: &str) -> Result<Value, String> {
    let t = state.todos.hold(id, Local::now())?;
    Ok(json!({"todo": t.id, "state": "held"}))
}

/// 보류 → 진행, nobody told; refused while another todo is active ([`START_HOLDS_ACTIVE`],
/// checked by the store under its lock — nothing is recorded before it).
pub fn resume(state: &AppState, id: &str) -> Result<Value, String> {
    resume_with(state, id, START_HOLDS_ACTIVE)
}

/// [`resume`] under either one-active policy (`hold_active` = [`START_HOLDS_ACTIVE`]).
pub(crate) fn resume_with(state: &AppState, id: &str, hold_active: bool) -> Result<Value, String> {
    Ok(went_active(&state.todos.resume(id, Local::now(), hold_active)?))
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

/// Out of the list; an underway one's owner hears 「취소」. The 진행 one removed: `resumed` as
/// [`done`].
pub fn remove(state: &AppState, id: &str) -> Result<Value, String> {
    let (t, resumed) = state.todos.remove(id, Local::now())?;
    let warning = if t.is_underway() { tell(state, &t, &todo::notice_message(Notice::Cancel, &t)) } else { None };
    Ok(with_warning(with_resumed(json!({"removed": t.id}), resumed.as_ref()), warning))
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
/// list or the notice fails (warnings). The 진행 todo gone with it: `resumed` as [`done`].
pub fn delete_item(state: &AppState, id: &str) -> Result<Value, String> {
    let it = state.inbox.delete(id)?;
    let mut warnings = Vec::new();
    let (removed, resumed) = state.todos.remove_item(id, Local::now()).unwrap_or_else(|e| {
        warnings.push(format!("항목은 삭제했지만 연결된 할일을 지우지 못했습니다 — {e}"));
        (Vec::new(), None)
    });
    let underway: Vec<Todo> = removed.into_iter().filter(|t| t.is_underway()).collect();
    if it.state != inbox::ItemState::Done || !underway.is_empty() {
        let sent = bridge::manager_pane(state, &it.owner_name)
            .and_then(|p| bridge::send(state, &p, &todo::item_deleted_message(&it, &underway)));
        if let Err(e) = sent {
            warnings.push(format!("담당 Manager에게 알리지 못했습니다 — {e}"));
        }
    }
    Ok(with_resumed(json!({"deleted": id, "cancelled": underway.len(), "warnings": warnings}), resumed.as_ref()))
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
    state.inbox.request_todo(id, &title)?;
    bridge::send(state, &disp, &msg)
}
