//! remote::rpc::dispatch against a Tauri-less AppState: allowed calls return what the Tauri
//! command returns; denied / unknown / bad args give the spec's Korean errors.
use app_lib::config::{ensure_dotdir, load_all};
use app_lib::pty::{PtyManager, PtySink};
use app_lib::remote::rpc::dispatch;
use app_lib::workspace::Workspace;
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
    let root = tempfile::tempdir().unwrap();
    let appdata = tempfile::tempdir().unwrap();
    let s = json!({ "workspaceRoot": root.path().to_string_lossy() });
    std::fs::write(appdata.path().join("settings.json"), s.to_string()).unwrap();
    ensure_dotdir(root.path()).unwrap();
    std::fs::write(root.path().join(".agentboard/config.json"), r#"{"tabs":[{"name":"billing","role":"manager","dir":"billing"}]}"#).unwrap();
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
