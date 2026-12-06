//! The tunnel (remote.json `tunnel`, plan 261204 §4.2): one program that runs while remote
//! access is on — started after the server, ended before it stops and when the app exits.
//!
//! - Its own job object (KILL_ON_JOB_CLOSE, like envcheck and the Slack notice): closing it —
//!   `stop`, drop, or the app dying (the OS closes the handle) — ends the program and what it
//!   started. In the app the program is also in the app's own job (`winjob.rs`).
//! - Never started beside a copy of the same program started outside the app
//!   (`proctree::pids_of_program`): the start is refused. A process the app did not start is
//!   never ended.
//! - stdout/stderr go to `tunnel.log` next to remote.json, new on every start — never on screen
//!   and never in the app's own log (the program's arguments and output can carry addresses).
//!   The app's log (eprintln) gets the pid and the exit code only; status messages carry no path.
use super::settings::TunnelSpec;
use crate::proctree;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const LOG_FILE: &str = "tunnel.log";
/// How often the watcher looks at the program.
const POLL: Duration = Duration::from_millis(100);

/// Program files that are not a tunnel: a shell or an interpreter would make "the same program
/// is already running" true for every console on this PC (plan 261204 §4.2, lead addition).
const NOT_A_TUNNEL: [&str; 16] = [
    "cmd.exe",
    "powershell.exe",
    "powershell_ise.exe",
    "pwsh.exe",
    "conhost.exe",
    "openconsole.exe",
    "wscript.exe",
    "cscript.exe",
    "mshta.exe",
    "node.exe",
    "python.exe",
    "pythonw.exe",
    "py.exe",
    "bash.exe",
    "sh.exe",
    "wsl.exe",
];

pub const DIRECT: &str = "터널 프로그램을 바로 지정하세요";

/// What 「원격 접속 정보」 shows (JSON `{"state": "running", "pid", "since"}` …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum TunnelStatus {
    /// No `tunnel` in remote.json.
    None,
    /// Set, not running (remote access off).
    Off,
    Running { pid: u32, since: String },
    /// Ended by itself while remote access stayed on; `code` None = no exit code.
    Exited { code: Option<i32>, at: String },
    /// Not started: a bad `tunnel` value, the same program already running, or a spawn failure.
    Error { message: String },
}

/// Called (outside every lock) when the program ends by itself.
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// `(program, start folder)` when `spec` names an absolute `.exe` that exists, is not a shell,
/// an interpreter, a program in the Windows folder or this app, and `cwd` (empty = the program's
/// folder) is an existing absolute folder. Messages carry no path.
pub fn check(spec: &TunnelSpec) -> Result<(PathBuf, PathBuf), String> {
    let exe = PathBuf::from(spec.exe.trim());
    if !exe.is_absolute() {
        return Err(format!("tunnel.exe 가 절대 경로가 아닙니다 — {DIRECT}"));
    }
    let name = exe.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !name.ends_with(".exe") {
        return Err(format!("tunnel.exe 는 .exe 파일이어야 합니다 — {DIRECT}"));
    }
    if !exe.is_file() {
        return Err("tunnel.exe 파일이 없습니다".into());
    }
    let key = proctree::program_key(&exe);
    let in_windows = std::env::var_os("SystemRoot")
        .map(|w| format!("{}\\", proctree::program_key(Path::new(&w)).trim_end_matches('\\')))
        .is_some_and(|w| key.starts_with(&w));
    let is_app = std::env::current_exe().is_ok_and(|me| proctree::program_key(&me) == key);
    if in_windows || is_app || NOT_A_TUNNEL.contains(&name.as_str()) {
        return Err(format!("tunnel.exe 로 셸·스크립트 실행기·Windows 프로그램·이 앱은 쓸 수 없습니다 — {DIRECT}"));
    }
    let cwd = if spec.cwd.trim().is_empty() {
        exe.parent().map(Path::to_path_buf).unwrap_or_default()
    } else {
        PathBuf::from(spec.cwd.trim())
    };
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err("tunnel.cwd 폴더가 없습니다".into());
    }
    Ok((exe, cwd))
}

struct Run {
    gen: u64,
    child: Child,
    #[cfg(windows)]
    job: Option<crate::winjob::JobGuard>,
    since: String,
}

#[derive(Default)]
struct Inner {
    run: Option<Run>,
    /// `Exited` / `Error` until the next start or stop; None = off.
    last: Option<TunnelStatus>,
    gen: u64,
}

/// One tunnel program at a time. Owned by `RemoteServer`.
pub struct Tunnel {
    log: PathBuf,
    inner: Arc<Mutex<Inner>>,
    notify: Arc<Mutex<Option<Notify>>>,
}

impl Tunnel {
    /// `log` = where the program's output goes (`<remote.json folder>/tunnel.log`).
    pub fn new(log: PathBuf) -> Self {
        Tunnel { log, inner: Arc::default(), notify: Arc::default() }
    }

    pub fn set_notify(&self, f: Notify) {
        *self.notify.lock().unwrap() = Some(f);
    }

    /// Start `spec` (a running one is stopped first). Problems become `Error` — never a panic,
    /// never a process ended that this tunnel did not start.
    pub fn start(&self, spec: &TunnelSpec) -> TunnelStatus {
        self.stop();
        let gen = {
            let mut g = self.inner.lock().unwrap();
            g.gen += 1;
            g.gen
        };
        match self.spawn(spec, gen) {
            Ok(run) => {
                let pid = run.child.id();
                eprintln!("[agentboard] tunnel started pid={pid}");
                self.inner.lock().unwrap().run = Some(run);
                let (inner, notify) = (self.inner.clone(), self.notify.clone());
                let _ = std::thread::Builder::new().name("tunnel-watch".into()).spawn(move || watch(inner, notify, gen));
            }
            Err(message) => {
                eprintln!("[agentboard] tunnel not started");
                self.inner.lock().unwrap().last = Some(TunnelStatus::Error { message });
            }
        }
        self.status(true)
    }

    fn spawn(&self, spec: &TunnelSpec, gen: u64) -> Result<Run, String> {
        let (exe, cwd) = check(spec)?;
        let others = proctree::pids_of_program(&exe);
        if !others.is_empty() {
            let pids: Vec<String> = others.iter().map(u32::to_string).collect();
            return Err(format!("같은 프로그램이 이미 돌고 있음 PID {} — 끄고 다시", pids.join(", ")));
        }
        let out = std::fs::File::create(&self.log).map_err(|e| format!("tunnel.log 를 만들 수 없습니다 — {e}"))?;
        let err = out.try_clone().map_err(|e| format!("tunnel.log 를 만들 수 없습니다 — {e}"))?;
        let mut cmd = Command::new(&exe);
        cmd.args(&spec.args).current_dir(&cwd).stdin(Stdio::null()).stdout(out).stderr(err);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd.spawn().map_err(|e| format!("터널 프로그램을 실행할 수 없습니다 — {e}"))?;
        #[cfg(windows)]
        let job = crate::winjob::JobGuard::new().ok().filter(|j| j.assign(child.id()).is_ok());
        Ok(Run {
            gen,
            child,
            #[cfg(windows)]
            job,
            since: super::hub::now_rfc3339(),
        })
    }

    /// End the program (its job closes: it and what it started end) and wait for it. Off after.
    pub fn stop(&self) -> TunnelStatus {
        let run = {
            let mut g = self.inner.lock().unwrap();
            g.last = None;
            g.run.take()
        };
        if let Some(mut r) = run {
            #[cfg(windows)]
            drop(r.job.take());
            let _ = r.child.kill();
            let _ = r.child.wait();
            eprintln!("[agentboard] tunnel stopped pid={}", r.child.id());
        }
        TunnelStatus::Off
    }

    /// `configured` = remote.json has `tunnel` (decides between `None` and `Off`).
    pub fn status(&self, configured: bool) -> TunnelStatus {
        let g = self.inner.lock().unwrap();
        if let Some(r) = &g.run {
            return TunnelStatus::Running { pid: r.child.id(), since: r.since.clone() };
        }
        match &g.last {
            Some(s) => s.clone(),
            None if configured => TunnelStatus::Off,
            None => TunnelStatus::None,
        }
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Until the run `gen` ends by itself (→ `Exited`, notify) or is stopped / replaced (→ quiet).
fn watch(inner: Arc<Mutex<Inner>>, notify: Arc<Mutex<Option<Notify>>>, gen: u64) {
    loop {
        std::thread::sleep(POLL);
        let mut g = inner.lock().unwrap();
        let Some(run) = g.run.as_mut().filter(|r| r.gen == gen) else { return };
        let ended = match run.child.try_wait() {
            Ok(None) => continue,
            Ok(Some(st)) => TunnelStatus::Exited { code: st.code(), at: super::hub::now_rfc3339() },
            Err(e) => TunnelStatus::Error { message: format!("터널 프로그램을 지켜볼 수 없습니다 — {e}") },
        };
        if let TunnelStatus::Exited { code, .. } = &ended {
            eprintln!("[agentboard] tunnel exited code={code:?}");
        }
        g.run = None; // its job closes with it: anything the program left behind ends too
        g.last = Some(ended);
        drop(g);
        let f = notify.lock().unwrap().clone();
        if let Some(f) = f {
            f();
        }
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(exe: &Path) -> TunnelSpec {
        TunnelSpec { exe: exe.to_string_lossy().into_owned(), args: Vec::new(), cwd: String::new() }
    }

    #[test]
    fn check_needs_an_absolute_existing_exe_and_folder() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("tun.exe");
        std::fs::write(&exe, b"x").unwrap();
        assert_eq!(check(&spec(&exe)), Ok((exe.clone(), d.path().to_path_buf())), "empty cwd = the program's folder");
        let rel = TunnelSpec { exe: "tun.exe".into(), ..spec(&exe) };
        assert!(check(&rel).unwrap_err().contains("절대 경로"));
        assert!(check(&spec(&d.path().join("nope.exe"))).unwrap_err().contains("파일이 없습니다"));
        let bat = d.path().join("run.cmd");
        std::fs::write(&bat, b"x").unwrap();
        assert!(check(&spec(&bat)).unwrap_err().contains(".exe"));
        let sub = d.path().join("cfg");
        std::fs::create_dir(&sub).unwrap();
        let with_cwd = TunnelSpec { cwd: sub.to_string_lossy().into_owned(), ..spec(&exe) };
        assert_eq!(check(&with_cwd).unwrap().1, sub);
        let bad_cwd = TunnelSpec { cwd: d.path().join("missing").to_string_lossy().into_owned(), ..spec(&exe) };
        assert!(check(&bad_cwd).unwrap_err().contains("cwd"));
        let rel_cwd = TunnelSpec { cwd: "cfg".into(), ..spec(&exe) };
        assert!(check(&rel_cwd).unwrap_err().contains("cwd"));
        // no message names a path
        for m in [check(&rel).unwrap_err(), check(&bad_cwd).unwrap_err(), check(&spec(&d.path().join("nope.exe"))).unwrap_err()] {
            assert!(!m.contains(":\\") && !m.contains(":/"), "{m}");
        }
    }

    /// A shell, an interpreter, anything in the Windows folder or this app is refused: "the same
    /// program is already running" would be true for every console, and none of them is a tunnel.
    #[test]
    fn check_refuses_shells_windows_programs_and_the_app() {
        let d = tempfile::tempdir().unwrap();
        for n in ["cmd.exe", "PowerShell.exe", "pwsh.exe", "node.exe", "python.exe", "wsl.exe"] {
            let f = d.path().join(n);
            std::fs::write(&f, b"x").unwrap();
            let e = check(&spec(&f)).unwrap_err();
            assert!(e.contains(DIRECT), "{n}: {e}");
        }
        let me = std::env::current_exe().unwrap();
        assert!(check(&spec(&me)).unwrap_err().contains(DIRECT), "this app (here: the test binary)");
        if let Some(w) = std::env::var_os("SystemRoot") {
            let ping = Path::new(&w).join("System32").join("PING.EXE");
            if ping.is_file() {
                assert!(check(&spec(&ping)).unwrap_err().contains(DIRECT));
            }
        }
    }

    #[test]
    fn status_without_a_run_is_none_or_off_and_errors_stay_until_stop() {
        let d = tempfile::tempdir().unwrap();
        let t = Tunnel::new(d.path().join(LOG_FILE));
        assert_eq!(t.status(false), TunnelStatus::None);
        assert_eq!(t.status(true), TunnelStatus::Off);
        let st = t.start(&spec(&d.path().join("nope.exe")));
        assert_eq!(st, TunnelStatus::Error { message: "tunnel.exe 파일이 없습니다".into() });
        assert_eq!(t.status(true), st, "the error stays while remote access is on");
        assert_eq!(t.stop(), TunnelStatus::Off);
        assert_eq!(t.status(true), TunnelStatus::Off);
        assert!(!d.path().join(LOG_FILE).exists(), "nothing started, no log");
    }

    #[test]
    fn status_json_shape() {
        let j = |s: TunnelStatus| serde_json::to_value(s).unwrap();
        assert_eq!(j(TunnelStatus::None), serde_json::json!({"state": "none"}));
        assert_eq!(j(TunnelStatus::Off), serde_json::json!({"state": "off"}));
        assert_eq!(j(TunnelStatus::Running { pid: 7, since: "t".into() }), serde_json::json!({"state": "running", "pid": 7, "since": "t"}));
        assert_eq!(j(TunnelStatus::Exited { code: None, at: "t".into() }), serde_json::json!({"state": "exited", "code": null, "at": "t"}));
        assert_eq!(j(TunnelStatus::Error { message: "m".into() }), serde_json::json!({"state": "error", "message": "m"}));
    }
}
