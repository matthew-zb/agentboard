//! Remote clients and fan-out (spec §6.4, §8).
//!
//! Lock rules (the remote design depends on them):
//! - One lock, `inner`. Order: `flush_lock -> hub` (`output` and `attach` run under a pane's
//!   PTY flush lock) and `hub -> panes` (only `drop_pane_if_current`, which reads
//!   `PtyManager::current_gen` under it). Nothing takes hub while holding panes, and hub takes
//!   no other app lock.
//! - No socket IO under the lock: each client has a bounded queue (`QUEUE_CAP`) filled with
//!   `try_send`; a full or closed queue kicks only that client (its connection loop is woken
//!   through `kill`), never waits.
//! - The status listener (`notify_status`) is called only outside the lock, and never from
//!   `output`/`event`/`attach`/`send`/`drop_pane*` — those run under app locks (flush lock, Ui).
//!   A kick inside them is reported later by the connection loop's `unregister`.
use super::frames;
use crate::pty::PtyManager;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};

pub const MAX_CLIENTS: usize = 8;
pub const QUEUE_CAP: usize = 4096;
pub const PTY_SIZE: &str = "pty-size";
pub const PTY_EXIT: &str = "pty-exit";
pub const KICK_CODE: u16 = 1013;
pub const KICK_REASON: &str = "원격 화면이 따라오지 못해 연결을 끊었습니다";
const GONE: &str = "원격 연결이 끊겼습니다";
const INPUT_EMIT_EVERY: Duration = Duration::from_secs(1);

pub type ClientId = u64;
pub type StatusFn = Arc<dyn Fn() + Send + Sync>;

/// Where a client or an input came from (JSON `"app"` | `"local"` | `"tunnel"`): this PC's app
/// window, a browser on this PC (127.0.0.1) or the tunnel port (「SSH 터널」, plan 261204 §4.4).
/// Tailscale (`"tailnet"`) was removed (plan 261207); nothing here reads an old value back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    App,
    Local,
    Tunnel,
}

/// A client's or an input's origin as this PC shows it. `login` came only from Tailscale and is
/// always `None` now (kept so the JSON keeps its shape).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Who {
    pub via: Source,
    pub login: Option<String>,
}

impl Who {
    pub fn local() -> Self {
        Who { via: Source::Local, login: None }
    }
    pub fn tunnel() -> Self {
        Who { via: Source::Tunnel, login: None }
    }
}

#[derive(Debug)]
pub enum Outgoing {
    Text(String),
    Binary(Vec<u8>),
    Close(u16, String),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub id: ClientId,
    pub login: Option<String>,
    pub since: String,
    pub via: Source,
}

#[derive(Serialize)]
pub struct PtySize<'a> {
    pub pane: &'a str,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Serialize)]
struct EventMsg<'a, T: ?Sized> {
    t: &'static str,
    name: &'a str,
    payload: &'a T,
}

pub fn event_text<T: Serialize + ?Sized>(name: &str, payload: &T) -> String {
    serde_json::to_string(&EventMsg { t: "event", name, payload }).expect("event serialize")
}

pub fn now_rfc3339() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

pub struct Registration {
    pub id: ClientId,
    pub rx: mpsc::Receiver<Outgoing>,
    pub kill: Arc<Notify>,
}

struct Client {
    info: ClientInfo,
    tx: mpsc::Sender<Outgoing>,
    kill: Arc<Notify>,
}

#[derive(Default)]
struct Inner {
    clients: HashMap<ClientId, Client>,
    subs: HashMap<String, BTreeSet<ClientId>>,
    input_at: Option<String>,
    /// Where the last remote input came from (「원격 입력 중 · SSH 터널」).
    input_from: Option<Who>,
    input_emitted: Option<Instant>,
}

pub struct RemoteHub {
    inner: Mutex<Inner>,
    count: AtomicUsize,
    next: AtomicU64,
    instance: String,
    listener: Mutex<Option<StatusFn>>,
    /// Who typed where (plan 261204 §4.5) — the app window's input too, so it lives here.
    input_log: super::inputlog::InputLog,
}

impl Default for RemoteHub {
    fn default() -> Self {
        Self::new()
    }
}

fn remove(g: &mut Inner, id: ClientId) -> Option<Client> {
    for s in g.subs.values_mut() {
        s.remove(&id);
    }
    g.subs.retain(|_, s| !s.is_empty());
    g.clients.remove(&id)
}

impl RemoteHub {
    pub fn new() -> Self {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).expect("OS random source");
        RemoteHub {
            inner: Mutex::new(Inner::default()),
            count: AtomicUsize::new(0),
            next: AtomicU64::new(1),
            instance: b.iter().map(|x| format!("{x:02x}")).collect(),
            listener: Mutex::new(None),
            input_log: super::inputlog::InputLog::new(),
        }
    }

    /// Random per app run: a client seeing another value after a reconnect reloads (spec §6.5).
    pub fn instance(&self) -> &str {
        &self.instance
    }

    pub fn input_log(&self) -> &super::inputlog::InputLog {
        &self.input_log
    }

    pub fn set_status_listener(&self, f: StatusFn) {
        *self.listener.lock().unwrap() = Some(f);
    }

    /// Call the status listener (outside every lock): clients came or went, input arrived, or —
    /// from the tunnel's watcher — the tunnel program ended by itself.
    pub fn notify_status(&self) {
        let f = self.listener.lock().unwrap().clone();
        if let Some(f) = f {
            f();
        }
    }

    fn recount(&self, g: &Inner) {
        self.count.store(g.clients.len(), Ordering::Release);
    }

    /// try_send to one client; a full or closed queue kicks it.
    fn push(&self, g: &mut Inner, id: ClientId, msg: Outgoing) -> bool {
        let Some(c) = g.clients.get(&id) else { return false };
        if c.tx.try_send(msg).is_ok() {
            return true;
        }
        if let Some(c) = remove(g, id) {
            c.kill.notify_one();
        }
        self.recount(g);
        false
    }

    /// A new client; its queue starts with `hello`.
    pub fn register(&self, who: Who) -> Result<Registration, String> {
        let Who { via, login } = who;
        let reg = {
            let mut g = self.inner.lock().unwrap();
            if g.clients.len() >= MAX_CLIENTS {
                return Err("원격 접속이 너무 많습니다".into());
            }
            let id = self.next.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = mpsc::channel(QUEUE_CAP);
            let kill = Arc::new(Notify::new());
            let hello = serde_json::json!({"t": "hello", "instance": self.instance, "login": login}).to_string();
            let _ = tx.try_send(Outgoing::Text(hello)); // empty queue
            g.clients.insert(id, Client { info: ClientInfo { id, login, since: now_rfc3339(), via }, tx, kill: kill.clone() });
            self.recount(&g);
            Registration { id, rx, kill }
        };
        self.notify_status();
        Ok(reg)
    }

    /// The connection ended (idempotent; also after a kick or `close_all`).
    pub fn unregister(&self, id: ClientId) {
        {
            let mut g = self.inner.lock().unwrap();
            remove(&mut g, id);
            self.recount(&g);
        }
        self.notify_status();
    }

    pub fn client_count(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }

    pub fn clients(&self) -> Vec<ClientInfo> {
        let g = self.inner.lock().unwrap();
        let mut v: Vec<ClientInfo> = g.clients.values().map(|c| c.info.clone()).collect();
        v.sort_by_key(|c| c.id);
        v
    }

    pub fn input_at(&self) -> Option<String> {
        self.inner.lock().unwrap().input_at.clone()
    }

    pub fn input_from(&self) -> Option<Who> {
        self.inner.lock().unwrap().input_from.clone()
    }

    pub fn send(&self, id: ClientId, msg: Outgoing) -> bool {
        let mut g = self.inner.lock().unwrap();
        self.push(&mut g, id, msg)
    }

    /// Every client gets the event (serialized once). Nothing at all without clients.
    pub fn event<T: Serialize + ?Sized>(&self, name: &str, payload: &T) {
        if self.client_count() == 0 {
            return;
        }
        let text = event_text(name, payload);
        let mut g = self.inner.lock().unwrap();
        let ids: Vec<ClientId> = g.clients.keys().copied().collect();
        for id in ids {
            self.push(&mut g, id, Outgoing::Text(text.clone()));
        }
    }

    /// PTY output of `pane` — called by the sink under the pane's flush lock.
    pub fn output(&self, pane: &str, bytes: &[u8]) {
        if self.client_count() == 0 {
            return;
        }
        let mut g = self.inner.lock().unwrap();
        let ids: Vec<ClientId> = match g.subs.get(pane) {
            Some(s) => s.iter().copied().collect(),
            None => return,
        };
        let frame = frames::out(pane, bytes);
        for id in ids {
            self.push(&mut g, id, Outgoing::Binary(frame.clone()));
        }
    }

    /// Spec §6.4: under the pane's flush lock, subscribe `client` and queue `pty-size` then the
    /// snapshot (SNAP with `call`) — so no byte is lost or doubled, and SNAP precedes every OUT.
    pub fn attach(&self, pty: &PtyManager, client: ClientId, pane: &str, call: u32) -> Result<(), String> {
        let missing = || format!("프로세스가 없는 창입니다: {pane}");
        let (cols, rows) = pty.size(pane).ok_or_else(missing)?;
        let mut res: Result<(), String> = Err(missing());
        let known = pty.attach_with(pane, |snap| {
            let mut g = self.inner.lock().unwrap();
            if !g.clients.contains_key(&client) {
                res = Err(GONE.into());
                return;
            }
            g.subs.entry(pane.to_string()).or_default().insert(client);
            let size = event_text(PTY_SIZE, &PtySize { pane, cols, rows });
            let ok = self.push(&mut g, client, Outgoing::Text(size))
                && self.push(&mut g, client, Outgoing::Binary(frames::snap(pane, call, &snap)));
            res = if ok { Ok(()) } else { Err(GONE.into()) };
        });
        if !known {
            return Err(missing());
        }
        res
    }

    /// The pane left the model (`Ui::drop_channel`).
    pub fn drop_pane(&self, pane: &str) {
        self.inner.lock().unwrap().subs.remove(pane);
    }

    /// The pane's process `gen` exited: drop its subscribers only if `gen` is still current
    /// (same rule as `ChannelMap::remove_if_current` — a respawn keeps its new subscribers).
    pub fn drop_pane_if_current(&self, pane: &str, gen: u64, pty: &PtyManager) {
        let mut g = self.inner.lock().unwrap();
        if pty.current_gen(pane) == Some(gen) {
            g.subs.remove(pane);
        }
    }

    /// Remote turned off / token changed: every client gets `Close` and is forgotten.
    pub fn close_all(&self, code: u16, reason: &str) {
        {
            let mut g = self.inner.lock().unwrap();
            for (_, c) in g.clients.drain() {
                if c.tx.try_send(Outgoing::Close(code, reason.to_string())).is_err() {
                    c.kill.notify_one();
                }
            }
            g.subs.clear();
            self.recount(&g);
        }
        self.notify_status();
    }

    /// A remote 「변경」 action arrived (spec §9.2): remembered; the listener at most once a second.
    pub fn note_input(&self, who: &Who) {
        let due = {
            let mut g = self.inner.lock().unwrap();
            g.input_at = Some(now_rfc3339());
            g.input_from = Some(who.clone());
            let now = Instant::now();
            let due = g.input_emitted.is_none_or(|t| now.duration_since(t) >= INPUT_EMIT_EVERY);
            if due {
                g.input_emitted = Some(now);
            }
            due
        };
        if due {
            self.notify_status();
        }
    }

    #[cfg(test)]
    pub(crate) fn subscribe_for_test(&self, id: ClientId, pane: &str) {
        self.inner.lock().unwrap().subs.entry(pane.to_string()).or_default().insert(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn texts(rx: &mut mpsc::Receiver<Outgoing>) -> Vec<String> {
        let mut v = Vec::new();
        while let Ok(m) = rx.try_recv() {
            if let Outgoing::Text(t) = m {
                v.push(t);
            }
        }
        v
    }

    #[test]
    fn hello_first_then_events_to_every_client() {
        let hub = RemoteHub::new();
        let mut a = hub.register(Who::local()).unwrap();
        let mut b = hub.register(Who::tunnel()).unwrap();
        hub.event("inbox-changed", &serde_json::json!({"version": 3}));
        let ta = texts(&mut a.rx);
        assert!(ta[0].contains("\"t\":\"hello\"") && ta[0].contains(hub.instance()), "{ta:?}");
        assert_eq!(ta[1], r#"{"t":"event","name":"inbox-changed","payload":{"version":3}}"#);
        let tb = texts(&mut b.rx);
        assert!(tb[0].contains("\"login\":null"), "{tb:?}");
        let vias: Vec<(Source, Option<String>)> = hub.clients().into_iter().map(|c| (c.via, c.login)).collect();
        assert!(vias.contains(&(Source::Local, None)) && vias.contains(&(Source::Tunnel, None)), "{vias:?}");
        assert_eq!(serde_json::to_value(Source::Tunnel).unwrap(), "tunnel");
        assert_eq!(serde_json::to_value(Source::Local).unwrap(), "local");
        assert_eq!(serde_json::to_value(Source::App).unwrap(), "app");
        assert_eq!(tb[1], ta[1]);
    }

    #[test]
    fn no_clients_means_nothing_happens() {
        let hub = RemoteHub::new();
        hub.event("x", &1);
        hub.output("p1", b"abc");
        assert_eq!(hub.client_count(), 0);
    }

    #[test]
    fn output_goes_only_to_subscribers() {
        let hub = RemoteHub::new();
        let mut a = hub.register(Who::local()).unwrap();
        let mut b = hub.register(Who::local()).unwrap();
        texts(&mut a.rx); // hello
        texts(&mut b.rx);
        hub.subscribe_for_test(a.id, "p1");
        hub.output("p1", b"hi");
        hub.output("p2", b"nobody");
        match a.rx.try_recv().unwrap() {
            Outgoing::Binary(f) => assert_eq!(f, frames::out("p1", b"hi")),
            m => panic!("{m:?}"),
        }
        assert!(a.rx.try_recv().is_err(), "p2 has no subscriber");
        assert!(b.rx.try_recv().is_err(), "b is not subscribed to p1");
    }

    #[test]
    fn full_queue_kicks_only_that_client() {
        let hub = RemoteHub::new();
        let slow = hub.register(Who::local()).unwrap();
        let mut fast = hub.register(Who::local()).unwrap();
        for i in 0..QUEUE_CAP + 10 {
            hub.event("e", &i);
            texts(&mut fast.rx);
        }
        assert_eq!(hub.client_count(), 1);
        assert_eq!(hub.clients()[0].id, fast.id);
        assert!(!hub.send(slow.id, Outgoing::Text("x".into())), "kicked client is gone");
    }

    #[test]
    fn client_limit() {
        let hub = RemoteHub::new();
        let keep: Vec<_> = (0..MAX_CLIENTS).map(|_| hub.register(Who::local()).unwrap()).collect();
        assert!(hub.register(Who::local()).is_err());
        hub.unregister(keep[0].id);
        assert!(hub.register(Who::local()).is_ok());
    }

    #[test]
    fn close_all_sends_close_and_forgets_everyone() {
        let hub = RemoteHub::new();
        let mut a = hub.register(Who::local()).unwrap();
        hub.subscribe_for_test(a.id, "p1");
        hub.close_all(1001, "원격 접속이 꺼졌습니다");
        assert_eq!(hub.client_count(), 0);
        texts(&mut a.rx);
        // the Close was the last message; the sender is gone
        assert!(matches!(a.rx.try_recv(), Err(mpsc::error::TryRecvError::Disconnected)));
        hub.output("p1", b"x"); // no subscribers left
    }

    #[test]
    fn status_listener_fires_on_register_unregister_and_throttled_input() {
        let hub = RemoteHub::new();
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        hub.set_status_listener(Arc::new(move || {
            n2.fetch_add(1, Ordering::SeqCst);
        }));
        let a = hub.register(Who::local()).unwrap();
        hub.note_input(&Who::local());
        hub.note_input(&Who::tunnel()); // within 1 s: no second call
        assert!(hub.input_at().is_some());
        assert_eq!(hub.input_from(), Some(Who::tunnel()), "the last input's origin");
        hub.unregister(a.id);
        assert_eq!(n.load(Ordering::SeqCst), 3);
    }
}
