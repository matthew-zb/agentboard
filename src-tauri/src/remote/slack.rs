//! Slack notice when remote access turns on: the phone-login QR (spec §5.2) as a PNG sent to
//! the user's own Slack DM with `holla slack files upload`. Optional, off by default
//! (`remote.json` `"slack": {"enabled": false, …}`); a failure never turns remote access off.
//!
//! The token and the `#t=` address live only inside the QR picture: never in the upload's
//! comment, a log line, an error text, a toast or `RemoteStatus`.
use serde::{Deserialize, Serialize};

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
