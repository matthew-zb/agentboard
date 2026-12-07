pub mod agentcfg;
pub mod attention;
pub mod autostart;
pub mod board;
pub mod bridge;
pub mod config;
pub mod control;
pub mod docs;
pub mod envcheck;
pub mod focus;
pub mod hookcli;
pub mod inbox;
pub mod issues;
pub mod launcher;
pub mod manual;
pub mod layout;
pub mod mcp_tools;
pub mod memo;
pub mod nightly;
pub mod persist;
pub mod proctree;
pub mod profiles;
pub mod roles;
pub mod shelldir;
pub mod teams;
pub mod termtheme;
pub mod title;
pub mod todo;
pub mod todo_ops;
pub mod workspace;
pub mod remote;
pub mod pty;
pub mod ring;
pub mod webview;
#[cfg(windows)]
pub mod winjob;

use config::Loaded;
use launcher::PromptJob;
use pty::{PtyManager, PtySink};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, RwLock};
use tauri::ipc::{Channel, InvokeResponseBody, Response};
use tauri::{AppHandle, Emitter, Manager, State};
use workspace::{Effects, PaneId, TabId, Workspace, WsCommand};

/// Payload of `ws_command` / `ws_snapshot` and of the `workspace-changed` event.
/// `errors` = number of config error lines (`config_errors().len()`).
/// `version` strictly increases in model order (stamped under the `ws` lock); the frontend
/// drops snapshots older than the last one it delivered (R16).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub workspace: Workspace,
    pub errors: usize,
    pub version: u64,
}

/// What the launcher pushes out to the frontend. Production: [`AppSink`] (Tauri event +
/// per-pane output channels); tests record. Both methods are leaves (no app lock taken).
pub trait Ui: Send + Sync {
    /// Emit `workspace-changed` with exactly this snapshot.
    fn workspace_changed(&self, snap: &Snapshot);
    /// Forget the pane's output channel (pane left the model, or its process is gone).
    fn drop_channel(&self, id: &str);
    /// Emit `inbox-changed` (`{"version": n}`) after an inbox mutation (leaf, no app lock).
    fn inbox_changed(&self, _version: u64) {}
    /// Emit `doc-changed` (`{"paneId": id}`): the pane's watched document changed (Task 14).
    fn doc_changed(&self, _pane: &str) {}
    /// Emit `env-changed` (no payload): environment check results or the skip list changed
    /// (Task 12; the status bar re-reads `env_status`).
    fn env_changed(&self) {}
    /// Emit `config-reloaded` (no payload): settings were read again at runtime; the frontend
    /// re-reads keybindings and the error list.
    fn config_reloaded(&self) {}
    /// Emit `board-changed` (no payload): a hook updated the dashboard board, or the nightly
    /// state changed (the dashboard re-reads `board_status`).
    fn board_changed(&self) {}

    /// Emit `focus-changed` with the new `{mode, since}` (palette or the dispatcher's
    /// `focus_set`).
    fn focus_changed(&self, _status: &focus::FocusStatus) {}

    /// Emit `todo-changed` (`{"version": n}`) after a 할일 change (leaf, no app lock).
    fn todo_changed(&self, _version: u64) {}
}

/// Lock order: see the module docs of `launcher`.
pub struct AppState {
    pub ws: Mutex<Workspace>,
    pub loaded: RwLock<Loaded>,
    pub pty: PtyManager,
    pub prompts: Mutex<HashMap<PaneId, PromptJob>>,
    /// Queue to the launcher worker thread (`launcher::submit`).
    pub effects: Mutex<mpsc::Sender<Effects>>,
    pub ui: Arc<dyn Ui>,
    /// Last issued `Snapshot::version`; incremented only while `ws` is held.
    pub version: AtomicU64,
    /// Serializes "versioned snapshot + emit" (order ws -> emit_lock; leaf).
    pub emit_lock: Mutex<()>,
    /// Debounced workspace.json writer (leaf: `notify` is a channel send).
    pub saver: persist::Saver,
    /// Startup problems outside config files (e.g. a discarded workspace.json), shown in the error list.
    pub startup_errors: Vec<String>,
    /// Set by the first confirmed exit (`app_exit`); later calls are ignored.
    pub exiting: AtomicBool,
    /// 집중근무 mode (`focus.rs`; leaf lock), loaded from `focus.json` at startup.
    pub focus: focus::FocusState,
    /// The memo's last known content (`memo.rs`; leaf lock).
    pub memo: memo::MemoState,
    /// Per-pane session status for the dashboard (`board.rs`; leaf lock).
    pub board: board::Board,
    /// Per-pane bearer tokens of role panes (leaf lock inside).
    pub tokens: agentcfg::Tokens,
    /// Control server base URL (`http://127.0.0.1:<port>`), set by the control server (Task 5)
    /// before the initial spawns. `None` → role panes get `agentcfg::PLACEHOLDER_CTRL_URL`.
    /// Leaf lock.
    pub ctrl_url: Mutex<Option<String>>,
    /// Where role panes' run files go (`%APPDATA%/agentboard/run`).
    pub run_dir: std::path::PathBuf,
    /// Hook event handlers of the control server (Tasks 7·10 register). Leaf lock.
    pub hooks: control::HookRouter,
    /// Nightly refresh (Task 11): state machine (leaf lock) + scheduler wake/stop signals.
    pub nightly: nightly::Runtime,
    /// Inbox store (`<workspaceRoot>/.agentboard/inbox`); its lock is a leaf (+ its own emit
    /// lock), see `inbox` module docs.
    pub inbox: inbox::Inbox,
    /// 할일 목록 (`<workspaceRoot>/.agentboard/todo.json`); leaf lock (+ its emit lock), see `todo` module docs.
    pub todos: todo::TodoStore,
    /// App → session messages (Task 7): session registrations + per-pane queues; leaf locks.
    pub bridge: bridge::Bridge,
    /// Last real keystroke per pane (`pty_write`, R4). Leaf lock. Task 11 reads it too.
    pub last_input: Mutex<HashMap<PaneId, std::time::Instant>>,
    /// Folder-trust timers of role panes per spawn generation (Task 9, `attention`). Leaf lock.
    pub trust: Mutex<HashMap<PaneId, attention::Trust>>,
    /// Watched documents of document panes (Task 14). Leaf lock.
    pub docs: docs::DocWatch,
    /// Environment check probe results (Task 12, `envcheck`). Leaf locks.
    pub env: envcheck::EnvCache,
    /// Last terminal title per pane, read from the PTY output (sidebar 「하는 일」, `title`). Leaf lock.
    pub titles: title::Titles,
    /// The folders shell panes report at their prompts (`shelldir`, plan 261204 §6). Leaf lock.
    pub shell_dirs: shelldir::ShellDirs,
    /// This PC's terminal theme for new Claude panes, and the one each pane started with
    /// (`termtheme`, plan 261202 상태바버튼 §5). Leaf lock.
    pub term_theme: termtheme::TermThemeState,
}

impl AppState {
    pub fn new(
        ws: Workspace,
        loaded: Loaded,
        pty: PtyManager,
        ui: Arc<dyn Ui>,
        effects: mpsc::Sender<Effects>,
        saver: persist::Saver,
        mut startup_errors: Vec<String>,
        run_dir: std::path::PathBuf,
    ) -> Self {
        // unreadable item files are skipped and listed with the startup errors (file names only)
        let inbox_dir = loaded.settings.workspace_root.join(".agentboard").join("inbox");
        let emit_ui = ui.clone();
        let (inbox, inbox_errors) = inbox::Inbox::load(inbox_dir, Arc::new(move |v| emit_ui.inbox_changed(v)));
        startup_errors.extend(inbox_errors);
        let todo_path = loaded.settings.workspace_root.join(todo::TODO_FILE);
        let todo_ui = ui.clone();
        let (todos, todo_errors) = todo::TodoStore::load(todo_path, Arc::new(move |v| todo_ui.todo_changed(v)));
        startup_errors.extend(todo_errors);
        let hooks = control::HookRouter::new();
        bridge::register_hooks(&hooks);
        attention::register_hooks(&hooks); // after the bridge: wraps its SessionStart
        board::register_hooks(&hooks); // last: wraps SessionStart/UserPromptSubmit/Stop (dashboard)
        AppState {
            ws: Mutex::new(ws),
            loaded: RwLock::new(loaded),
            pty,
            prompts: Mutex::new(HashMap::new()),
            effects: Mutex::new(effects),
            ui,
            version: AtomicU64::new(0),
            emit_lock: Mutex::new(()),
            saver,
            startup_errors,
            exiting: AtomicBool::new(false),
            focus: focus::FocusState::default(),
            memo: memo::MemoState::default(),
            board: board::Board::default(),
            tokens: agentcfg::Tokens::new(),
            ctrl_url: Mutex::new(None),
            run_dir,
            hooks,
            nightly: nightly::Runtime::new(),
            inbox,
            todos,
            bridge: bridge::Bridge::new(),
            last_input: Mutex::new(HashMap::new()),
            trust: Mutex::new(HashMap::new()),
            docs: docs::DocWatch::new(),
            env: envcheck::EnvCache::new(),
            titles: title::Titles::default(),
            shell_dirs: shelldir::ShellDirs::default(),
            term_theme: termtheme::TermThemeState::default(),
        }
    }
}

/// Per-pane frontend output channels. The map lock is taken before the `panes` lock
/// (`channels -> panes`, in `remove_if_current`) and nothing else is acquired under it.
pub struct ChannelMap<C> {
    map: Mutex<HashMap<String, C>>,
}

impl<C> Default for ChannelMap<C> {
    fn default() -> Self {
        ChannelMap { map: Mutex::new(HashMap::new()) }
    }
}

impl<C> ChannelMap<C> {
    pub fn insert(&self, id: &str, ch: C) {
        self.map.lock().unwrap().insert(id.to_string(), ch);
    }

    pub fn remove(&self, id: &str) {
        self.map.lock().unwrap().remove(id);
    }

    /// Hand the pane's channel to `send`; a `false` result (frontend gone) drops the channel.
    pub fn deliver(&self, id: &str, send: impl FnOnce(&C) -> bool) {
        let mut m = self.map.lock().unwrap();
        if let Some(ch) = m.get(id) {
            if !send(ch) {
                m.remove(id);
            }
        }
    }

    /// Drop the channel only if `gen` is still the id's current generation. The check and the
    /// removal happen under the map lock, and a newer generation's channel can only be
    /// inserted (`pty_attach`) after that generation is registered — so an old process's exit
    /// never drops a respawned pane's channel. Returns whether `gen` was current (the caller
    /// then announces the exit).
    pub fn remove_if_current(&self, id: &str, gen: u64, pty: &PtyManager) -> bool {
        let mut m = self.map.lock().unwrap();
        if pty.current_gen(id) != Some(gen) {
            return false;
        }
        m.remove(id);
        true
    }

    #[cfg(test)]
    fn get(&self, id: &str) -> Option<C>
    where
        C: Clone,
    {
        self.map.lock().unwrap().get(id).cloned()
    }
}

/// Delivers PTY output to the attached frontend channel as raw binary and forwards
/// output/exit to the launcher. The single ring buffer lives in PtyManager, which snapshots
/// and runs the registration under its flush lock (see `PtyManager::attach_with`).
/// Remote (spec §3, §8): every Ui event and PTY output also goes to `hub`, right after the
/// local window — the hub returns at once while no remote client is connected. The hub never
/// calls the remote status listener from these paths (`event`/`output`/`drop_pane*`).
pub struct AppSink {
    app: AppHandle,
    channels: ChannelMap<Channel<InvokeResponseBody>>,
    hub: Arc<remote::hub::RemoteHub>,
}

#[derive(Clone, Serialize)]
struct ExitPayload {
    id: String,
    gen: u64,
    code: i32,
}

impl AppSink {
    fn new(app: AppHandle, hub: Arc<remote::hub::RemoteHub>) -> Self {
        AppSink { app, channels: ChannelMap::default(), hub }
    }
}

impl Ui for AppSink {
    fn workspace_changed(&self, snap: &Snapshot) {
        let _ = self.app.emit(launcher::WORKSPACE_CHANGED, snap);
        self.hub.event(launcher::WORKSPACE_CHANGED, snap);
    }

    fn drop_channel(&self, id: &str) {
        self.channels.remove(id);
        self.hub.drop_pane(id);
    }

    fn inbox_changed(&self, version: u64) {
        let p = inbox::InboxChanged { version };
        let _ = self.app.emit(inbox::INBOX_CHANGED, &p);
        self.hub.event(inbox::INBOX_CHANGED, &p);
    }

    fn todo_changed(&self, version: u64) {
        let p = todo::TodoChanged { version };
        let _ = self.app.emit(todo::TODO_CHANGED, &p);
        self.hub.event(todo::TODO_CHANGED, &p);
    }

    fn doc_changed(&self, pane: &str) {
        let p = DocChanged { pane_id: pane.to_string() };
        let _ = self.app.emit(docs::DOC_CHANGED, &p);
        self.hub.event(docs::DOC_CHANGED, &p);
    }

    fn env_changed(&self) {
        let _ = self.app.emit(ENV_CHANGED, ());
        self.hub.event(ENV_CHANGED, &());
    }

    fn config_reloaded(&self) {
        let _ = self.app.emit(CONFIG_RELOADED, ());
        self.hub.event(CONFIG_RELOADED, &());
    }

    fn board_changed(&self) {
        let _ = self.app.emit(board::BOARD_CHANGED, ());
        self.hub.event(board::BOARD_CHANGED, &());
    }

    fn focus_changed(&self, status: &focus::FocusStatus) {
        let _ = self.app.emit(FOCUS_CHANGED, status);
        self.hub.event(FOCUS_CHANGED, status);
    }
}

/// Event: the focus mode changed; payload `{mode, since}` (`focus.rs`).
pub const FOCUS_CHANGED: &str = "focus-changed";

/// Event: config.json / templates / profiles / keybindings were read again (`config_reload`).
pub const CONFIG_RELOADED: &str = "config-reloaded";

/// Event: environment check results / skip list changed (Task 12).
pub const ENV_CHANGED: &str = "env-changed";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DocChanged {
    pane_id: String,
}

impl PtySink for AppSink {
    // Runs under the pane's flush lock: flush_lock -> panes map (current_gen),
    // flush_lock -> prompts, flush_lock -> channels. Stale generations are dropped.
    fn output(&self, id: &str, gen: u64, bytes: &[u8]) {
        if let Some(state) = self.app.try_state::<AppState>() {
            if !launcher::on_output(&state, id, gen, bytes) {
                return;
            }
        }
        self.channels.deliver(id, |ch| ch.send(InvokeResponseBody::Raw(bytes.to_vec())).is_ok());
        self.hub.output(id, bytes); // flush_lock -> hub (spec §6.4)
    }

    // Runs on the pane's waiter thread with no PTY lock held.
    fn exited(&self, id: &str, gen: u64, code: i32) {
        let Some(state) = self.app.try_state::<AppState>() else { return };
        if !launcher::on_exited(&state, id, gen, code) {
            return; // stale: the id belongs to a newer spawn (or none) — keep its channel
        }
        // Re-checked under the channel lock: a restart may have registered (and attached) a
        // newer generation since `on_exited` released `ws`.
        if self.channels.remove_if_current(id, gen, &state.pty) {
            // the remote subscribers too — re-checked under the hub lock (a respawn keeps its own)
            self.hub.drop_pane_if_current(id, gen, &state.pty);
            let p = ExitPayload { id: id.to_string(), gen, code };
            let _ = self.app.emit(remote::hub::PTY_EXIT, &p);
            self.hub.event(remote::hub::PTY_EXIT, &p);
        }
    }
}

#[tauri::command]
fn pty_attach(
    state: State<'_, AppState>,
    sink: State<'_, Arc<AppSink>>,
    pane: String,
    channel: Channel<InvokeResponseBody>,
) -> Result<Response, String> {
    let mut snap = Vec::new();
    // snapshot + subscribe under PtyManager's flush lock (current generation): no loss, no duplicates
    let known = state.pty.attach_with(&pane, |s| {
        snap = s;
        sink.channels.insert(&pane, channel);
    });
    if !known {
        return Err(format!("프로세스가 없는 창입니다: {pane}"));
    }
    Ok(Response::new(snap))
}

/// Most bytes one `pty_write_raw` call may carry (terminal replies and mouse reports are tiny).
pub const RAW_WRITE_MAX: usize = 64 * 1024;

/// User keystrokes / paste: counts as input (R4 — bridge PTY fallback, nightly quiet check).
pub(crate) fn write_user(state: &AppState, pane: &str, bytes: &[u8]) -> Result<(), String> {
    bridge::note_input(state, pane);
    state.pty.write(pane, bytes)
}

/// Terminal replies (CPR, DA, focus, mouse reports) and xterm binary data: written as-is,
/// never counted as input.
pub(crate) fn write_raw(state: &AppState, pane: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > RAW_WRITE_MAX {
        return Err(format!("입력이 너무 깁니다: {}바이트(최대 {RAW_WRITE_MAX})", bytes.len()));
    }
    state.pty.write(pane, bytes)
}

/// IPC contract: user input only (`term.onData` minus terminal replies, paste, sync fan-out).
#[tauri::command]
fn pty_write(state: State<'_, AppState>, sink: State<'_, Arc<AppSink>>, pane: String, data: String) -> Result<(), String> {
    // real keystrokes only (R4): the bridge's PTY fallback and Task 11's quiet check use it
    write_user(&state, &pane, data.as_bytes())?;
    // the input record (plan 261204 §4.5): this PC's app window — when and where, never what
    let src = remote::hub::Source::App;
    sink.hub.input_log().record(src, None, Some(&pane), remote::inputlog::Kind::Input, None, || pane_label(&state, &pane));
    Ok(())
}

/// A pane as the input record shows it: `tab/pane` (the pane name alone when they match) — not
/// ` · `, which separates the fields of a 「최근 입력」 line.
pub(crate) fn pane_label(state: &AppState, pane: &str) -> Option<String> {
    let ws = state.ws.lock().unwrap();
    let p = ws.panes.get(pane)?;
    let tab = ws.tabs.get(&p.tab).map(|t| t.name.as_str()).unwrap_or("");
    Some(if tab.is_empty() || tab == p.name { p.name.clone() } else { format!("{tab}/{}", p.name) })
}

/// IPC contract: terminal replies (UTF-8 bytes) and `term.onBinary` (one byte per char), as a
/// number array 0–255 of at most [`RAW_WRITE_MAX`] items. Not counted as user input.
#[tauri::command]
fn pty_write_raw(state: State<'_, AppState>, pane: String, bytes: Vec<u8>) -> Result<(), String> {
    write_raw(&state, &pane, &bytes)
}

/// The PTY size follows this PC's window; remote clients are told (`pty-size`) and draw at it.
#[tauri::command]
fn pty_resize(
    state: State<'_, AppState>,
    sink: State<'_, Arc<AppSink>>,
    pane: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state.pty.resize(&pane, cols, rows)?;
    sink.hub.event(remote::hub::PTY_SIZE, &remote::hub::PtySize { pane: &pane, cols, rows });
    Ok(())
}

/// Apply a model command (`launcher::execute`); spawn/kill effects run on the launcher worker
/// afterwards (statuses then arrive through `workspace-changed`).
#[tauri::command]
fn ws_command(state: State<'_, AppState>, cmd: WsCommand) -> Result<Snapshot, String> {
    launcher::execute(&state, cmd)
}

#[tauri::command]
fn ws_snapshot(state: State<'_, AppState>) -> Snapshot {
    launcher::snapshot(&state)
}

#[tauri::command]
fn config_errors(state: State<'_, AppState>) -> Vec<String> {
    launcher::error_lines(&state)
}

/// Read config.json, templates, agent profiles and keybindings again without restarting:
/// `Ok({added, keptMissing, promptsUpdated})`, or the error lines (`file:line:col: …`) with
/// nothing changed (`launcher::reload_config_from`). File IO off the UI thread.
#[tauri::command]
async fn config_reload(app: AppHandle) -> Result<workspace::ReloadReport, Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or_else(|| vec!["앱 상태가 아직 준비되지 않았습니다".to_string()])?;
        launcher::reload_config(&state)
    })
    .await
    .map_err(|e| vec![format!("설정을 다시 읽는 작업이 중단되었습니다 — {e}")])?
}

/// `config.json` `memo` settings for the memo applet: `{"vi": bool}` (re-read on
/// `config-reloaded`).
#[tauri::command]
fn memo_settings(state: State<'_, AppState>) -> config::MemoConfig {
    state.loaded.read().unwrap().config.memo.clone()
}

/// 집중근무 mode for the status bar / inbox: `{mode: "normal"|"hold"|"focus", since}`.
#[tauri::command]
fn focus_get(state: State<'_, AppState>) -> focus::FocusStatus {
    state.focus.status()
}

/// Palette "집중근무 시작/해제", "전달 멈춤": the same switch as the dispatcher's MCP
/// `focus_set` (`mode`: normal | hold | focus).
#[tauri::command]
fn focus_set(state: State<'_, AppState>, mode: String) -> Result<focus::FocusStatus, String> {
    focus_set_in(&state, &mode)
}

pub(crate) fn focus_set_in(state: &AppState, mode: &str) -> Result<focus::FocusStatus, String> {
    let m = focus::FocusMode::parse(mode).ok_or_else(|| format!("알 수 없는 모드입니다: {mode}"))?;
    focus::set(state, m)
}

#[tauri::command]
fn get_keybindings(state: State<'_, AppState>) -> BTreeMap<String, String> {
    state.loaded.read().unwrap().keybindings.0.clone()
}

#[tauri::command]
fn get_passthrough(state: State<'_, AppState>, pane: String) -> Vec<String> {
    passthrough_in(&state, &pane)
}

pub(crate) fn passthrough_in(state: &AppState, pane: &str) -> Vec<String> {
    let Some(p) = state.ws.lock().unwrap().pane_by_id(pane).cloned() else { return Vec::new() };
    if p.kind.is_applet() {
        return Vec::new(); // no terminal, no profile
    }
    let loaded = state.loaded.read().unwrap();
    launcher::profile_for(&p, &loaded).map(|prof| prof.passthrough_keys.clone()).unwrap_or_default()
}

/// Directories directly under `workspaceRoot`, excluding names starting with `.`, sorted.
#[tauri::command]
fn list_workspace_dirs(state: State<'_, AppState>) -> Vec<String> {
    list_workspace_dirs_in(&state)
}

pub(crate) fn list_workspace_dirs_in(state: &AppState) -> Vec<String> {
    let root = state.loaded.read().unwrap().settings.workspace_root.clone();
    let Ok(rd) = std::fs::read_dir(&root) else { return Vec::new() };
    let mut v: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    v.sort();
    v
}

#[tauri::command]
fn create_workspace_dir(state: State<'_, AppState>, name: String) -> Result<(), String> {
    create_workspace_dir_in(&state, &name)
}

pub(crate) fn create_workspace_dir_in(state: &AppState, name: &str) -> Result<(), String> {
    launcher::check_dir_name(name)?;
    let root = state.loaded.read().unwrap().settings.workspace_root.clone();
    let path = root.join(name);
    if path.exists() {
        return Err(format!("이미 있는 폴더입니다: {name}"));
    }
    std::fs::create_dir(&path).map_err(|e| format!("폴더를 만들 수 없습니다: {} — {e}", path.display()))
}

#[tauri::command]
fn list_templates(state: State<'_, AppState>) -> Vec<String> {
    state.loaded.read().unwrap().templates.keys().cloned().collect()
}

/// `config.json` defaultTemplate (the new-tab wizard lists it first).
#[tauri::command]
fn default_template(state: State<'_, AppState>) -> String {
    state.loaded.read().unwrap().config.default_template.clone()
}

#[tauri::command]
fn missing_dirs(state: State<'_, AppState>) -> Vec<(TabId, String)> {
    launcher::missing_dirs(&state.ws.lock().unwrap())
}

/// Number of running agents (panes with a live process) for the close confirmation.
#[tauri::command]
fn running_count(state: State<'_, AppState>) -> usize {
    state.ws.lock().unwrap().running_count()
}

/// True for the first call only: one exit runs, a second close click meanwhile does nothing.
fn begin_exit(flag: &AtomicBool) -> bool {
    !flag.swap(true, Ordering::SeqCst)
}

/// Confirmed app exit: save workspace.json (up to `persist::FLUSH_WAIT`), kill every pane
/// process, exit — on a blocking thread, so the window is not frozen meanwhile. Only the first
/// call acts.
#[tauri::command]
async fn app_exit(app: AppHandle) {
    let Some(state) = app.try_state::<AppState>() else { return app.exit(0) };
    if !begin_exit(&state.exiting) {
        return;
    }
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if let Some(state) = app.try_state::<AppState>() {
            state.saver.flush();
            state.pty.kill_all();
        }
        app.exit(0);
    })
    .await;
}

/// Inbox applet (Task 10): items newest first (done ones only with `show_done`) + version.
#[tauri::command]
fn inbox_list(state: State<'_, AppState>, show_done: bool) -> inbox::InboxList {
    inbox_list_with_owners(&state, show_done)
}

/// `inbox_list` plus the owners that have no tab any more (R29, review #9). `ws` is read and
/// released before the inbox is called.
pub(crate) fn inbox_list_with_owners(state: &AppState, show_done: bool) -> inbox::InboxList {
    let known: std::collections::BTreeSet<String> = {
        let ws = state.ws.lock().unwrap();
        ws.tabs.values().filter(|t| bridge::owner_session_in(&ws, &t.name).is_some()).map(|t| t.name.clone()).collect()
    };
    let mut l = state.inbox.list(show_done);
    let unknown: std::collections::BTreeSet<String> =
        l.items.iter().filter(|i| !known.contains(&i.owner_name)).map(|i| i.owner_name.clone()).collect();
    l.unknown_owners = unknown.into_iter().collect();
    l
}

#[tauri::command]
fn inbox_get(state: State<'_, AppState>, id: String) -> Result<inbox::InboxItem, String> {
    state.inbox.get(&id).ok_or_else(|| format!("인박스 항목을 찾을 수 없습니다: {id}"))
}

#[tauri::command]
fn inbox_mark_read(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.inbox.mark_read(&id)
}

/// 읽음 off (inbox Space / 「안 읽음으로」 on a read item).
#[tauri::command]
fn inbox_mark_unread(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.inbox.mark_unread(&id)
}

/// The user closes an item (any open state → `done`, 12-02) and the owner Manager is told
/// via the dispatcher. Returns a Korean warning when that notice could not be queued.
#[tauri::command]
fn inbox_confirm_done(state: State<'_, AppState>, id: String) -> Result<Option<String>, String> {
    bridge::confirm_done(&state, &id)
}

/// The user deletes an item from the inbox applet (2026-11-30): its record removed for good
/// (12-02, no archive copy), its todos out, the
/// owner Manager told when it was not done. Returns Korean warnings (the deletion stands).
#[tauri::command]
fn inbox_delete(state: State<'_, AppState>, id: String) -> Result<Vec<String>, String> {
    inbox_delete_in(&state, &id)
}

pub(crate) fn inbox_delete_in(state: &AppState, id: &str) -> Result<Vec<String>, String> {
    let r = todo_ops::delete_item(state, id)?;
    Ok(r["warnings"].as_array().map(|a| a.iter().filter_map(|w| w.as_str().map(String::from)).collect()).unwrap_or_default())
}

/// The 할일 applet's list: `{version, todos}` (array order = priority, done ones included).
#[tauri::command]
fn todo_list(state: State<'_, AppState>) -> todo::TodoList {
    state.todos.list()
}

/// The user starts (대기 → 진행, 보류 → 재개) / holds / finishes a todo from the 할일 applet
/// (`action` = `start`|`hold`|`done`, 2026-12-02) — the dispatcher's todo_* rules and notices.
/// Returns [`TodoChange`] (the remote client gets the same).
#[tauri::command]
fn todo_change(state: State<'_, AppState>, id: String, action: String) -> Result<TodoChange, String> {
    todo_change_in(&state, &id, &action)
}

/// What `todo_change` hands back (2026-12-06): `warning` = a Korean reason the owner Manager could
/// not be told (the change stands), `resumed` = the id of the 보류 todo that went 진행 again by
/// itself because the 진행 one was finished (자동 재개). Both null when there is nothing to say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TodoChange {
    pub warning: Option<String>,
    pub resumed: Option<String>,
}

pub(crate) fn todo_change_in(state: &AppState, id: &str, action: &str) -> Result<TodoChange, String> {
    let v = todo_ops::user_change(state, id, action)?;
    let text = |k: &str| v[k].as_str().map(String::from);
    Ok(TodoChange { warning: text("warning"), resumed: text("resumed") })
}

/// 인박스 「할일로 (i)」: record 「할일 추가 요청」 and ask the dispatcher to `todo_add`
/// (`title` empty = the item's title; `text` may be empty).
#[tauri::command]
fn inbox_todo_request(state: State<'_, AppState>, id: String, title: String, text: String) -> Result<(), String> {
    todo_ops::request(&state, &id, &title, &text)
}

/// Ask (via the dispatcher) the owner Manager to create an issue for the item.
#[tauri::command]
fn inbox_request_issue(state: State<'_, AppState>, id: String) -> Result<(), String> {
    bridge::relay_issue_request(&state, &id)
}

/// Result of `inbox_add_files`: the copied files and, when the dispatcher could not be told,
/// a Korean warning (the files stay copied).
#[derive(serde::Serialize)]
struct AddFilesResult {
    files: Vec<String>,
    warning: Option<String>,
}

/// Copy files into the item's issue `input/` or `output/` (never overwriting); returns the new
/// files. Runs on a blocking thread (copies may be large).
#[tauri::command]
async fn inbox_add_files(
    app: AppHandle,
    id: String,
    paths: Vec<String>,
    target: inbox::Target,
) -> Result<AddFilesResult, String> {
    let paths: Vec<std::path::PathBuf> = paths.into_iter().map(std::path::PathBuf::from).collect();
    let (id2, app2) = (id.clone(), app.clone());
    let res = tauri::async_runtime::spawn_blocking(move || {
        let app = app2;
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        let owner = state.inbox.get(&id).ok_or_else(|| format!("인박스 항목을 찾을 수 없습니다: {id}"))?.owner_name;
        // ws taken and released here; the inbox is called without it
        let workspace = mcp_tools::owner_workspace(&state, &owner)?;
        state.inbox.add_files(&id, &paths, target, &workspace)
    })
    .await
    .map_err(|e| format!("파일 복사 작업이 중단되었습니다 — {e}"))??;
    let files: Vec<String> = res.into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
    // spec §5: the owner Manager hears about the new files through the dispatcher
    let warning = match app.try_state::<AppState>() {
        Some(state) => bridge::notify_files_saved(&state, &id2, &files).err(),
        None => Some("앱 상태가 아직 준비되지 않았습니다".into()),
    }
    .map(|e| format!("파일은 복사했지만 담당 Manager에게 알리지 못했습니다 — {e}"));
    Ok(AddFilesResult { files, warning })
}

// ───────── document tabs (Task 14) ─────────

pub(crate) fn workspace_root(state: &AppState) -> std::path::PathBuf {
    state.loaded.read().unwrap().settings.workspace_root.clone()
}

/// Dashboard status: per role pane (current generation) idle, last prompt/reply, context size,
/// and the nightly machine's phase. In memory only; `board-changed` says when to re-read.
#[tauri::command]
fn board_status(state: State<'_, AppState>) -> board::BoardStatus {
    board::status(&state)
}

/// This PC's window shows terminal theme `theme` (`dark` | `light`): Claude panes started from
/// now on get it (`termtheme`, plan 261202 상태바버튼 §5). Saved in `%APPDATA%/agentboard/ui.json`.
/// This PC only — refused from remote clients (`remote::rpc`).
#[tauri::command]
fn term_theme_set(state: State<'_, AppState>, theme: String) -> Result<(), String> {
    term_theme_set_in(&state, &theme)
}

pub(crate) fn term_theme_set_in(state: &AppState, theme: &str) -> Result<(), String> {
    let t = termtheme::TermTheme::parse(theme).ok_or_else(|| format!("알 수 없는 테마입니다: {theme}"))?;
    state.term_theme.set(t).map(|_| ())
}

/// `memo_read` reply: the file relative to workspaceRoot (for `doc_watch`) and its whole text.
#[derive(Serialize)]
struct MemoText {
    path: String,
    text: String,
}

/// `loaded` is read (released) before the memo lock is taken.
pub(crate) fn memo_read_in(state: &AppState) -> Result<MemoText, String> {
    let (path, text) = memo::read(&workspace_root(state), &state.memo)?;
    Ok(MemoText { path, text })
}

pub(crate) fn memo_save_in(state: &AppState, text: &str) -> Result<(), String> {
    memo::save(&workspace_root(state), &state.memo, text)
}

/// The memo applet's text: `{path: "MEMO.md", text}` — the whole file; header/body are split by
/// the frontend. Created from the header draft when missing; an external edit since the app's
/// last read/save is backed up first (`memo.rs`). File IO off the UI thread.
#[tauri::command]
async fn memo_read(app: AppHandle) -> Result<MemoText, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        memo_read_in(&state)
    })
    .await
    .map_err(|e| format!("메모를 읽는 작업이 중단되었습니다 — {e}"))?
}

/// Save the memo applet's whole text (header kept by the frontend): the current file goes to
/// `.agentboard/memo.bak` first, then an atomic write.
#[tauri::command]
async fn memo_save(app: AppHandle, text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        memo_save_in(&state, &text)
    })
    .await
    .map_err(|e| format!("메모를 저장하는 작업이 중단되었습니다 — {e}"))?
}

/// Read a document (`path`: absolute or relative to workspaceRoot). Validated on every call
/// (`docs::resolve_doc`): an existing `.md` inside workspaceRoot after resolving links.
#[tauri::command]
async fn doc_read(app: AppHandle, path: String) -> Result<docs::DocText, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        docs::read_doc(&workspace_root(&state), &path)
    })
    .await
    .map_err(|e| format!("문서를 읽는 작업이 중단되었습니다 — {e}"))?
}

/// The 「문서 열기」 list (`docs::list_docs`): documents open in panes → recently opened →
/// the folder of tab `tab` (the focused one) → workspaceRoot breadth-first; md / txt, at most
/// 5,000, `partial` when a walk or the cap cut it.
#[tauri::command]
async fn doc_list(app: AppHandle, tab: Option<String>) -> Result<docs::DocList, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        Ok(doc_list_in(&state, tab.as_deref()))
    })
    .await
    .map_err(|e| format!("문서 목록 작업이 중단되었습니다 — {e}"))?
}

pub(crate) fn doc_list_in(state: &AppState, tab: Option<&str>) -> docs::DocList {
    // ws taken and released before any file system call
    let (open, recent, tab_dir) = {
        let ws = state.ws.lock().unwrap();
        let open: Vec<String> = ws
            .panes
            .values()
            .filter(|p| p.kind.is_doc())
            .filter_map(|p| p.doc_path.as_ref().map(|d| d.to_string_lossy().into_owned()))
            .collect();
        (open, ws.recent_docs.clone(), tab.and_then(|t| ws.tabs.get(t)).map(|t| t.workspace.clone()))
    };
    docs::list_docs(&workspace_root(state), tab_dir.as_deref(), &open, &recent, docs::LIST_MAX)
}

/// 「문서 열기」 path input (`docs::complete_doc`): the typed text as a document to open (md /
/// txt, the tab's folder then workspaceRoot) and its last segment completed from one folder.
#[tauri::command]
async fn doc_complete(app: AppHandle, tab: Option<String>, text: String) -> Result<docs::DocComplete, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        Ok(doc_complete_in(&state, tab.as_deref(), &text))
    })
    .await
    .map_err(|e| format!("경로 완성 작업이 중단되었습니다 — {e}"))?
}

pub(crate) fn doc_complete_in(state: &AppState, tab: Option<&str>, text: &str) -> docs::DocComplete {
    let tab_dir = {
        let ws = state.ws.lock().unwrap();
        tab.and_then(|t| ws.tabs.get(t)).map(|t| t.workspace.clone())
    };
    docs::complete_doc(&workspace_root(state), tab_dir.as_deref(), text)
}

/// Which `cands` (paths written in pane `pane_id`'s terminal) are files the preview can show
/// (`docs::probe_paths`: the pane's working folder, then workspaceRoot; None alike for
/// anything refused, missing or outside). Same order as `cands`.
#[tauri::command]
async fn path_probe(app: AppHandle, pane_id: String, cands: Vec<String>) -> Result<Vec<Option<docs::PathHit>>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        Ok(path_probe_in(&state, &pane_id, &cands))
    })
    .await
    .map_err(|e| format!("경로 확인 작업이 중단되었습니다 — {e}"))?
}

pub(crate) fn path_probe_in(state: &AppState, pane_id: &str, cands: &[String]) -> Vec<Option<docs::PathHit>> {
    // ws taken and released before any file system call
    let cwd = state.ws.lock().unwrap().pane_by_id(pane_id).map(|p| p.cwd.clone());
    docs::probe_paths(&workspace_root(state), cwd.as_deref(), cands)
}

/// Watch the document a document pane shows, or the memo applet's MEMO.md (replaces the pane's
/// previous one). The watcher thread polls mtimes every second and emits `doc-changed {paneId}`.
/// Runs on a blocking thread (canonicalize can be slow on a network share — review #12).
#[tauri::command]
async fn doc_watch(app: AppHandle, pane_id: String, path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        doc_watch_blocking(&state, pane_id, path)
    })
    .await
    .map_err(|e| format!("문서 감시 작업이 중단되었습니다 — {e}"))?
}

pub(crate) fn doc_watch_blocking(state: &AppState, pane_id: String, path: String) -> Result<(), String> {
    // ws taken and released; then loaded(read), released; then the watch map (leaf)
    // a document pane or the memo applet (memo.js watches MEMO.md); terminals and other applets ✗
    let watches = state.ws.lock().unwrap().pane_by_id(&pane_id).is_some_and(|p| p.kind.watches_file());
    if !watches {
        return Err(format!("문서 창이 아닙니다: {pane_id}"));
    }
    // a document missing right now is still watched (inside the root), so it reloads once created
    let abs = docs::resolve_watch_path(&workspace_root(state), &path)?;
    let mtime = docs::mtime_of(&abs);
    state.docs.watch(&pane_id, abs, mtime);
    // the pane may have closed (and been unwatched by run_effects) since the check above:
    // re-check after inserting so no orphan entry stays polled (locks taken one at a time)
    let alive = state.ws.lock().unwrap().pane_by_id(&pane_id).is_some();
    if !alive {
        state.docs.unwatch(&pane_id);
    }
    Ok(())
}

/// An image of a document as a `data:` URL. `src` is validated lexically before any file
/// system call (`docs::check_image_src`: no UNC / device / drive / absolute paths), then
/// resolved against the document's folder and prefix-checked against the canonical
/// workspaceRoot (`docs::resolve_image`). Replaces the asset protocol (fix round 1, R23).
#[tauri::command]
async fn doc_image(app: AppHandle, doc: String, src: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        docs::read_image(&workspace_root(&state), &doc, &src)
    })
    .await
    .map_err(|e| format!("이미지를 읽는 작업이 중단되었습니다 — {e}"))?
}

/// The picture a preview pane shows (`OpenPathSplit` with an image path) as a `data:` URL
/// with its rel (`docs::read_view_image`: the preview path checks, the document image cap).
/// No new HTTP path: the remote view gets the same bytes through the RPC.
#[tauri::command]
async fn view_image(app: AppHandle, path: String) -> Result<docs::ViewImage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        docs::read_view_image(&workspace_root(&state), &path)
    })
    .await
    .map_err(|e| format!("그림을 읽는 작업이 중단되었습니다 — {e}"))?
}

#[tauri::command]
fn doc_unwatch(state: State<'_, AppState>, pane_id: String) {
    state.docs.unwatch(&pane_id);
}

/// An http(s) link of a document → the system browser (opener plugin's Rust API; the frontend
/// gets no opener capability). Anything else is refused. The browser is started outside the
/// app's job object so that it outlives the app (`docs::open_external`).
#[tauri::command]
fn doc_open_url(url: String) -> Result<(), String> {
    docs::open_external(&url, spawn_url_opener, open_url_directly)
}

/// The opener as a process outside the app's job: `<this exe> --open-url <url>` (main.rs).
/// Arguments go through CreateProcess quoting, no shell.
#[cfg(windows)]
fn spawn_url_opener(url: &str) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg(docs::OPEN_URL_FLAG).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    winjob::spawn_outside_job(&mut cmd).map(drop) // not waited for: it opens the url and exits
}

#[cfg(not(windows))]
fn spawn_url_opener(_url: &str) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

fn open_url_directly(url: &str) -> Result<(), String> {
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| format!("브라우저를 열 수 없습니다 — {e}"))
}

/// `agentboard.exe --open-url <url>` (started by [`doc_open_url`]): open it and return the
/// exit code; no Tauri/WebView.
pub fn run_open_url(url: &str) -> i32 {
    docs::run_open_url_with(url, open_url_directly)
}

/// Files of the inbox item's issue folder (`input/`, `output/`), for the inbox detail. The
/// folder is re-derived and checked with `issues::resolve` (stored paths are not trusted).
/// Runs on a blocking thread (canonicalize + read_dir — review #12).
#[tauri::command]
async fn inbox_issue_files(app: AppHandle, id: String) -> Result<docs::IssueFiles, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        inbox_issue_files_in(&state, &id)
    })
    .await
    .map_err(|e| format!("이슈 파일 목록 작업이 중단되었습니다 — {e}"))?
}

pub(crate) fn inbox_issue_files_in(state: &AppState, id: &str) -> Result<docs::IssueFiles, String> {
    let item = state.inbox.get(id).ok_or_else(|| format!("인박스 항목을 찾을 수 없습니다: {id}"))?;
    let Some(issue) = item.issue else { return Ok(docs::IssueFiles::default()) };
    let workspace = mcp_tools::owner_workspace(state, &item.owner_name)?;
    docs::issue_files(&issues::resolve(&workspace, &issue)?)
}

/// The work folder of tab `tab_id` (ws taken and released before any file system call).
fn tab_workspace(state: &AppState, tab_id: &str) -> Result<std::path::PathBuf, String> {
    let ws = state.ws.lock().unwrap();
    ws.tabs.get(tab_id).map(|t| t.workspace.clone()).ok_or_else(|| format!("탭을 찾을 수 없습니다: {tab_id}"))
}

/// Sidebar issue counts (plan 261206 사이드바 이슈 §I1·I2·I7): `{tabId: {open, hold}}` for every
/// tab whose `issues/README.md` can be read (`issues::read_list`, cached); other tabs are left out.
/// Runs on a blocking thread (canonicalize + README reads).
#[tauri::command]
async fn issue_counts(app: AppHandle) -> Result<std::collections::BTreeMap<String, issues::IssueCount>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        Ok(issue_counts_in(&state))
    })
    .await
    .map_err(|e| format!("이슈 수 세기 작업이 중단되었습니다 — {e}"))?
}

pub(crate) fn issue_counts_in(state: &AppState) -> std::collections::BTreeMap<String, issues::IssueCount> {
    let tabs: Vec<(String, std::path::PathBuf)> = {
        let ws = state.ws.lock().unwrap();
        ws.tabs.iter().map(|(id, t)| (id.clone(), t.workspace.clone())).collect()
    };
    tabs.into_iter().filter_map(|(id, dir)| issues::read_list(&dir).ok().map(|rows| (id, issues::IssueCount::of(&rows)))).collect()
}

/// The issue list of tab `tab_id` in README order, ✅ rows included (the front filters).
/// Runs on a blocking thread.
#[tauri::command]
async fn issue_list(app: AppHandle, tab_id: String) -> Result<Vec<issues::IssueRow>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        issue_list_in(&state, &tab_id)
    })
    .await
    .map_err(|e| format!("이슈 목록 작업이 중단되었습니다 — {e}"))?
}

pub(crate) fn issue_list_in(state: &AppState, tab_id: &str) -> Result<Vec<issues::IssueRow>, String> {
    issues::read_list(&tab_workspace(state, tab_id)?)
}

/// What can be previewed of listed issue `id` of tab `tab_id` (`issues::view_files`: the README
/// and md · txt · image files, folder opened with `issues::resolve_listed`). Runs on a blocking
/// thread.
#[tauri::command]
async fn issue_view_files(app: AppHandle, tab_id: String, id: String) -> Result<issues::ViewFiles, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        issue_view_files_in(&state, &tab_id, &id)
    })
    .await
    .map_err(|e| format!("이슈 파일 목록 작업이 중단되었습니다 — {e}"))?
}

pub(crate) fn issue_view_files_in(state: &AppState, tab_id: &str, id: &str) -> Result<issues::ViewFiles, String> {
    issues::view_files(&tab_workspace(state, tab_id)?, id)
}

/// The document watcher thread: one `poll` per second; changed panes get `doc-changed`.
fn start_doc_watcher(app: AppHandle) {
    let _ = std::thread::Builder::new().name("doc-watch".into()).spawn(move || loop {
        std::thread::sleep(docs::POLL_INTERVAL);
        let Some(state) = app.try_state::<AppState>() else { continue };
        if state.docs.is_empty() {
            continue;
        }
        for pane in state.docs.poll(docs::mtime_of) {
            state.ui.doc_changed(&pane);
        }
    });
}

// ───────── startup · autostart · environment (Task 12) ─────────

/// Environment check items from the cached probe results (status bar); `None` until the first
/// check after start finished (`env-changed` follows). Never runs the probes itself.
#[tauri::command]
fn env_status(state: State<'_, AppState>) -> Option<Vec<envcheck::EnvItem>> {
    envcheck::current(&state)
}

/// Whether AgentBoard starts at login (HKCU Run value).
#[tauri::command]
fn autostart_get() -> Result<bool, String> {
    autostart::is_enabled()
}

/// Turn starting at login on/off; returns the new state.
#[tauri::command]
fn autostart_set(on: bool) -> Result<bool, String> {
    if on {
        autostart::enable()?;
    } else {
        autostart::disable()?;
    }
    autostart::is_enabled()
}

/// New-tab wizard, role "Manager": same path as MCP `create_manager_tab` (config.json entry,
/// so it survives a restart), but the tab opens in the focused group with the focus.
#[tauri::command]
async fn create_manager_tab(app: AppHandle, name: String, dir: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.try_state::<AppState>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
        mcp_tools::create_manager_tab_ui(&state, name, dir)
    })
    .await
    .map_err(|e| format!("탭을 만드는 작업이 중단되었습니다 — {e}"))?
}

// ───────── remote access (remote spec §9) — this PC's window only, never remote RPC ─────────

/// Event (this PC's window only, never sent to remote clients): `RemoteStatus` after the remote
/// server was turned on/off, a client came or went, the token changed, or a remote change arrived.
pub const REMOTE_STATUS: &str = "remote-status";

/// Event (this PC's window only, never sent to remote clients): `remote::slack::Notice` — the
/// Slack login-QR notice's result after this PC turned remote access on (`remote.json`
/// `slack`, off by default). Never carries the token.
pub const REMOTE_NOTICE: &str = "remote-notice";

/// The frontend files the remote server serves (`TauriAssets`, built once in setup).
struct RemoteAssets(Arc<dyn remote::server::Assets>);

#[tauri::command]
fn remote_get(srv: State<'_, remote::server::RemoteServer>) -> remote::server::RemoteStatus {
    srv.status()
}

/// Turn the remote server on (reads/creates `remote.json`, binds 127.0.0.1:<port>) or off.
/// A failure to start is in the returned status's `error` (`on: false`).
#[tauri::command]
async fn remote_set(app: AppHandle, on: bool) -> Result<remote::server::RemoteStatus, String> {
    remote_turn(&app, on).await
}

/// The one on/off path (plan 261204 §4.3): 「원격 접속 켜기/끄기」 (`remote_set`) and
/// `remote.json` `startOn` at app start. The status goes to this PC's window; turning on also
/// starts the Slack notice.
async fn remote_turn(app: &AppHandle, on: bool) -> Result<remote::server::RemoteStatus, String> {
    let srv = app.try_state::<remote::server::RemoteServer>().ok_or("앱 상태가 아직 준비되지 않았습니다")?;
    let was_on = srv.status().on;
    let st = if on {
        let assets = app.try_state::<RemoteAssets>().ok_or("앱 상태가 아직 준비되지 않았습니다")?.0.clone();
        srv.turn_on(app.clone(), assets).await
    } else {
        srv.turn_off()
    };
    let _ = app.emit(REMOTE_STATUS, &st);
    if on && !was_on && st.on {
        // Slack login-QR notice (skipped unless remote.json `slack` is enabled and tunnelPort set):
        // its own thread, so the start answers at once and a failure changes nothing
        let h = app.clone();
        remote::slack::spawn_send(srv.login_notice_plan(), Arc::new(remote::slack::ProcessRunner), std::env::temp_dir(), move |n| {
            let _ = h.emit(REMOTE_NOTICE, &n);
        });
    }
    Ok(st)
}

/// 「앱 시작 때 원격 켜기」: set `remote.json` `startOn` (only that key). This PC's window only —
/// refused from a remote client (`remote/rpc.rs`), like every `remote_*` command.
#[tauri::command]
fn remote_start_on_set(app: AppHandle, srv: State<'_, remote::server::RemoteServer>, on: bool) -> Result<remote::server::RemoteStatus, String> {
    remote::settings::set_start_on(&appdata_dir(), on)?;
    let st = srv.status();
    let _ = app.emit(REMOTE_STATUS, &st);
    Ok(st)
}

/// The input record (plan 261204 §4.5), newest first: when, which pane, from where — never what.
/// Also answered to a remote client (read-only; `remote/ws.rs`).
#[tauri::command]
fn remote_input_log(srv: State<'_, remote::server::RemoteServer>) -> Vec<remote::inputlog::Entry> {
    srv.hub().input_log().recent()
}

/// The app token, shown in this PC's 「원격 접속 정보」 only.
#[tauri::command]
fn remote_token(srv: State<'_, remote::server::RemoteServer>) -> Result<String, String> {
    srv.token()
}

/// A new token: every remote session and connection ends.
#[tauri::command]
fn remote_token_reset(app: AppHandle, srv: State<'_, remote::server::RemoteServer>) -> Result<String, String> {
    let t = srv.reset_token()?;
    let _ = app.emit(REMOTE_STATUS, srv.status());
    Ok(t)
}

/// Restore a loaded workspace.json (spec §9 rules, `persist::restore_plan`; config role tabs
/// that could not be added become startup errors). A plan that does not validate (e.g. a
/// hand-edited file) falls back to a fresh start from config with a startup error; the file is
/// first moved to `workspace.json.bak` — if that fails, `saving` is turned off so the saved
/// layout is never overwritten.
fn restore_or_fresh(
    ws: Workspace,
    loaded: &Loaded,
    ws_path: &std::path::Path,
    saving: &mut bool,
    startup_errors: &mut Vec<String>,
    restored: &mut bool,
) -> (Workspace, Effects) {
    let (mut ws, fx, errors) = persist::restore_plan(ws, loaded);
    match ws.normalize_and_validate() {
        Ok(()) => {
            startup_errors.extend(errors);
            *restored = true;
            (ws, fx)
        }
        Err(e) => {
            eprintln!("[agentboard] 복원 규칙 적용 실패: {e}");
            match persist::move_to_bak(ws_path) {
                Ok(()) => startup_errors.push(format!(
                    "저장된 작업 상태를 복원할 수 없어 초기 배치로 시작했습니다(원본은 workspace.json.bak) — {e}"
                )),
                Err(be) => {
                    *saving = false;
                    startup_errors.push(format!(
                        "저장된 작업 상태를 복원할 수 없어 초기 배치로 시작했습니다. 이번 실행의 변경 사항은 저장되지 않습니다 — {e} ({be})"
                    ));
                }
            }
            let ws = Workspace::from_config(loaded);
            let fx = launcher::initial_effects(&ws);
            (ws, fx)
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    // the embedded frontend's file names, for the remote server (TauriAssets: no SPA fallback)
    let asset_keys: Arc<std::collections::HashSet<String>> =
        Arc::new(context.assets().iter().map(|(k, _)| k.into_owned()).collect());
    tauri::Builder::default()
        // R30 / final review #4: registered first — a second launch (autostart + shortcut,
        // installer relaunch) hands over to the running instance, which shows and focuses its
        // window, and exits before restoring a second set of role sessions. The `--hook` CLI
        // mode never gets here (main.rs returns before `run`), so hooks keep working.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        // the main WebView never leaves the app (document links, image maps, …): fix round 1
        .plugin(webview::nav_guard())
        .invoke_handler(tauri::generate_handler![
            pty_attach,
            pty_write,
            pty_write_raw,
            pty_resize,
            ws_command,
            ws_snapshot,
            config_errors,
            get_keybindings,
            memo_settings,
            focus_get,
            focus_set,
            config_reload,
            get_passthrough,
            list_workspace_dirs,
            create_workspace_dir,
            list_templates,
            default_template,
            missing_dirs,
            running_count,
            app_exit,
            inbox_list,
            inbox_get,
            inbox_mark_read,
            inbox_mark_unread,
            inbox_confirm_done,
            inbox_delete,
            inbox_add_files,
            inbox_todo_request,
            inbox_request_issue,
            todo_list,
            todo_change,
            inbox_issue_files,
            issue_counts,
            issue_list,
            issue_view_files,
            doc_read,
            doc_list,
            doc_complete,
            path_probe,
            doc_watch,
            doc_unwatch,
            doc_open_url,
            doc_image,
            view_image,
            memo_read,
            memo_save,
            board_status,
            term_theme_set,
            env_status,
            autostart_get,
            autostart_set,
            create_manager_tab,
            remote_get,
            remote_set,
            remote_token,
            remote_token_reset,
            remote_start_on_set,
            remote_input_log,
        ])
        .setup(move |app| {
            // load_all = load_settings + ensure_dotdir (incl. powershell profile) + load
            let appdata = appdata_dir();
            let loaded = config::load_all(&appdata);
            let ws_path = appdata.join("workspace.json");
            let mut startup_errors = Vec::new();
            // spec: MEMO.md (the memo next to the dispatcher) exists from the start; never overwritten
            if let Err(e) = memo::ensure(&loaded.settings.workspace_root) {
                startup_errors.push(format!("MEMO.md를 만들 수 없습니다 — {e}"));
            }
            let mut saving = true;
            // tab ids are trustworthy for the legacy inbox migration only in a restored layout
            let mut restored = false;
            let (ws, initial) = match persist::load(&ws_path) {
                Ok(Some(ws)) => restore_or_fresh(ws, &loaded, &ws_path, &mut saving, &mut startup_errors, &mut restored),
                Ok(None) => {
                    let ws = Workspace::from_config(&loaded);
                    let fx = launcher::initial_effects(&ws);
                    (ws, fx)
                }
                Err(e) => {
                    eprintln!("[agentboard] workspace.json 복원 실패: {e}");
                    startup_errors.push(e.user_message().to_string());
                    // an original that could not be preserved must never be overwritten
                    saving = e.may_overwrite();
                    let ws = Workspace::from_config(&loaded);
                    let fx = launcher::initial_effects(&ws);
                    (ws, fx)
                }
            };
            let handle = app.handle().clone();
            // clone under `ws`, released before the saver writes (no lock held during IO)
            let saver = if saving {
                persist::Saver::new(ws_path, move || {
                    handle.try_state::<AppState>().map(|s| s.ws.lock().unwrap().clone())
                })
            } else {
                persist::Saver::disabled()
            };

            // remote access: off at start (spec §9.1); the hub only fans out while clients exist
            let hub = Arc::new(remote::hub::RemoteHub::new());
            hub.input_log().set_file(appdata.join(remote::inputlog::FILE));
            app.manage(remote::server::RemoteServer::new(hub.clone(), appdata.clone()));
            app.manage(RemoteAssets(Arc::new(remote::server::TauriAssets { app: app.handle().clone(), keys: asset_keys.clone() })));
            {
                // called by the hub outside its lock, never from event/output paths (hub docs):
                // this PC's window hears `remote-status`; remote clients never do
                let h = app.handle().clone();
                hub.set_status_listener(Arc::new(move || {
                    if let Some(srv) = h.try_state::<remote::server::RemoteServer>() {
                        let _ = h.emit(REMOTE_STATUS, srv.status());
                    }
                }));
            }
            let sink = Arc::new(AppSink::new(app.handle().clone(), hub));
            let pty = PtyManager::new(sink.clone());
            let (tx, rx) = mpsc::channel();
            app.manage(sink.clone()); // pty_attach registers output channels on it
            // control server: bound before AppState exists (a failure becomes a startup error),
            // serving + ctrl_url before the initial spawns so role panes get the real URL
            let listener = match tauri::async_runtime::block_on(control::bind()) {
                Ok(l) => Some(l),
                Err(e) => {
                    eprintln!("[agentboard] 제어 서버 시작 실패: {e}");
                    startup_errors.push(format!(
                        "제어 서버를 시작할 수 없습니다: {e} — 역할 에이전트의 MCP 도구와 hook 보고가 동작하지 않습니다"
                    ));
                    None
                }
            };
            app.manage(AppState::new(ws, loaded, pty, sink, tx, saver, startup_errors, agentcfg::default_run_dir()));
            app.state::<AppState>().focus.load(appdata.join(focus::FILE_NAME)); // the saved focus mode (F5)
            // this PC's terminal theme, before the launcher thread starts the first Claude panes
            app.state::<AppState>().term_theme.load(appdata.join(termtheme::FILE_NAME));
            {
                // R29: items written before name-keyed ownership carry a tab id; map it once
                let state = app.state::<AppState>();
                let ws = state.ws.lock().unwrap().clone();
                let errs = state.inbox.migrate_legacy_owners(|tab, name| legacy_owner(&ws.tabs, restored, tab, name));
                for e in errs {
                    eprintln!("[agentboard] 인박스 항목 이전 실패: {e}");
                }
            }
            if let Some(listener) = listener {
                let handle = app.handle().clone();
                if let Err(e) = tauri::async_runtime::block_on(control::serve_on(handle, listener)) {
                    eprintln!("[agentboard] 제어 서버 시작 실패: {e}");
                }
            }
            // app → session messages: delivered off the hook/command threads
            bridge::start_worker(app.handle().clone());
            // document tabs: mtime polling (Task 14)
            start_doc_watcher(app.handle().clone());
            // the user manual (plan 261206 설치판 사용설명서 M2·M5): the bundled copy to
            // <workspaceRoot>/.agentboard/manual, once, off the UI thread; a failure is one log line
            let manual_root = workspace_root(&app.state::<AppState>());
            let manual_res = app.path().resource_dir().map(|d| d.join(manual::DIR));
            let _ = std::thread::Builder::new().name("manual-sync".into()).spawn(move || {
                let r = match manual_res {
                    Ok(res) => manual::sync(&res, &manual_root),
                    Err(_) => Ok(manual::Synced::NoResources),
                };
                match r {
                    Ok(s) => eprintln!("[agentboard] 사용 설명서: {s:?}"),
                    Err(e) => eprintln!("[agentboard] 사용 설명서 복사 실패: {e}"),
                }
            });
            // nightly refresh scheduler (Task 11); last run date in %APPDATA%/agentboard/nightly.json
            nightly::start(app.handle().clone(), appdata.join(nightly::FILE_NAME));
            board::start_session_poll(app.handle().clone()); // plain claude panes (dashboard D3b)
            // spawning happens on the launcher thread: window creation is not blocked
            launcher::start(app.handle(), rx, initial);
            // environment check (Task 12): probes run off the UI thread; `env-changed` when done
            let handle = app.handle().clone();
            let _ = std::thread::Builder::new().name("envcheck".into()).spawn(move || {
                if let Some(state) = handle.try_state::<AppState>() {
                    let items = envcheck::refresh(&state);
                    let bad: Vec<&str> = items.iter().filter(|i| !i.ok).map(|i| i.id.as_str()).collect();
                    eprintln!("[agentboard] envcheck: items={} failing={bad:?}", items.len());
                }
            });

            // remote access at app start (remote.json `startOn`, default off): the same path as
            // 「원격 접속 켜기」. A failure is the remote status's error, like a manual start.
            if remote::settings::read_start_on(&appdata) {
                let h = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = remote_turn(&h, true).await {
                        eprintln!("[agentboard] 원격 자동 켜기 실패: {e}");
                    }
                });
            }

            if let Some(w) = app.get_webview_window("main") {
                webview::disable_browser_accelerators(&w);
                webview::maybe_open_devtools(&w);
            }
            Ok(())
        })
        .build(context)
        .expect("error while building AgentBoard")
        .run(|app, event| {
            // Flush the pending save on every way out (Task 17 may veto the exit; an extra save is harmless).
            if matches!(event, tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit) {
                if let Some(state) = app.try_state::<AppState>() {
                    state.saver.flush();
                }
            }
            // only on the real exit: an ExitRequested may be vetoed (Task 17) and the app goes on
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(state) = app.try_state::<AppState>() {
                    state.nightly.stop(); // the scheduler thread ends at its next wake
                }
                // the tunnel program ends with the app (its job would end it as the process goes)
                if let Some(srv) = app.try_state::<remote::server::RemoteServer>() {
                    srv.tunnel_stop();
                }
            }
        });
}

/// Owner name of a pre-R29 inbox item that stored tab id `tab` and name `name`: the stored name
/// when a role tab still has it; otherwise the current name of tab `tab` — but only when the
/// layout was restored from workspace.json (a fresh start renumbers tab ids, so an id could
/// name another Manager). `None` = keep the stored name (owner unknown, dispatcher only).
fn legacy_owner(tabs: &TabMap, restored: bool, tab: &str, name: &str) -> Option<String> {
    if tabs.values().any(|t| t.name == name && t.role.is_some()) {
        return Some(name.to_string());
    }
    if !restored {
        return None;
    }
    tabs.get(tab).filter(|t| t.role.is_some()).map(|t| t.name.clone())
}

type TabMap = std::collections::BTreeMap<crate::workspace::TabId, crate::workspace::Tab>;

/// `%APPDATA%/agentboard` (settings.json, workspace.json) — not Tauri's identifier-based dir.
pub fn appdata_dir() -> std::path::PathBuf {
    dirs::config_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("agentboard")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn it_builds() {}

    /// The Tauri command list has the local-only remote commands (front F6 calls them).
    #[test]
    fn remote_commands_are_registered() {
        let lib = include_str!("lib.rs");
        let start = lib.find("generate_handler![").unwrap();
        let list = &lib[start..start + lib[start..].find(']').unwrap()];
        for n in ["remote_get,", "remote_set,", "remote_token,", "remote_token_reset,", "remote_start_on_set,", "remote_input_log,"] {
            assert!(list.contains(n), "{n}");
        }
    }

    /// Plan 261206 설치판 사용설명서 M2·M5: the manual is copied once at start, after the app state
    /// (workspaceRoot from the config) exists, on its own thread, and a failure only logs.
    #[test]
    fn manual_sync_runs_once_off_the_ui_thread_after_the_state() {
        // line ends as LF: a Windows checkout with core.autocrlf=true (the CI runner) has CRLF
        let lib = include_str!("lib.rs").replace("\r\n", "\n");
        let code = &lib[..lib.find("#[cfg(test)]\nmod tests {").unwrap()];
        assert_eq!(code.matches("manual::sync(").count(), 1);
        let at = code.find("manual::sync(").unwrap();
        assert!(code.find("app.manage(AppState::new(").unwrap() < at, "after the app state exists");
        let spawn = code[..at].rfind("std::thread::Builder::new().name(\"manual-sync\".into()).spawn(").unwrap();
        assert!(at - spawn < 400, "inside the manual-sync thread");
        assert!(code.contains("eprintln!(\"[agentboard] 사용 설명서 복사 실패: {e}\")"));
        assert!(code.contains("resource_dir().map(|d| d.join(manual::DIR))"));
    }

    /// The Slack login-QR notice (remote spec, `remote/slack.rs`): started by `remote_set` only
    /// when that call turned remote access on, on its own thread, and its result goes to this
    /// PC's window only (`remote-notice` is never handed to the hub).
    #[test]
    fn remote_notice_is_started_by_remote_set_and_local_only() {
        // line ends as LF: a Windows checkout with core.autocrlf=true (the CI runner) has CRLF
        let lib = include_str!("lib.rs").replace("\r\n", "\n");
        let code = &lib[..lib.find("#[cfg(test)]\nmod tests {").unwrap()];
        assert!(code.contains("pub const REMOTE_NOTICE: &str = \"remote-notice\";"));
        let f = &code[code.find("async fn remote_turn(").unwrap()..];
        let f = &f[..f.find("\n}\n").unwrap()];
        assert!(f.contains("let was_on = srv.status().on;"), "{f}");
        assert!(f.contains("if on && !was_on && st.on {"), "{f}");
        assert!(f.contains("remote::slack::spawn_send(srv.login_notice_plan()"), "{f}");
        assert!(f.contains(".emit(REMOTE_NOTICE, &n)"), "{f}");
        assert!(!code.contains("event(REMOTE_NOTICE") && !code.contains("event(\"remote-notice\""), "never to the hub");
    }

    /// plan 261204 §4.3: 「원격 접속 켜기/끄기」 and `startOn` at app start are one path
    /// (`remote_turn`); `startOn` is read without creating remote.json, after the app state
    /// exists, and only this PC's window changes it (`remote_start_on_set`, refused remotely).
    #[test]
    fn start_on_uses_the_remote_set_path_and_is_set_locally_only() {
        // line ends as LF: a Windows checkout with core.autocrlf=true (the CI runner) has CRLF
        let lib = include_str!("lib.rs").replace("\r\n", "\n");
        let code = &lib[..lib.find("#[cfg(test)]\nmod tests {").unwrap()];
        let body = |sig: &str| {
            let f = &code[code.find(sig).unwrap_or_else(|| panic!("{sig}"))..];
            f[..f.find("\n}\n").unwrap()].to_string()
        };
        let set = body("async fn remote_set(");
        assert!(set.contains("remote_turn(&app, on).await"), "{set}");
        let setup = &code[code.find(".setup(move |app| {").unwrap()..];
        let setup = &setup[..setup.find("\n        })\n").unwrap()];
        let read = setup.find("remote::settings::read_start_on(&appdata)").expect("setup reads startOn");
        assert!(setup[read..].contains("remote_turn(&h, true).await"), "{setup}");
        assert!(setup.find("app.manage(AppState::new(").unwrap() < read, "startOn after the app state exists");
        // plan 261204 §4.3: on = server then tunnel (`turn_on`), off = tunnel then server
        // (`turn_off`), and the tunnel ends on the real exit
        let turn = body("async fn remote_turn(");
        assert!(turn.contains("srv.turn_on(app.clone(), assets).await") && turn.contains("srv.turn_off()"), "{turn}");
        let srv = include_str!("remote/server.rs").replace("\r\n", "\n");
        let off = &srv[srv.find("pub fn turn_off(&self)").unwrap()..];
        let off = &off[..off.find("\n    }\n").unwrap()];
        assert!(off.find("self.tunnel.stop();").unwrap() < off.find("self.stop()").unwrap(), "{off}");
        let exit = &code[code.find("if matches!(event, tauri::RunEvent::Exit) {").unwrap()..];
        assert!(exit[..exit.find("\n        });").unwrap()].contains("srv.tunnel_stop();"), "{exit}");
        let start_on = body("fn remote_start_on_set(");
        assert!(start_on.contains("remote::settings::set_start_on("), "{start_on}");
        assert!(start_on.contains(".emit(REMOTE_STATUS"), "{start_on}");
        assert_eq!(remote::rpc::lookup("remote_start_on_set").map(|r| r.kind), Some(remote::rpc::Kind::Deny));
    }

    /// plan 261204 §4.5: the app window's keystrokes go to the input record as source `app`,
    /// pane and time only — `data` is written to the PTY and never handed to the record.
    #[test]
    fn app_window_input_is_recorded_without_the_bytes() {
        let lib = include_str!("lib.rs").replace("\r\n", "\n");
        let f = &lib[lib.find("fn pty_write(state: State<'_, AppState>").unwrap()..];
        let f = &f[..f.find("\n}\n").unwrap()];
        let rec = &f[f.find(".input_log().record(").expect("pty_write records")..];
        let rec = &rec[..rec.find(";\n").unwrap()];
        assert!(f.contains("remote::hub::Source::App"), "{f}");
        assert!(!rec.contains("data"), "the typed bytes never reach the record: {rec}");
        assert!(f.find("write_user(&state, &pane, data.as_bytes())?").unwrap() < f.find(".input_log().record(").unwrap(), "recorded after a successful write");
    }

    /// R29 legacy migration: the stored name wins; a tab id is trusted only in a restored
    /// layout (a fresh start renumbers ids); otherwise the owner stays unknown.
    #[test]
    fn legacy_inbox_owner_mapping() {
        let mut tabs = TabMap::new();
        let mut tab = |id: &str, name: &str, role: Option<crate::roles::Role>| {
            let t = crate::workspace::Tab {
                id: id.into(),
                name: name.into(),
                dir: name.into(),
                template: "solo".into(),
                is_dispatcher: false,
                workspace: std::path::PathBuf::from(name),
                layout: crate::layout::LayoutNode::Leaf("p".into()),
                last_focused_pane_id: "p".into(),
                maximized_pane_id: None,
                sync_input: false,
                role,
                team_seq: Default::default(),
                asks: Vec::new(),
            };
            tabs.insert(id.into(), t);
        };
        use crate::roles::Role::Manager;
        tab("t2", "billing", Some(Manager));
        tab("t5", "ops", Some(Manager));
        tab("t7", "notes", None);
        assert_eq!(legacy_owner(&tabs, false, "t5", "billing").as_deref(), Some("billing"), "name still exists");
        assert_eq!(legacy_owner(&tabs, false, "t5", "renamed"), None, "fresh start: ids are not trusted");
        assert_eq!(legacy_owner(&tabs, true, "t5", "renamed").as_deref(), Some("ops"), "restored: id → current name");
        assert_eq!(legacy_owner(&tabs, true, "t7", "renamed"), None, "not a role tab");
        assert_eq!(legacy_owner(&tabs, true, "t9", "renamed"), None, "gone");
    }

    struct NullSink;
    impl PtySink for NullSink {
        fn output(&self, _: &str, _: u64, _: &[u8]) {}
        fn exited(&self, _: &str, _: u64, _: i32) {}
    }

    fn cmd(args: &[&str]) -> pty::SpawnSpec {
        pty::SpawnSpec {
            cmd: "cmd.exe".into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            env: vec![],
            env_remove: vec![],
            cwd: std::env::current_dir().unwrap(),
            cols: 80,
            rows: 24,
        }
    }

    #[test]
    fn stale_exit_keeps_new_generation_channel() {
        let pty = PtyManager::new_per_child_job(Arc::new(NullSink));
        let chs: ChannelMap<&str> = ChannelMap::default();
        let g1 = pty.spawn("c", cmd(&["/c", "exit 0"])).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while pty.is_running("c") && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        chs.insert("c", "gen1-channel");
        // restart: gen2 registered and attached before gen1's exited is delivered
        let g2 = pty.spawn("c", cmd(&[])).unwrap();
        chs.insert("c", "gen2-channel");
        assert!(!chs.remove_if_current("c", g1, &pty), "stale exit must not drop (and so not emit pty-exit)");
        assert_eq!(chs.get("c"), Some("gen2-channel"));
        // the current generation's exit drops its channel
        assert!(chs.remove_if_current("c", g2, &pty));
        assert_eq!(chs.get("c"), None);
        // unknown ids: nothing to drop, not current
        assert!(!chs.remove_if_current("nope", g2, &pty));
        pty.remove("c");
    }

    struct NullUi;
    impl Ui for NullUi {
        fn workspace_changed(&self, _: &Snapshot) {}
        fn drop_channel(&self, _: &str) {}
    }

    /// AppState whose PtyManager runs an idle `cmd.exe` as pane "p" (PTY only, not in the model).
    struct WriteFx {
        state: AppState,
        _rx: mpsc::Receiver<Effects>,
        _keep: (tempfile::TempDir, tempfile::TempDir),
    }

    impl Drop for WriteFx {
        fn drop(&mut self) {
            self.state.pty.remove("p");
        }
    }

    fn write_fx() -> WriteFx {
        let root = tempfile::tempdir().unwrap();
        let appdata = tempfile::tempdir().unwrap();
        let s = serde_json::json!({ "workspaceRoot": root.path().to_string_lossy() });
        std::fs::write(appdata.path().join("settings.json"), s.to_string()).unwrap();
        config::ensure_dotdir(root.path()).unwrap();
        let loaded = config::load_all(appdata.path());
        let ws = Workspace::from_config(&loaded);
        let (tx, rx) = mpsc::channel();
        let pty = PtyManager::new_per_child_job(Arc::new(NullSink));
        pty.spawn("p", cmd(&[])).unwrap();
        let state =
            AppState::new(ws, loaded, pty, Arc::new(NullUi), tx, persist::Saver::disabled(), Vec::new(), appdata.path().join("run"));
        WriteFx { state, _rx: rx, _keep: (root, appdata) }
    }

    /// IPC contract of the memo: `memo_read` → `{path: "MEMO.md", text}` under workspaceRoot
    /// (created from the header draft when missing), `memo_save({text})` writes the whole file.
    #[test]
    fn memo_commands_use_the_workspace_root() {
        let f = write_fx();
        let root = workspace_root(&f.state);
        let m = memo_read_in(&f.state).unwrap();
        assert_eq!(serde_json::to_value(&m).unwrap(), serde_json::json!({"path": "MEMO.md", "text": memo::DEFAULT_MEMO}));
        assert_eq!(std::fs::read_to_string(root.join("MEMO.md")).unwrap(), memo::DEFAULT_MEMO);
        memo_save_in(&f.state, "x").unwrap();
        assert_eq!(std::fs::read_to_string(root.join("MEMO.md")).unwrap(), "x");
        assert_eq!(std::fs::read_to_string(root.join(".agentboard/memo.bak")).unwrap(), memo::DEFAULT_MEMO);
    }

    /// IPC contract of the 할일 applet: `todo_list` → `{version, todos}` (empty at first).
    #[test]
    fn todo_commands_read_the_store() {
        let f = write_fx();
        let l = serde_json::to_value(f.state.todos.list()).unwrap();
        assert_eq!(l, serde_json::json!({"version": 0, "todos": []}));
    }

    /// The exit (flush up to 5 s, kill all) runs off the UI thread now, so the window stays
    /// responsive: a second close click meanwhile must not start a second exit.
    #[test]
    fn app_exit_runs_once() {
        let flag = std::sync::atomic::AtomicBool::new(false);
        assert!(begin_exit(&flag));
        assert!(!begin_exit(&flag), "an exit is already running");
        assert!(!begin_exit(&flag));
    }

    /// Terminal replies / mouse reports (pty_write_raw) are not user activity: they must not
    /// hold back the bridge's PTY fallback or the nightly quiet check (R4).
    #[test]
    fn raw_write_does_not_note_input_but_user_write_does() {
        let f = write_fx();
        write_raw(&f.state, "p", b"\x1b[I").unwrap();
        assert!(f.state.last_input.lock().unwrap().get("p").is_none(), "a focus report is not input");
        write_user(&f.state, "p", b"x").unwrap();
        assert!(f.state.last_input.lock().unwrap().get("p").is_some(), "a keystroke is input");
    }

    #[test]
    fn raw_write_rejects_oversized_payload() {
        let f = write_fx();
        let err = write_raw(&f.state, "p", &vec![b'a'; RAW_WRITE_MAX + 1]).unwrap_err();
        assert!(err.contains("너무 깁니다"), "{err}");
        assert!(f.state.last_input.lock().unwrap().get("p").is_none());
        // exactly the maximum passes the size check (an unknown pane then fails on its own)
        let err = write_raw(&f.state, "nope", &vec![b'a'; RAW_WRITE_MAX]).unwrap_err();
        assert!(err.contains("unknown pane"), "{err}");
    }
}
