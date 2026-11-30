//! The dispatcher's 할일 tools (spec 2026-11-30 todo §3·§5): the app records — the inbox item
//! (transition or a new item) and `todo.json` — and tells the owner Manager itself with an app
//! message (`bridge::send`, sender `agentboard`), not through the dispatcher. `todo_add`
//! checks the owner Manager first and records nothing when it is missing or not running; the
//! other tools change the list and return a `warning` when the notice could not be queued.
//! Locks: `ws` (released) → inbox → todos → bridge, one at a time, never nested.

use crate::todo::{self, NewTodo, Notice, Todo};
use crate::{bridge, inbox, AppState};
use chrono::Local;
use serde_json::{json, Value};

fn with_warning(mut v: Value, w: Option<String>) -> Value {
    if let Some(w) = w {
        v["warning"] = json!(w);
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

pub fn add(state: &AppState, owner: &str, title: &str, text: &str, item: Option<&str>, top: bool) -> Result<Value, String> {
    let title = todo::clean_title(title)?;
    let text = todo::clean_todo_text(text)?;
    let pane = bridge::manager_pane(state, owner)?;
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
    state.inbox.todo(&item_id, &title, &text)?;
    let new = NewTodo { title, text, owner: owner.to_string(), item: item_id.clone() };
    let (t, position, total) = state.todos.add(new, top, Local::now())?;
    let warning = bridge::send(state, &pane, &todo::add_message(&t, position, total))
        .err()
        .map(|e| format!("할일을 기록했지만 담당 Manager에게 알리지 못했습니다 — {e}"));
    Ok(with_warning(json!({"todo": t.id, "item": item_id, "position": position, "total": total}), warning))
}

pub fn move_to(state: &AppState, id: &str, position: usize) -> Result<Value, String> {
    let (t, first) = state.todos.move_to(id, position)?;
    let warning = if first { tell(state, &t, &todo::first_message(&t)) } else { None };
    Ok(with_warning(json!({"todo": t.id, "position": state.todos.position(&t.id)}), warning))
}

pub fn hold(state: &AppState, id: &str) -> Result<Value, String> {
    let t = state.todos.hold(id, Local::now())?;
    let warning = tell(state, &t, &todo::notice_message(Notice::Hold, &t));
    Ok(with_warning(json!({"todo": t.id, "state": "held"}), warning))
}

pub fn resume(state: &AppState, id: &str) -> Result<Value, String> {
    let t = state.todos.resume(id, Local::now())?;
    let warning = tell(state, &t, &todo::notice_message(Notice::Resume, &t));
    Ok(with_warning(json!({"todo": t.id, "state": "active"}), warning))
}

pub fn remove(state: &AppState, id: &str) -> Result<Value, String> {
    let t = state.todos.remove(id)?;
    let warning = if t.is_open() { tell(state, &t, &todo::notice_message(Notice::Cancel, &t)) } else { None };
    Ok(with_warning(json!({"removed": t.id}), warning))
}

pub fn clear(state: &AppState) -> Result<Value, String> {
    let all = state.todos.clear()?;
    let open: Vec<&Todo> = all.iter().filter(|t| t.is_open()).collect();
    let warnings: Vec<String> =
        open.iter().filter_map(|t| tell(state, t, &todo::notice_message(Notice::Cancel, t))).collect();
    Ok(json!({"removed": all.len(), "cancelled": open.len(), "warnings": warnings}))
}

/// 인박스 항목 삭제 (`inbox_delete` tool / Tauri command, 2026-11-30): archive the item, take
/// its todos out and — when the item was not done or open todos went with it — tell the owner
/// Manager once. The deletion stands even when the todo list or the notice fails (warnings).
pub fn delete_item(state: &AppState, id: &str, who: &str) -> Result<Value, String> {
    let it = state.inbox.delete(id, who)?;
    let mut warnings = Vec::new();
    let removed = state.todos.remove_item(id).unwrap_or_else(|e| {
        warnings.push(format!("항목은 삭제했지만 연결된 할일을 지우지 못했습니다 — {e}"));
        Vec::new()
    });
    let open: Vec<Todo> = removed.into_iter().filter(|t| t.is_open()).collect();
    if it.state != inbox::ItemState::Done || !open.is_empty() {
        let sent = bridge::manager_pane(state, &it.owner_name)
            .and_then(|p| bridge::send(state, &p, &todo::item_deleted_message(&it, &open)));
        if let Err(e) = sent {
            warnings.push(format!("담당 Manager에게 알리지 못했습니다 — {e}"));
        }
    }
    Ok(json!({"deleted": id, "cancelled": open.len(), "warnings": warnings}))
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
