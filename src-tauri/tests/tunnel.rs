//! The tunnel program's real process path (`remote/tunnel.rs`, plan 261204 §4.2, §7), with a
//! copy of this test executable as the fake tunnel program — never a real tunnel, never a
//! system program. Copies live under cargo's own temp folder (`CARGO_TARGET_TMPDIR`), one per
//! test, so "the same program is already running" never sees this runner or another test.
//!
//! `harness = false`: `main` is the fake when called as `fake-tunnel …` (cargo never passes
//! that), otherwise it runs the tests below.
//! - `fake-tunnel sleep`: writes its pid to `pid` in its folder, one line to stdout and one to
//!   stderr, then sleeps 60 s
//! - `fake-tunnel exit <n>`: one line to stdout, exits with `n` after 300 ms
//! - `fake-tunnel host <exe>`: an "app" — starts `<exe> fake-tunnel sleep` as its tunnel (folder
//!   = its own), then sleeps 60 s (killed by the test to see the tunnel end with it)
use app_lib::control::StateHost;
use app_lib::proctree;
use app_lib::remote::hub::RemoteHub;
use app_lib::remote::server::{DirAssets, RemoteServer};
use app_lib::remote::settings::TunnelSpec;
use app_lib::remote::tunnel::{Tunnel, TunnelStatus, LOG_FILE};
use app_lib::AppState;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("fake-tunnel") {
        std::process::exit(fake(&args[2..]));
    }
    let filter = args.iter().skip(1).find(|a| !a.starts_with('-')).cloned();
    let tests: &[(&str, fn())] = &[
        ("runs_logs_to_tunnel_log_and_stops", runs_logs_to_tunnel_log_and_stops),
        ("ending_by_itself_is_exited_with_the_code_and_notifies", ending_by_itself_is_exited_with_the_code_and_notifies),
        ("same_program_outside_refuses_and_is_left_running", same_program_outside_refuses_and_is_left_running),
        ("ends_when_its_owner_process_dies", ends_when_its_owner_process_dies),
        ("server_on_starts_the_tunnel_after_it_and_off_ends_it", server_on_starts_the_tunnel_after_it_and_off_ends_it),
        ("no_server_no_tunnel_and_a_bad_tunnel_keeps_the_server", no_server_no_tunnel_and_a_bad_tunnel_keeps_the_server),
    ];
    let (mut passed, mut failed) = (0, 0);
    for (name, f) in tests {
        if filter.as_ref().is_some_and(|w| !name.contains(w.as_str())) {
            continue;
        }
        match std::panic::catch_unwind(f) {
            Ok(()) => {
                println!("test {name} ... ok");
                passed += 1;
            }
            Err(_) => {
                println!("test {name} ... FAILED");
                failed += 1;
            }
        }
    }
    println!("test result: {}. {passed} passed; {failed} failed", if failed == 0 { "ok" } else { "FAILED" });
    if failed > 0 {
        std::process::exit(101);
    }
}

fn fake(args: &[String]) -> i32 {
    let here = std::env::current_dir().unwrap();
    match args.first().map(String::as_str) {
        Some("sleep") => {
            std::fs::write(here.join("pid"), std::process::id().to_string()).unwrap();
            println!("fake tunnel out");
            eprintln!("fake tunnel err");
            let _ = std::io::stdout().flush();
            std::thread::sleep(Duration::from_secs(60));
            0
        }
        Some("exit") => {
            println!("fake tunnel exit");
            std::thread::sleep(Duration::from_millis(300));
            args.get(1).and_then(|n| n.parse().ok()).unwrap_or(1)
        }
        Some("host") => {
            let t = Tunnel::new(here.join(LOG_FILE));
            let st = t.start(&sleep_spec(Path::new(&args[1]), &here));
            std::fs::write(here.join("host-status"), format!("{st:?}")).unwrap();
            std::thread::sleep(Duration::from_secs(60));
            0
        }
        _ => 2,
    }
}

/// A fresh folder under cargo's temp folder with a copy of this executable named `name`.
fn copy_of_me(name: &str) -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let exe = d.path().join(name);
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    (d, exe)
}

fn sleep_spec(exe: &Path, cwd: &Path) -> TunnelSpec {
    TunnelSpec { exe: exe.to_string_lossy().into_owned(), args: vec!["fake-tunnel".into(), "sleep".into()], cwd: cwd.to_string_lossy().into_owned() }
}

fn wait_until(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    f()
}

fn alive(pid: u32) -> bool {
    proctree::creation_time(pid).is_some()
}

fn read_pid(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join("pid")).ok()?.trim().parse().ok()
}

fn runs_logs_to_tunnel_log_and_stops() {
    let (d, exe) = copy_of_me("tun-a.exe");
    let t = Tunnel::new(d.path().join(LOG_FILE));
    let st = t.start(&sleep_spec(&exe, d.path()));
    let TunnelStatus::Running { pid, since } = st else { panic!("{st:?}") };
    assert!(!since.is_empty());
    assert!(wait_until(10, || read_pid(d.path()) == Some(pid)), "the program runs in cwd");
    assert!(wait_until(5, || {
        let log = std::fs::read_to_string(d.path().join(LOG_FILE)).unwrap_or_default();
        log.contains("fake tunnel out") && log.contains("fake tunnel err")
    }));
    assert_eq!(t.status(true), TunnelStatus::Running { pid, since: since.clone() });
    assert_eq!(t.stop(), TunnelStatus::Off);
    assert!(wait_until(5, || !alive(pid)), "stopped program still running");
    assert_eq!(t.status(true), TunnelStatus::Off);
    // a second start: the log is new
    std::fs::write(d.path().join(LOG_FILE), "old line\n").unwrap();
    let TunnelStatus::Running { pid: pid2, .. } = t.start(&sleep_spec(&exe, d.path())) else { panic!() };
    assert!(wait_until(10, || read_pid(d.path()) == Some(pid2)));
    assert!(!std::fs::read_to_string(d.path().join(LOG_FILE)).unwrap().contains("old line"));
    drop(t); // drop stops it too
    assert!(wait_until(5, || !alive(pid2)));
}

fn ending_by_itself_is_exited_with_the_code_and_notifies() {
    let (d, exe) = copy_of_me("tun-b.exe");
    let t = Tunnel::new(d.path().join(LOG_FILE));
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    t.set_notify(Arc::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
    }));
    let spec = TunnelSpec { args: vec!["fake-tunnel".into(), "exit".into(), "3".into()], ..sleep_spec(&exe, d.path()) };
    assert!(matches!(t.start(&spec), TunnelStatus::Running { .. }));
    assert!(wait_until(10, || matches!(t.status(true), TunnelStatus::Exited { code: Some(3), .. })), "{:?}", t.status(true));
    assert!(wait_until(2, || calls.load(Ordering::SeqCst) == 1));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(calls.load(Ordering::SeqCst), 1, "notified once");
    assert_eq!(t.stop(), TunnelStatus::Off, "off and on again clears it");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "a stop is not an end by itself");
}

fn same_program_outside_refuses_and_is_left_running() {
    let (d, exe) = copy_of_me("tun-c.exe");
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let mut other = std::process::Command::new(&exe).args(["fake-tunnel", "sleep"]).current_dir(outside.path()).spawn().unwrap();
    assert!(wait_until(10, || read_pid(outside.path()) == Some(other.id())));
    assert_eq!(proctree::pids_of_program(&exe), vec![other.id()]);
    let t = Tunnel::new(d.path().join(LOG_FILE));
    let st = t.start(&sleep_spec(&exe, d.path()));
    assert_eq!(st, TunnelStatus::Error { message: format!("같은 프로그램이 이미 돌고 있음 PID {} — 끄고 다시", other.id()) });
    assert!(read_pid(d.path()).is_none(), "nothing started");
    std::thread::sleep(Duration::from_millis(300));
    assert!(alive(other.id()), "a process the app did not start is never ended");
    let _ = other.kill();
    let _ = other.wait();
    // gone → the start works
    assert!(matches!(t.start(&sleep_spec(&exe, d.path())), TunnelStatus::Running { .. }));
    t.stop();
}

fn ends_when_its_owner_process_dies() {
    let (host_dir, host) = copy_of_me("app-host.exe");
    let (_d, tun) = copy_of_me("tun-d.exe");
    let mut app = std::process::Command::new(&host)
        .args(["fake-tunnel", "host", &tun.to_string_lossy()])
        .current_dir(host_dir.path())
        .spawn()
        .unwrap();
    assert!(wait_until(15, || read_pid(host_dir.path()).is_some()), "the host's tunnel did not start");
    let pid = read_pid(host_dir.path()).unwrap();
    assert!(alive(pid));
    let _ = app.kill(); // the "app" dies without stopping anything
    let _ = app.wait();
    assert!(wait_until(5, || !alive(pid)), "tunnel {pid} outlived its owner");
}

#[derive(Clone)]
struct NoState;
impl StateHost for NoState {
    fn get(&self) -> Option<&AppState> {
        None
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn write_remote_json(dir: &Path, port: u16, tunnel: &TunnelSpec) {
    let v = serde_json::json!({"port": port, "tunnel": tunnel});
    std::fs::write(dir.join("remote.json"), v.to_string()).unwrap();
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2).build().unwrap()
}

fn server_on_starts_the_tunnel_after_it_and_off_ends_it() {
    let (d, exe) = copy_of_me("tun-e.exe");
    let assets = tempfile::tempdir().unwrap();
    let hub = Arc::new(RemoteHub::new());
    let heard = Arc::new(AtomicUsize::new(0));
    let h = heard.clone();
    hub.set_status_listener(Arc::new(move || {
        h.fetch_add(1, Ordering::SeqCst);
    }));
    let srv = RemoteServer::new(hub, d.path().to_path_buf());
    write_remote_json(d.path(), free_port(), &sleep_spec(&exe, d.path()));
    assert_eq!(srv.status().tunnel, TunnelStatus::Off, "configured, off");
    let rt = rt();
    let st = rt.block_on(srv.turn_on(NoState, Arc::new(DirAssets(assets.path().to_path_buf()))));
    assert!(st.on, "{:?}", st.error);
    let TunnelStatus::Running { pid, .. } = st.tunnel else { panic!("{:?}", st.tunnel) };
    assert!(wait_until(10, || read_pid(d.path()) == Some(pid)));
    // on again: nothing restarts
    let again = rt.block_on(srv.turn_on(NoState, Arc::new(DirAssets(assets.path().to_path_buf()))));
    assert!(matches!(again.tunnel, TunnelStatus::Running { pid: p, .. } if p == pid));
    let off = srv.turn_off();
    assert!(!off.on);
    assert_eq!(off.tunnel, TunnelStatus::Off);
    assert!(wait_until(5, || !alive(pid)));
    // the program ending by itself reaches the status listener (→ this PC's window)
    let ends = TunnelSpec { args: vec!["fake-tunnel".into(), "exit".into(), "4".into()], ..sleep_spec(&exe, d.path()) };
    write_remote_json(d.path(), free_port(), &ends);
    let before = heard.load(Ordering::SeqCst);
    let st = rt.block_on(srv.turn_on(NoState, Arc::new(DirAssets(assets.path().to_path_buf()))));
    assert!(st.on);
    assert!(wait_until(10, || matches!(srv.status().tunnel, TunnelStatus::Exited { code: Some(4), .. })));
    assert!(wait_until(2, || heard.load(Ordering::SeqCst) > before));
    assert!(srv.status().on, "the server stays on");
    srv.turn_off();
}

fn no_server_no_tunnel_and_a_bad_tunnel_keeps_the_server() {
    let (d, exe) = copy_of_me("tun-f.exe");
    let assets = tempfile::tempdir().unwrap();
    let srv = RemoteServer::new(Arc::new(RemoteHub::new()), d.path().to_path_buf());
    let rt = rt();
    // the port is taken: the server does not start, so neither does the tunnel
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    write_remote_json(d.path(), taken.local_addr().unwrap().port(), &sleep_spec(&exe, d.path()));
    let st = rt.block_on(srv.turn_on(NoState, Arc::new(DirAssets(assets.path().to_path_buf()))));
    assert!(!st.on && st.error.is_some());
    assert_eq!(st.tunnel, TunnelStatus::Off);
    std::thread::sleep(Duration::from_millis(300));
    assert!(read_pid(d.path()).is_none(), "no tunnel without the server");
    drop(taken);
    // a bad tunnel: the server is on, the tunnel shows the error
    let bad = TunnelSpec { exe: "relative.exe".into(), args: Vec::new(), cwd: String::new() };
    write_remote_json(d.path(), free_port(), &bad);
    let st = rt.block_on(srv.turn_on(NoState, Arc::new(DirAssets(assets.path().to_path_buf()))));
    assert!(st.on, "{:?}", st.error);
    assert!(matches!(&st.tunnel, TunnelStatus::Error { message } if message.contains("절대 경로")), "{:?}", st.tunnel);
    assert_eq!(srv.turn_off().tunnel, TunnelStatus::Off);
    // no tunnel in remote.json: none
    std::fs::write(d.path().join("remote.json"), format!("{{\"port\": {}}}", free_port())).unwrap();
    let st = rt.block_on(srv.turn_on(NoState, Arc::new(DirAssets(assets.path().to_path_buf()))));
    assert!(st.on);
    assert_eq!(st.tunnel, TunnelStatus::None);
    srv.turn_off();
}
