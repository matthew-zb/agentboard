//! Slack notice when remote access turns on: the phone-login QR (spec §5.2) as a PNG sent to
//! the user's own Slack DM with `holla slack files upload`. Optional, off by default
//! (`remote.json` `"slack": {"enabled": false, …}`); a failure never turns remote access off.
//!
//! The token and the `#t=` address live only inside the QR picture: never in the upload's
//! comment, a log line, an error text, a toast or `RemoteStatus`.
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::Path;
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

/// The phone-login address `<tsUrl>/#t=<token>` — the same string as the frontend's
/// `qrPayload` (shared cases: `tests/fixtures/remote-login-url.json`). Goes only into the QR.
pub fn login_url(ts_url: &str, token: &str) -> String {
    format!("{ts_url}/#t={token}")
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
            let s = crate::remote::settings::RemoteSettings { ts_host: c["tsHost"].as_str().unwrap().into(), ..Default::default() };
            let ts_url = s.ts_url().unwrap();
            assert_eq!(ts_url, c["tsUrl"].as_str().unwrap());
            assert_eq!(login_url(&ts_url, c["token"].as_str().unwrap()), c["url"].as_str().unwrap());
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
        let url = login_url("https://my-pc.tail0a1b.ts.net", &"ab".repeat(32));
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
        assert_eq!(on(HOLLA, "zigbang", "D012AB3CD").check(), Ok(()));
        assert_eq!(on("C:/tools/holla/HOLLA.EXE", "my_ws-2", "#me").check(), Ok(()));
    }

    #[test]
    fn holla_must_be_an_absolute_exe_path() {
        for h in ["", "  ", "holla.exe", r"tools\holla.exe", r"C:\tools\holla.cmd", r"C:\tools\holla.bat", r"C:\tools\holla", "C:\\tools\\\"holla.exe", "C:\\tools\\ho\nlla.exe"] {
            let e = on(h, "zigbang", "D012").check().unwrap_err();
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
            let e = on(HOLLA, "zigbang", c).check().unwrap_err();
            assert!(e.contains("channel"), "{c:?}: {e}");
        }
        assert_eq!(on(HOLLA, "zigbang", &format!("#{}", "a".repeat(80))).check(), Ok(()));
    }
}
