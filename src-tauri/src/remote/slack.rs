//! Slack notice when remote access turns on: the phone-login QR (spec §5.2) as a PNG sent to
//! the user's own Slack DM with `holla slack files upload`. Optional, off by default
//! (`remote.json` `"slack": {"enabled": false, …}`); a failure never turns remote access off.
//!
//! The token and the `#t=` address live only inside the QR picture: never in the upload's
//! comment, a log line, an error text, a toast or `RemoteStatus`.
use super::settings::RemoteSettings;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// `remote.json` `"slack"` (all fields optional; unknown keys are refused like the rest of the
/// file).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SlackSettings {
    #[serde(default)]
    pub enabled: bool,
    /// Absolute path of `holla.exe`.
    #[serde(default)]
    pub holla: String,
    #[serde(default)]
    pub workspace: String,
    /// The DM channel id (`D…`) or `#name`.
    #[serde(default)]
    pub channel: String,
}

impl SlackSettings {
    /// Value check when enabled (a bad value is a 「슬랙 알림 설정 오류」, never a start error).
    pub fn check(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        // `.exe` only: a `.cmd`/`.bat` runs through cmd.exe, which would parse the arguments
        let h = self.holla.as_str();
        let exe = std::path::Path::new(h).extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if h.trim() != h || !std::path::Path::new(h).is_absolute() || !exe || h.chars().any(|c| c.is_control() || c == '"') {
            return Err("holla 는 holla.exe 의 절대경로여야 합니다(.exe, 따옴표·제어 문자 없이)".into());
        }
        if !name_ok(&self.workspace, 64) {
            return Err("workspace 는 영문·숫자로 시작하는 영문·숫자·_·- 64자 이하여야 합니다".into());
        }
        if !name_ok(self.channel.strip_prefix('#').unwrap_or(&self.channel), 80) {
            return Err("channel 은 DM 채널 id 나 #이름(영문·숫자로 시작, 영문·숫자·_·- 80자 이하)이어야 합니다".into());
        }
        Ok(())
    }
}

/// The phone-login address `<tunnelUrl>/#t=<token>` (plan 261207 B1: the SSH tunnel address
/// `http://127.0.0.1:<tunnelPort>`) — the same string as the frontend's `qrPayload` (shared
/// cases: `tests/fixtures/remote-login-url.json`). Goes only into the QR.
pub fn login_url(base: &str, token: &str) -> String {
    format!("{base}/#t={token}")
}

/// Pixels per QR module and the quiet zone (modules) around the code.
const QR_SCALE: usize = 8;
const QR_QUIET: usize = 4;

/// `text` as a QR code (ECC M) in an 8-bit grayscale PNG: black modules on white.
pub fn qr_png(text: &str) -> Result<Vec<u8>, String> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M).map_err(|e| format!("QR 을 만들 수 없습니다 — {e}"))?;
    let n = code.width();
    let colors = code.to_colors();
    let side = (n + 2 * QR_QUIET) * QR_SCALE;
    let mut px = vec![255u8; side * side];
    for (i, c) in colors.iter().enumerate() {
        if *c != Color::Dark {
            continue;
        }
        let (mx, my) = (i % n + QR_QUIET, i / n + QR_QUIET);
        for y in my * QR_SCALE..(my + 1) * QR_SCALE {
            px[y * side + mx * QR_SCALE..y * side + (mx + 1) * QR_SCALE].fill(0);
        }
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, side as u32, side as u32);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| format!("QR 그림을 만들 수 없습니다 — {e}"))?;
    w.write_image_data(&px).map_err(|e| format!("QR 그림을 만들 수 없습니다 — {e}"))?;
    w.finish().map_err(|e| format!("QR 그림을 만들 수 없습니다 — {e}"))?;
    Ok(out)
}

/// How a `holla` run ended. `out` is its stderr then stdout (capped), raw: callers redact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    Ok,
    Exit { code: Option<i32>, out: String },
    Timeout,
    Error(String),
}

/// Runs a program (injectable: tests use a fake). Blocking — call off the UI thread.
pub trait Runner: Send + Sync {
    fn run(&self, program: &Path, args: &[OsString], timeout: Duration) -> RunOutcome;
}

/// The real runner: no shell (the argument list goes to the program as is), no window, stdin
/// closed, killed when `timeout` passes.
pub struct ProcessRunner;

/// Bytes kept from each of stdout / stderr (the rest is drained and dropped).
const OUT_CAP: u64 = 64 * 1024;

/// Read a pipe on its own thread (capped, then drained so the child never blocks on a full
/// pipe); the bytes arrive on the returned channel when the pipe closes.
fn drain<R: std::io::Read + Send + 'static>(pipe: Option<R>) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = std::io::Read::read_to_end(&mut std::io::Read::take(&mut p, OUT_CAP), &mut buf);
            let _ = std::io::copy(&mut p, &mut std::io::sink());
        }
        let _ = tx.send(buf);
    });
    rx
}

impl Runner for ProcessRunner {
    /// Like `envcheck::run_shell`: the process goes into its own job object (KILL_ON_JOB_CLOSE)
    /// right after it starts; on timeout the job is closed and the process killed.
    fn run(&self, program: &Path, args: &[OsString], timeout: Duration) -> RunOutcome {
        use std::process::{Command, Stdio};
        use std::time::Instant;
        let mut cmd = Command::new(program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return RunOutcome::Error(format!("holla 를 실행할 수 없습니다 — {e}")),
        };
        #[cfg(windows)]
        let job = crate::winjob::JobGuard::new().ok();
        #[cfg(windows)]
        if let Some(j) = &job {
            let _ = j.assign(child.id());
        }
        let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) if Instant::now() >= deadline => {
                    #[cfg(windows)]
                    drop(job);
                    let _ = child.kill();
                    let _ = child.wait();
                    return RunOutcome::Timeout;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return RunOutcome::Error(format!("holla 를 기다릴 수 없습니다 — {e}"));
                }
            }
        };
        #[cfg(windows)]
        drop(job);
        if status.success() {
            return RunOutcome::Ok;
        }
        let text = |rx: std::sync::mpsc::Receiver<Vec<u8>>| {
            rx.recv_timeout(Duration::from_millis(500)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
        };
        let out = format!("{}\n{}", text(err), text(out)).trim().to_string();
        RunOutcome::Exit { code: status.code(), out }
    }
}

// ───────── the notice: plan → QR PNG in a temp file → holla → toast text ─────────

/// How long holla may take before it is killed.
pub const TIMEOUT: Duration = Duration::from_secs(30);
pub const TITLE: &str = "AgentBoard 원격 로그인 QR";
/// Temp PNG names: `<prefix><pid>-<16 hex>.png`.
pub const TMP_PREFIX: &str = "agentboard-remote-qr-";
/// Longest holla output kept in a failure text (characters).
pub const ERR_MAX: usize = 200;
pub const SENT: &str = "슬랙으로 로그인 QR 을 보냈습니다";

/// What to do after remote access turned on (`RemoteServer::login_notice_plan`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Off, no usable `tunnelPort`, no `slack` block or `enabled: false`.
    Skip,
    /// `enabled` but a bad value (`SlackSettings::check`).
    ConfigError(String),
    Send(Job),
}

/// One upload. `Debug` never shows the token.
#[derive(Clone, PartialEq, Eq)]
pub struct Job {
    pub holla: PathBuf,
    pub workspace: String,
    pub channel: String,
    /// `http://127.0.0.1:<tunnelPort>` (`RemoteSettings::tunnel_url`).
    pub url: String,
    pub token: String,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("holla", &self.holla)
            .field("workspace", &self.workspace)
            .field("channel", &self.channel)
            .field("url", &self.url)
            .field("token", &"<토큰>")
            .finish()
    }
}

/// The plan for these settings and the token `/auth` checks (the caller passes the running
/// server's; off = no plan at all).
pub fn plan(s: &RemoteSettings, token: &str) -> Plan {
    let Some(k) = s.slack.as_ref().filter(|k| k.enabled) else { return Plan::Skip };
    let Some(url) = s.tunnel_url() else { return Plan::Skip };
    if let Err(e) = k.check() {
        return Plan::ConfigError(e);
    }
    Plan::Send(Job {
        holla: PathBuf::from(&k.holla),
        workspace: k.workspace.clone(),
        channel: k.channel.clone(),
        url,
        token: token.to_string(),
    })
}

/// The toast for this PC's window (`remote-notice`), never for remote clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub ok: bool,
    pub text: String,
}

/// Run the plan: `None` for `Skip`, otherwise the toast. Blocking (holla, up to `timeout`).
pub fn send(plan: &Plan, runner: &dyn Runner, dir: &Path, timeout: Duration) -> Option<Notice> {
    match plan {
        Plan::Skip => None,
        Plan::ConfigError(e) => Some(Notice { ok: false, text: format!("슬랙 알림 설정 오류: {e}") }),
        Plan::Send(job) => Some(match upload(job, runner, dir, timeout) {
            Ok(()) => Notice { ok: true, text: SENT.into() },
            Err(e) => failed(&e),
        }),
    }
}

fn failed(why: &str) -> Notice {
    Notice { ok: false, text: format!("슬랙 알림 실패: {why}") }
}

/// QR PNG → temp file → holla. The `Err` text is already redacted.
fn upload(job: &Job, runner: &dyn Runner, dir: &Path, timeout: Duration) -> Result<(), String> {
    let png = qr_png(&login_url(&job.url, &job.token))?;
    let tmp = TempPng::create(dir, &png)?;
    let comment = format!("AgentBoard 원격 접속 켜짐 — {} · {}", job.url, chrono::Local::now().format("%H:%M"));
    let args: Vec<OsString> = vec![
        "slack".into(),
        "files".into(),
        "upload".into(),
        "--workspace".into(),
        job.workspace.clone().into(),
        "--channel".into(),
        job.channel.clone().into(),
        "--file".into(),
        // `/` separators: holla names the Slack file `path.split("/").pop()`; with `\` the whole
        // path (the Windows user name included) would become the file's name in Slack
        tmp.0.to_string_lossy().replace('\\', "/").into(),
        "--title".into(),
        TITLE.into(),
        "--comment".into(),
        comment.into(),
    ];
    let why = match runner.run(&job.holla, &args, timeout) {
        RunOutcome::Ok => return Ok(()),
        RunOutcome::Exit { code, out } => {
            let code = code.map_or_else(|| "없음".to_string(), |c| c.to_string());
            if out.trim().is_empty() {
                format!("holla 종료 코드 {code}")
            } else {
                format!("holla 종료 코드 {code} — {out}")
            }
        }
        RunOutcome::Timeout => format!("holla 가 {}초 안에 끝나지 않아 멈췄습니다", timeout.as_secs()),
        RunOutcome::Error(e) => e,
    };
    Err(redact(&why, &job.token, Some(&tmp.0)))
    // `tmp` is dropped here (and on every early return or unwind): the PNG is removed
}

/// The temp PNG, removed when dropped (success, failure, timeout, panic).
struct TempPng(PathBuf);

impl TempPng {
    /// `<dir>/<TMP_PREFIX><pid>-<16 hex>.png`, created new (never an existing file). Errors
    /// name the file only, never the folder (it holds the user name).
    fn create(dir: &Path, bytes: &[u8]) -> Result<TempPng, String> {
        use std::io::Write;
        let mut r = [0u8; 8];
        getrandom::fill(&mut r).map_err(|e| format!("임시 QR 파일 이름을 만들 수 없습니다 — {e}"))?;
        let hex: String = r.iter().map(|b| format!("{b:02x}")).collect();
        let name = format!("{TMP_PREFIX}{}-{hex}.png", std::process::id());
        let path = dir.join(&name);
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("임시 QR 파일({name})을 만들 수 없습니다 — {e}"))?;
        let guard = TempPng(path); // from here on the file goes away whatever happens
        f.write_all(bytes).map_err(|e| format!("임시 QR 파일({name})을 쓸 수 없습니다 — {e}"))?;
        Ok(guard)
    }
}

impl Drop for TempPng {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `send` on its own thread (returns at once); a panic in it becomes 「슬랙 알림 실패: 내부
/// 오류」. `Skip` starts nothing.
pub fn spawn_send(plan: Plan, runner: Arc<dyn Runner>, dir: PathBuf, emit: impl FnOnce(Notice) + Send + 'static) {
    if plan == Plan::Skip {
        return;
    }
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| send(&plan, &*runner, &dir, TIMEOUT)));
        let n = match r {
            Ok(n) => n,
            Err(_) => Some(failed("내부 오류")),
        };
        if let Some(n) = n {
            emit(n);
        }
    });
}

/// Text safe to show: the token (exact, any 64-hex run, anything after `#t=`) and the temp
/// PNG's path (file name kept) removed, one line, at most `ERR_MAX` characters.
pub fn redact(s: &str, token: &str, tmp: Option<&Path>) -> String {
    use std::sync::LazyLock;
    static FRAGMENT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"#t=\S*").unwrap());
    static HEX: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[0-9A-Fa-f]{64,}").unwrap());
    // any path form ending in our temp file name (a short 8.3 or `/` form of the folder too)
    static TMP: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(&format!(r"\S*[\\/]({}[0-9]+-[0-9a-f]+\.png)", regex::escape(TMP_PREFIX))).unwrap());
    let mut s = s.to_string();
    if !token.is_empty() {
        s = s.replace(token, "<토큰>");
    }
    if let Some(p) = tmp {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for form in [p.to_string_lossy().into_owned(), p.to_string_lossy().replace('\\', "/")] {
            if !form.is_empty() {
                s = s.replace(&form, &name);
            }
        }
    }
    // holla colours its messages (`\x1b[31m✗\x1b[0m …`): escape codes and other controls go
    static ANSI: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap());
    let s = ANSI.replace_all(&s, "");
    let s: String = s.chars().map(|c| if c.is_control() && !c.is_whitespace() { ' ' } else { c }).collect();
    let s = TMP.replace_all(&s, "$1");
    let s = FRAGMENT.replace_all(&s, "#t=<토큰>");
    let s = HEX.replace_all(&s, "<토큰>");
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > ERR_MAX {
        s.chars().take(ERR_MAX).collect::<String>() + "…"
    } else {
        s
    }
}

/// Starts with an ASCII letter/digit (never read as a flag), then letters, digits, `_`, `-`.
fn name_ok(s: &str, max: usize) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= max
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(holla: &str, workspace: &str, channel: &str) -> SlackSettings {
        SlackSettings { enabled: true, holla: holla.into(), workspace: workspace.into(), channel: channel.into() }
    }
    const HOLLA: &str = r"C:\tools\holla\holla.exe";

    /// Same cases as the frontend's `qrPayload` test (tests/js/remote-logic.test.mjs).
    #[test]
    fn login_url_matches_the_shared_frontend_cases() {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/remote-login-url.json");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let cases = v["cases"].as_array().unwrap();
        assert!(cases.len() >= 2);
        for c in cases {
            let port = u16::try_from(c["tunnelPort"].as_u64().unwrap()).unwrap();
            let s = crate::remote::settings::RemoteSettings { tunnel_port: Some(port), ..Default::default() };
            let base = s.tunnel_url().unwrap();
            assert_eq!(base, c["tunnelUrl"].as_str().unwrap());
            assert_eq!(login_url(&base, c["token"].as_str().unwrap()), c["url"].as_str().unwrap());
        }
    }

    /// Decode a grayscale PNG and read the QR codes in it.
    fn read_qr(png_bytes: &[u8]) -> Vec<String> {
        let mut r = png::Decoder::new(std::io::Cursor::new(png_bytes)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        assert_eq!(info.color_type, png::ColorType::Grayscale);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        let (w, h) = (info.width as usize, info.height as usize);
        let mut img = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| buf[y * info.line_size + x]);
        img.detect_grids().iter().map(|g| g.decode().unwrap().1).collect()
    }

    #[test]
    fn qr_png_decodes_back_to_the_login_url() {
        let url = login_url("http://127.0.0.1:47616", &"ab".repeat(32));
        let png = qr_png(&url).unwrap();
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        assert_eq!(read_qr(&png), vec![url]);
    }

    #[test]
    fn disabled_is_never_checked() {
        assert_eq!(SlackSettings::default().check(), Ok(()));
        let s = SlackSettings { enabled: false, holla: "x.cmd".into(), workspace: "-bad".into(), channel: "a b".into() };
        assert_eq!(s.check(), Ok(()));
    }

    #[test]
    fn good_values_pass() {
        assert_eq!(on(HOLLA, "myteam", "D012AB3CD").check(), Ok(()));
        assert_eq!(on("C:/tools/holla/HOLLA.EXE", "my_ws-2", "#me").check(), Ok(()));
    }

    #[test]
    fn holla_must_be_an_absolute_exe_path() {
        for h in ["", "  ", "holla.exe", r"tools\holla.exe", r"C:\tools\holla.cmd", r"C:\tools\holla.bat", r"C:\tools\holla", "C:\\tools\\\"holla.exe", "C:\\tools\\ho\nlla.exe"] {
            let e = on(h, "myteam", "D012").check().unwrap_err();
            assert!(e.contains("holla"), "{h:?}: {e}");
        }
    }

    #[test]
    fn workspace_is_narrow() {
        for w in ["", "-w", "a b", "zig;bang", "#zig", "가나", &"a".repeat(65)] {
            let e = on(HOLLA, w, "D012").check().unwrap_err();
            assert!(e.contains("workspace"), "{w:?}: {e}");
        }
        assert_eq!(on(HOLLA, &"a".repeat(64), "D012").check(), Ok(()));
    }

    #[test]
    fn channel_is_narrow_with_an_optional_hash() {
        for c in ["", "#", "-c", "#-c", "a b", "##a", "D0/1", &"a".repeat(81)] {
            let e = on(HOLLA, "myteam", c).check().unwrap_err();
            assert!(e.contains("channel"), "{c:?}: {e}");
        }
        assert_eq!(on(HOLLA, "myteam", &format!("#{}", "a".repeat(80))).check(), Ok(()));
    }
}

/// plan / send / spawn_send / redact with a fake runner (the real process path:
/// tests/remote_slack.rs).
#[cfg(test)]
mod notice_tests {
    use super::*;
    use std::sync::Mutex;

    const TOKEN: &str = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";
    const URL: &str = "http://127.0.0.1:50000";

    fn job() -> Job {
        Job { holla: r"C:\tools\holla\holla.exe".into(), workspace: "myteam".into(), channel: "D012".into(), url: URL.into(), token: TOKEN.into() }
    }

    /// One recorded call: program, arguments, timeout, and the `--file` bytes at call time.
    type Call = (PathBuf, Vec<String>, Duration, Option<Vec<u8>>);
    type Answer = Box<dyn Fn(&[String]) -> RunOutcome + Send + Sync>;

    struct Fake {
        calls: Mutex<Vec<Call>>,
        answer: Answer,
    }
    impl Fake {
        fn new(answer: impl Fn(&[String]) -> RunOutcome + Send + Sync + 'static) -> Fake {
            Fake { calls: Mutex::new(Vec::new()), answer: Box::new(answer) }
        }
        fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }
    }
    impl Runner for Fake {
        fn run(&self, program: &Path, args: &[OsString], timeout: Duration) -> RunOutcome {
            let a: Vec<String> = args.iter().map(|s| s.to_string_lossy().into_owned()).collect();
            let file = a.iter().position(|x| x == "--file").and_then(|i| std::fs::read(&a[i + 1]).ok());
            self.calls.lock().unwrap().push((program.to_path_buf(), a.clone(), timeout, file));
            (self.answer)(&a)
        }
    }

    fn arg<'a>(a: &'a [String], name: &str) -> &'a str {
        &a[a.iter().position(|x| x == name).unwrap() + 1]
    }

    fn dir_is_empty(d: &Path) -> bool {
        std::fs::read_dir(d).unwrap().next().is_none()
    }

    fn read_qr(png_bytes: &[u8]) -> Vec<String> {
        let mut r = png::Decoder::new(std::io::Cursor::new(png_bytes)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        let mut img = rqrr::PreparedImage::prepare_from_greyscale(info.width as usize, info.height as usize, |x, y| buf[y * info.line_size + x]);
        img.detect_grids().iter().map(|g| g.decode().unwrap().1).collect()
    }

    fn settings(tunnel_port: Option<u16>, slack: Option<SlackSettings>) -> RemoteSettings {
        RemoteSettings { tunnel_port, slack, ..Default::default() }
    }
    fn slack(enabled: bool, holla: &str) -> SlackSettings {
        SlackSettings { enabled, holla: holla.into(), workspace: "myteam".into(), channel: "D012".into() }
    }

    #[test]
    /// plan 261207 B1: the QR carries the SSH tunnel address — no usable `tunnelPort`, no notice.
    fn plan_skips_unless_enabled_with_a_tunnel_port() {
        let h = r"C:\tools\holla\holla.exe";
        assert_eq!(plan(&settings(Some(50000), None), TOKEN), Plan::Skip);
        assert_eq!(plan(&settings(Some(50000), Some(slack(false, h))), TOKEN), Plan::Skip);
        assert_eq!(plan(&settings(None, Some(slack(true, h))), TOKEN), Plan::Skip, "no tunnelPort: nothing to log in to");
        assert_eq!(plan(&settings(Some(1023), Some(slack(true, h))), TOKEN), Plan::Skip, "an unusable tunnelPort: no QR");
        assert_eq!(plan(&settings(None, Some(slack(true, "bad.cmd"))), TOKEN), Plan::Skip);
        match plan(&settings(Some(50000), Some(slack(true, "holla.cmd"))), TOKEN) {
            Plan::ConfigError(e) => assert!(e.contains("holla"), "{e}"),
            p => panic!("{p:?}"),
        }
        assert_eq!(plan(&settings(Some(50000), Some(slack(true, h))), TOKEN), Plan::Send(job()));
    }

    #[test]
    fn debug_output_never_shows_the_token() {
        let s = format!("{:?} {:?}", job(), Plan::Send(job()));
        assert!(!s.contains(TOKEN), "{s}");
    }

    #[test]
    fn skip_runs_nothing_and_config_error_is_a_notice_without_running() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::new(|_| RunOutcome::Ok);
        assert_eq!(send(&Plan::Skip, &f, d.path(), TIMEOUT), None);
        let n = send(&Plan::ConfigError("workspace 는 …".into()), &f, d.path(), TIMEOUT).unwrap();
        assert_eq!(n, Notice { ok: false, text: "슬랙 알림 설정 오류: workspace 는 …".into() });
        assert!(f.calls().is_empty());
        assert!(dir_is_empty(d.path()));
    }

    #[test]
    fn send_uploads_the_qr_with_the_exact_arguments_then_removes_the_file() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::new(|_| RunOutcome::Ok);
        let n = send(&Plan::Send(job()), &f, d.path(), TIMEOUT).unwrap();
        assert_eq!(n, Notice { ok: true, text: SENT.into() });
        let calls = f.calls();
        assert_eq!(calls.len(), 1);
        let (program, a, timeout, png) = &calls[0];
        assert_eq!(program, Path::new(r"C:\tools\holla\holla.exe"));
        assert_eq!(*timeout, TIMEOUT);
        // `/` separators: holla names the Slack file `path.split("/").pop()` — with `\` the
        // whole path (and the Windows user name) would become the file name
        let file_arg = arg(a, "--file").to_string();
        assert!(!file_arg.contains('\\'), "{file_arg}");
        let name = file_arg.rsplit('/').next().unwrap();
        assert!(name.starts_with(TMP_PREFIX) && name.ends_with(".png"), "{name}");
        let file = PathBuf::from(&file_arg);
        assert_eq!(file.parent().unwrap(), d.path());
        let comment = arg(a, "--comment").to_string();
        let want: Vec<String> = ["slack", "files", "upload", "--workspace", "myteam", "--channel", "D012", "--file", &file_arg, "--title", TITLE, "--comment", &comment]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(a, &want);
        let re = regex::Regex::new(r"^AgentBoard 원격 접속 켜짐 — http://127\.0\.0\.1:50000 · \d\d:\d\d$").unwrap();
        assert!(re.is_match(&comment), "{comment}");
        assert_eq!(read_qr(png.as_ref().unwrap()), vec![login_url(URL, TOKEN)], "the token is in the QR picture");
        for x in a {
            assert!(!x.contains(TOKEN) && !x.contains("#t="), "only the picture carries the token: {x}");
            // only plain space quoting on the command line (no `"`, no trailing `\`), which
            // Rust's quoting and holla's (Bun) argv parsing read the same way; never a flag
            assert!(!x.contains('"') && !x.ends_with('\\') && !x.is_empty(), "{x}");
        }
        for v in a[4..].iter().step_by(2) {
            assert!(!v.starts_with('-'), "a value read as a flag: {v}");
        }
        assert!(dir_is_empty(d.path()), "temp PNG removed");
    }

    #[test]
    fn temp_png_names_are_unique() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::new(|_| RunOutcome::Ok);
        send(&Plan::Send(job()), &f, d.path(), TIMEOUT);
        send(&Plan::Send(job()), &f, d.path(), TIMEOUT);
        let c = f.calls();
        assert_ne!(arg(&c[0].1, "--file"), arg(&c[1].1, "--file"));
    }

    #[test]
    fn failure_timeout_and_error_all_remove_the_file_and_never_show_the_token() {
        let d = tempfile::tempdir().unwrap();
        let other_hex = "ab".repeat(32);
        // a holla that echoes everything back: the file path, the token, a `#t=` address
        let echo = {
            let other_hex = other_hex.clone();
            move |a: &[String]| RunOutcome::Exit {
                code: Some(1),
                out: format!(
                    "error: not_in_channel\nfile {} url {URL}/#t={TOKEN} raw {TOKEN} other {other_hex} next #t=shortsecret\n{}",
                    arg(a, "--file"),
                    "y".repeat(1000)
                ),
            }
        };
        let answers: Vec<Answer> = vec![
            Box::new(echo),
            Box::new(|_: &[String]| RunOutcome::Timeout),
            Box::new(|_: &[String]| RunOutcome::Error(format!("holla 를 실행할 수 없습니다 — {TOKEN}"))),
        ];
        for answer in answers {
            let f = Fake { calls: Mutex::new(Vec::new()), answer };
            let n = send(&Plan::Send(job()), &f, d.path(), Duration::from_secs(30)).unwrap();
            assert!(!n.ok);
            assert!(n.text.starts_with("슬랙 알림 실패: "), "{}", n.text);
            assert!(!n.text.contains(TOKEN) && !n.text.contains(&other_hex) && !n.text.contains("shortsecret"), "{}", n.text);
            assert!(!n.text.contains(&d.path().to_string_lossy().into_owned()), "no temp folder (user name): {}", n.text);
            assert!(!n.text.contains('\n'), "{}", n.text);
            assert!(n.text.chars().count() <= "슬랙 알림 실패: ".chars().count() + ERR_MAX + 1, "{}", n.text);
            assert!(dir_is_empty(d.path()), "temp PNG removed: {}", n.text);
        }
    }

    #[test]
    fn exit_and_timeout_texts_say_what_happened() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::new(|_| RunOutcome::Exit { code: Some(3), out: "channel_not_found".into() });
        let t = send(&Plan::Send(job()), &f, d.path(), TIMEOUT).unwrap().text;
        assert!(t.contains('3') && t.contains("channel_not_found"), "{t}");
        let f = Fake::new(|_| RunOutcome::Timeout);
        let t = send(&Plan::Send(job()), &f, d.path(), TIMEOUT).unwrap().text;
        assert!(t.contains("30초"), "{t}");
    }

    #[test]
    fn redact_removes_token_hex_fragment_and_temp_path() {
        let tmp = Path::new(r"C:\Users\someone\AppData\Local\Temp\agentboard-remote-qr-12-0011223344556677.png");
        let s = format!("a {TOKEN} b #t=zz9 c {} d {} e\n\n f", "0F".repeat(32), tmp.display());
        let r = redact(&s, TOKEN, Some(tmp));
        assert!(!r.contains(TOKEN) && !r.contains("zz9") && !r.contains(&"0F".repeat(32)), "{r}");
        assert!(!r.contains("someone"), "{r}");
        assert!(r.contains("agentboard-remote-qr-12-0011223344556677.png"), "the file name may stay: {r}");
        assert!(!r.contains('\n'), "{r}");
        // holla colours its errors (`\x1b[31m✗\x1b[0m …`): no escape codes or controls in a toast
        assert_eq!(redact("\x1b[31m✗\x1b[0m invalid_auth\x07", TOKEN, None), "✗ invalid_auth");
        let fwd = Path::new("C:/Users/someone/AppData/Local/Temp/agentboard-remote-qr-12-0011223344556677.png");
        assert_eq!(redact(&format!("File {} failed", fwd.display()), TOKEN, Some(fwd)), "File agentboard-remote-qr-12-0011223344556677.png failed");
        let long = redact(&"가".repeat(500), TOKEN, None);
        assert_eq!(long.chars().count(), ERR_MAX + 1, "cut on a char boundary + …");
    }

    #[test]
    fn notice_serializes_as_ok_and_text() {
        let v = serde_json::to_value(Notice { ok: true, text: SENT.into() }).unwrap();
        assert_eq!(v, serde_json::json!({"ok": true, "text": SENT}));
    }

    #[test]
    fn spawn_send_returns_before_holla_finishes() {
        let d = tempfile::tempdir().unwrap();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let go_rx = Mutex::new(go_rx);
        let f: Arc<dyn Runner> = Arc::new(Fake::new(move |_| {
            let _ = go_rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
            RunOutcome::Ok
        }));
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_send(Plan::Send(job()), f, d.path().to_path_buf(), move |n| tx.send(n).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "still uploading, spawn_send already returned");
        go_tx.send(()).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Notice { ok: true, text: SENT.into() });
    }

    #[test]
    fn spawn_send_panic_becomes_an_internal_error_notice() {
        let d = tempfile::tempdir().unwrap();
        let f: Arc<dyn Runner> = Arc::new(Fake::new(|_| panic!("boom")));
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_send(Plan::Send(job()), f, d.path().to_path_buf(), move |n| tx.send(n).unwrap());
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Notice { ok: false, text: "슬랙 알림 실패: 내부 오류".into() });
        assert!(dir_is_empty(d.path()), "temp PNG removed on unwind");
    }

    #[test]
    fn spawn_send_skip_never_emits() {
        let d = tempfile::tempdir().unwrap();
        let fake = Arc::new(Fake::new(|_| RunOutcome::Ok));
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_send(Plan::Skip, fake.clone(), d.path().to_path_buf(), move |n| tx.send(n).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        assert!(fake.calls().is_empty());
    }

    /// No log line can carry the token: the module prints nothing (outside tests).
    #[test]
    fn module_never_prints() {
        let src = include_str!("slack.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        for m in ["eprintln!", "println!", "dbg!", "eprint!", "print!("] {
            assert!(!code.contains(m), "{m}");
        }
    }
}
