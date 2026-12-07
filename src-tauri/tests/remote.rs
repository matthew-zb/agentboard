//! The remote server on an ephemeral 127.0.0.1 port against a Tauri-less AppState (spec §14):
//! authentication matrix over raw HTTP, WebSocket calls/events/terminal, off = no listener.
use app_lib::config::{ensure_dotdir, load_all};
use app_lib::pty::{PtyManager, PtySink, SpawnSpec};
use app_lib::remote::frames;
use app_lib::remote::hub::RemoteHub;
use app_lib::remote::server::{DirAssets, RemoteServer};
use app_lib::remote::settings::RemoteSettings;
use app_lib::remote::slack::{self, Plan, RunOutcome, Runner, SlackSettings};
use app_lib::workspace::Workspace;
use app_lib::{AppState, Snapshot, Ui};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

/// The removed Tailscale path (plan 261207): what Serve sent — a `<name>.ts.net` Host and its
/// identity header. Now refused on both listeners.
const TS: &str = "pc.tn.ts.net";
const ME: &str = "me@example.com";
/// A `tunnelPort` that is never an ephemeral port (those start at 49152), never bound here.
const TUNNEL_PORT: u16 = 47616;

/// Forwards like AppSink: Ui events and PTY output reach the hub.
struct HubUi(Arc<RemoteHub>);
impl Ui for HubUi {
    fn workspace_changed(&self, s: &Snapshot) {
        self.0.event("workspace-changed", s);
    }
    fn drop_channel(&self, id: &str) {
        self.0.drop_pane(id);
    }
    fn focus_changed(&self, st: &app_lib::focus::FocusStatus) {
        self.0.event("focus-changed", st);
    }
}
struct HubSink(Arc<RemoteHub>);
impl PtySink for HubSink {
    fn output(&self, id: &str, _: u64, b: &[u8]) {
        self.0.output(id, b);
    }
    fn exited(&self, _: &str, _: u64, _: i32) {}
}

struct Fx {
    rt: tokio::runtime::Runtime,
    state: Arc<AppState>,
    server: Arc<RemoteServer>,
    addr: SocketAddr,
    token: String,
    assets: std::path::PathBuf,
    _keep: (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir, tempfile::TempDir),
}

/// Stub frontend files: core tests must not depend on front's real `src/` (built in parallel).
/// index.html carries a CSP <meta> so the strip is tested end to end.
fn stub_assets() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let w = |p: &str, s: &str| {
        let f = d.path().join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, s).unwrap();
    };
    w("index.html", r#"<html><head><meta http-equiv="Content-Security-Policy" content="connect-src ipc:"></head><body><script type="module" src="app.js"></script></body></html>"#);
    w("remote-login.html", r#"<html><body><script type="module" src="remote-login.js"></script></body></html>"#);
    w("remote-login.js", "export {};");
    w("app.js", "export {};");
    w("manifest.webmanifest", "{}");
    w("icons/icon-192.png", "png");
    d
}

fn fixture() -> Fx {
    fixture_with(None, None)
}

/// `fixture` with a `slack` block and a `tunnelPort` in the running settings (holla is never
/// run here, and the tunnel port is not opened).
fn fixture_with(slack: Option<SlackSettings>, tunnel_port: Option<u16>) -> Fx {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2).build().unwrap();
    let (root, appdata, remote_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let assets_dir = stub_assets();
    std::fs::write(appdata.path().join("settings.json"), json!({"workspaceRoot": root.path().to_string_lossy()}).to_string()).unwrap();
    ensure_dotdir(root.path()).unwrap();
    // a Manager tab "billing" (workspace <root>/billing) — the upload test's item owner
    std::fs::write(root.path().join(".agentboard/config.json"), r#"{"tabs":[{"name":"billing","role":"manager","dir":"billing"}]}"#).unwrap();
    std::fs::create_dir_all(root.path().join("billing")).unwrap();
    let loaded = load_all(appdata.path());
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    let ws = Workspace::from_config(&loaded);
    let hub = Arc::new(RemoteHub::new());
    let (tx, _rx) = mpsc::channel();
    let pty = PtyManager::new_per_child_job(Arc::new(HubSink(hub.clone())));
    let state = Arc::new(AppState::new(ws, loaded, pty, Arc::new(HubUi(hub.clone())), tx, app_lib::persist::Saver::disabled(), Vec::new(), appdata.path().join("run")));
    let server = Arc::new(RemoteServer::new(hub, remote_dir.path().to_path_buf()));
    let assets = assets_dir.path().to_path_buf();
    let (addr, token) = rt.block_on(async {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let settings = RemoteSettings { port: addr.port(), slack, tunnel_port, ..Default::default() };
        server.start_on(state.clone(), Arc::new(DirAssets(assets.clone())), l, settings).await.unwrap();
        (addr, server.token().unwrap())
    });
    Fx { rt, state, server, addr, token, assets, _keep: (root, appdata, remote_dir, assets_dir) }
}

/// One raw HTTP/1.1 request → (status, head, body).
fn http(addr: SocketAddr, req: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, head.to_string(), body.to_string())
}

fn get(addr: SocketAddr, path: &str, headers: &str) -> (u16, String, String) {
    http(addr, &format!("GET {path} HTTP/1.1\r\n{headers}Connection: close\r\n\r\n"))
}

fn local(addr: SocketAddr) -> String {
    format!("Host: 127.0.0.1:{}\r\n", addr.port())
}
fn old_serve() -> String {
    format!("Host: {TS}\r\nTailscale-User-Login: {ME}\r\nX-Forwarded-For: 100.64.0.9\r\n")
}

/// POST /auth → the Set-Cookie session id.
fn login(fx: &Fx, host_headers: &str, origin: &str) -> String {
    let body = json!({"token": fx.token}).to_string();
    let (st, head, _) = http(fx.addr, &format!(
        "POST /auth HTTP/1.1\r\n{host_headers}Origin: {origin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    assert_eq!(st, 204, "{head}");
    let line = head.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).unwrap();
    line.split_once("ab_remote=").unwrap().1.split(';').next().unwrap().to_string()
}

/// Raw upgrade request; reads only the response head (a 101 keeps the socket open).
fn ws_upgrade(addr: SocketAddr, headers: &str) -> u16 {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let req = format!(
        "GET /ws HTTP/1.1\r\n{headers}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") && s.read(&mut b).map_or(false, |n| n == 1) {
        buf.push(b[0]);
    }
    String::from_utf8_lossy(&buf).split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0)
}

#[test]
fn host_identity_and_session_matrix() {
    let fx = fixture();
    let a = fx.addr;
    assert_eq!(get(a, "/", "Host: evil.com\r\n").0, 403);
    assert!(matches!(get(a, "/", "").0, 400 | 403), "no Host: hyper may answer 400 first — never 200");
    let (st, _, body) = get(a, "/", &local(a));
    assert_eq!(st, 200);
    assert!(body.contains("remote-login.js"), "no session → login page");
    assert_eq!(get(a, "/app.js", &local(a)).0, 401);
    assert_eq!(get(a, "/remote-login.js", &local(a)).0, 200, "public");
    assert_eq!(get(a, "/manifest.webmanifest", &local(a)).0, 200, "public");
    assert_eq!(get(a, "/session", &local(a)).0, 401);
    // proxy traces on a local Host
    assert_eq!(get(a, "/", &format!("{}X-Forwarded-For: 100.64.0.9\r\n", local(a))).0, 403);
    // Tailscale access is gone (plan 261207 §4.2): what Serve sent is refused, and so is any
    // Tailscale header on this PC's own Host
    assert_eq!(get(a, "/", &old_serve()).0, 403);
    assert_eq!(get(a, "/", &format!("Host: {TS}\r\n")).0, 403);
    assert_eq!(get(a, "/", &format!("{}Tailscale-User-Login: {ME}\r\n", local(a))).0, 403);
    assert_eq!(get(a, "/remote-login.js", &old_serve()).0, 403, "not even the public files");
    let body = json!({"token": fx.token}).to_string();
    let (st, head, _) = http(a, &format!(
        "POST /auth HTTP/1.1\r\n{}Origin: https://{TS}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        old_serve(),
        body.len()
    ));
    assert_eq!(st, 403, "the right token over the old path: no session");
    assert!(!head.to_ascii_lowercase().contains("set-cookie"), "{head}");
    // sessions are bound to their path
    let sid = login(&fx, &local(a), &format!("http://127.0.0.1:{}", a.port()));
    let cookie = format!("Cookie: ab_remote={sid}\r\n");
    assert_eq!(get(a, "/app.js", &format!("{}{cookie}", local(a))).0, 200);
    assert_eq!(get(a, "/session", &format!("{}{cookie}", local(a))).0, 204);
    assert_eq!(get(a, "/app.js", &format!("{}{cookie}", old_serve())).0, 403, "a session never opens the old path");
    let (st, _, body) = get(a, "/", &format!("{}{cookie}", local(a)));
    assert_eq!(st, 200);
    assert!(body.contains("app.js") && !body.to_ascii_lowercase().contains("http-equiv=\"content-security-policy\""));
}

#[test]
fn auth_needs_same_origin_and_the_token() {
    let fx = fixture();
    let a = fx.addr;
    let post = |origin: Option<&str>, token: &str| {
        let body = json!({"token": token}).to_string();
        let o = origin.map(|o| format!("Origin: {o}\r\n")).unwrap_or_default();
        http(a, &format!("POST /auth HTTP/1.1\r\n{}{o}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", local(a), body.len())).0
    };
    let me = format!("http://127.0.0.1:{}", a.port());
    assert_eq!(post(None, &fx.token), 403);
    assert_eq!(post(Some("http://evil.com"), &fx.token), 403);
    assert_eq!(post(Some(&me), "wrong"), 401);
    assert_eq!(post(Some(&me), &fx.token), 204);
    for _ in 0..10 {
        post(Some(&me), "wrong");
    }
    assert_eq!(post(Some(&me), &fx.token), 429, "limited even with the right token");
}

#[test]
fn security_headers_and_no_control_routes() {
    let fx = fixture();
    let a = fx.addr;
    let sid = login(&fx, &local(a), &format!("http://127.0.0.1:{}", a.port()));
    let h = format!("{}Cookie: ab_remote={sid}\r\n", local(a));
    let (_, head, _) = get(a, "/", &h);
    let lower = head.to_ascii_lowercase();
    for needle in ["content-security-policy: default-src 'self'", "x-content-type-options: nosniff", "cache-control: no-store", "x-frame-options: deny"] {
        assert!(lower.contains(needle), "{needle} missing in {head}");
    }
    assert!(!lower.contains("access-control-allow-origin"));
    // refusals carry the same headers: the guard's 403, a 401, a 404
    for (path, hdrs, want) in [("/", "Host: evil.com\r\n".to_string(), 403), ("/app.js", local(a), 401), ("/nope.js", h.clone(), 404)] {
        let (st, head, _) = get(a, path, &hdrs);
        assert_eq!(st, want, "{path}");
        let lower = head.to_ascii_lowercase();
        for needle in ["content-security-policy: default-src 'self'", "x-content-type-options: nosniff", "cache-control: no-store", "x-frame-options: deny", "referrer-policy: no-referrer"] {
            assert!(lower.contains(needle), "{needle} missing in the {want} answer: {head}");
        }
    }
    assert_eq!(get(a, "/mcp", &h).0, 404);
    assert_eq!(get(a, "/hook/Stop", &h).0, 404);
    assert_eq!(http(a, &format!("POST /mcp HTTP/1.1\r\n{h}Content-Length: 0\r\nConnection: close\r\n\r\n")).0, 404);
    // traversal: our path check answers 404; hyper may refuse a malformed request line with 400
    for p in ["/../Cargo.toml", "/%2e%2e/Cargo.toml", "/icons/../app.js", "/vendor\\..\\..\\Cargo.toml"] {
        assert!(matches!(get(a, p, &h).0, 400 | 404), "{p}");
    }
}

#[test]
fn websocket_upgrade_matrix() {
    let fx = fixture();
    let a = fx.addr;
    let me = format!("http://127.0.0.1:{}", a.port());
    let sid = login(&fx, &local(a), &me);
    let ck = format!("Cookie: ab_remote={sid}\r\n");
    assert_eq!(ws_upgrade(a, &format!("{}{ck}", local(a))), 403, "no Origin");
    assert_eq!(ws_upgrade(a, &format!("{}{ck}Origin: http://evil.com\r\n", local(a))), 403);
    assert_eq!(ws_upgrade(a, &format!("{}Origin: {me}\r\n", local(a))), 401, "no session");
    assert_eq!(ws_upgrade(a, &format!("{}{ck}Origin: {me}\r\n", local(a))), 101);
    // the old Tailscale path never upgrades, even with a valid session cookie (plan 261207)
    assert_eq!(ws_upgrade(a, &format!("{}{ck}Origin: https://{TS}\r\n", old_serve())), 403);
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(fx: &Fx) -> Ws {
    let me = format!("http://127.0.0.1:{}", fx.addr.port());
    let sid = login(fx, &local(fx.addr), &me);
    let mut req = format!("ws://127.0.0.1:{}/ws", fx.addr.port()).into_client_request().unwrap();
    req.headers_mut().insert("Origin", me.parse().unwrap());
    req.headers_mut().insert("Cookie", format!("ab_remote={sid}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let hello: Value = serde_json::from_str(&next_text(&mut ws).await).unwrap();
    assert_eq!(hello["t"], "hello");
    ws
}

async fn next_text(ws: &mut Ws) -> String {
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("timeout").expect("closed").unwrap() {
            Message::Text(t) => return t.to_string(),
            Message::Ping(_) | Message::Pong(_) => continue,
            m => panic!("expected text, got {m:?}"),
        }
    }
}

async fn call(ws: &mut Ws, id: u32, cmd: &str, args: Value) -> Value {
    call_seen(ws, id, cmd, args).await.0
}

/// The reply, plus every other text message that arrived before it (an event a call causes is
/// queued while the command runs — before its reply, as with Tauri's emit-then-return).
async fn call_seen(ws: &mut Ws, id: u32, cmd: &str, args: Value) -> (Value, Vec<Value>) {
    ws.send(Message::Text(json!({"t": "call", "id": id, "cmd": cmd, "args": args}).to_string().into())).await.unwrap();
    let mut seen = Vec::new();
    loop {
        let v: Value = serde_json::from_str(&next_text(ws).await).unwrap();
        if v["t"] == "reply" && v["id"] == id {
            return (v, seen);
        }
        seen.push(v);
    }
}

fn is_focus_hold(v: &Value) -> bool {
    v["t"] == "event" && v["name"] == "focus-changed" && v["payload"]["mode"] == "hold"
}

#[test]
fn calls_denials_and_events_reach_every_client() {
    let fx = fixture();
    fx.rt.block_on(async {
        let mut a = connect(&fx).await;
        let mut b = connect(&fx).await;
        let snap = call(&mut a, 1, "ws_snapshot", json!({})).await;
        assert_eq!(snap["ok"], true);
        assert!(snap["value"]["version"].is_u64());
        // plan 261204: 「앱 시작 때 원격 켜기」 and turning remote on/off (with its tunnel) are this PC only
        for (i, n) in ["app_exit", "autostart_set", "pty_resize", "doc_open_url", "inbox_add_files", "remote_token", "remote_start_on_set", "remote_set"].iter().enumerate() {
            let r = call(&mut a, 10 + i as u32, n, json!({})).await;
            assert_eq!(r["ok"], false);
            assert_eq!(r["error"], format!("원격에서는 할 수 없는 동작입니다: {n}"));
        }
        let r = call(&mut a, 20, "inbox_get", json!({"id": "x"})).await;
        assert_eq!(r["error"], "알 수 없는 명령입니다: inbox_get");
        // a change from client A reaches A and B (mirror)
        let (r, seen) = call_seen(&mut a, 21, "focus_set", json!({"mode": "hold"})).await;
        assert_eq!(r["ok"], true, "{r}");
        assert!(seen.iter().any(is_focus_hold), "A got focus-changed before its reply: {seen:?}");
        loop {
            let v: Value = serde_json::from_str(&next_text(&mut b).await).unwrap();
            if v["t"] == "event" && v["name"] == "focus-changed" {
                assert!(is_focus_hold(&v), "{v}");
                break;
            }
        }
        // no token anywhere in what the remote saw
        let st = call(&mut b, 22, "ws_snapshot", json!({})).await.to_string();
        assert!(!st.contains(&fx.token));
    });
}

#[test]
fn terminal_attach_input_and_output_for_two_clients() {
    let fx = fixture();
    let spec = SpawnSpec {
        cmd: "cmd.exe".into(),
        args: vec!["/k".into(), "prompt $G".into()],
        env: vec![],
        env_remove: vec![],
        cwd: std::env::current_dir().unwrap(),
        cols: 100,
        rows: 30,
    };
    fx.state.pty.spawn("x1", spec).unwrap();
    fx.rt.block_on(async {
        let mut a = connect(&fx).await;
        let mut b = connect(&fx).await;
        for (ws, id) in [(&mut a, 7u32), (&mut b, 8u32)] {
            ws.send(Message::Text(json!({"t":"call","id":id,"cmd":"pty_attach","args":{"pane":"x1"}}).to_string().into())).await.unwrap();
            let size: Value = serde_json::from_str(&next_text(ws).await).unwrap();
            assert_eq!(size["name"], "pty-size");
            assert_eq!((size["payload"]["cols"].as_u64(), size["payload"]["rows"].as_u64()), (Some(100), Some(30)));
            match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.unwrap().unwrap().unwrap() {
                Message::Binary(bin) => {
                    let f = frames::decode(&bin).unwrap();
                    assert_eq!((f.kind, f.pane.as_str(), f.call), (frames::SNAP, "x1", Some(id)));
                }
                m => panic!("{m:?}"),
            }
        }
        // input from A (IN frame) → reply ok → output reaches both
        a.send(Message::Binary(frames::encode(frames::IN, "x1", Some(99), b"echo remote-marker\r\n").into())).await.unwrap();
        for ws in [&mut a, &mut b] {
            let mut seen = String::new();
            let end = tokio::time::Instant::now() + Duration::from_secs(15);
            while !seen.contains("remote-marker\r\n") || seen.matches("remote-marker").count() < 2 {
                assert!(tokio::time::Instant::now() < end, "output not seen: {seen:?}");
                match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.unwrap().unwrap().unwrap() {
                    Message::Binary(bin) => seen.push_str(&String::from_utf8_lossy(&frames::decode(&bin).unwrap().body)),
                    Message::Text(t) => {
                        let v: Value = serde_json::from_str(&t).unwrap();
                        if v["t"] == "reply" {
                            assert_eq!((v["id"].as_u64(), v["ok"].as_bool()), (Some(99), Some(true)));
                        }
                    }
                    _ => {}
                }
            }
        }
        // bad frame kind from a client closes that connection
        a.send(Message::Binary(frames::out("x1", b"x").into())).await.unwrap();
        let closed = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Ok(m)) = a.next().await {
                if matches!(m, Message::Close(_)) {
                    return true;
                }
            }
            true
        })
        .await
        .unwrap();
        assert!(closed);
    });
    fx.state.pty.kill_all();
}

#[test]
fn turning_off_closes_clients_and_the_port() {
    let fx = fixture();
    fx.rt.block_on(async {
        let mut a = connect(&fx).await;
        assert_eq!(fx.server.status().clients.len(), 1);
        let st = fx.server.stop();
        assert!(!st.on);
        let got_close = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(m) = a.next().await {
                if matches!(m, Ok(Message::Close(_)) | Err(_)) {
                    return true;
                }
            }
            true
        })
        .await
        .unwrap();
        assert!(got_close);
    });
    let mut refused = false;
    for _ in 0..40 {
        if TcpStream::connect_timeout(&fx.addr, Duration::from_millis(200)).is_err() {
            refused = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(refused, "listener still accepting after stop");
}

#[test]
fn start_reads_remote_json_port_and_token_reset_drops_sessions() {
    let fx = fixture();
    fx.server.stop();
    // a free port, written into remote.json, then the real start path
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let dir = fx._keep.2.path();
    // an old file with the removed Tailscale keys (plan 261207 §4.1): the real start path still turns on
    std::fs::write(dir.join("remote.json"), json!({"port": port, "tsHost": TS, "allowedLogins": [ME]}).to_string()).unwrap();
    let st = fx.rt.block_on(fx.server.start(fx.state.clone(), Arc::new(DirAssets(fx.assets.clone()))));
    assert!(st.on && st.error.is_none(), "{:?}", st.error);
    assert_eq!(st.local_url, format!("http://127.0.0.1:{port}"));
    assert!(!serde_json::to_string(&st).unwrap().contains(TS), "nothing of the old keys is shown");
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let me = format!("http://127.0.0.1:{port}");
    let fx2 = Fx { addr, token: fx.server.token().unwrap(), ..fx };
    let sid = login(&fx2, &local(addr), &me);
    let ck = format!("{}Cookie: ab_remote={sid}\r\n", local(addr));
    assert_eq!(get(addr, "/session", &ck).0, 204);
    let new = fx2.server.reset_token().unwrap();
    assert_ne!(new, fx2.token);
    assert_eq!(get(addr, "/session", &ck).0, 401, "old session gone after reset");
    fx2.server.stop();
}

fn two_free_ports() -> (u16, u16) {
    let a = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let b = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    (a.local_addr().unwrap().port(), b.local_addr().unwrap().port())
}

fn refused(addr: SocketAddr) -> bool {
    (0..40).any(|_| {
        let r = TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_err();
        if !r {
            std::thread::sleep(Duration::from_millis(50));
        }
        r
    })
}

/// plan 261204 §4.4: `tunnelPort` opens a second 127.0.0.1 listener. Its connections are
/// 「SSH 터널」 (`via: tunnel`), it refuses every other Host, its sessions are not the main
/// port's, input through it is shown as from it, and both listeners close on stop.
#[test]
fn tunnel_port_listener_is_its_own_path() {
    let fx = fixture();
    fx.server.stop();
    let (port, tport) = two_free_ports();
    let dir = fx._keep.2.path().to_path_buf();
    std::fs::write(dir.join("remote.json"), json!({"port": port, "tunnelPort": tport, "tsHost": TS, "allowedLogins": [ME]}).to_string()).unwrap();
    let st = fx.rt.block_on(fx.server.start(fx.state.clone(), Arc::new(DirAssets(fx.assets.clone()))));
    assert!(st.on && st.error.is_none(), "{:?}", st.error);
    assert_eq!(st.tunnel_url, Some(format!("http://127.0.0.1:{tport}")));
    let main: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let tun: SocketAddr = format!("127.0.0.1:{tport}").parse().unwrap();
    assert_eq!(get(tun, "/session", &local(tun)).0, 401, "the tunnel Host is classified (no session yet)");
    assert_eq!(get(tun, "/session", &format!("Host: localhost:{tport}\r\n")).0, 401);
    assert_eq!(get(tun, "/session", &local(main)).0, 403, "the main port's Host on the tunnel listener");
    assert_eq!(get(tun, "/session", &old_serve()).0, 403, "never Tailscale on the tunnel port");
    assert_eq!(get(tun, "/session", &format!("{}Tailscale-User-Login: {ME}\r\n", local(tun))).0, 403, "nor its header on the tunnel Host");
    assert_eq!(get(main, "/session", &local(tun)).0, 403, "the tunnel Host on the main listener");
    let fxt = Fx { addr: tun, token: fx.server.token().unwrap(), ..fx };
    let sid = login(&fxt, &local(tun), &format!("http://127.0.0.1:{tport}"));
    let ck = |a: SocketAddr| format!("{}Cookie: ab_remote={sid}\r\n", local(a));
    assert_eq!(get(tun, "/session", &ck(tun)).0, 204);
    assert_eq!(get(main, "/session", &ck(main)).0, 401, "a tunnel session is not a local one");
    fxt.rt.block_on(async {
        let mut ws = connect(&fxt).await;
        let st = fxt.server.status();
        assert_eq!(st.clients.len(), 1);
        assert_eq!(serde_json::to_value(&st.clients[0]).unwrap()["via"], "tunnel");
        // a change command through the tunnel: 「원격 입력 중 · SSH 터널」
        let _ = call(&mut ws, 1, "inbox_mark_read", json!({"id": "nope"})).await;
        assert_eq!(serde_json::to_value(fxt.server.status().input_from).unwrap(), json!({"via": "tunnel", "login": null}));
    });
    fxt.server.stop();
    assert!(refused(main) && refused(tun), "both listeners close on stop");
}

/// A tunnel port that cannot open (taken, or equal to `port`) is an error line; the main port
/// serves as before.
#[test]
fn a_bad_tunnel_port_is_an_error_line_and_the_main_port_works() {
    let fx = fixture();
    fx.server.stop();
    let dir = fx._keep.2.path().to_path_buf();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let tport = taken.local_addr().unwrap().port();
    let (port, _) = two_free_ports();
    std::fs::write(dir.join("remote.json"), json!({"port": port, "tunnelPort": tport}).to_string()).unwrap();
    let st = fx.rt.block_on(fx.server.start(fx.state.clone(), Arc::new(DirAssets(fx.assets.clone()))));
    assert!(st.on, "{:?}", st.error);
    assert!(st.error.as_deref().is_some_and(|e| e.contains(&format!("터널 전용 포트 {tport}"))), "{:?}", st.error);
    let main: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    assert_eq!(get(main, "/session", &local(main)).0, 401, "the main port serves");
    fx.server.stop();
    // stop() only signals: the listeners close on the runtime a moment later, so a start on the
    // same port right away can hit os error 10048 — the equal-ports case uses a fresh port
    let (same, _) = two_free_ports();
    std::fs::write(dir.join("remote.json"), json!({"port": same, "tunnelPort": same}).to_string()).unwrap();
    let st = fx.rt.block_on(fx.server.start(fx.state.clone(), Arc::new(DirAssets(fx.assets.clone()))));
    assert!(st.on && st.error.as_deref().is_some_and(|e| e.contains("port 와 달라야")), "{:?}", st.error);
    fx.server.stop();
    drop(taken);
}

/// plan 261204 §4.5: remote terminal input and a remote change command are recorded as when,
/// which pane and from where — the typed text and the command's arguments are nowhere (memory,
/// file, the `remote_input_log` reply).
#[test]
fn input_record_keeps_where_and_who_never_what() {
    const MARK: &str = "MARK-zq81";
    let fx = fixture();
    let log_dir = tempfile::tempdir().unwrap();
    let log_file = log_dir.path().join("input-log.jsonl");
    fx.server.hub().input_log().set_file(log_file.clone());
    let spec = SpawnSpec {
        cmd: "cmd.exe".into(),
        args: vec!["/k".into(), "prompt $G".into()],
        env: vec![],
        env_remove: vec![],
        cwd: std::env::current_dir().unwrap(),
        cols: 100,
        rows: 30,
    };
    fx.state.pty.spawn("x2", spec).unwrap();
    let reply = fx.rt.block_on(async {
        let mut ws = connect(&fx).await;
        for id in [5u32, 6] {
            ws.send(Message::Binary(frames::encode(frames::IN, "x2", Some(id), format!("rem {MARK}\r\n").as_bytes()).into())).await.unwrap();
            loop {
                let v: Value = serde_json::from_str(&next_text(&mut ws).await).unwrap();
                if v["t"] == "reply" && v["id"] == id {
                    assert_eq!(v["ok"], true, "{v}");
                    break;
                }
            }
        }
        let _ = call(&mut ws, 7, "inbox_mark_read", json!({"id": MARK})).await;
        call(&mut ws, 8, "remote_input_log", json!({})).await
    });
    let _ = fx.state.pty.kill("x2");
    assert_eq!(reply["ok"], true, "{reply}");
    let entries = fx.server.hub().input_log().recent();
    let shape: Vec<(String, Option<String>, String, Option<String>, u32)> = entries
        .iter()
        .map(|e| {
            let v = serde_json::to_value(e).unwrap();
            (v["source"].as_str().unwrap().into(), e.pane.clone(), v["kind"].as_str().unwrap().into(), e.command.clone(), e.count)
        })
        .collect();
    assert_eq!(
        shape,
        [("local".into(), None, "command".into(), Some("inbox_mark_read".into()), 1), ("local".into(), Some("x2".into()), "input".into(), None, 2)]
    );
    assert_eq!(reply["value"], serde_json::to_value(&entries).unwrap(), "the remote reply is the same record");
    let file = std::fs::read_to_string(&log_file).unwrap();
    assert_eq!(file.lines().count(), 2, "{file}");
    for (what, text) in [("memory", serde_json::to_string(&entries).unwrap()), ("file", file), ("reply", reply.to_string())] {
        assert!(!text.contains(MARK), "{what} carries input or arguments: {text}");
    }
}

/// POST /upload with a binary body → (status, body text).
fn upload(addr: SocketAddr, headers: &str, body: &[u8]) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let head = format!(
        "POST /upload HTTP/1.1\r\n{headers}Content-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).unwrap();
    let _ = s.write_all(body); // a refused body may be cut off by the server: read the answer anyway
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let status = text.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default())
}

#[test]
fn upload_saves_into_the_issue_folder() {
    let fx = fixture();
    let a = fx.addr;
    // an item of Manager "billing" with a linked issue (same steps as inbox.rs add_files tests)
    let id = fx.state.inbox.post_system("billing", "업로드 시험", vec![], vec![]).unwrap();
    let ws = fx._keep.0.path().join("billing");
    let caller = app_lib::control::Caller {
        pane: "p-billing".into(),
        role: app_lib::roles::Role::Manager,
        tab: "t-billing".into(),
        tab_name: "billing".into(),
        team: None,
        session_name: "billing".into(),
    };
    let (iid, idir) = app_lib::issues::create(&ws, "업로드", chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap()).unwrap();
    fx.state.inbox.link_issue(&caller, &id, &iid, &idir).unwrap();

    let me = format!("http://127.0.0.1:{}", a.port());
    let sid = login(&fx, &local(a), &me);
    let base = format!("{}Cookie: ab_remote={sid}\r\nX-AB-Item: {id}\r\nX-AB-Target: input\r\n", local(a));
    let ok = format!("{base}Origin: {me}\r\n");

    assert_eq!(upload(a, &format!("{base}X-AB-Name: note.md\r\n"), b"x").0, 403, "no Origin");
    let no_session = format!("{}Origin: {me}\r\nX-AB-Item: {id}\r\nX-AB-Target: input\r\nX-AB-Name: note.md\r\n", local(a));
    assert_eq!(upload(a, &no_session, b"x").0, 401);
    for bad in ["..%2Fx", "a%5Cb", "CON", "x%3Aads", "%zz"] {
        let (st, body) = upload(a, &format!("{ok}X-AB-Name: {bad}\r\n"), b"x");
        assert_eq!(st, 400, "{bad}: {body}");
        assert!(body.contains("\"error\""), "{body}");
    }
    assert_eq!(upload(a, &format!("{ok}X-AB-Name: big.bin\r\n"), &vec![0u8; 26_214_401]).0, 413);
    let other = format!("{}Cookie: ab_remote={sid}\r\nOrigin: {me}\r\nX-AB-Item: nope\r\nX-AB-Target: input\r\nX-AB-Name: note.md\r\n", local(a));
    assert_eq!(upload(a, &other, b"x").0, 404);

    let (st, body) = upload(a, &format!("{ok}X-AB-Name: note.md\r\n"), "한글 내용".as_bytes());
    assert_eq!(st, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    let first = std::path::PathBuf::from(v["file"].as_str().unwrap());
    assert_eq!(first, idir.join(app_lib::issues::INPUT_DIR).join("note.md"));
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "한글 내용");
    let (st, body) = upload(a, &format!("{ok}X-AB-Name: note.md\r\n"), b"second");
    assert_eq!(st, 200, "{body}");
    let second: Value = serde_json::from_str(&body).unwrap();
    assert_ne!(second["file"], v["file"], "never overwrites");
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "한글 내용");
}

/// Lead review (11-30): the status listener (C8: emits `remote-status` from `server.status()`)
/// runs from hub calls; `stop` / `reset_token` must not hold `run` while calling the hub.
#[test]
fn status_listener_calling_status_does_not_deadlock() {
    let fx = fixture();
    let s2 = fx.server.clone();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c2 = calls.clone();
    fx.server.hub().set_status_listener(Arc::new(move || {
        let _ = s2.status();
        c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }));
    let within_a_second = |f: Box<dyn FnOnce() + Send>| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            f();
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(1)).is_ok()
    };
    fx.rt.block_on(async {
        let _a = connect(&fx).await; // register → listener → status()
        let s = fx.server.clone();
        assert!(within_a_second(Box::new(move || {
            s.reset_token().unwrap();
        })), "reset_token deadlocked");
        let s = fx.server.clone();
        assert!(within_a_second(Box::new(move || {
            s.stop();
        })), "stop deadlocked");
    });
    assert!(calls.load(std::sync::atomic::Ordering::SeqCst) >= 3, "register, reset, stop");
    assert!(!fx.server.status().on);
}

/// One HTTP/1.1 response read off a kept-alive stream → (status, head); status 0 = the server
/// closed (or reset) the connection before a whole head arrived.
fn read_response(s: &mut TcpStream) -> (u16, String) {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) => head.push(b[0]),
            _ => return (0, String::from_utf8_lossy(&head).into_owned()),
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let status = head.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let len: usize = head
        .lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    let _ = s.read_exact(&mut body);
    (status, head)
}

/// Lead security review (11-30): an HTTP/1 keep-alive connection opened before `stop()` must
/// not serve another request afterwards — the connection is closed, or the guard answers 503.
#[test]
fn keep_alive_connection_is_dead_after_stop() {
    let fx = fixture();
    let mut s = TcpStream::connect(fx.addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let req = format!("GET /remote-login.js HTTP/1.1\r\n{}\r\n", local(fx.addr));
    s.write_all(req.as_bytes()).unwrap();
    assert_eq!(read_response(&mut s).0, 200, "first request on the kept-alive connection");
    fx.server.stop();
    let second = match s.write_all(req.as_bytes()) {
        Err(_) => (0, String::new()),
        Ok(()) => read_response(&mut s),
    };
    eprintln!("keep-alive after stop: status {} (0 = closed)", second.0);
    match second {
        (0, _) => {}
        (503, head) => {
            let lower = head.to_ascii_lowercase();
            assert!(lower.contains("content-security-policy: default-src 'self'") && lower.contains("cache-control: no-store"), "{head}");
        }
        (st, head) => panic!("a stopped server answered {st}: {head}"),
    }
}

/// The guard's `closed` branch, deterministically: what a request that slips in between
/// `stop()` and the listener shutdown sees — 503 with the security headers, no new session.
#[test]
fn closed_server_answers_503_to_everything() {
    let fx = fixture();
    let a = fx.addr;
    fx.server.mark_closed_for_test();
    let me = format!("http://127.0.0.1:{}", a.port());
    let (st, head, body) = get(a, "/remote-login.js", &local(a));
    assert_eq!(st, 503, "{head}");
    assert!(body.contains("원격 접속이 꺼졌습니다"), "{body}");
    let lower = head.to_ascii_lowercase();
    assert!(lower.contains("content-security-policy: default-src 'self'") && lower.contains("x-frame-options: deny"), "{head}");
    let tok = json!({"token": fx.token}).to_string();
    let (st, head, _) = http(a, &format!(
        "POST /auth HTTP/1.1\r\n{}Origin: {me}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{tok}",
        local(a),
        tok.len()
    ));
    assert_eq!(st, 503, "no session is made on a closed server");
    assert!(!head.to_ascii_lowercase().contains("set-cookie"));
    assert_eq!(ws_upgrade(a, &format!("{}Origin: {me}\r\n", local(a))), 503);
    fx.server.stop();
}

/// A client that closes first gets the server's Close back — a finished close handshake, not a
/// dropped socket (which a browser reports as 1006).
#[test]
fn client_close_gets_a_close_reply() {
    let fx = fixture();
    fx.rt.block_on(async {
        let mut a = connect(&fx).await;
        a.close(None).await.unwrap();
        let replied = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match a.next().await {
                    Some(Ok(Message::Close(_))) => return true,
                    Some(Ok(_)) => continue,
                    Some(Err(_)) | None => return false,
                }
            }
        })
        .await
        .expect("timeout");
        assert!(replied, "no Close frame back from the server");
    });
}

// ───────── Slack login-QR notice: which token, when, and that a failure changes nothing ─────────

fn slack_on() -> SlackSettings {
    SlackSettings { enabled: true, holla: r"C:\tools\holla\holla.exe".into(), workspace: "myteam".into(), channel: "D012".into() }
}

#[test]
fn login_notice_plan_carries_the_token_auth_checks_and_skips_once_off() {
    let fx = fixture_with(Some(slack_on()), Some(TUNNEL_PORT));
    let Plan::Send(job) = fx.server.login_notice_plan() else { panic!("{:?}", fx.server.login_notice_plan()) };
    assert_eq!(job.url, format!("http://127.0.0.1:{TUNNEL_PORT}"), "the QR carries the SSH tunnel address (plan 261207 B1)");
    // the plan's token logs in: it is the one /auth compares
    let a = fx.addr;
    let fx = Fx { token: job.token.clone(), ..fx };
    login(&fx, &local(a), &format!("http://127.0.0.1:{}", a.port()));
    // a token reset while on: the next plan carries the new one
    let new = fx.server.reset_token().unwrap();
    let Plan::Send(job2) = fx.server.login_notice_plan() else { panic!() };
    assert_eq!(job2.token, new);
    // turned off right after turning on (before the notice thread asked): nothing to send
    fx.server.stop();
    assert_eq!(fx.server.login_notice_plan(), Plan::Skip);
}

#[test]
fn without_a_slack_block_the_plan_is_skip() {
    let fx = fixture();
    assert_eq!(fx.server.login_notice_plan(), Plan::Skip);
}

#[test]
fn a_failed_slack_notice_leaves_remote_access_on() {
    struct Failing;
    impl Runner for Failing {
        fn run(&self, _: &std::path::Path, _: &[std::ffi::OsString], _: Duration) -> RunOutcome {
            RunOutcome::Exit { code: Some(1), out: "invalid_auth".into() }
        }
    }
    let fx = fixture_with(Some(slack_on()), Some(TUNNEL_PORT));
    let d = tempfile::tempdir().unwrap();
    let n = slack::send(&fx.server.login_notice_plan(), &Failing, d.path(), slack::TIMEOUT).unwrap();
    assert!(!n.ok, "{n:?}");
    let st = fx.server.status();
    assert!(st.on && st.error.is_none(), "{:?}", st.error);
    let json = serde_json::to_string(&st).unwrap();
    assert!(!json.contains(&fx.token) && !json.contains("#t="), "{json}");
    assert_eq!(get(fx.addr, "/remote-login.js", &local(fx.addr)).0, 200, "still serving");
}
