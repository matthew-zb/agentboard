//! Remote settings `%APPDATA%/agentboard/remote.json` (spec §9.1) and the app token
//! `%APPDATA%/agentboard/remote-token` (spec §5.2). Never under the operational `.agentboard`.
use super::slack::SlackSettings;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const SETTINGS_FILE: &str = "remote.json";
pub const TOKEN_FILE: &str = "remote-token";
pub const DEFAULT_PORT: u16 = 47615;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteSettings {
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub ts_host: String,
    #[serde(default)]
    pub allowed_logins: Vec<String>,
    /// Optional Slack notice when remote access turns on (`slack.rs`); absent = off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slack: Option<SlackSettings>,
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

impl Default for RemoteSettings {
    fn default() -> Self {
        RemoteSettings { port: DEFAULT_PORT, ts_host: String::new(), allowed_logins: Vec::new(), slack: None }
    }
}

impl RemoteSettings {
    /// `tsHost` as compared with `Host`: trimmed, lowercase, no `https://`, no trailing `/` or
    /// `.`; `None` when empty (then every Tailscale request is refused).
    pub fn ts_host_norm(&self) -> Option<String> {
        let mut h = self.ts_host.trim().to_ascii_lowercase();
        if let Some(rest) = h.strip_prefix("https://") {
            h = rest.to_string();
        }
        let h = h.trim_end_matches('/').trim_end_matches('.').to_string();
        (!h.is_empty()).then_some(h)
    }

    /// `https://<tsHost>` — the Tailscale address shown in 「원격 접속 정보」 and the base of
    /// the phone-login QR (this PC's window and the Slack notice use this same value).
    pub fn ts_url(&self) -> Option<String> {
        self.ts_host_norm().map(|h| format!("https://{h}"))
    }

    fn validate(&self) -> Result<(), String> {
        if self.port == 0 {
            return Err("port 는 1~65535 여야 합니다".into());
        }
        if let Some(h) = self.ts_host_norm() {
            if !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
                return Err(format!("tsHost 에 쓸 수 없는 글자가 있습니다(이름만, 포트·경로 없이): {h}"));
            }
        }
        Ok(())
    }
}

/// Read `remote.json` (created with defaults when missing). Errors name `file:line:col`.
pub fn load_or_create(dir: &Path) -> Result<RemoteSettings, String> {
    let file = dir.join(SETTINGS_FILE);
    match std::fs::read_to_string(&file) {
        Ok(text) => {
            let s: RemoteSettings = serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|e| format!("{}:{}:{} — {e}", file.display(), e.line(), e.column()))?;
            s.validate().map_err(|e| format!("{} — {e}", file.display()))?;
            Ok(s)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let s = RemoteSettings::default();
            std::fs::create_dir_all(dir).map_err(|e| format!("{} 폴더를 만들 수 없습니다 — {e}", dir.display()))?;
            let json = serde_json::to_string_pretty(&s).expect("settings serialize");
            std::fs::write(&file, json + "\n").map_err(|e| format!("{}를 만들 수 없습니다 — {e}", file.display()))?;
            Ok(s)
        }
        Err(e) => Err(format!("{}를 읽을 수 없습니다 — {e}", file.display())),
    }
}

/// 32 random bytes as 64 lowercase hex characters.
pub fn new_token() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("OS random source");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn valid_token(t: &str) -> bool {
    t.len() == 64 && t.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// The token, created when the file is missing or broken.
pub fn load_or_create_token(dir: &Path) -> Result<String, String> {
    if let Ok(t) = std::fs::read_to_string(dir.join(TOKEN_FILE)) {
        let t = t.trim();
        if valid_token(t) {
            return Ok(t.to_string());
        }
    }
    write_token(dir, &new_token())
}

/// A new token (the caller drops every session and connection).
pub fn reset_token(dir: &Path) -> Result<String, String> {
    write_token(dir, &new_token())
}

fn write_token(dir: &Path, t: &str) -> Result<String, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{} 폴더를 만들 수 없습니다 — {e}", dir.display()))?;
    let tmp = dir.join(format!("{TOKEN_FILE}.tmp"));
    std::fs::write(&tmp, t)
        .and_then(|_| std::fs::rename(&tmp, dir.join(TOKEN_FILE)))
        .map_err(|e| format!("토큰 파일을 쓸 수 없습니다 — {e}"))?;
    Ok(t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_created_with_defaults() {
        let d = tempfile::tempdir().unwrap();
        let s = load_or_create(d.path()).unwrap();
        assert_eq!(s, RemoteSettings::default());
        assert_eq!(s.port, DEFAULT_PORT);
        let text = std::fs::read_to_string(d.path().join(SETTINGS_FILE)).unwrap();
        assert!(text.contains("\"tsHost\": \"\""), "{text}");
        assert!(text.contains("\"allowedLogins\": []"), "{text}");
        assert!(!text.contains("slack"), "no slack block by default: {text}");
    }

    #[test]
    fn slack_block_is_read() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join(SETTINGS_FILE),
            r#"{"slack": {"enabled": true, "holla": "C:/h/holla.exe", "workspace": "zigbang", "channel": "D012"}}"#,
        )
        .unwrap();
        let s = load_or_create(d.path()).unwrap();
        let k = s.slack.unwrap();
        assert!(k.enabled);
        assert_eq!((k.holla.as_str(), k.workspace.as_str(), k.channel.as_str()), ("C:/h/holla.exe", "zigbang", "D012"));
    }

    /// Like the rest of the file: a typo or a wrong type inside `slack` is a start error
    /// naming file:line:col. A bad *value* is not (`SlackSettings::check`, a Slack notice).
    #[test]
    fn slack_unknown_key_or_type_is_refused_but_bad_values_are_not() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(SETTINGS_FILE);
        std::fs::write(&f, "{
  \"slack\": {\"enable\": true}
}").unwrap();
        assert!(load_or_create(d.path()).unwrap_err().contains("remote.json:2:"));
        std::fs::write(&f, "{
  \"slack\": {\"enabled\": \"yes\"}
}").unwrap();
        assert!(load_or_create(d.path()).unwrap_err().contains("remote.json:2:"));
        std::fs::write(&f, r#"{"slack": {"enabled": true, "holla": "holla.cmd", "workspace": "-x", "channel": ""}}"#).unwrap();
        assert!(load_or_create(d.path()).is_ok());
    }

    #[test]
    fn ts_url_is_https_plus_the_normalized_host() {
        let s = |h: &str| RemoteSettings { ts_host: h.into(), ..Default::default() }.ts_url();
        assert_eq!(s(""), None);
        assert_eq!(s("https://PC.tn.ts.net/"), Some("https://pc.tn.ts.net".into()));
    }

    #[test]
    fn bad_json_names_file_line_and_column() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(SETTINGS_FILE), "{\n  \"port\": 1,\n  oops\n}").unwrap();
        let e = load_or_create(d.path()).unwrap_err();
        assert!(e.contains("remote.json:3:"), "{e}");
    }

    #[test]
    fn unknown_field_port_zero_and_bad_host_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(SETTINGS_FILE);
        std::fs::write(&f, r#"{"port": 1, "allowedLogin": []}"#).unwrap();
        assert!(load_or_create(d.path()).is_err());
        std::fs::write(&f, r#"{"port": 0}"#).unwrap();
        assert!(load_or_create(d.path()).unwrap_err().contains("port"));
        std::fs::write(&f, r#"{"tsHost": "pc.tn.ts.net:8443"}"#).unwrap();
        assert!(load_or_create(d.path()).unwrap_err().contains("tsHost"));
    }

    #[test]
    fn ts_host_is_normalized() {
        let s = |h: &str| RemoteSettings { ts_host: h.into(), ..Default::default() }.ts_host_norm();
        assert_eq!(s(""), None);
        assert_eq!(s("  "), None);
        assert_eq!(s("PC.Tn.ts.net"), Some("pc.tn.ts.net".into()));
        assert_eq!(s("https://pc.tn.ts.net/"), Some("pc.tn.ts.net".into()));
        assert_eq!(s("pc.tn.ts.net."), Some("pc.tn.ts.net".into()));
    }

    #[test]
    fn token_is_64_hex_stable_and_reset_changes_it() {
        let d = tempfile::tempdir().unwrap();
        let a = load_or_create_token(d.path()).unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(load_or_create_token(d.path()).unwrap(), a);
        let b = reset_token(d.path()).unwrap();
        assert_ne!(a, b);
        assert_eq!(load_or_create_token(d.path()).unwrap(), b);
        std::fs::write(d.path().join(TOKEN_FILE), "short").unwrap();
        let c = load_or_create_token(d.path()).unwrap();
        assert_eq!(c.len(), 64, "a broken token file is replaced");
    }
}
