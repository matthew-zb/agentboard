//! Real-shell check of the §6 prompt tail (plan 261204 창분할_경로열기): a PowerShell started the
//! way the app starts a plain shell pane reports its folder (OSC 7) through the PTY, and the
//! prompt the profile set still shows. Needs pwsh / powershell.exe, so `#[ignore]`:
//! `cargo test --test shell_dir -- --ignored --nocapture`. Runs in a temporary folder with
//! `-NoProfile` (no user profile read or changed).
#![cfg(windows)]
use app_lib::pty::{PtyManager, PtySink, SpawnSpec};
use app_lib::shelldir::{add_tail, dir_of, ShellKind, PWSH_PROMPT};
use app_lib::title::OscReader;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Sink {
    out: Mutex<Vec<u8>>,
}
impl PtySink for Sink {
    fn output(&self, _: &str, _: u64, bytes: &[u8]) {
        self.out.lock().unwrap().extend_from_slice(bytes);
    }
    fn exited(&self, _: &str, _: u64, _: i32) {}
}

/// Folders reported in `bytes` (fed in small chunks, as the PTY reader does).
fn dirs(bytes: &[u8]) -> Vec<PathBuf> {
    let mut r = OscReader::default();
    let mut v = Vec::new();
    for c in bytes.chunks(7) {
        r.feed_with(c, |b| {
            if let Some(d) = dir_of(b) {
                v.push(d);
            }
        });
    }
    v
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().trim_end_matches('\\').eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches('\\'))
}

fn wait_for(sink: &Sink, what: &str, mut f: impl FnMut(&[u8]) -> bool) -> Vec<u8> {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let out = sink.out.lock().unwrap().clone();
        if f(&out) {
            return out;
        }
        if Instant::now() >= end {
            panic!("timed out waiting for {what}; output:\n{}", String::from_utf8_lossy(&out));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Text right after the last OSC 7 / OSC 9;9 of `out` (the prompt the wrapper returned).
fn after_last_report(out: &[u8]) -> String {
    let text = String::from_utf8_lossy(out);
    let start = text.rfind("\x1b]7;").or_else(|| text.rfind("\x1b]9;9;")).expect("a report");
    let rest = &text[start..];
    let end = rest.find("\x1b\\").map(|i| i + 2).or_else(|| rest.find('\x07').map(|i| i + 1)).expect("terminated");
    rest[end..].to_string()
}

/// `pre` runs before the tail (a profile that sets its own prompt); after the `cd`, `then` is typed.
fn run_shell(shell: &Path, pre: Option<&str>, then: Option<&str>) -> (PathBuf, PathBuf, Vec<u8>) {
    let base = tempfile::tempdir().unwrap();
    let sub = base.path().join("한글 폴더 #1 %x");
    std::fs::create_dir_all(&sub).unwrap();
    let mut args = vec!["-NoLogo".to_string(), "-NoProfile".to_string()];
    let mut env = BTreeMap::new();
    add_tail(ShellKind::Pwsh, &mut args, &mut env, &BTreeMap::new(), &BTreeMap::new(), None);
    if let Some(pre) = pre {
        // the profile's prompt first, then the tail (what -NoExit -EncodedCommand sees after a profile)
        let script = format!("{pre}\n{PWSH_PROMPT}");
        *args.last_mut().unwrap() = app_lib::shelldir::encoded_command(&script);
    }
    let sink = Arc::new(Sink::default());
    let pty = PtyManager::new_per_child_job(sink.clone());
    let spec = SpawnSpec {
        cmd: shell.to_path_buf(),
        args,
        env: env.into_iter().collect(),
        env_remove: vec![],
        cwd: base.path().to_path_buf(),
        cols: 200,
        rows: 30,
    };
    pty.spawn("s", spec).expect("spawn");
    let basep = base.path().to_path_buf();
    wait_for(&sink, "the first report", |o| dirs(o).iter().any(|d| same(d, &basep)));
    pty.write("s", format!("Set-Location -LiteralPath '{}'\r", sub.display()).as_bytes()).unwrap();
    let mut out = wait_for(&sink, "the report after cd", |o| dirs(o).iter().any(|d| same(d, &sub)) && after_last_report(o).contains('>'));
    if let Some(then) = then {
        let n = dirs(&out).len();
        pty.write("s", format!("{then}\r").as_bytes()).unwrap();
        out = wait_for(&sink, "the next prompt", |o| dirs(o).len() > n && after_last_report(o).contains('>'));
    }
    pty.write("s", b"exit\r").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    pty.remove("s");
    std::thread::sleep(Duration::from_millis(300));
    (basep, sub, out)
}

fn shells() -> Vec<PathBuf> {
    ["pwsh", "powershell"].iter().filter_map(|s| which::which(s).ok()).collect()
}

#[test]
#[ignore]
fn powershell_reports_its_folder_and_keeps_the_default_prompt() {
    let found = shells();
    assert!(!found.is_empty(), "no PowerShell on this machine");
    for shell in found {
        let (base, sub, out) = run_shell(&shell, None, None);
        let got = dirs(&out);
        eprintln!("{}: reports {:?}", shell.display(), got);
        assert!(same(&got[0], &base), "first report = the start folder: {got:?}");
        assert!(got.iter().any(|d| same(d, &sub)), "Hangul, space, # and % survive: {got:?}");
        let prompt = after_last_report(&out);
        eprintln!("{}: prompt after the report {:?}", shell.display(), prompt.chars().take(80).collect::<String>());
        let want = format!("PS {}>", sub.display());
        assert!(prompt.starts_with(&want) || prompt.contains(&want), "the default prompt follows the report: {prompt:?}");
    }
}

#[test]
#[ignore]
fn cmd_reports_its_folder_with_osc_9_9_and_keeps_its_prompt() {
    let base = tempfile::tempdir().unwrap();
    let sub = base.path().join("한글 폴더 #1");
    std::fs::create_dir_all(&sub).unwrap();
    let mut args = Vec::new();
    let mut env = BTreeMap::new();
    let pane_env = BTreeMap::from([("PROMPT".to_string(), "[$P]$G".to_string())]);
    env.extend(pane_env.clone());
    add_tail(ShellKind::Cmd, &mut args, &mut env, &BTreeMap::new(), &pane_env, None);
    let sink = Arc::new(Sink::default());
    let pty = PtyManager::new_per_child_job(sink.clone());
    let spec = SpawnSpec {
        cmd: which::which("cmd").unwrap(),
        args,
        env: env.into_iter().collect(),
        env_remove: vec![],
        cwd: base.path().to_path_buf(),
        cols: 200,
        rows: 30,
    };
    pty.spawn("c", spec).expect("spawn");
    let basep = base.path().to_path_buf();
    wait_for(&sink, "the first report", |o| dirs(o).iter().any(|d| same(d, &basep)));
    pty.write("c", format!("cd /d \"{}\"\r", sub.display()).as_bytes()).unwrap();
    let out = wait_for(&sink, "the report after cd", |o| dirs(o).iter().any(|d| same(d, &sub)) && after_last_report(o).contains('>'));
    let prompt = after_last_report(&out);
    eprintln!("cmd: reports {:?}, prompt {:?}", dirs(&out), prompt.chars().take(80).collect::<String>());
    assert!(prompt.contains(&format!("[{}]>", sub.display())), "the pane's own prompt follows: {prompt:?}");
    pty.write("c", b"exit\r").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    pty.remove("c");
    std::thread::sleep(Duration::from_millis(300));
}

/// A Git Bash / MSYS bash (not WSL's `bash.exe` in System32 or the Store alias).
fn git_bash() -> Option<PathBuf> {
    which::which_all("bash").ok()?.find(|p| {
        let s = p.to_string_lossy().to_ascii_lowercase();
        !s.contains("system32") && !s.contains("windowsapps")
    })
}

#[test]
#[ignore]
fn git_bash_reports_its_folder_and_keeps_its_prompt_and_status() {
    let bash = git_bash().expect("no Git Bash on this machine");
    let base = tempfile::tempdir().unwrap();
    let sub = base.path().join("한글 폴더 #1 %x");
    std::fs::create_dir_all(&sub).unwrap();
    let mut args = vec!["--noprofile".to_string(), "--norc".to_string(), "-i".to_string()];
    let profile_env = BTreeMap::from([("PROMPT_COMMAND".to_string(), "AB_OWN=ran".to_string())]);
    let mut env = profile_env.clone();
    add_tail(ShellKind::Bash, &mut args, &mut env, &profile_env, &BTreeMap::new(), None);
    // a prompt showing the last status, and the folder to go to (typed as ASCII: `cd "$AB_DIR"`)
    env.insert("PS1".into(), "R[$?] $AB_OWN $ ".into());
    env.insert("AB_DIR".into(), sub.to_string_lossy().into_owned());
    let sink = Arc::new(Sink::default());
    let pty = PtyManager::new_per_child_job(sink.clone());
    let spec = SpawnSpec {
        cmd: bash.clone(),
        args,
        env: env.into_iter().collect(),
        env_remove: vec![],
        cwd: base.path().to_path_buf(),
        cols: 200,
        rows: 30,
    };
    pty.spawn("b", spec).expect("spawn");
    let basep = base.path().to_path_buf();
    wait_for(&sink, "the first report", |o| dirs(o).iter().any(|d| same(d, &basep)));
    pty.write("b", b"cd \"$AB_DIR\"\r").unwrap();
    let out = wait_for(&sink, "the report after cd", |o| dirs(o).iter().any(|d| same(d, &sub)) && after_last_report(o).contains('$'));
    let n = dirs(&out).len();
    pty.write("b", b"false\r").unwrap();
    let out = wait_for(&sink, "the prompt after false", |o| dirs(o).len() > n && after_last_report(o).contains('$'));
    let got = dirs(&out);
    let prompt = after_last_report(&out);
    eprintln!("{}: reports {:?}, prompt {:?}", bash.display(), got, prompt.chars().take(60).collect::<String>());
    assert!(got.iter().any(|d| same(d, &sub)), "Hangul, space, # and % survive: {got:?}");
    assert!(prompt.contains("R[1] ran $"), "the own PROMPT_COMMAND ran after the tail and PS1 sees $? = 1: {prompt:?}");
    assert!(String::from_utf8_lossy(&out).contains("R[0] ran $"), "after the cd: 0");
    pty.write("b", b"exit\r").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    pty.remove("b");
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
#[ignore]
fn powershell_keeps_a_profile_prompt_and_its_last_status() {
    for shell in shells() {
        let pre = r#"function global:prompt { "MY[$?] " + (Get-Location).Path + '> ' }"#;
        // a failing native command last: the profile prompt still sees its $? (False)
        let (_, sub, out) = run_shell(&shell, Some(pre), Some("cmd /c exit 3"));
        let prompt = after_last_report(&out);
        eprintln!("{}: profile prompt after the report {:?}", shell.display(), prompt.chars().take(80).collect::<String>());
        assert!(prompt.contains(&format!("MY[False] {}>", sub.display())), "{prompt:?}");
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains(&format!("MY[True] {}>", sub.display())), "after the cd: True");
    }
}
