//! The Slack notice's real process path (`ProcessRunner`), with this test executable as the
//! fake `holla.exe` — a real `.exe`, started through `Command` with an argument list, like
//! holla. No real holla, no real Slack, no `%APPDATA%`, no real temp root (tempfile folders).
//!
//! `harness = false`: `main` is the fake when called as `slack files upload …` (cargo never
//! passes those arguments), otherwise it runs the tests below. The fake's behaviour is chosen
//! by the `--workspace` value and it writes what it saw next to the `--file` it was given:
//! - `fakeok`: `args.json` (its arguments) and `seen.png` (a copy of the file), exit 0
//! - `fakefail`: `args.json`, then on stderr the QR's own content (a holla that echoes the
//!   login address — worst case for the error text) and a long tail, exit 2
//! - `fakesleep`: appends to `beat` every 50 ms for 60 s (to see the kill)
use app_lib::remote::settings::RemoteSettings;
use app_lib::remote::slack::{self, Plan, ProcessRunner, RunOutcome, Runner, SlackSettings};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 4 && args[1..4] == ["slack", "files", "upload"] {
        std::process::exit(fake_holla(&args[4..]));
    }
    let filter = args.iter().skip(1).find(|a| !a.starts_with('-')).cloned();
    let tests: &[(&str, fn())] = &[
        ("runner_passes_the_argument_list_untouched", runner_passes_the_argument_list_untouched),
        ("runner_reports_exit_code_and_output", runner_reports_exit_code_and_output),
        ("runner_kills_on_timeout", runner_kills_on_timeout),
        ("runner_reports_a_missing_program", runner_reports_a_missing_program),
        ("notice_end_to_end_ok", notice_end_to_end_ok),
        ("notice_end_to_end_failure_hides_token_and_path", notice_end_to_end_failure_hides_token_and_path),
        ("notice_end_to_end_timeout_kills_and_cleans_up", notice_end_to_end_timeout_kills_and_cleans_up),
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

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn fake_holla(args: &[String]) -> i32 {
    let file = PathBuf::from(flag(args, "--file").unwrap_or_default());
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let all: Vec<String> = std::iter::once("slack files upload".to_string()).chain(args.iter().cloned()).collect();
    match flag(args, "--workspace") {
        Some("fakeok") => {
            std::fs::write(dir.join("args.json"), serde_json::to_string(&all).unwrap()).unwrap();
            std::fs::copy(&file, dir.join("seen.png")).unwrap();
            println!("ok");
            0
        }
        Some("fakefail") => {
            std::fs::write(dir.join("args.json"), serde_json::to_string(&all).unwrap()).unwrap();
            let seen = std::fs::read(&file).map(|b| read_qr(&b).join(" ")).unwrap_or_default();
            eprintln!("upload failed: channel_not_found\nwhile sending {seen}\n{}", "x".repeat(2000));
            2
        }
        Some("fakesleep") => {
            use std::io::Write;
            let end = Instant::now() + Duration::from_secs(60);
            while Instant::now() < end {
                let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("beat")).unwrap();
                let _ = f.write_all(b".");
                std::thread::sleep(Duration::from_millis(50));
            }
            0
        }
        _ => 3,
    }
}

/// Decode a grayscale PNG and read the QR codes in it.
fn read_qr(png_bytes: &[u8]) -> Vec<String> {
    let Ok(mut r) = png::Decoder::new(std::io::Cursor::new(png_bytes)).read_info() else { return Vec::new() };
    let mut buf = vec![0; r.output_buffer_size().unwrap_or(0)];
    let Ok(info) = r.next_frame(&mut buf) else { return Vec::new() };
    let (w, h) = (info.width as usize, info.height as usize);
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| buf[y * info.line_size + x]);
    img.detect_grids().iter().filter_map(|g| g.decode().ok()).map(|d| d.1).collect()
}

fn me() -> PathBuf {
    std::env::current_exe().unwrap()
}

fn os(v: &[&str]) -> Vec<OsString> {
    v.iter().map(OsString::from).collect()
}

fn runner_passes_the_argument_list_untouched() {
    let d = tempfile::tempdir().unwrap();
    let png = d.path().join("in.png");
    std::fs::write(&png, b"not really a png").unwrap();
    let png_s = png.to_str().unwrap();
    // characters a shell would act on, quotes, spaces, Hangul: all must arrive as given
    let comment = r#"AgentBoard 원격 접속 켜짐 — http://127.0.0.1:47616 · 12:34 & echo hi | more ^ "q" %PATH%"#;
    let args = ["slack", "files", "upload", "--workspace", "fakeok", "--channel", "#me", "--file", png_s, "--title", "AgentBoard 원격 로그인 QR", "--comment", comment];
    let r = ProcessRunner.run(&me(), &os(&args), Duration::from_secs(20));
    assert_eq!(r, RunOutcome::Ok);
    let seen: Vec<String> = serde_json::from_str(&std::fs::read_to_string(d.path().join("args.json")).unwrap()).unwrap();
    let mut want = vec!["slack files upload".to_string()];
    want.extend(args[3..].iter().map(|s| s.to_string()));
    assert_eq!(seen, want);
    assert_eq!(std::fs::read(d.path().join("seen.png")).unwrap(), b"not really a png");
}

fn runner_reports_exit_code_and_output() {
    let d = tempfile::tempdir().unwrap();
    let png = d.path().join("in.png");
    std::fs::write(&png, b"x").unwrap();
    let args = ["slack", "files", "upload", "--workspace", "fakefail", "--file", png.to_str().unwrap()];
    match ProcessRunner.run(&me(), &os(&args), Duration::from_secs(20)) {
        RunOutcome::Exit { code, out } => {
            assert_eq!(code, Some(2));
            assert!(out.contains("upload failed: channel_not_found"), "{out}");
            assert!(out.len() <= 64 * 1024 * 2 + 1, "capped");
        }
        other => panic!("{other:?}"),
    }
}

fn runner_kills_on_timeout() {
    let d = tempfile::tempdir().unwrap();
    let png = d.path().join("in.png");
    std::fs::write(&png, b"x").unwrap();
    let args = ["slack", "files", "upload", "--workspace", "fakesleep", "--file", png.to_str().unwrap()];
    let t0 = Instant::now();
    let r = ProcessRunner.run(&me(), &os(&args), Duration::from_millis(1500));
    assert_eq!(r, RunOutcome::Timeout);
    assert!(t0.elapsed() < Duration::from_secs(10), "{:?}", t0.elapsed());
    let beat = d.path().join("beat");
    let n0 = std::fs::metadata(&beat).map(|m| m.len()).unwrap_or(0);
    assert!(n0 > 0, "the fake ran before the timeout");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(std::fs::metadata(&beat).unwrap().len(), n0, "killed: no more beats");
}

fn runner_reports_a_missing_program() {
    let d = tempfile::tempdir().unwrap();
    let r = ProcessRunner.run(&d.path().join("no-holla.exe"), &os(&["slack"]), Duration::from_secs(5));
    assert!(matches!(r, RunOutcome::Error(_)), "{r:?}");
}

// ───────── the whole notice: plan (with check) → QR PNG temp file → real process → toast ─────

const TOKEN: &str = "5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed";

/// The plan for this executable as holla (a real absolute `.exe`: `check` passes).
fn plan_for(workspace: &str) -> Plan {
    let s = RemoteSettings {
        tunnel_port: Some(47616),
        slack: Some(SlackSettings { enabled: true, holla: me().to_string_lossy().into_owned(), workspace: workspace.into(), channel: "D012AB".into() }),
        ..Default::default()
    };
    let p = slack::plan(&s, TOKEN);
    assert!(matches!(p, Plan::Send(_)), "{p:?}");
    p
}

/// Temp PNGs still in `d` (the fake's own records are not).
fn leftovers(d: &Path) -> Vec<String> {
    std::fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(slack::TMP_PREFIX))
        .collect()
}

fn notice_end_to_end_ok() {
    let d = tempfile::tempdir().unwrap();
    let n = slack::send(&plan_for("fakeok"), &ProcessRunner, d.path(), slack::TIMEOUT).unwrap();
    assert!(n.ok, "{n:?}");
    assert_eq!(n.text, slack::SENT);
    let seen: Vec<String> = serde_json::from_str(&std::fs::read_to_string(d.path().join("args.json")).unwrap()).unwrap();
    assert_eq!(seen[1..7], ["--workspace", "fakeok", "--channel", "D012AB", "--file", seen[6].as_str()]);
    assert!(!seen[6].contains('\\') && seen[6].rsplit('/').next().unwrap().starts_with(slack::TMP_PREFIX), "{}", seen[6]);
    assert_eq!(seen[7..9], ["--title", slack::TITLE]);
    assert!(seen[10].starts_with("AgentBoard 원격 접속 켜짐 — http://127.0.0.1:47616 · "), "{}", seen[10]);
    assert!(seen.iter().all(|a| !a.contains(TOKEN) && !a.contains("#t=")), "{seen:?}");
    let png = std::fs::read(d.path().join("seen.png")).unwrap();
    assert_eq!(read_qr(&png), vec![format!("http://127.0.0.1:47616/#t={TOKEN}")]);
    assert!(leftovers(d.path()).is_empty());
}

fn notice_end_to_end_failure_hides_token_and_path() {
    let d = tempfile::tempdir().unwrap();
    let n = slack::send(&plan_for("fakefail"), &ProcessRunner, d.path(), slack::TIMEOUT).unwrap();
    assert!(!n.ok);
    assert!(n.text.starts_with("슬랙 알림 실패: holla 종료 코드 2 — upload failed: channel_not_found"), "{}", n.text);
    assert!(n.text.contains("while sending http://127.0.0.1:47616/#t=<토큰>"), "the fake echoed the QR: {}", n.text);
    assert!(!n.text.contains(TOKEN), "{}", n.text);
    assert!(!n.text.contains(&d.path().to_string_lossy().into_owned()), "{}", n.text);
    assert!(leftovers(d.path()).is_empty());
}

fn notice_end_to_end_timeout_kills_and_cleans_up() {
    let d = tempfile::tempdir().unwrap();
    let t0 = Instant::now();
    let n = slack::send(&plan_for("fakesleep"), &ProcessRunner, d.path(), Duration::from_millis(1500)).unwrap();
    assert!(t0.elapsed() < Duration::from_secs(10));
    assert!(!n.ok);
    assert!(n.text.contains("끝나지 않아 멈췄습니다"), "{}", n.text);
    assert!(leftovers(d.path()).is_empty(), "removed after the kill");
    let n0 = std::fs::metadata(d.path().join("beat")).unwrap().len();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(std::fs::metadata(d.path().join("beat")).unwrap().len(), n0, "killed");
}
