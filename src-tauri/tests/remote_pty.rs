//! RemoteHub over a real PtyManager (cmd.exe): attach has no gap or duplicate, two clients get
//! the same output, and an old generation's exit keeps a respawned pane's subscribers.
use app_lib::pty::{PtyManager, PtySink, SpawnSpec};
use app_lib::remote::frames;
use app_lib::remote::hub::{Outgoing, RemoteHub, Who};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct HubSink {
    hub: Arc<RemoteHub>,
    exits: Mutex<Vec<(String, u64)>>,
}
impl PtySink for HubSink {
    fn output(&self, id: &str, _gen: u64, bytes: &[u8]) {
        self.hub.output(id, bytes); // as AppSink does, under the flush lock
    }
    fn exited(&self, id: &str, gen: u64, _code: i32) {
        self.exits.lock().unwrap().push((id.to_string(), gen));
    }
}

fn spec(cmd: &str, args: &[&str]) -> SpawnSpec {
    SpawnSpec {
        cmd: cmd.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        env: vec![],
        env_remove: vec![],
        cwd: std::env::current_dir().unwrap(),
        cols: 80,
        rows: 24,
    }
}

fn setup() -> (Arc<HubSink>, Arc<RemoteHub>, PtyManager) {
    let hub = Arc::new(RemoteHub::new());
    let sink = Arc::new(HubSink { hub: hub.clone(), exits: Mutex::new(Vec::new()) });
    let pty = PtyManager::new_per_child_job(sink.clone());
    (sink, hub, pty)
}

fn wait_until(mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// Drain a client's queue on a thread until `done` and 300 ms of silence.
fn collect(mut rx: tokio::sync::mpsc::Receiver<Outgoing>, done: impl Fn() -> bool + Send + 'static) -> std::thread::JoinHandle<Vec<Outgoing>> {
    std::thread::spawn(move || {
        let mut v = Vec::new();
        let mut quiet_since = Instant::now();
        loop {
            match rx.try_recv() {
                Ok(m) => {
                    v.push(m);
                    quiet_since = Instant::now();
                }
                Err(_) if done() && quiet_since.elapsed() > Duration::from_millis(300) => return v,
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    })
}

/// SNAP body + every following OUT body of `pane`, checking the order hello → pty-size → SNAP → OUT*.
fn replay(msgs: &[Outgoing], pane: &str, call: u32) -> Vec<u8> {
    let mut it = msgs.iter();
    assert!(matches!(it.next(), Some(Outgoing::Text(t)) if t.contains("\"hello\"")));
    assert!(matches!(it.next(), Some(Outgoing::Text(t)) if t.contains("\"pty-size\"") && t.contains("\"cols\":80")));
    let mut out = match it.next() {
        Some(Outgoing::Binary(b)) => {
            let f = frames::decode(b).unwrap();
            assert_eq!((f.kind, f.pane.as_str(), f.call), (frames::SNAP, pane, Some(call)));
            f.body
        }
        m => panic!("expected SNAP, got {m:?}"),
    };
    for m in it {
        match m {
            Outgoing::Binary(b) => {
                let f = frames::decode(b).unwrap();
                assert_eq!((f.kind, f.pane.as_str()), (frames::OUT, pane));
                out.extend_from_slice(&f.body);
            }
            m => panic!("unexpected {m:?}"),
        }
    }
    out
}

#[test]
fn remote_attach_has_no_gap_or_duplicate_under_concurrent_output() {
    let (sink, hub, pty) = setup();
    pty.spawn("a1", spec("cmd.exe", &["/c", "for /L %i in (1,1,6000) do @echo line-%i-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"])).unwrap();
    assert!(wait_until(|| !pty.snapshot("a1").is_empty()));
    let reg = hub.register(Who::local()).unwrap();
    hub.attach(&pty, reg.id, "a1", 42).unwrap();
    let s2 = sink.clone();
    let msgs = collect(reg.rx, move || !s2.exits.lock().unwrap().is_empty()).join().unwrap();
    let got = replay(&msgs, "a1", 42);
    assert!(got.len() < 1_048_576, "ring must not wrap for this comparison");
    assert_eq!(got, pty.snapshot("a1"));
}

#[test]
fn two_clients_get_the_same_output() {
    let (sink, hub, pty) = setup();
    pty.spawn("b1", spec("cmd.exe", &["/c", "echo one & ping -n 2 127.0.0.1 >nul & echo two-marker"])).unwrap();
    assert!(wait_until(|| pty.size("b1").is_some()));
    let (ra, rb) = (hub.register(Who::local()).unwrap(), hub.register(Who::local()).unwrap());
    hub.attach(&pty, ra.id, "b1", 1).unwrap();
    hub.attach(&pty, rb.id, "b1", 2).unwrap();
    let (s1, s2) = (sink.clone(), sink.clone());
    let ha = collect(ra.rx, move || !s1.exits.lock().unwrap().is_empty());
    let hb = collect(rb.rx, move || !s2.exits.lock().unwrap().is_empty());
    let a = replay(&ha.join().unwrap(), "b1", 1);
    let b = replay(&hb.join().unwrap(), "b1", 2);
    assert_eq!(a, pty.snapshot("b1"));
    assert_eq!(b, pty.snapshot("b1"));
    assert!(String::from_utf8_lossy(&a).contains("two-marker"));
}

#[test]
fn old_generation_exit_keeps_respawned_subscribers() {
    let (sink, hub, pty) = setup();
    let g1 = pty.spawn("c", spec("cmd.exe", &["/c", "exit 0"])).unwrap();
    assert!(wait_until(|| sink.exits.lock().unwrap().iter().any(|(_, g)| *g == g1)));
    let _g2 = pty.spawn("c", spec("cmd.exe", &["/c", "ping -n 3 127.0.0.1 >nul & echo gen2-marker"])).unwrap();
    let reg = hub.register(Who::local()).unwrap();
    assert!(wait_until(|| pty.size("c").is_some()));
    hub.attach(&pty, reg.id, "c", 5).unwrap();
    hub.drop_pane_if_current("c", g1, &pty); // late exit of gen 1: must not drop gen 2's subscriber
    let s = sink.clone();
    let msgs = collect(reg.rx, move || s.exits.lock().unwrap().len() >= 2).join().unwrap();
    assert!(String::from_utf8_lossy(&replay(&msgs, "c", 5)).contains("gen2-marker"));
}

#[test]
fn attach_to_unknown_pane_fails_with_the_tauri_message() {
    let (_sink, hub, pty) = setup();
    let reg = hub.register(Who::local()).unwrap();
    assert_eq!(hub.attach(&pty, reg.id, "nope", 1).unwrap_err(), "프로세스가 없는 창입니다: nope");
}
