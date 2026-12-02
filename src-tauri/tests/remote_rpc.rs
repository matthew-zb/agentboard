//! remote::rpc::dispatch against a Tauri-less AppState: allowed calls return what the Tauri
//! command returns; denied / unknown / bad args give the spec's Korean errors.
use app_lib::config::{ensure_dotdir, load_all};
use app_lib::pty::{PtyManager, PtySink};
use app_lib::remote::rpc::dispatch;
use app_lib::workspace::{PaneKind, Workspace};
use app_lib::{AppState, Snapshot, Ui};
use serde_json::{json, Value};
use std::sync::{mpsc, Arc};

struct NullSink;
impl PtySink for NullSink {
    fn output(&self, _: &str, _: u64, _: &[u8]) {}
    fn exited(&self, _: &str, _: u64, _: i32) {}
}
struct NullUi;
impl Ui for NullUi {
    fn workspace_changed(&self, _: &Snapshot) {}
    fn drop_channel(&self, _: &str) {}
}

fn state() -> (Arc<AppState>, (tempfile::TempDir, tempfile::TempDir)) {
    state_with(r#"{"tabs":[{"name":"billing","role":"manager","dir":"billing"}]}"#)
}

/// `config` = `.agentboard/config.json`.
fn state_with(config: &str) -> (Arc<AppState>, (tempfile::TempDir, tempfile::TempDir)) {
    let root = tempfile::tempdir().unwrap();
    let appdata = tempfile::tempdir().unwrap();
    let s = json!({ "workspaceRoot": root.path().to_string_lossy() });
    std::fs::write(appdata.path().join("settings.json"), s.to_string()).unwrap();
    ensure_dotdir(root.path()).unwrap();
    std::fs::write(root.path().join(".agentboard/config.json"), config).unwrap();
    let loaded = load_all(appdata.path());
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    let ws = Workspace::from_config(&loaded);
    let (tx, _rx) = mpsc::channel();
    let pty = PtyManager::new_per_child_job(Arc::new(NullSink));
    let st = Arc::new(AppState::new(ws, loaded, pty, Arc::new(NullUi), tx, app_lib::persist::Saver::disabled(), Vec::new(), appdata.path().join("run")));
    (st, (root, appdata))
}

#[test]
fn allowed_calls_return_the_tauri_shapes() {
    let (st, _k) = state();
    let snap = dispatch(&st, "ws_snapshot", &json!({})).unwrap();
    assert!(snap["version"].as_u64().unwrap() >= 1 && snap["workspace"].is_object());
    let list = dispatch(&st, "inbox_list", &json!({"showDone": true})).unwrap();
    assert!(list["items"].is_array());
    assert!(dispatch(&st, "list_templates", &json!({})).unwrap().is_array());
    assert_eq!(dispatch(&st, "focus_get", &json!({})).unwrap()["mode"], "normal");
    assert!(dispatch(&st, "todo_list", &json!({})).unwrap()["todos"].is_array());
    assert!(dispatch(&st, "memo_settings", &json!({})).unwrap().is_object());
    assert_eq!(dispatch(&st, "doc_unwatch", &json!({"paneId": "p999"})).unwrap(), Value::Null);
}

#[test]
fn mirror_command_goes_through_the_one_command_path() {
    let (st, _k) = state();
    let before = dispatch(&st, "ws_snapshot", &json!({})).unwrap()["version"].as_u64().unwrap();
    let ws = st.ws.lock().unwrap().clone();
    let (tab, dispatcher) = {
        let id = |name: &str| ws.tabs.iter().find(|(_, t)| t.name == name).unwrap().0.clone();
        (id("billing"), id("dispatcher"))
    };
    // WsCommand serde: {"type": "renameTab", "tab", "name"} — applied by launcher::execute
    let v = dispatch(&st, "ws_command", &json!({"cmd": {"type": "renameTab", "tab": tab, "name": "billing2"}})).unwrap();
    assert!(v["version"].as_u64().unwrap() > before);
    assert_eq!(st.ws.lock().unwrap().tabs[&tab].name, "billing2");
    assert_eq!(dispatch(&st, "ws_snapshot", &json!({})).unwrap()["workspace"]["tabs"][&tab]["name"], "billing2");
    // the launcher's own refusal comes back as its Korean message
    let e = dispatch(&st, "ws_command", &json!({"cmd": {"type": "renameTab", "tab": dispatcher, "name": "x"}})).unwrap_err();
    assert_eq!(e, json!("Dispatcher 탭의 이름은 바꿀 수 없습니다"));
    // a wrong shape is our argument error, never a launcher answer
    assert_eq!(dispatch(&st, "ws_command", &json!({"cmd": {"type": "renameTab"}})).unwrap_err(), json!("인자가 잘못되었습니다: cmd"));
}

#[test]
fn denied_unknown_and_bad_args() {
    let (st, _k) = state();
    for n in ["app_exit", "autostart_set", "pty_resize", "doc_open_url", "inbox_add_files", "remote_token"] {
        assert_eq!(dispatch(&st, n, &json!({})).unwrap_err(), json!(format!("원격에서는 할 수 없는 동작입니다: {n}")));
    }
    assert_eq!(dispatch(&st, "inbox_get", &json!({})).unwrap_err(), json!("알 수 없는 명령입니다: inbox_get"));
    assert_eq!(dispatch(&st, "inbox_list", &json!({"showDone": "yes"})).unwrap_err(), json!("인자가 잘못되었습니다: showDone"));
    assert_eq!(dispatch(&st, "focus_set", &json!({})).unwrap_err(), json!("인자가 잘못되었습니다: mode"));
    // terminal commands travel as frames, not JSON dispatch
    assert!(dispatch(&st, "pty_write", &json!({"pane": "p1", "data": "x"})).is_err());
}

/// doc_watch (this rpc and the Tauri command share `doc_watch_blocking`): the memo applet is
/// watched like a document pane, and an outside edit of MEMO.md is reported for the memo pane by
/// the watcher's poll (the watcher thread turns that into `doc-changed {paneId}`, memo.js
/// re-reads). Terminals and the other applets (inbox · todo · dashboard) are refused as before.
#[test]
fn doc_watch_takes_the_memo_applet_and_refuses_other_panes() {
    // the dispatcher tab as installed: dispatcher | inbox · todo · memo applets
    let (st, k) = state_with(r#"{"dispatcher": {"agent": "claude", "template": "dispatcher-inbox"}}"#);
    let root = k.0.path();
    std::fs::write(root.join("MEMO.md"), "# m\n## 메모\n- a\n").unwrap();
    std::fs::write(root.join("a.md"), "# a\n").unwrap();
    for cmd in [json!({"type": "openDoc", "path": "a.md"}), json!({"type": "openDashboard"})] {
        dispatch(&st, "ws_command", &json!({ "cmd": cmd })).unwrap();
    }
    let panes: Vec<(String, PaneKind)> = st.ws.lock().unwrap().panes.values().map(|p| (p.id.clone(), p.kind.clone())).collect();
    let applet = |kind: &str| panes.iter().find(|(_, k)| *k == PaneKind::Applet { kind: kind.into() }).map(|(id, _)| id.clone());
    let (memo, doc) = (applet("memo").expect("dispatcher memo pane"), applet("doc").expect("doc pane"));
    for kind in ["inbox", "todo", "dashboard"] {
        assert!(applet(kind).is_some(), "{kind} pane present");
    }
    assert!(panes.iter().any(|(_, k)| *k == PaneKind::Terminal));

    // the memo pane and a document pane are watched
    assert_eq!(dispatch(&st, "doc_watch", &json!({"paneId": memo, "path": "MEMO.md"})).unwrap(), Value::Null);
    assert_eq!(dispatch(&st, "doc_watch", &json!({"paneId": doc, "path": "a.md"})).unwrap(), Value::Null);
    assert!(st.docs.contains(&memo) && st.docs.contains(&doc));
    // an outside edit of MEMO.md: the next poll reports the memo pane, once
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(10);
    std::fs::File::options().write(true).open(root.join("MEMO.md")).unwrap().set_modified(later).unwrap();
    assert_eq!(st.docs.poll(app_lib::docs::mtime_of), vec![memo.clone()]);
    assert!(st.docs.poll(app_lib::docs::mtime_of).is_empty());

    // every other pane is refused with the same message as before and stays unwatched
    for (id, kind) in panes.iter().filter(|(id, _)| *id != memo && *id != doc) {
        let e = dispatch(&st, "doc_watch", &json!({"paneId": id, "path": "MEMO.md"})).unwrap_err();
        assert_eq!(e, json!(format!("문서 창이 아닙니다: {id}")), "{kind:?}");
        assert!(!st.docs.contains(id), "{kind:?}");
    }
    let e = dispatch(&st, "doc_watch", &json!({"paneId": "p999", "path": "MEMO.md"})).unwrap_err();
    assert_eq!(e, json!("문서 창이 아닙니다: p999"));
}
