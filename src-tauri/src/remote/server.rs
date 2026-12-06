//! The remote HTTP/WebSocket server (spec §3, §5): 127.0.0.1:<port> only, its own router
//! (never `control.rs`'s), started and stopped by the user (`RemoteServer`).
//!
//! - Every request goes through `guard` first (the router's outermost layer, the fallback
//!   included): Host / proxy / identity classification (`auth::classify`), and every answer —
//!   403, 401, 404 too — gets the security headers (spec §5.4).
//! - `RemoteServer`'s `run` and `last_error` locks are never held while calling the hub
//!   (`close_all` / `register` / … call the status listener, which reads `status()`), and never
//!   across an `.await`.
//! - Logs never carry a token, a session id, a cookie or an identity header value — error kinds
//!   only.
use super::auth::{self, AuthLimiter, Sessions, Via};
use super::hub::{ClientInfo, RemoteHub, Who};
use super::settings::{self, RemoteSettings};
use super::slack;
use super::tunnel::{self, Tunnel, TunnelStatus};
use super::upload;
use crate::control::StateHost;
use crate::{bridge, inbox, mcp_tools};
use axum::body::{to_bytes, Body, Bytes, HttpBody};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde_json::json;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;
use tokio::sync::watch;

pub const WS_MAX: usize = 4 * 1024 * 1024;
pub const IN_MAX: usize = 1024 * 1024;
pub const PING: std::time::Duration = std::time::Duration::from_secs(15);
pub const AUTH_BODY_MAX: usize = 4096;
pub const PUBLIC: [&str; 4] = ["remote-login.js", "manifest.webmanifest", "icons/icon-192.png", "icons/icon-512.png"];
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// Static files of the frontend. Production: Tauri's embedded assets; tests: `src/`.
pub trait Assets: Send + Sync + 'static {
    /// `path` is relative, already checked (no `..`, `\`, `%`, NUL). `(bytes, mime)`.
    fn get(&self, path: &str) -> Option<(Vec<u8>, String)>;
}

/// Files under a folder (tests, dev). The path check in `clean_path` runs before this.
pub struct DirAssets(pub PathBuf);
impl Assets for DirAssets {
    fn get(&self, path: &str) -> Option<(Vec<u8>, String)> {
        let p = self.0.join(path);
        std::fs::read(&p).ok().map(|b| (b, mime_for(path).to_string()))
    }
}

/// The embedded-asset key of a cleaned relative path (`app.js` → `/app.js`, as Tauri's
/// `AssetKey` writes it).
pub fn asset_key(path: &str) -> String {
    format!("/{path}")
}

/// The key of `path` if the app really embeds it. Tauri's `asset_resolver().get` answers an
/// unknown path with `index.html` (SPA fallback: `x` → `x.html` → `x/index.html` →
/// `index.html`), which would turn `/mcp` or `/nope.js` into a 200 — so only listed keys go there.
pub fn known_asset(keys: &std::collections::HashSet<String>, path: &str) -> Option<String> {
    let key = asset_key(path);
    keys.contains(&key).then_some(key)
}

/// The app's embedded frontend (production). `keys` = every embedded asset key, read once from
/// the Tauri context at startup (`Context::assets().iter()`).
pub struct TauriAssets {
    pub app: tauri::AppHandle,
    pub keys: Arc<std::collections::HashSet<String>>,
}

impl Assets for TauriAssets {
    fn get(&self, path: &str) -> Option<(Vec<u8>, String)> {
        let key = known_asset(&self.keys, path)?;
        let asset = self.app.asset_resolver().get(key)?;
        let mime = match mime_for(path) {
            "application/octet-stream" => asset.mime_type,
            m => m.to_string(),
        };
        Some((asset.bytes, mime))
    }
}

pub fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        _ => "application/octet-stream",
    }
}

/// `/a/b.js` → `a/b.js`; `/` → `index.html`; anything suspicious → None (404).
fn clean_path(raw: &str) -> Option<String> {
    let p = raw.strip_prefix('/')?;
    if p.is_empty() {
        return Some("index.html".into());
    }
    if p.contains("..") || p.contains('\\') || p.contains('%') || p.contains('\0') || p.contains("//") || p.contains(':') {
        return None;
    }
    Some(p.to_string())
}

/// Remove `<meta http-equiv="Content-Security-Policy" …>` (spec §15 R3): the header CSP rules.
/// ASCII lowercasing keeps byte offsets, so indices found in `lower` slice `html` safely.
pub fn strip_csp_meta(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut i = 0;
    while let Some(off) = lower[i..].find("<meta") {
        let start = i + off;
        let Some(end_off) = lower[start..].find('>') else { break };
        let end = start + end_off + 1;
        let tag = &lower[start..end];
        out.push_str(&html[i..start]);
        if !(tag.contains("http-equiv") && tag.contains("content-security-policy")) {
            out.push_str(&html[start..end]);
        }
        i = end;
    }
    out.push_str(&html[i..]);
    out
}

/// Everything a request handler needs; one per start.
pub struct Ctx<H: StateHost> {
    pub host: H,
    pub hub: Arc<RemoteHub>,
    pub settings: RemoteSettings,
    pub port: u16,
    /// The tunnel port's listener, when open (plan 261204 §4.4).
    pub tunnel_port: Option<u16>,
    pub secrets: Arc<Secrets>,
    pub limiter: AuthLimiter,
    pub assets: Arc<dyn Assets>,
}

/// The app token (as checked by `/auth`) and the sessions made with it. Replaced as a whole
/// on every start, so stopping forgets every session.
/// `closed` is set by `stop()` before the listener shuts down: a request that still reaches this
/// server (a kept-alive connection the shutdown has not closed yet) is answered 503 by `guard`.
pub struct Secrets {
    pub token: RwLock<String>,
    pub sessions: Sessions,
    pub closed: AtomicBool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    pub on: bool,
    pub port: u16,
    pub local_url: String,
    pub ts_url: Option<String>,
    pub allowed_logins: Vec<String>,
    pub clients: Vec<ClientInfo>,
    pub input_at: Option<String>,
    pub error: Option<String>,
    pub settings_path: String,
    /// `remote.json` `startOn` as the file says now (it can change while on).
    pub start_on: bool,
    /// The tunnel program (`remote.json` `tunnel`): none / off / running / exited / error.
    pub tunnel: TunnelStatus,
    /// `http://127.0.0.1:<tunnelPort>` when `remote.json` has `tunnelPort` (「SSH 터널」).
    pub tunnel_url: Option<String>,
    /// Where the last remote input came from (on only).
    pub input_from: Option<Who>,
}

struct Running {
    settings: RemoteSettings,
    port: u16,
    tunnel_port: Option<u16>,
    stop: watch::Sender<bool>,
    secrets: Arc<Secrets>,
}

/// On/off switch of the remote server (spec §9). Off at app start; `start` reads `remote.json`.
/// `turn_on` / `turn_off` add the tunnel program (plan 261204 §4.3).
pub struct RemoteServer {
    hub: Arc<RemoteHub>,
    dir: PathBuf,
    run: Mutex<Option<Running>>,
    last_error: Mutex<Option<String>>,
    tunnel: Tunnel,
}

/// `remote.json` as it is now, without creating it (the off status).
fn read_settings(dir: &Path) -> Option<RemoteSettings> {
    let text = std::fs::read_to_string(dir.join(settings::SETTINGS_FILE)).ok()?;
    serde_json::from_str::<RemoteSettings>(text.trim_start_matches('\u{feff}')).ok().filter(|s| s.port != 0)
}

impl RemoteServer {
    /// `dir` = where `remote.json` and `remote-token` live (`%APPDATA%/agentboard`).
    pub fn new(hub: Arc<RemoteHub>, dir: PathBuf) -> Self {
        let tunnel = Tunnel::new(dir.join(tunnel::LOG_FILE));
        let h = hub.clone();
        tunnel.set_notify(Arc::new(move || h.notify_status())); // the program ended by itself
        RemoteServer { hub, dir, run: Mutex::new(None), last_error: Mutex::new(None), tunnel }
    }

    /// 「원격 접속 켜기」 (and `startOn` at app start): the server, then — when this call turned
    /// it on and `remote.json` has `tunnel` — the tunnel program. A tunnel problem leaves the
    /// server on (`status().tunnel`). Already on → nothing changes (the tunnel as it is: an
    /// ended one comes back with off and on).
    pub async fn turn_on<H: StateHost>(&self, host: H, assets: Arc<dyn Assets>) -> RemoteStatus {
        if self.run.lock().unwrap().is_some() {
            return self.status();
        }
        if self.start(host, assets).await.on {
            let spec = self.run.lock().unwrap().as_ref().and_then(|r| r.settings.tunnel.clone()); // released first
            if let Some(spec) = spec {
                self.tunnel.start(&spec);
            }
        }
        self.status()
    }

    /// 「원격 접속 끄기」: the tunnel program first (no new way in), then the server.
    pub fn turn_off(&self) -> RemoteStatus {
        self.tunnel.stop();
        self.stop()
    }

    /// App exit: the tunnel program ends (its job would end it anyway when the app process goes).
    pub fn tunnel_stop(&self) {
        self.tunnel.stop();
    }

    pub fn hub(&self) -> &Arc<RemoteHub> {
        &self.hub
    }

    fn set_error(&self, e: Option<String>) {
        *self.last_error.lock().unwrap() = e;
    }

    /// Turn on: read (or create) `remote.json`, bind `127.0.0.1:<port>`, serve. Problems end up
    /// in `status().error`; already on → the current status.
    pub async fn start<H: StateHost>(&self, host: H, assets: Arc<dyn Assets>) -> RemoteStatus {
        if self.run.lock().unwrap().is_some() {
            return self.status();
        }
        let s = match settings::load_or_create(&self.dir) {
            Ok(s) => s,
            Err(e) => {
                self.set_error(Some(e));
                return self.status();
            }
        };
        let listener = match tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, s.port)).await {
            Ok(l) => l,
            Err(e) => {
                self.set_error(Some(format!("포트 {}를 열 수 없습니다 — {e}", s.port)));
                return self.status();
            }
        };
        // the tunnel port (plan 261204 §4.4): a problem is an error line, the server stays on
        let tunnel = match s.tunnel_port_check() {
            Ok(None) => Ok(None),
            Ok(Some(tp)) => tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, tp))
                .await
                .map(Some)
                .map_err(|e| format!("터널 전용 포트 {tp}를 열 수 없습니다 — {e}")),
            Err(e) => Err(e),
        };
        let (tunnel, tunnel_err) = match tunnel {
            Ok(l) => (l, None),
            Err(e) => (None, Some(e)),
        };
        match self.start_on_with(host, assets, listener, tunnel, s).await {
            Err(e) => self.set_error(Some(e)),
            Ok(()) => {
                if tunnel_err.is_some() {
                    self.set_error(tunnel_err);
                }
            }
        }
        self.status()
    }

    /// Serve on an already bound listener (tests bind port 0). Needs a tokio runtime.
    pub async fn start_on<H: StateHost>(
        &self,
        host: H,
        assets: Arc<dyn Assets>,
        listener: tokio::net::TcpListener,
        s: RemoteSettings,
    ) -> Result<(), String> {
        self.start_on_with(host, assets, listener, None, s).await
    }

    /// `start_on` plus the tunnel port's listener (its connections are `Via::Tunnel`). Both
    /// serve the same router and close together on `stop`.
    pub async fn start_on_with<H: StateHost>(
        &self,
        host: H,
        assets: Arc<dyn Assets>,
        listener: tokio::net::TcpListener,
        tunnel: Option<tokio::net::TcpListener>,
        s: RemoteSettings,
    ) -> Result<(), String> {
        let port = listener.local_addr().map_err(|e| format!("원격 서버 주소를 읽을 수 없습니다 — {e}"))?.port();
        let tunnel_port = match &tunnel {
            Some(l) => Some(l.local_addr().map_err(|e| format!("터널 전용 포트 주소를 읽을 수 없습니다 — {e}"))?.port()),
            None => None,
        };
        let token = self.start_token()?;
        let secrets = Arc::new(Secrets { token: RwLock::new(token), sessions: Sessions::new(), closed: AtomicBool::new(false) });
        let ctx = Arc::new(Ctx {
            host,
            hub: self.hub.clone(),
            settings: s.clone(),
            port,
            tunnel_port,
            secrets: secrets.clone(),
            limiter: AuthLimiter::new(),
            assets,
        });
        let (tx, rx) = watch::channel(false);
        {
            let mut run = self.run.lock().unwrap();
            if run.is_some() {
                return Err("원격 접속이 이미 켜져 있습니다".into());
            }
            *run = Some(Running { settings: s, port, tunnel_port, stop: tx, secrets });
        }
        serve(listener, router(ctx.clone(), Entry::Main), rx.clone());
        if let Some(l) = tunnel {
            serve(l, router(ctx, Entry::Tunnel), rx);
        }
        self.set_error(None);
        Ok(())
    }

    /// The token a start serves with — the one place it is chosen. `/auth` compares it and the
    /// Slack notice reads it back from `Running` (`login_notice_plan`), so a change here needs
    /// nothing else.
    fn start_token(&self) -> Result<String, String> {
        // (a) a fresh token on every start would be `settings::reset_token(&self.dir)` here
        settings::load_or_create_token(&self.dir)
    }

    /// Turn off: no new connections (the listener closes), every session forgotten, every
    /// client closed (1001).
    pub fn stop(&self) -> RemoteStatus {
        let r = self.run.lock().unwrap().take(); // guard released before the hub is called
        // (b) revoking the token on stop would be `settings::reset_token(&self.dir)` here
        if let Some(r) = r {
            r.secrets.closed.store(true, Ordering::Release);
            let _ = r.stop.send(true);
            r.secrets.sessions.clear();
            self.hub.close_all(1001, "원격 접속이 꺼졌습니다");
        }
        self.status()
    }

    pub fn status(&self) -> RemoteStatus {
        let running = self.run.lock().unwrap().as_ref().map(|r| (r.settings.clone(), r.port, r.tunnel_port));
        let error = self.last_error.lock().unwrap().clone();
        let settings_path = self.dir.join(settings::SETTINGS_FILE).to_string_lossy().into_owned();
        let file = read_settings(&self.dir);
        let start_on = file.as_ref().is_some_and(|s| s.start_on);
        let (on, s, port, tunnel_port) = match running {
            Some((s, port, bound)) => {
                let tp = bound.or(s.tunnel_port); // configured but not open: shown with the error
                (true, s, port, tp)
            }
            None => {
                let s = file.unwrap_or_default();
                let (port, tp) = (s.port, s.tunnel_port);
                (false, s, port, tp)
            }
        };
        RemoteStatus {
            on,
            port,
            local_url: format!("http://127.0.0.1:{port}"),
            ts_url: s.ts_url(),
            allowed_logins: s.allowed_logins,
            clients: if on { self.hub.clients() } else { Vec::new() },
            input_at: if on { self.hub.input_at() } else { None },
            error,
            settings_path,
            start_on,
            tunnel: self.tunnel.status(s.tunnel.is_some()),
            tunnel_url: tunnel_port.map(|p| format!("http://127.0.0.1:{p}")),
            input_from: if on { self.hub.input_from() } else { None },
        }
    }

    /// Test-only: mark the running server closed without shutting it down (the window between
    /// `stop()` and the listener closing), so the guard's 503 can be checked deterministically.
    #[doc(hidden)]
    pub fn mark_closed_for_test(&self) {
        if let Some(r) = self.run.lock().unwrap().as_ref() {
            r.secrets.closed.store(true, Ordering::Release);
        }
    }

    /// What the Slack notice should do now (`slack::plan`), from the running settings and the
    /// token `/auth` compares. Off (e.g. turned off right after turning on) → `Skip`.
    pub fn login_notice_plan(&self) -> slack::Plan {
        let run = self.run.lock().unwrap(); // no hub call while held
        let Some(r) = run.as_ref() else { return slack::Plan::Skip };
        let token = r.secrets.token.read().unwrap().clone();
        slack::plan(&r.settings, &token)
    }

    /// The app token (created when missing) — for this PC's window only.
    pub fn token(&self) -> Result<String, String> {
        settings::load_or_create_token(&self.dir)
    }

    /// A new token: when on, every session is dropped and every client closed (1008).
    pub fn reset_token(&self) -> Result<String, String> {
        let new = settings::reset_token(&self.dir)?;
        let secrets = self.run.lock().unwrap().as_ref().map(|r| r.secrets.clone()); // guard released
        if let Some(sec) = secrets {
            *sec.token.write().unwrap() = new.clone();
            sec.sessions.clear();
            self.hub.close_all(1008, "토큰이 바뀌었습니다");
        }
        Ok(new)
    }
}

/// Which listener a request came through: the main port, or the tunnel port (plan 261204 §4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Main,
    Tunnel,
}

/// One listener's server; it ends on stop (true) and also when `Running` is dropped (sender gone).
fn serve(listener: tokio::net::TcpListener, app: Router, mut rx: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let shutdown = async move {
            let _ = rx.wait_for(|v| *v).await;
        };
        if let Err(e) = axum::serve(listener, app).with_graceful_shutdown(shutdown).await {
            eprintln!("[agentboard] remote server stopped: {:?}", e.kind());
        }
    });
}

pub fn router<H: StateHost>(ctx: Arc<Ctx<H>>, entry: Entry) -> Router {
    Router::new()
        .route("/", get(root::<H>))
        .route("/session", get(session::<H>))
        .route("/auth", post(auth_post::<H>))
        .route("/ws", get(super::ws::upgrade::<H>))
        .route("/upload", post(upload_post::<H>))
        .fallback(static_file::<H>)
        .layer(middleware::from_fn_with_state(ctx.clone(), guard::<H>))
        .layer(Extension(entry)) // outermost: the guard reads it
        .with_state(ctx)
}

/// Spec §5.1 for every request, then the §5.4 headers on every answer (refusals included).
async fn guard<H: StateHost>(State(ctx): State<Arc<Ctx<H>>>, Extension(entry): Extension<Entry>, mut req: Request, next: Next) -> Response {
    let classified = if ctx.secrets.closed.load(Ordering::Acquire) {
        Err((StatusCode::SERVICE_UNAVAILABLE, "원격 접속이 꺼졌습니다"))
    } else {
        let c = match (entry, ctx.tunnel_port) {
            (Entry::Main, _) => auth::classify(req.headers(), &ctx.settings, ctx.port),
            (Entry::Tunnel, Some(tp)) => auth::classify_tunnel(req.headers(), tp),
            (Entry::Tunnel, None) => Err(auth::Deny::BadHost),
        };
        c.map_err(|deny| (StatusCode::FORBIDDEN, deny.message()))
    };
    let mut res = match classified {
        Ok(via) => {
            req.extensions_mut().insert(via);
            next.run(req).await
        }
        Err(refused) => refused.into_response(),
    };
    let h = res.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

pub(crate) fn session_ok<H: StateHost>(ctx: &Ctx<H>, headers: &HeaderMap, via: &Via) -> bool {
    auth::session_id(headers).is_some_and(|id| ctx.secrets.sessions.check(&id, via))
}

fn json_err(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}

fn html(bytes: &[u8]) -> Response {
    let text = strip_csp_meta(&String::from_utf8_lossy(bytes));
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], text).into_response()
}

fn content_length(h: &HeaderMap) -> Option<u64> {
    h.get(header::CONTENT_LENGTH)?.to_str().ok()?.trim().parse().ok()
}

/// After refusing an upload as too big, at most this much more is read and dropped …
const DRAIN_MAX: usize = 64 * 1024 * 1024;
/// … for at most this long.
const DRAIN_TIME: std::time::Duration = std::time::Duration::from_secs(10);

enum BodyRead {
    Done(Vec<u8>),
    TooBig,
    Failed,
}

/// The next data chunk of `body` (trailers skipped); `None` at the end.
async fn next_chunk(body: &mut Body) -> Option<Result<Bytes, axum::Error>> {
    loop {
        match std::future::poll_fn(|cx| std::pin::Pin::new(&mut *body).poll_frame(cx)).await? {
            Ok(frame) => {
                if let Ok(data) = frame.into_data() {
                    return Some(Ok(data));
                }
            }
            Err(e) => return Some(Err(e)),
        }
    }
}

/// Read and drop what the client still sends (bounded by `DRAIN_MAX` / `DRAIN_TIME`). Answering
/// while request bytes are unread makes the socket close with data pending, which Windows turns
/// into a reset — and the client then loses the 413 it was about to read. Only reached after the
/// session and origin checks.
async fn drain(body: &mut Body) {
    let _ = tokio::time::timeout(DRAIN_TIME, async {
        let mut n = 0usize;
        while let Some(Ok(c)) = next_chunk(body).await {
            n += c.len();
            if n > DRAIN_MAX {
                break;
            }
        }
    })
    .await;
}

/// The whole body if it is at most `max` bytes; over it, the rest is drained (`TooBig`).
async fn read_upload(body: &mut Body, max: usize) -> BodyRead {
    let mut buf = Vec::new();
    while let Some(chunk) = next_chunk(body).await {
        let Ok(c) = chunk else { return BodyRead::Failed };
        if buf.len() + c.len() > max {
            drain(body).await;
            return BodyRead::TooBig;
        }
        buf.extend_from_slice(&c);
    }
    BodyRead::Done(buf)
}

/// `/`: the app with a session, the login page without.
async fn root<H: StateHost>(State(ctx): State<Arc<Ctx<H>>>, Extension(via): Extension<Via>, headers: HeaderMap) -> Response {
    let page = if session_ok(&ctx, &headers, &via) { "index.html" } else { "remote-login.html" };
    match ctx.assets.get(page) {
        Some((bytes, _)) => html(&bytes),
        None => (StatusCode::INTERNAL_SERVER_ERROR, "화면 파일을 찾을 수 없습니다").into_response(),
    }
}

/// `/session`: 204 with a valid session, else 401 (the client's reconnect decides with it).
async fn session<H: StateHost>(State(ctx): State<Arc<Ctx<H>>>, Extension(via): Extension<Via>, headers: HeaderMap) -> Response {
    if session_ok(&ctx, &headers, &via) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

#[derive(serde::Deserialize)]
struct AuthBody {
    token: String,
}

/// `POST /auth {"token"}` (spec §5.2): same-origin only, rate limited, constant-time compare,
/// then a session cookie bound to this path.
async fn auth_post<H: StateHost>(
    State(ctx): State<Arc<Ctx<H>>>,
    Extension(via): Extension<Via>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !auth::origin_ok(&headers, &via, &ctx.settings) {
        return json_err(StatusCode::FORBIDDEN, "허용되지 않은 출처입니다");
    }
    if ctx.limiter.blocked(Instant::now()) {
        return json_err(StatusCode::TOO_MANY_REQUESTS, "잠시 뒤 다시 시도하세요");
    }
    if content_length(&headers).is_some_and(|n| n > AUTH_BODY_MAX as u64) {
        return json_err(StatusCode::PAYLOAD_TOO_LARGE, "요청이 너무 큽니다");
    }
    let Ok(bytes) = to_bytes(body, AUTH_BODY_MAX).await else {
        return json_err(StatusCode::PAYLOAD_TOO_LARGE, "요청이 너무 큽니다");
    };
    let Ok(b) = serde_json::from_slice::<AuthBody>(&bytes) else {
        return json_err(StatusCode::BAD_REQUEST, "요청 형식이 잘못되었습니다");
    };
    let ok = auth::token_eq(&b.token, ctx.secrets.token.read().unwrap().as_str());
    if !ok {
        ctx.limiter.fail(Instant::now());
        return json_err(StatusCode::UNAUTHORIZED, "토큰이 맞지 않습니다");
    }
    let id = ctx.secrets.sessions.create(&via);
    let mut r = StatusCode::NO_CONTENT.into_response();
    r.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&auth::set_cookie(&id, &via)).expect("cookie is ASCII"));
    r
}

/// Every other path: the frontend's files. Public ones (login script, manifest, icons) need no
/// session; anything else does (401). Unknown / suspicious paths and other methods → 404 — so
/// `/mcp` and `/hook/*` never answer 200 here.
async fn static_file<H: StateHost>(
    State(ctx): State<Arc<Ctx<H>>>,
    Extension(via): Extension<Via>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if method != Method::GET {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(path) = clean_path(uri.path()) else { return StatusCode::NOT_FOUND.into_response() };
    if !PUBLIC.contains(&path.as_str()) && !session_ok(&ctx, &headers, &via) {
        return (StatusCode::UNAUTHORIZED, "세션이 없습니다").into_response();
    }
    match ctx.assets.get(&path) {
        Some((bytes, _)) if path.ends_with(".html") => html(&bytes),
        Some((bytes, mime)) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `POST /upload` (spec §10.3): session → same origin → item / target / name headers → size →
/// `Inbox::add_bytes` (blocking thread) → the owner Manager is told like 「자료 저장」.
async fn upload_post<H: StateHost>(
    State(ctx): State<Arc<Ctx<H>>>,
    Extension(via): Extension<Via>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !session_ok(&ctx, &headers, &via) {
        return json_err(StatusCode::UNAUTHORIZED, "세션이 없습니다");
    }
    if !auth::origin_ok(&headers, &via, &ctx.settings) {
        return json_err(StatusCode::FORBIDDEN, "허용되지 않은 출처입니다");
    }
    let hv = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::trim).filter(|v| !v.is_empty());
    let Some(id) = hv("x-ab-item").map(str::to_string) else {
        return json_err(StatusCode::BAD_REQUEST, "인박스 항목이 지정되지 않았습니다");
    };
    let Some(target) = hv("x-ab-target").and_then(|t| serde_json::from_value::<inbox::Target>(json!(t)).ok()) else {
        return json_err(StatusCode::BAD_REQUEST, "저장 위치는 input 또는 output 이어야 합니다");
    };
    let Some(raw_name) = hv("x-ab-name").and_then(upload::percent_decode) else {
        return json_err(StatusCode::BAD_REQUEST, "파일 이름이 잘못되었습니다");
    };
    let name = match upload::sanitize_name(&raw_name) {
        Ok(n) => n,
        Err(e) => return json_err(StatusCode::BAD_REQUEST, &e),
    };
    let mut body = body;
    let too_big = || json_err(StatusCode::PAYLOAD_TOO_LARGE, "파일이 너무 큽니다(최대 25 MiB)");
    if content_length(&headers).is_some_and(|n| n > upload::UPLOAD_MAX as u64) {
        drain(&mut body).await;
        return too_big();
    }
    let bytes = match read_upload(&mut body, upload::UPLOAD_MAX).await {
        BodyRead::Done(b) => b,
        BodyRead::TooBig => return too_big(),
        BodyRead::Failed => return json_err(StatusCode::BAD_REQUEST, "파일을 받는 중에 연결이 끊겼습니다"),
    };
    let who = via.who();
    ctx.hub.note_input(&who);
    ctx.hub.input_log().record(who.via, who.login.as_deref(), None, super::inputlog::Kind::Command, Some("upload"), || None);
    let c = ctx.clone();
    let r = tokio::task::spawn_blocking(move || -> Result<(String, Option<String>), (StatusCode, String)> {
        let state = c.host.get().ok_or((StatusCode::SERVICE_UNAVAILABLE, "앱 상태가 아직 준비되지 않았습니다".to_string()))?;
        let item = state.inbox.get(&id).ok_or_else(|| (StatusCode::NOT_FOUND, format!("인박스 항목을 찾을 수 없습니다: {id}")))?;
        // ws taken and released inside; the inbox is called without it
        let ws = mcp_tools::owner_workspace(state, &item.owner_name).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        let path = state.inbox.add_bytes(&id, &name, &bytes, target, &ws).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        let file = path.to_string_lossy().into_owned();
        let warning = bridge::notify_files_saved(state, &id, std::slice::from_ref(&file))
            .err()
            .map(|e| format!("파일은 저장했지만 담당 Manager에게 알리지 못했습니다 — {e}"));
        Ok((file, warning))
    })
    .await;
    match r {
        Ok(Ok((file, warning))) => (StatusCode::OK, Json(json!({ "file": file, "warning": warning }))).into_response(),
        Ok(Err((st, e))) => json_err(st, &e),
        Err(_) => json_err(StatusCode::INTERNAL_SERVER_ERROR, "파일 저장 작업이 중단되었습니다"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csp_meta_is_removed_and_nothing_else() {
        let plain = "<html><head><meta charset=\"utf-8\"><title>한글</title></head></html>";
        assert_eq!(strip_csp_meta(plain), plain);
        let one = "<head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'self'\"><title>x</title></head>";
        assert_eq!(strip_csp_meta(one), "<head><meta charset=\"utf-8\"><title>x</title></head>");
        let odd = "<HEAD><META HTTP-EQUIV='content-security-policy' CONTENT='x'/></HEAD>";
        assert_eq!(strip_csp_meta(odd), "<HEAD></HEAD>");
    }

    #[test]
    fn path_cleaning() {
        assert_eq!(clean_path("/").as_deref(), Some("index.html"));
        assert_eq!(clean_path("/vendor/xterm.css").as_deref(), Some("vendor/xterm.css"));
        for bad in ["", "app.js", "/../x", "/a/../b", "/a\\b", "/%2e%2e/x", "/a//b", "/C:/x", "/a\0b"] {
            assert_eq!(clean_path(bad), None, "{bad:?}");
        }
    }

    /// Tauri's resolver answers an unknown path with `index.html` (its SPA fallback), so
    /// `TauriAssets` serves only names in the embedded key list (`/app.js`, `/vendor/x.js`).
    #[test]
    fn tauri_asset_paths() {
        assert_eq!(asset_key("index.html"), "/index.html");
        assert_eq!(asset_key("vendor/xterm.css"), "/vendor/xterm.css");
        let keys: std::collections::HashSet<String> = ["/index.html", "/app.js", "/vendor/xterm.css"].iter().map(|s| s.to_string()).collect();
        assert_eq!(known_asset(&keys, "app.js").as_deref(), Some("/app.js"));
        assert_eq!(known_asset(&keys, "vendor/xterm.css").as_deref(), Some("/vendor/xterm.css"));
        for unknown in ["nope.js", "mcp", "hook/Stop", "vendor", "app.js/index.html"] {
            assert_eq!(known_asset(&keys, unknown), None, "{unknown}");
        }
    }

    /// Lead review (11-30): `remote_get` runs at every app start — while off, `status()` only
    /// reads `remote.json` and never creates it (only `start` does).
    #[test]
    fn off_status_reads_but_never_creates_remote_json() {
        let d = tempfile::tempdir().unwrap();
        let server = RemoteServer::new(Arc::new(RemoteHub::new()), d.path().to_path_buf());
        let st = server.status();
        assert!(!st.on && st.clients.is_empty());
        assert_eq!(st.port, settings::DEFAULT_PORT);
        assert!(!d.path().join(settings::SETTINGS_FILE).exists(), "status() created remote.json");
        assert!(st.settings_path.ends_with("remote.json"));
        // an existing file is read (not rewritten)
        let text = r#"{"port": 47001, "tsHost": "PC.tn.ts.net", "allowedLogins": ["a@b.c"]}"#;
        std::fs::write(d.path().join(settings::SETTINGS_FILE), text).unwrap();
        let st = server.status();
        assert_eq!((st.port, st.local_url.as_str()), (47001, "http://127.0.0.1:47001"));
        assert_eq!(st.ts_url.as_deref(), Some("https://pc.tn.ts.net"));
        assert_eq!(st.allowed_logins, ["a@b.c"]);
        assert_eq!(std::fs::read_to_string(d.path().join(settings::SETTINGS_FILE)).unwrap(), text);
        assert!(!d.path().join(settings::TOKEN_FILE).exists(), "status() never makes a token");
        assert!(!st.start_on);
        std::fs::write(d.path().join(settings::SETTINGS_FILE), r#"{"startOn": true}"#).unwrap();
        assert!(server.status().start_on, "startOn is read from the file");
    }

    /// Off: no Slack notice, and asking never creates remote.json or a token.
    #[test]
    fn off_login_notice_plan_is_skip_and_creates_nothing() {
        let d = tempfile::tempdir().unwrap();
        let server = RemoteServer::new(Arc::new(RemoteHub::new()), d.path().to_path_buf());
        let on = r#"{"tsHost": "pc.tn.ts.net", "slack": {"enabled": true, "holla": "C:/h/holla.exe", "workspace": "w", "channel": "D1"}}"#;
        std::fs::write(d.path().join(settings::SETTINGS_FILE), on).unwrap();
        assert_eq!(server.login_notice_plan(), slack::Plan::Skip);
        assert!(!d.path().join(settings::TOKEN_FILE).exists());
    }
}
