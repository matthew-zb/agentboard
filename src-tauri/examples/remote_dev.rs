//! Development aid (remote spec §14): the remote server alone, on 127.0.0.1, against a
//! throwaway workspace — so the remote screen can be checked in a browser on this PC without
//! stopping the installed (single-instance) AgentBoard.
//!
//! ```text
//! cargo run --manifest-path src-tauri/Cargo.toml --example remote_dev -- [--port 47699] [--src <dir>] [--todos]
//!     [--demo main|first|hold|focus|error|env|tabs] [--root <missing or empty dir>] [--term-theme dark|light]
//! ```
//!
//! - `--demo <scene>`: example screens for the user guide (`docs/guide/images/`) — see `mod demo`.
//!   `--root` puts the workspace there (so on-screen paths read like an example) and removes it
//!   when the example ends with Enter — or when its input closes (the driving script went away),
//!   so the folder never outlives the run unless the process is killed.
//!
//! - Everything lives in a new temp folder (workspaceRoot, appdata, remote settings): the real
//!   `%APPDATA%\agentboard` and any operational `.agentboard` are never touched.
//! - Tabs: the Dispatcher (inbox · 할일 · memo applets), a plain tab "dev" with two `cmd.exe`
//!   terminals, and a Manager tab "billing" whose inbox item has a linked issue (upload check).
//!   Role panes (Dispatcher, Manager) would start a real `claude`: they are not started here and
//!   say so; every other pane is started by the launcher's own `run_effects`, and the sink keeps
//!   the model in step (`launcher::on_output` / `on_exited`) like the app's `AppSink`.
//! - `--term-theme dark|light`: light terminal check (plan 261202 §5) — this PC's terminal theme
//!   for Claude panes (what `term_theme_set` keeps), and instead of the tabs above one tab "dev"
//!   whose left pane runs a **real** plain `claude` (profile `claude`, so it gets the theme-only
//!   settings file; its session files go to the user's `~/.claude` like any session) beside two
//!   `cmd.exe` (the Dispatcher tab stays, not started, as without the flag).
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

struct Args {
    port: u16,
    src: PathBuf,
    /// `--demo <scene>`: example data for the user guide screenshots (see `demo`).
    demo: Option<String>,
    /// `--root <dir>`: workspace root (must be missing or empty; removed at the end) — so paths
    /// on screen read like an example instead of a temp folder under the user profile.
    root: Option<PathBuf>,
    /// `--todos`: five example todos of the upload-check item (see `seed_todos`).
    todos: bool,
    /// `--term-theme dark|light`: the light terminal check (see the module doc).
    term_theme: Option<app_lib::termtheme::TermTheme>,
}

fn args() -> Args {
    let mut a = Args { port: DEFAULT_PORT, src: PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../src")), demo: None, root: None, todos: false, term_theme: None };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--port" => a.port = it.next().and_then(|p| p.parse().ok()).expect("--port <1..65535>"),
            "--src" => a.src = PathBuf::from(it.next().expect("--src <dir>")),
            "--demo" => {
                let s = it.next().expect("--demo <scene>");
                assert!(demo::SCENES.contains(&s.as_str()), "--demo: one of {:?}", demo::SCENES);
                a.demo = Some(s);
            }
            "--root" => a.root = Some(PathBuf::from(it.next().expect("--root <dir>"))),
            "--todos" => a.todos = true,
            "--term-theme" => {
                let t = it.next().and_then(|t| app_lib::termtheme::TermTheme::parse(&t));
                a.term_theme = Some(t.expect("--term-theme dark|light"));
            }
            other => panic!("unknown argument {other} (use --port N, --src DIR, --demo SCENE, --root DIR, --todos, --term-theme T)"),
        }
    }
    a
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
    let Args { port, src, demo: scene, root: given_root, todos, term_theme } = args();
    assert!(scene.is_none() || term_theme.is_none(), "--demo 와 --term-theme 은 함께 쓰지 않습니다");
    let tmp = tempfile::Builder::new().prefix("agentboard-remote-dev-").tempdir().expect("temp folder");
    if let Some(r) = &given_root {
        let non_empty = r.exists() && std::fs::read_dir(r).map(|mut d| d.next().is_some()).unwrap_or(true);
        assert!(!non_empty, "--root {} 가 비어 있지 않습니다 — 없는 폴더나 빈 폴더를 주세요", r.display());
    }
    let root = given_root.clone().unwrap_or_else(|| tmp.path().join("workspace"));
    let (appdata, remote_dir) = (tmp.path().join("appdata"), tmp.path().join("remote"));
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
        root.join(".agentboard/templates/term-check.json"),
        r#"{"name": "term-check", "layout": {"split": "vertical", "sizes": [60, 40], "children": [
            {"pane": {"name": "claude", "agent": "claude", "focus": true}},
            {"split": "horizontal", "sizes": [50, 50], "children": [
                {"pane": {"name": "shell", "agent": "cmd"}},
                {"pane": {"name": "git", "agent": "cmd"}}]}]}}"#,
    );
    let config = match (&scene, term_theme) {
        (Some(s), _) => demo::prepare(s, &root, tmp.path()),
        (None, Some(_)) => r#"{"tabs": [{"name": "dev", "dir": "dev", "template": "term-check"}]}"#.to_string(),
        (None, None) => r#"{"dispatcher": {"agent": "claude", "template": "dispatcher-inbox"},
            "tabs": [{"name": "dev", "dir": "dev", "template": "dev-two"},
                     {"name": "billing", "role": "manager", "dir": "billing"}]}"#
            .to_string(),
    };
    write(root.join(".agentboard/config.json"), &config);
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
    if let Some(t) = term_theme {
        state.term_theme.set(t).expect("no file: memory only"); // before the first spawn
    }

    // role panes would run a real `claude`: shown as not started (with --demo they run the
    // stand-in that prints example output); all others via the launcher
    let initial = {
        let mut ws = state.ws.lock().unwrap();
        let roles: Vec<String> = if scene.is_some() {
            Vec::new()
        } else {
            ws.panes.values().filter(|p| p.role.is_some()).map(|p| p.id.clone()).collect()
        };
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

    if let Some(s) = &scene {
        demo::seed(&state, &root, s);
    }

    // an item of Manager "billing" with a linked issue: 「자료 저장」 → upload has a target
    let item = (|| -> Result<String, String> {
        if scene.is_some() {
            return Err("--demo 에서는 만들지 않음".into());
        }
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
    if let (Err(e), None) = (&item, &scene) {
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
        let settings = RemoteSettings { port, ..Default::default() };
        server.start_on(state.clone(), Arc::new(DirAssets(src.clone())), listener, settings).await.expect("start");
        server.token().expect("token")
    });

    println!("[remote_dev] 원격 서버: http://127.0.0.1:{port}");
    println!("[remote_dev] 토큰: {token}");
    println!("[remote_dev] 화면 파일: {}", src.display());
    println!("[remote_dev] 임시 폴더: {}", tmp.path().display());
    if given_root.is_some() {
        println!("[remote_dev] 작업 루트: {} (끝낼 때 지움 — Ctrl+C 로 끝내면 남음)", root.display());
    }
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
            // input closed with --root: the driving script is gone — end and remove the root
            _ if given_root.is_some() => break,
            // no console input (started in the background): keep serving until killed
            _ => std::thread::park(),
        }
    }
    server.stop();
    state.pty.kill_all();
    drop(rt);
    if given_root.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(500)); // terminals let go of their cwd
        if let Err(e) = std::fs::remove_dir_all(&root) {
            eprintln!("[remote_dev] {} 를 지우지 못했습니다 — {e}", root.display());
        }
    }
    println!("[remote_dev] 끝 — 임시 폴더를 지웁니다.");
}

/// `--demo <scene>`: example screens for the user guide (`docs/guide/images/`). Example data
/// only — made through the same MCP tool functions the role sessions call (`mcp_tools::call`).
/// Role panes run a stand-in for `claude` (a `.cmd` in the temp folder) that prints example
/// output and waits, so no real session starts and nothing reaches one. The tab / pane icons
/// (● ○ ? …) come from board entries set here directly ([`board`]), as the hooks would leave them.
mod demo {
    use super::write;
    use app_lib::board::HookKind;
    use app_lib::control::Caller;
    use app_lib::mcp_tools;
    use app_lib::roles::Role;
    use app_lib::workspace::{AttentionKind, Pane, PaneStatus, WsCommand};
    use app_lib::AppState;
    use serde_json::{json, Value};
    use std::path::Path;
    use std::time::{Duration, Instant};

    /// main = the everyday screen · first = right after the first start · hold = 전달 멈춤 with
    /// held items · focus = 집중근무 with hidden items · error = a broken template ([설정 오류]) ·
    /// env = a failing envRequire check · tabs = main plus Manager tabs in every icon state
    /// ([`TAB_SCENE_TABS`]).
    pub const SCENES: &[&str] = &["main", "first", "hold", "focus", "error", "env", "tabs"];

    /// `tabs`: extra Manager tabs — ops ⚠ (permission), web ◌ (no SessionStart yet), api ✕ 1
    /// (the stand-in ends with exit code 1), sales ● (working).
    const TAB_SCENE_TABS: &[&str] = &["ops", "web", "api", "sales"];

    /// The stand-in `claude`: prints the session's example output and waits; a session with a
    /// file `exit\<name>` next to it ends with exit code 1 instead (`tabs`: ✕ 1).
    const FAKE_CMD: &str = "@echo off\r\nchcp 65001 >nul\r\nif exist \"%~dp0out\\%~2.txt\" (type \"%~dp0out\\%~2.txt\") else (echo example session %~2)\r\nif exist \"%~dp0exit\\%~2\" exit /b 1\r\n:w\r\npause >nul\r\ngoto w\r\n";

    /// Session name → example output (`{c}` cyan, `{y}` yellow, `{d}` dim, `{b}` bold, `{r}` reset).
    const OUTPUTS: &[(&str, &str)] = &[
        (
            "dispatcher",
            "{d}설명서용 예시 화면 — 실제 Claude 세션이 아니라 예시 출력입니다{r}\n\n\
             {c}●{r} 시작 리뷰를 마쳤습니다.\n  - 인박스: 새 항목 4, 진행 중 2, 종료 제안됨 1\n  - 할일: 진행 1, 대기 4, 보류 1\n  - 환경 점검: 이상 없음\n\n\
             {c}●{r} billing 이 '거래처 계약 갱신 검토' 종료를 제안했습니다.\n  인박스에서 내용을 보고 c 로 확인해 주세요.\n\n{b}>{r} ",
        ),
        (
            "billing",
            "{d}billing Manager — 설명서용 예시 출력{r}\n\n\
             {c}●{r} 할일 '12월 정산 리포트 초안' 진행 중\n  - 팀 batch 를 만들었습니다 — 리드 1, 팀원 2\n  - 11월 데이터 추출 끝, 표 정리 중\n\n\
             {c}●{r} '거래처 계약 갱신 검토' — 최종 의견과 함께 종료를 제안했습니다\n\n\
             {y}●{r} 결정이 필요합니다: 환불 예외 3건 승인 여부\n  → 인박스 '환불 요청 3건 확인' 참고\n\n{b}>{r} ",
        ),
        (
            "billing-batch-lead",
            "{d}팀 batch 리드 — 설명서용 예시 출력{r}\n\n\
             {c}●{r} brief.md 를 읽고 일을 나눴습니다.\n  - m1: 거래처별 정산 표\n  - m2: 요약 문단, 차트\n\n\
             {c}●{r} m1 결과 검토 — 합계 1건 불일치, 다시 확인 요청\n\n{b}>{r} ",
        ),
        ("billing-batch-m1", "{d}팀 batch 팀원 m1 — 설명서용 예시 출력{r}\n\n{c}●{r} 거래처별 정산 표 작성 중 (12/18 거래처)\n\n{b}>{r} "),
        (
            "billing-batch-m2",
            "{d}팀 batch 팀원 m2 — 설명서용 예시 출력{r}\n\n{c}●{r} 요약 문단 초안과 차트를 리드에게 보냈습니다\n  다음 지시를 기다립니다\n\n{b}>{r} ",
        ),
    ];

    /// Board entries ([`board`]) per session: (last prompt, last reply — None while working,
    /// minutes ago). The dispatcher's comes from [`dispatcher_board`].
    const BOARD: &[(&str, &str, Option<&str>, u64)] = &[
        ("billing", "할일 — 12월 정산 리포트 초안 (1번 처리 시작)", None, 30),
        ("billing-batch-lead", "m1 결과 검토 — 합계 다시 확인", None, 4),
        ("billing-batch-m1", "거래처별 정산 표 작성", None, 12),
        ("billing-batch-m2", "요약 문단·차트", Some("요약 문단 초안과 차트를 리드에게 보냈습니다."), 6),
        ("ops", "배포 스크립트 점검", None, 2),
        ("sales", "11월 매출 보고서 정리", None, 9),
    ];

    const FIRST_REVIEW: &str = "{d}설명서용 예시 화면 - 실제 Claude 세션이 아니라 예시 출력입니다{r}\n\n\
         {c}●{r} 시작 리뷰를 마쳤습니다.\n  - 환경 점검: 이상 없음\n  - 인박스: 비어 있음\n  - 업무 탭: 아직 없음\n\n\
         {c}●{r} 업무 탭을 만들려면 Alt+n 마법사를 쓰거나,\n  폴더 이름과 함께 말씀해 주세요.\n\n{b}>{r} ";
    const ENV_REVIEW: &str = "{d}설명서용 예시 화면 - 실제 Claude 세션이 아니라 예시 출력입니다{r}\n\n\
         {c}●{r} 시작 리뷰 - 환경 점검에서 1개가 실패했습니다.\n  - holla: 없음, 필수 (handover 의 슬랙 확인에 필요)\n\n\
         {y}●{r} 설치할까요? 승인하시면 안내대로 설치합니다.\n  handover 를 쓰지 않으면 config.json 에\n  \"envRequire\": [] 를 넣으면 이 점검이 빠집니다.\n\n{b}>{r} ";

    fn ansi(s: &str) -> String {
        s.replace("{c}", "\x1b[36m")
            .replace("{y}", "\x1b[33m")
            .replace("{d}", "\x1b[2m")
            .replace("{b}", "\x1b[1m")
            .replace("{r}", "\x1b[0m")
            .replace('\n', "\r\n")
    }

    /// Files of the scene; returns config.json.
    pub fn prepare(scene: &str, root: &Path, tmp: &Path) -> String {
        std::fs::create_dir_all(root.join("docs")).unwrap();
        let fake = tmp.join("fake-claude");
        write(fake.join("claude-demo.cmd"), FAKE_CMD);
        for (name, text) in OUTPUTS {
            write(fake.join("out").join(format!("{name}.txt")), &ansi(text));
        }
        // the dispatcher's review matches what the scene shows
        let review = match scene {
            "first" => Some(FIRST_REVIEW),
            "env" => Some(ENV_REVIEW),
            _ => None,
        };
        if let Some(text) = review {
            write(fake.join("out").join("dispatcher.txt"), &ansi(text));
        }
        let mut profile: Value = serde_json::from_str(include_str!("../defaults/agents/claude.json")).unwrap();
        profile["cmd"] = json!(fake.join("claude-demo.cmd").to_string_lossy());
        write(root.join(".agentboard/agents/claude.json"), &serde_json::to_string_pretty(&profile).unwrap());
        if scene == "error" {
            // a missing comma: 「설정 오류」 with file:line:col
            write(
                root.join(".agentboard/templates/report.json"),
                "{\n  \"name\": \"report\",\n  \"layout\": { \"pane\": { \"name\": \"main\" \"agent\": \"cmd\" } }\n}\n",
            );
        }
        if scene == "first" {
            return json!({ "dispatcher": { "agent": "claude", "template": "dispatcher-inbox" }, "envRequire": [] }).to_string();
        }
        let env = if scene == "env" {
            // the default item (config.rs default_env_require), with a check that always fails
            let mut d = serde_json::to_value(app_lib::config::default_env_require()).unwrap();
            d[0]["check"] = json!("exit 1");
            d
        } else {
            json!([])
        };
        let mut names = vec![json!("dev"), json!("billing")];
        let mut tabs = vec![
            json!({ "name": "dev", "dir": "dev", "template": "dev-two" }),
            json!({ "name": "billing", "role": "manager", "dir": "billing", "template": "manager" }),
        ];
        if scene == "tabs" {
            write(fake.join("exit").join("api"), ""); // api's stand-in ends with code 1: ✕ 1
            for name in TAB_SCENE_TABS {
                std::fs::create_dir_all(root.join(name)).unwrap();
                names.push(json!(name));
                tabs.push(json!({ "name": name, "role": "manager", "dir": name, "template": "manager" }));
            }
        }
        json!({
            "dispatcher": { "agent": "claude", "template": "dispatcher-inbox" },
            "defaultGroup": "work",
            "groups": { "split": "horizontal", "sizes": [50, 50], "children": [
                { "group": { "name": "control", "tabs": ["dispatcher"] } },
                { "group": { "name": "work", "tabs": names } }
            ] },
            "tabs": tabs,
            "envRequire": env
        })
        .to_string()
    }

    fn wait_pane(state: &AppState, f: impl Fn(&Pane) -> bool) -> Pane {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(p) = state.ws.lock().unwrap().panes.values().find(|p| f(p) && matches!(p.status, PaneStatus::Running)) {
                return p.clone();
            }
            assert!(Instant::now() < until, "[demo] 창이 시작되지 않았습니다");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The running pane of session `name` (e.g. `billing`, `billing-batch-m1`).
    fn session_pane(state: &AppState, name: &str) -> Pane {
        wait_pane(state, |p| p.session_name.as_deref() == Some(name))
    }

    /// The board entry of session `name` as its hooks would leave it, set directly
    /// (`Board::apply` — no hook handler runs: no bridge, no start prompt, nothing is typed into
    /// the stand-in): SessionStart, the prompt (● 동작 중), and with `reply` the Stop (○ 대기),
    /// `ago_min` minutes ago.
    fn board(state: &AppState, name: &str, prompt: &str, reply: Option<&str>, ago_min: u64) {
        let p = session_pane(state, name);
        let gen = state.pty.current_gen(&p.id).unwrap_or_else(|| panic!("[demo] no process: {name}"));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        let at = now - ago_min * 60_000;
        state.board.apply(&p.id, gen, HookKind::SessionStart, &json!({}), at);
        state.board.apply(&p.id, gen, HookKind::Prompt, &json!({ "prompt": prompt }), at);
        if let Some(r) = reply {
            state.board.apply(&p.id, gen, HookKind::Stop, &json!({ "last_assistant_message": r }), at);
        }
        state.ui.board_changed();
    }

    /// The terminal title Claude Code sets for session `name` once it has summed up the
    /// conversation (`✳ <topic>`, OSC 0), fed as if it came in the session's output.
    fn title(state: &AppState, name: &str, topic: &str) {
        let p = session_pane(state, name);
        let gen = state.pty.current_gen(&p.id).unwrap_or_else(|| panic!("[demo] no process: {name}"));
        if state.titles.feed(&p.id, gen, format!("\x1b]0;\u{2733} {topic}\x07").as_bytes()) {
            state.ui.board_changed();
        }
    }

    /// The sessions of [`BOARD`] that this scene has.
    fn board_all(state: &AppState, names: &[&str]) {
        for (name, prompt, reply, ago) in BOARD.iter().filter(|b| names.contains(&b.0)) {
            board(state, name, prompt, *reply, *ago);
        }
    }

    /// The dispatcher after its start review (○ 대기), matching its example output.
    fn dispatcher_board(state: &AppState, scene: &str) {
        let reply = match scene {
            "first" => "시작 리뷰를 마쳤습니다. 업무 탭은 아직 없습니다.",
            "env" => "시작 리뷰 — 환경 점검에서 1개가 실패했습니다(holla). 설치할까요?",
            _ => "시작 리뷰를 마쳤습니다. 인박스: 새 항목 4, 진행 중 2, 종료 제안됨 1",
        };
        board(state, "dispatcher", "시작 리뷰: 환경 점검 → handover 인덱스 → 인박스", Some(reply), 5);
    }

    fn caller(state: &AppState, p: &Pane) -> Caller {
        let tab_name = state.ws.lock().unwrap().tabs.get(&p.tab).map(|t| t.name.clone()).unwrap_or_default();
        Caller {
            pane: p.id.clone(),
            role: p.role.expect("role pane"),
            tab: p.tab.clone(),
            tab_name,
            team: p.team.clone(),
            session_name: p.session_name.clone().unwrap_or_default(),
        }
    }

    fn call(state: &AppState, c: &Caller, tool: &str, args: Value) -> Value {
        mcp_tools::call(state, c, tool, args).unwrap_or_else(|e| panic!("[demo] {tool}: {e}"))
    }

    /// `todo_add` → the new todo id.
    fn add_todo(state: &AppState, d: &Caller, args: Value) -> String {
        let r = call(state, d, "todo_add", args);
        r["todo"].as_str().unwrap_or_else(|| panic!("[demo] todo id: {r}")).to_string()
    }

    /// 「N번 처리 시작」 as the store sees it: the inbox 「시작」 line, then 진행 (one at a time —
    /// the store refuses a second). Not `todo_start`: that tells the owner Manager's session, and
    /// the example has a stand-in, not a session — so nothing is sent.
    fn start_todo(state: &AppState, id: &str) {
        let t = state.todos.get(id).unwrap_or_else(|| panic!("[demo] no todo {id}"));
        state.inbox.todo_started(&t.item, &t.title).unwrap_or_else(|e| panic!("[demo] todo_started: {e}"));
        state.todos.start(id, chrono::Local::now(), false).unwrap_or_else(|e| panic!("[demo] start {id}: {e}"));
    }

    /// `inbox_post` → the new item id (the tool returns it as text or in an object).
    fn post(state: &AppState, m: &Caller, title: &str, check: &[&str], risk: &[&str], source: &str) -> String {
        post_with(state, m, title, check, risk, source, json!({}))
    }

    /// `post` with more `inbox_post` arguments (`extra`, an object merged in — e.g. `ask`).
    fn post_with(state: &AppState, m: &Caller, title: &str, check: &[&str], risk: &[&str], source: &str, extra: Value) -> String {
        let before: Vec<String> = state.inbox.list(true).items.iter().map(|i| i.id.clone()).collect();
        let mut args = json!({ "title": title, "check": check, "risk": risk, "source": source });
        if let (Some(a), Some(e)) = (args.as_object_mut(), extra.as_object()) {
            a.extend(e.clone());
        }
        call(state, m, "inbox_post", args);
        state
            .inbox
            .list(true)
            .items
            .iter()
            .find(|i| !before.contains(&i.id) && i.title == title)
            .map(|i| i.id.clone())
            .unwrap_or_else(|| panic!("[demo] posted item not found: {title}"))
    }

    pub fn seed(state: &AppState, root: &Path, scene: &str) {
        dispatcher_board(state, scene);
        if scene == "first" {
            return;
        }
        let pause = || std::thread::sleep(Duration::from_millis(1100)); // distinct timeline seconds
        // billing by name: the tabs scene has more Manager tabs
        let mgr = session_pane(state, "billing");
        let disp = wait_pane(state, |p| p.role == Some(Role::Dispatcher));
        let (m, d) = (caller(state, &mgr), caller(state, &disp));
        // billing works on 1번 (●) until its need_user below (?)
        board_all(state, &["billing"]);

        let memo = format!(
            "{}\n- 12월 정산 리포트 초안 — billing\n- 환불 예외 3건 결정\n- 월말 마감 체크리스트 확인 — billing\n",
            app_lib::memo::DEFAULT_MEMO.trim_end()
        );
        app_lib::memo::save(root, &state.memo, &memo).unwrap();

        // done: posted, proposed, confirmed
        let done = post(state, &m, "세금계산서 발행 오류 문의", &["오류가 난 발행 건 확인"], &["없음"], "메일 「발행 오류」, 11-27 10:02");
        call(state, &m, "inbox_propose_close", json!({ "item": done, "final_opinion": "대행사 쪽 일시 장애였고 재발행으로 끝났습니다." }));
        state.inbox.confirm_done(&done).unwrap();
        pause();

        // close proposed: its todo stays 대기 and shows 「종료 제안」 (only the user ends a todo)
        let renew = post(
            state,
            &m,
            "거래처 계약 갱신 검토",
            &["갱신 조건 중 바뀐 3가지", "자동 갱신 조항 유지 여부"],
            &["단가 5% 인상"],
            "메일 「계약 갱신 안내」, 11-28 14:20",
        );
        add_todo(state, &d, json!({ "owner": "billing", "title": "2. 계약 갱신 조건 비교", "text": "작년 계약서와 비교", "item": renew }));
        pause();
        call(state, &m, "inbox_note", json!({ "item": renew, "text": "작년 계약서와 비교 끝 — 바뀐 것은 단가 조항 하나" }));
        call(
            state,
            &m,
            "inbox_propose_close",
            json!({ "item": renew, "final_opinion": "바뀐 것은 단가 조항뿐이고 내부 기준(7%) 안입니다. 이대로 갱신해도 됩니다." }),
        );
        pause();

        // in progress with an issue folder, files, a todo and a progress note with a PR link
        let report = post(
            state,
            &m,
            "12월 정산 리포트 초안",
            &["거래처별 합계가 원장과 맞는지", "전월 대비 증감 설명"],
            &["거래처 1곳 데이터가 늦게 옴"],
            "슬랙 #billing, 11-30 17:05",
        );
        let issue = call(state, &m, "issue_create", json!({ "item": report, "title": "12월 정산 리포트" }));
        let report_todo = add_todo(
            state,
            &d,
            json!({ "owner": "billing", "title": "1. 12월 정산 리포트 초안", "text": "지난달 양식 그대로, 금요일까지", "item": report, "top": true }),
        );
        pause();
        state
            .inbox
            .add_bytes(&report, "11월-원장-발췌.csv", "거래처,금액\nA사,1200000\nB사,830000\n".as_bytes(), app_lib::inbox::Target::Input, &root.join("billing"))
            .unwrap();
        let idir = state
            .inbox
            .get(&report)
            .and_then(|i| i.issue_path.clone())
            .unwrap_or_else(|| panic!("[demo] issue path: {issue}"));
        write(std::path::PathBuf::from(idir).join(app_lib::issues::OUTPUT_DIR).join("리포트-초안.md"), REPORT_MD);

        // todos without an item (the app makes one): three waiting (title numbers 「3.」·「c12-1.」
        // and none), one done and one held — one 진행 at a time, so each is started in turn
        for title in ["3. 환불 정책 문서 정리", "c12-1. 세금계산서 재발행 확인", "거래처 연락처 정리"] {
            add_todo(state, &d, json!({ "owner": "billing", "title": title, "text": "" }));
        }
        let fin = add_todo(state, &d, json!({ "owner": "billing", "title": "5. 11월 정산 마감", "text": "" }));
        start_todo(state, &fin);
        pause();
        call(state, &d, "todo_done", json!({ "todo": fin })); // 「5번 완료」
        let fin_item = state.todos.get(&fin).map(|t| t.item).unwrap_or_else(|| panic!("[demo] no todo {fin}"));
        call(state, &m, "inbox_propose_close", json!({ "item": fin_item, "final_opinion": "11월 정산을 마감했습니다." }));
        state.inbox.confirm_done(&fin_item).unwrap();
        let held = add_todo(state, &d, json!({ "owner": "billing", "title": "4. 월말 마감 체크리스트 갱신", "text": "새 항목 2개 추가" }));
        start_todo(state, &held);
        pause();
        call(state, &d, "todo_hold", json!({ "todo": held })); // 「4번 보류」
        pause();

        // 「1번 처리 시작」, then the Manager's note (the card shows the notes since the start)
        start_todo(state, &report_todo);
        pause();
        call(
            state,
            &m,
            "inbox_note",
            json!({ "item": report, "text": "표 정리 끝, 검토 요청 https://github.com/example/billing/pull/42" }),
        );
        pause();
        // 결정 대기 (plan 261204 탭결정대기표시): the PR waits for the user's approval — 「결정·승인」
        // in the inbox and the detail's 「결정 대기」 line
        call(state, &m, "inbox_ask", json!({ "item": report, "ask": "리포트 초안 PR #42 검토·승인", "ask_kind": "approval" }));
        pause();

        // a new item and a decision request (? on the billing tab): its ask is a question, so the
        // billing tab shows 「결정 2」 (this one first — the newest — then the PR above)
        post_with(
            state,
            &m,
            "환불 요청 3건 확인",
            &["환불 사유가 정책 예외인지", "결제 수단별 처리 기한"],
            &["처리 기한 12-03"],
            "슬랙 #cs-refund, 12-01 09:12",
            json!({ "ask": "환불 예외 3건 승인 여부를 정해 주세요", "ask_kind": "question" }),
        );
        call(state, &m, "need_user", json!({ "reason": "환불 예외 3건 승인 여부를 정해 주세요" }));
        // everything read but the newest item
        for it in state.inbox.list(false).items.iter().filter(|i| i.title != "환불 요청 3건 확인") {
            let _ = state.inbox.mark_read(&it.id);
        }

        // team batch: brief/roster, a lead and two members
        let teams = root.join("billing").join("teams").join("batch");
        write(teams.join("brief.md"), BRIEF_MD);
        write(teams.join("roster.md"), ROSTER_MD);
        let lead = call(state, &m, "hire_lead", json!({ "team": "batch", "brief_path": "teams/batch/brief.md" }));
        let lead_pane = lead["pane"].as_str().unwrap().to_string();
        let lp = wait_pane(state, |p| p.id == lead_pane);
        let l = caller(state, &lp);
        // each member's first extra line is its sidebar 「하는 일」 until a title comes (roster.md)
        for part in ["거래처별 정산 표 담당", "요약 문단·차트 담당"] {
            call(state, &l, "hire_member", json!({ "extra_prompt": part }));
        }
        // the team: lead ● · m1 ● · m2 ○ (its part sent to the lead)
        board_all(state, &["billing-batch-lead", "billing-batch-m1", "billing-batch-m2"]);
        // sidebar 「하는 일」: dispatcher and lead have a topic title; billing shows its 진행 todo
        // (1번), m1·m2 what they were hired for
        title(state, "dispatcher", "인박스 새 항목 정리");
        title(state, "billing-batch-lead", "m1 합계 불일치 재확인");

        if scene == "tabs" {
            // ops ⚠ (a permission question while it works) · web ◌ (no board entry) ·
            // api ✕ 1 (exited — see FAKE_CMD) · sales ●
            board_all(state, &["ops", "sales"]);
            let ops = session_pane(state, "ops");
            let cmd = WsCommand::SetAttention {
                pane: ops.id.clone(),
                on: true,
                reason: Some(app_lib::attention::PERMISSION_REASON.into()),
                kind: Some(AttentionKind::Permission),
            };
            app_lib::launcher::execute(state, cmd).unwrap_or_else(|e| panic!("[demo] attention: {e}"));
        }

        if scene == "env" {
            // the app probes at start; the example only for this scene (holla's check fails)
            app_lib::envcheck::refresh(state);
        }
        if scene == "hold" || scene == "focus" {
            // only the two items below arrive during the mode (the rest were already read):
            // 전달 멈춤 shows them as one 「(보류 — 2건)」 line, 집중근무 hides them (inbox head)
            for it in state.inbox.list(false).items {
                let _ = state.inbox.mark_read(&it.id);
            }
            // mode and item times are minute stamps: start the mode in the next minute
            let minute = chrono::Local::now().format("%H:%M").to_string();
            while chrono::Local::now().format("%H:%M").to_string() == minute {
                std::thread::sleep(Duration::from_millis(500));
            }
            let mode = if scene == "hold" { app_lib::focus::FocusMode::Hold } else { app_lib::focus::FocusMode::Focus };
            app_lib::focus::set(state, mode).unwrap();
            pause();
            post(state, &m, "거래처 B 세금계산서 재발행 요청", &["재발행 사유"], &["없음"], "메일 「재발행 요청」, 12-01 10:40");
            post(state, &m, "결제 대행사 점검 공지 (12-05)", &["점검 시간대 결제 실패 안내 필요 여부"], &["없음"], "메일 「정기 점검 안내」, 12-01 10:45");
        }
    }

    const REPORT_MD: &str = "# 12월 정산 리포트 (초안)\n\n설명서용 예시 문서입니다.\n\n## 요약\n\n- 거래처 18곳, 합계 2,030,000원\n- 전월 대비 4% 증가 — B사 신규 계약\n\n## 흐름\n\n```mermaid\nflowchart LR\n    A[원장 추출] --> B[거래처별 표]\n    B --> C{합계 일치?}\n    C -- 예 --> D[요약·차트]\n    C -- 아니오 --> B\n    D --> E[리포트 초안]\n```\n\n## 남은 일\n\n1. 늦게 온 거래처 1곳 반영\n2. 차트 색 맞추기\n";
    const BRIEF_MD: &str = "상태: 진행 중\n\n# 팀 batch — 12월 정산 리포트 초안\n\n- 맡긴 이: billing (Manager)\n- 목표: 거래처별 정산 표와 요약 문단·차트로 리포트 초안을 만든다.\n- 산출물: issues/ 의 12월 정산 리포트 03.산출물/\n- 완료 기준: 합계가 원장과 맞고, 전월 대비 증감 설명이 있다.\n";
    const ROSTER_MD: &str = "# roster — 팀 batch\n\n- 리드: billing-batch-lead\n- m1: 거래처별 정산 표\n- m2: 요약 문단·차트\n";
}
