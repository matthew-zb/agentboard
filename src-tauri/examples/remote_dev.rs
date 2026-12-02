//! Development aid (remote spec §14): the remote server alone, on 127.0.0.1, against a
//! throwaway workspace — so the remote screen can be checked in a browser on this PC without
//! stopping the installed (single-instance) AgentBoard.
//!
//! ```text
//! cargo run --manifest-path src-tauri/Cargo.toml --example remote_dev -- [--port 47699] [--src <dir>] [--todos]
//! ```
//!
//! - Everything lives in a new temp folder (workspaceRoot, appdata, remote settings): the real
//!   `%APPDATA%\agentboard` and any operational `.agentboard` are never touched.
//! - Tabs: the Dispatcher (inbox · 할일 · memo applets), a plain tab "dev" with two `cmd.exe`
//!   terminals, and a Manager tab "billing" whose inbox item has a linked issue (upload check).
//!   Role panes (Dispatcher, Manager) would start a real `claude`: they are not started here and
//!   say so; every other pane is started by the launcher's own `run_effects`, and the sink keeps
//!   the model in step (`launcher::on_output` / `on_exited`) like the app's `AppSink`.
//! - `--todos`: five example todos of that item (one 진행, one 보류, one 완료, two 대기), written
//!   to the store directly — no Manager is told (role panes are not started here).
//! - 127.0.0.1 only (`tsHost` empty, no allowed logins). Prints the URL, the token and the temp
//!   folder. Enter ends it (processes killed); Ctrl+C kills the process, and the per-child job
//!   objects take the terminals with it (the temp folder then stays — its path is printed).
use app_lib::config::{ensure_dotdir, load_all};
use app_lib::pty::{PtyManager, PtySink};
use app_lib::remote::hub::{RemoteHub, PTY_EXIT};
use app_lib::remote::server::{DirAssets, RemoteServer};
use app_lib::remote::settings::RemoteSettings;
use app_lib::workspace::{Effects, PaneStatus, Workspace};
use app_lib::{launcher, AppState, Snapshot, Ui};
use serde_json::json;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, OnceLock, Weak};

const DEFAULT_PORT: u16 = 47699;

/// Every `Ui` event goes to the remote clients, with the names and payloads of `AppSink`.
struct HubUi(Arc<RemoteHub>);
impl Ui for HubUi {
    fn workspace_changed(&self, s: &Snapshot) {
        self.0.event(launcher::WORKSPACE_CHANGED, s);
    }
    fn drop_channel(&self, id: &str) {
        self.0.drop_pane(id);
    }
    fn inbox_changed(&self, version: u64) {
        self.0.event(app_lib::inbox::INBOX_CHANGED, &json!({ "version": version }));
    }
    fn todo_changed(&self, version: u64) {
        self.0.event(app_lib::todo::TODO_CHANGED, &json!({ "version": version }));
    }
    fn doc_changed(&self, pane: &str) {
        self.0.event(app_lib::docs::DOC_CHANGED, &json!({ "paneId": pane }));
    }
    fn env_changed(&self) {
        self.0.event(app_lib::ENV_CHANGED, &());
    }
    fn config_reloaded(&self) {
        self.0.event(app_lib::CONFIG_RELOADED, &());
    }
    fn board_changed(&self) {
        self.0.event(app_lib::board::BOARD_CHANGED, &());
    }
    fn focus_changed(&self, st: &app_lib::focus::FocusStatus) {
        self.0.event(app_lib::FOCUS_CHANGED, st);
    }
}

/// Like `AppSink`'s PtySink: the launcher sees output/exit first (statuses stay right), then the
/// hub. The state is plugged in after `AppState` exists (it owns the PtyManager that owns us).
struct HubSink {
    hub: Arc<RemoteHub>,
    state: OnceLock<Weak<AppState>>,
}
impl HubSink {
    fn state(&self) -> Option<Arc<AppState>> {
        self.state.get().and_then(Weak::upgrade)
    }
}
impl PtySink for HubSink {
    fn output(&self, id: &str, gen: u64, bytes: &[u8]) {
        if let Some(st) = self.state() {
            if !launcher::on_output(&st, id, gen, bytes) {
                return; // stale generation
            }
        }
        self.hub.output(id, bytes);
    }
    fn exited(&self, id: &str, gen: u64, code: i32) {
        let Some(st) = self.state() else { return };
        if !launcher::on_exited(&st, id, gen, code) {
            return;
        }
        self.hub.drop_pane_if_current(id, gen, &st.pty);
        self.hub.event(PTY_EXIT, &json!({ "id": id, "gen": gen, "code": code }));
    }
}

fn args() -> (u16, PathBuf, bool) {
    let mut port = DEFAULT_PORT;
    let mut src = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../src"));
    let mut todos = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--port" => port = it.next().and_then(|p| p.parse().ok()).expect("--port <1..65535>"),
            "--src" => src = PathBuf::from(it.next().expect("--src <dir>")),
            "--todos" => todos = true,
            other => panic!("unknown argument {other} (use --port N, --src DIR, --todos)"),
        }
    }
    (port, src, todos)
}

/// `--todos`: five todos of `item` (owner billing) straight into the store — t1 진행 (25 min),
/// t2 보류 (started 2 h ago), t5 완료, t3·t4 대기. No Manager notice, no inbox timeline line.
fn seed_todos(state: &AppState, item: &str) -> Result<String, String> {
    use app_lib::todo::NewTodo;
    use chrono::Duration;
    let examples = [
        ("1. 정산 배치 재실행", "어제 실패한 정산 배치를 다시 돌리고 결과 건수를 확인한다 (예시)."),
        ("2. 영수증 OCR 결과 확인", "OCR 인식률이 낮은 영수증 10건을 골라 원본과 대조한다 (예시).\n틀린 항목은 표로 정리."),
        ("3. 월말 보고서 초안", "11월 정산 요약과 이슈 목록으로 보고서 초안을 쓴다 (예시)."),
        ("4. 거래처 목록 정리", "중복된 거래처를 합치고 연락처를 최신으로 맞춘다 (예시)."),
        ("5. 지난주 회의록 공유", "지난주 정산 회의록을 팀 채널에 올린다 (예시)."),
    ];
    let now = chrono::Local::now();
    let mut ids = Vec::new();
    for (title, text) in examples {
        let new = NewTodo { title: title.into(), text: text.into(), owner: "billing".into(), item: item.into() };
        ids.push(state.todos.add(new, false, now - Duration::hours(3))?.0.id);
    }
    let (t1, t2, t3, t4, t5) = (&ids[0], &ids[1], &ids[2], &ids[3], &ids[4]);
    state.todos.start(t2, now - Duration::hours(2), false)?;
    state.todos.hold(t2, now - Duration::minutes(90))?;
    state.todos.start(t1, now - Duration::minutes(25), false)?;
    state.todos.done(t5, now - Duration::minutes(40))?;
    Ok(format!("진행 {t1}, 보류 {t2}, 완료 {t5}, 대기 {t3}·{t4}"))
}

fn write(path: PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn main() {
    let (port, src, todos) = args();
    let tmp = tempfile::Builder::new().prefix("agentboard-remote-dev-").tempdir().expect("temp folder");
    let (root, appdata, remote_dir) = (tmp.path().join("workspace"), tmp.path().join("appdata"), tmp.path().join("remote"));
    for d in [&root, &appdata, &remote_dir, &root.join("dev"), &root.join("billing")] {
        std::fs::create_dir_all(d).unwrap();
    }
    write(appdata.join("settings.json"), &json!({ "workspaceRoot": root.to_string_lossy() }).to_string());
    ensure_dotdir(&root).expect(".agentboard");
    write(
        root.join(".agentboard/templates/dev-two.json"),
        r#"{"name": "dev-two", "layout": {"split": "vertical", "sizes": [50, 50], "children": [
            {"pane": {"name": "left", "agent": "cmd", "focus": true}},
            {"pane": {"name": "right", "agent": "cmd"}}]}}"#,
    );
    write(
        root.join(".agentboard/config.json"),
        r#"{"dispatcher": {"agent": "claude", "template": "dispatcher-inbox"},
            "tabs": [{"name": "dev", "dir": "dev", "template": "dev-two"},
                     {"name": "billing", "role": "manager", "dir": "billing"}]}"#,
    );
    let _ = app_lib::memo::ensure(&root);
    let loaded = load_all(&appdata);
    if !loaded.errors.is_empty() {
        eprintln!("[remote_dev] 설정 오류: {:?}", loaded.errors);
    }
    let ws = Workspace::from_config(&loaded);

    let hub = Arc::new(RemoteHub::new());
    let sink = Arc::new(HubSink { hub: hub.clone(), state: OnceLock::new() });
    let pty = PtyManager::new_per_child_job(sink.clone());
    let (tx, rx) = mpsc::channel::<Effects>();
    let state = Arc::new(AppState::new(
        ws,
        loaded,
        pty,
        Arc::new(HubUi(hub.clone())),
        tx,
        app_lib::persist::Saver::disabled(),
        Vec::new(),
        appdata.join("run"),
    ));
    let _ = sink.state.set(Arc::downgrade(&state));

    // role panes would run a real `claude`: shown as not started; all others via the launcher
    let initial = {
        let mut ws = state.ws.lock().unwrap();
        let roles: Vec<String> = ws.panes.values().filter(|p| p.role.is_some()).map(|p| p.id.clone()).collect();
        for id in &roles {
            ws.set_status(id, PaneStatus::Failed { message: "개발용 예제(remote_dev)는 역할 창을 띄우지 않습니다".into() });
        }
        Effects { spawn: ws.panes.keys().filter(|id| !roles.contains(id)).map(|id| (id.clone(), false)).collect(), kill: Vec::new() }
    };
    {
        let st = state.clone();
        std::thread::Builder::new()
            .name("launcher".into())
            .spawn(move || {
                launcher::run_effects(&st, initial);
                while let Ok(fx) = rx.recv() {
                    launcher::run_effects(&st, fx); // restarts / closes from the remote screen
                }
            })
            .unwrap();
    }
    {
        // document panes: the app's 1 s mtime poll (doc-changed)
        let st = Arc::downgrade(&state);
        std::thread::spawn(move || loop {
            std::thread::sleep(app_lib::docs::POLL_INTERVAL);
            let Some(st) = st.upgrade() else { return };
            for pane in st.docs.poll(app_lib::docs::mtime_of) {
                st.ui.doc_changed(&pane);
            }
        });
    }

    // an item of Manager "billing" with a linked issue: 「자료 저장」 → upload has a target
    let item = (|| -> Result<String, String> {
        let id = state.inbox.post_system("billing", "원격 업로드 시험 항목", vec!["원격 화면에서 자료 저장(업로드) 확인".into()], vec![])?;
        let (iid, idir) = app_lib::issues::create(&root.join("billing"), "원격 업로드", chrono::Local::now().date_naive())?;
        let caller = app_lib::control::Caller {
            pane: "p-billing".into(),
            role: app_lib::roles::Role::Manager,
            tab: "t-billing".into(),
            tab_name: "billing".into(),
            team: None,
            session_name: "billing".into(),
        };
        state.inbox.link_issue(&caller, &id, &iid, &idir)?;
        Ok(id)
    })();
    if let Err(e) = &item {
        eprintln!("[remote_dev] 업로드 시험 항목을 만들지 못했습니다: {e}");
    }
    let seeded = match (&item, todos) {
        (Ok(id), true) => Some(seed_todos(&state, id)),
        (Err(_), true) => Some(Err("업로드 시험 항목이 없습니다".into())),
        _ => None,
    };

    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2).build().unwrap();
    let server = Arc::new(RemoteServer::new(hub.clone(), remote_dir.clone()));
    let token = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap_or_else(|e| panic!("127.0.0.1:{port} 를 열 수 없습니다 — {e}"));
        let settings = RemoteSettings { port, ts_host: String::new(), allowed_logins: Vec::new(), slack: None };
        server.start_on(state.clone(), Arc::new(DirAssets(src.clone())), listener, settings).await.expect("start");
        server.token().expect("token")
    });

    println!("[remote_dev] 원격 서버: http://127.0.0.1:{port}");
    println!("[remote_dev] 토큰: {token}");
    println!("[remote_dev] 화면 파일: {}", src.display());
    println!("[remote_dev] 임시 폴더: {}", tmp.path().display());
    if let Ok(id) = &item {
        println!("[remote_dev] 업로드 시험 항목: {id} (담당 billing, 이슈 연결됨)");
    }
    match &seeded {
        Some(Ok(line)) => println!("[remote_dev] 할일 예시: {line}"),
        Some(Err(e)) => eprintln!("[remote_dev] 할일 예시를 만들지 못했습니다: {e}"),
        None => {}
    }
    println!("[remote_dev] Enter 를 누르면 끝냅니다 (Ctrl+C 도 됨).");

    let mut line = String::new();
    loop {
        match std::io::stdin().read_line(&mut line) {
            Ok(n) if n > 0 => break,
            // no console input (started in the background): keep serving until killed
            _ => std::thread::park(),
        }
    }
    server.stop();
    state.pty.kill_all();
    drop(rt);
    println!("[remote_dev] 끝 — 임시 폴더를 지웁니다.");
}
