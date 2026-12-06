//! Remote RPC (spec §7): one rule per api.js command and a dispatcher that calls the same
//! bodies as the Tauri commands. Terminal commands are handled by `ws` (frames, attach).
use crate::{board, bridge, docs, envcheck, launcher, mcp_tools, todo_ops, AppState};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// pty_attach (JSON call, SNAP reply) and pty_write / pty_write_raw (IN / RAW frames).
    Terminal,
    /// Sync Tauri command: one at a time per client, in arrival order.
    Ordered,
    /// Async Tauri command: runs on its own blocking thread.
    Concurrent,
    /// Refused from a remote client.
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub kind: Kind,
    /// Shows 「원격 입력 중」 on this PC (spec §9.2).
    pub mutating: bool,
}

const fn r(kind: Kind, mutating: bool) -> Rule {
    Rule { kind, mutating }
}
use Kind::{Concurrent as C, Deny as D, Ordered as O, Terminal as T};

pub const TABLE: &[(&str, Rule)] = &[
    ("pty_attach", r(T, false)),
    ("pty_write", r(T, true)),
    ("pty_write_raw", r(T, false)),
    ("pty_resize", r(D, false)),
    ("ws_command", r(O, true)),
    ("ws_snapshot", r(O, false)),
    ("config_errors", r(O, false)),
    ("config_reload", r(C, true)),
    ("get_keybindings", r(O, false)),
    ("get_passthrough", r(O, false)),
    ("list_workspace_dirs", r(O, false)),
    ("create_workspace_dir", r(O, true)),
    ("list_templates", r(O, false)),
    ("default_template", r(O, false)),
    ("missing_dirs", r(O, false)),
    ("running_count", r(O, false)),
    ("app_exit", r(D, false)),
    ("inbox_list", r(O, false)),
    ("board_status", r(O, false)),
    // this PC's theme for new Claude panes: a phone's theme is its own (plan 261202 §5)
    ("term_theme_set", r(D, false)),
    ("inbox_mark_read", r(O, true)),
    ("inbox_mark_unread", r(O, true)),
    ("inbox_confirm_done", r(O, true)),
    ("inbox_delete", r(O, true)),
    ("inbox_add_files", r(D, false)),
    ("inbox_todo_request", r(O, true)),
    ("todo_list", r(O, false)),
    ("todo_change", r(O, true)),
    ("inbox_request_issue", r(O, true)),
    ("inbox_issue_files", r(C, false)),
    // sidebar issues (plan 261206): read-only, like inbox_issue_files
    ("issue_counts", r(C, false)),
    ("issue_list", r(C, false)),
    ("issue_view_files", r(C, false)),
    ("doc_read", r(C, false)),
    ("doc_list", r(C, false)),
    ("doc_complete", r(C, false)),
    ("path_probe", r(C, false)),
    ("doc_watch", r(C, false)),
    ("doc_unwatch", r(O, false)),
    ("doc_open_url", r(D, false)),
    ("doc_image", r(C, false)),
    ("view_image", r(C, false)),
    ("memo_read", r(C, false)),
    ("memo_save", r(C, true)),
    ("memo_settings", r(O, false)),
    ("focus_get", r(O, false)),
    ("focus_set", r(O, true)),
    ("env_status", r(O, false)),
    ("autostart_get", r(O, false)),
    ("autostart_set", r(D, false)),
    ("create_manager_tab", r(C, true)),
    ("remote_get", r(D, false)),
    ("remote_set", r(D, false)),
    ("remote_token", r(D, false)),
    ("remote_token_reset", r(D, false)),
    ("remote_start_on_set", r(D, false)),
    // read-only, answered by the connection from the hub (ws.rs) — plan 261204 §4.5
    ("remote_input_log", r(O, false)),
];

pub fn lookup(cmd: &str) -> Option<Rule> {
    TABLE.iter().find(|(n, _)| *n == cmd).map(|(_, r)| *r)
}

pub fn deny_message(cmd: &str) -> String {
    format!("원격에서는 할 수 없는 동작입니다: {cmd}")
}

pub fn unknown_message(cmd: &str) -> String {
    format!("알 수 없는 명령입니다: {cmd}")
}

fn arg<T: DeserializeOwned>(args: &Value, key: &str) -> Result<T, Value> {
    serde_json::from_value(args.get(key).cloned().unwrap_or(Value::Null)).map_err(|_| json!(format!("인자가 잘못되었습니다: {key}")))
}

fn ok<T: serde::Serialize>(v: T) -> Result<Value, Value> {
    Ok(serde_json::to_value(v).expect("reply serialize"))
}

fn res<T: serde::Serialize>(r: Result<T, String>) -> Result<Value, Value> {
    r.map(|v| serde_json::to_value(v).expect("reply serialize")).map_err(Value::String)
}

/// Run an Ordered/Concurrent command with the api.js argument object (camelCase keys).
pub fn dispatch(state: &AppState, cmd: &str, args: &Value) -> Result<Value, Value> {
    match lookup(cmd) {
        None => return Err(json!(unknown_message(cmd))),
        Some(Rule { kind: Kind::Deny, .. }) => return Err(json!(deny_message(cmd))),
        Some(Rule { kind: Kind::Terminal, .. }) => return Err(json!("터미널 입출력은 원격 연결이 직접 처리합니다")),
        _ => {}
    }
    match cmd {
        "ws_command" => res(launcher::execute(state, arg(args, "cmd")?)),
        "ws_snapshot" => ok(launcher::snapshot(state)),
        "config_errors" => ok(launcher::error_lines(state)),
        "config_reload" => launcher::reload_config(state).map(|v| serde_json::to_value(v).expect("reply")).map_err(|e| json!(e)),
        "get_keybindings" => ok(state.loaded.read().unwrap().keybindings.0.clone()),
        "get_passthrough" => ok(crate::passthrough_in(state, &arg::<String>(args, "pane")?)),
        "list_workspace_dirs" => ok(crate::list_workspace_dirs_in(state)),
        "create_workspace_dir" => res(crate::create_workspace_dir_in(state, &arg::<String>(args, "name")?)),
        "list_templates" => ok(state.loaded.read().unwrap().templates.keys().cloned().collect::<Vec<_>>()),
        "default_template" => ok(state.loaded.read().unwrap().config.default_template.clone()),
        "missing_dirs" => ok(launcher::missing_dirs(&state.ws.lock().unwrap())),
        "running_count" => ok(state.ws.lock().unwrap().running_count()),
        "inbox_list" => ok(crate::inbox_list_with_owners(state, arg(args, "showDone")?)),
        "board_status" => ok(board::status(state)),
        "inbox_mark_read" => res(state.inbox.mark_read(&arg::<String>(args, "id")?)),
        "inbox_mark_unread" => res(state.inbox.mark_unread(&arg::<String>(args, "id")?)),
        "inbox_confirm_done" => res(bridge::confirm_done(state, &arg::<String>(args, "id")?)),
        "inbox_delete" => res(crate::inbox_delete_in(state, &arg::<String>(args, "id")?)),
        "inbox_todo_request" => {
            res(todo_ops::request(state, &arg::<String>(args, "id")?, &arg::<String>(args, "title")?, &arg::<String>(args, "text")?))
        }
        "todo_list" => ok(state.todos.list()),
        "todo_change" => res(crate::todo_change_in(state, &arg::<String>(args, "id")?, &arg::<String>(args, "action")?)),
        "inbox_request_issue" => res(bridge::relay_issue_request(state, &arg::<String>(args, "id")?)),
        "inbox_issue_files" => res(crate::inbox_issue_files_in(state, &arg::<String>(args, "id")?)),
        "issue_counts" => ok(crate::issue_counts_in(state)),
        "issue_list" => res(crate::issue_list_in(state, &arg::<String>(args, "tabId")?)),
        "issue_view_files" => res(crate::issue_view_files_in(state, &arg::<String>(args, "tabId")?, &arg::<String>(args, "id")?)),
        "doc_read" => res(docs::read_doc(&crate::workspace_root(state), &arg::<String>(args, "path")?)),
        "doc_list" => {
            let tab: Option<String> = arg(args, "tab")?;
            ok(crate::doc_list_in(state, tab.as_deref()))
        }
        "doc_complete" => {
            let tab: Option<String> = arg(args, "tab")?;
            ok(crate::doc_complete_in(state, tab.as_deref(), &arg::<String>(args, "text")?))
        }
        "path_probe" => ok(crate::path_probe_in(state, &arg::<String>(args, "paneId")?, &arg::<Vec<String>>(args, "cands")?)),
        "doc_watch" => res(crate::doc_watch_blocking(state, arg(args, "paneId")?, arg(args, "path")?)),
        "doc_unwatch" => {
            state.docs.unwatch(&arg::<String>(args, "paneId")?);
            Ok(Value::Null)
        }
        "doc_image" => res(docs::read_image(&crate::workspace_root(state), &arg::<String>(args, "doc")?, &arg::<String>(args, "src")?)),
        "view_image" => res(docs::read_view_image(&crate::workspace_root(state), &arg::<String>(args, "path")?)),
        "memo_read" => res(crate::memo_read_in(state)),
        "memo_save" => res(crate::memo_save_in(state, &arg::<String>(args, "text")?)),
        "memo_settings" => ok(state.loaded.read().unwrap().config.memo.clone()),
        "focus_get" => ok(state.focus.status()),
        "focus_set" => res(crate::focus_set_in(state, &arg::<String>(args, "mode")?)),
        "env_status" => ok(envcheck::current(state)),
        "autostart_get" => res(crate::autostart::is_enabled()),
        "create_manager_tab" => res(mcp_tools::create_manager_tab_ui(state, arg(args, "name")?, arg(args, "dir")?)),
        _ => Err(json!(unknown_message(cmd))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(rel: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
    }

    /// Spec §7: every name api.js invokes is classified, and every allowed name is a real
    /// Tauri command (generate_handler!) — the table cannot drift from the code.
    #[test]
    fn table_covers_api_js_and_matches_generate_handler() {
        let api = read("../src/api.js");
        let re = regex::Regex::new(r#"invoke\(\s*['"]([a-z_]+)['"]"#).unwrap();
        let names: Vec<String> = re.captures_iter(&api).map(|c| c[1].to_string()).collect();
        assert!(names.len() >= 40, "found only {names:?}");
        for n in &names {
            assert!(lookup(n).is_some(), "api.js invokes {n} but the remote table has no rule");
        }
        let lib = read("src/lib.rs");
        let start = lib.find("generate_handler![").unwrap();
        let handlers = &lib[start..start + lib[start..].find(']').unwrap()];
        for (name, rule) in TABLE {
            if rule.kind != Kind::Deny {
                assert!(handlers.contains(&format!("{name},")) || handlers.contains(&format!("{name}\n")), "{name} is not a Tauri command");
            }
        }
    }

    #[test]
    fn deny_list_is_exactly_the_spec() {
        let denied: Vec<&str> = TABLE.iter().filter(|(_, r)| r.kind == Kind::Deny).map(|(n, _)| *n).collect();
        assert_eq!(
            denied,
            ["pty_resize", "app_exit", "term_theme_set", "inbox_add_files", "doc_open_url", "autostart_set", "remote_get", "remote_set", "remote_token", "remote_token_reset", "remote_start_on_set"]
        );
        assert_eq!(deny_message("app_exit"), "원격에서는 할 수 없는 동작입니다: app_exit");
        assert_eq!(unknown_message("inbox_get"), "알 수 없는 명령입니다: inbox_get");
        assert!(lookup("inbox_get").is_none(), "registered but unused by api.js: not remote");
        assert!(lookup("ws_command").unwrap().mutating);
        assert!(!lookup("ws_snapshot").unwrap().mutating);
        assert_eq!(lookup("doc_list").unwrap().kind, Kind::Concurrent);
        assert_eq!(lookup("doc_complete").unwrap().kind, Kind::Concurrent);
        assert!(lookup("doc_list_md").is_none(), "the old name is gone");
        assert_eq!(lookup("pty_attach").unwrap().kind, Kind::Terminal);
    }

    /// Sidebar issues (plan 261206 사이드바 이슈): the three list commands are read-only and run
    /// on their own blocking thread, like inbox_issue_files; they are real Tauri commands.
    #[test]
    fn issue_list_commands_are_concurrent_and_read_only() {
        let lib = read("src/lib.rs");
        for n in ["issue_counts", "issue_list", "issue_view_files"] {
            assert_eq!(lookup(n), Some(r(C, false)), "{n}");
            assert!(lib.contains(&format!("async fn {n}(app: AppHandle")), "{n} runs off the UI thread");
        }
    }

    /// 할일 칸 s·b·c (2026-12-02 todo-actions §3): Ordered like the inbox c·d, and it shows
    /// 「원격 입력 중」.
    #[test]
    fn todo_change_is_ordered_and_mutating() {
        assert_eq!(lookup("todo_change"), Some(r(O, true)));
        assert!(read("../src/api.js").contains("invoke('todo_change', { id, action })"));
    }
}
