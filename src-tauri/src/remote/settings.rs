//! Remote settings `%APPDATA%/agentboard/remote.json` (spec §9.1) and the app token
//! `%APPDATA%/agentboard/remote-token` (spec §5.2). Never under the operational `.agentboard`.
use super::slack::SlackSettings;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const SETTINGS_FILE: &str = "remote.json";
pub const TOKEN_FILE: &str = "remote-token";
pub const DEFAULT_PORT: u16 = 47615;

/// The keys of the removed Tailscale path (plan 261207): an existing file still has them.
const OLD_KEYS: [&str; 2] = ["tsHost", "allowedLogins"];

/// A key that is read and dropped: any value is accepted, nothing is kept, it is never written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dropped;

impl<'de> Deserialize<'de> for Dropped {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(d).map(|_| Dropped)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteSettings {
    #[serde(default = "default_port")]
    pub port: u16,
    /// Old `tsHost` (Tailscale access was removed, plan 261207 §4.1): read and dropped so a file
    /// written before still loads; any other unknown key is still refused.
    #[serde(default, skip_serializing, rename = "tsHost")]
    pub old_ts_host: Dropped,
    /// Old `allowedLogins`, like `old_ts_host`.
    #[serde(default, skip_serializing, rename = "allowedLogins")]
    pub old_allowed_logins: Dropped,
    /// Optional Slack notice when remote access turns on (`slack.rs`); absent = off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slack: Option<SlackSettings>,
    /// Turn remote access on when the app starts, the same path as 「원격 접속 켜기」
    /// (plan 261204 §4.3). Absent = off. Changed by this PC's window only (`set_start_on`).
    #[serde(default)]
    pub start_on: bool,
    /// A program run while remote access is on (`tunnel.rs`, plan 261204 §4.1); absent = none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnel: Option<TunnelSpec>,
    /// The SSH tunnel's own port (plan 261204 §4.4): a second 127.0.0.1 listener whose
    /// connections show as 「SSH 터널」. Absent = none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnel_port: Option<u16>,
}

/// `remote.json` `tunnel`: the program, its arguments and its start folder. Checked when it
/// starts (`tunnel::check`), not when the file is read: a bad value leaves the server on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TunnelSpec {
    /// Absolute path of the program (`.exe`).
    pub exe: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Start folder; empty = the program's own folder.
    #[serde(default)]
    pub cwd: String,
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

impl Default for RemoteSettings {
    fn default() -> Self {
        RemoteSettings {
            port: DEFAULT_PORT,
            old_ts_host: Dropped,
            old_allowed_logins: Dropped,
            slack: None,
            start_on: false,
            tunnel: None,
            tunnel_port: None,
        }
    }
}

impl RemoteSettings {
    /// `http://127.0.0.1:<tunnelPort>` when `tunnelPort` is usable (`tunnel_port_check`): the base
    /// of the phone-login QR (plan 261207 B1 — this PC's window and the Slack notice use this same
    /// value). A phone reaches it through its SSH forward of the same port number; no usable
    /// `tunnelPort` = no QR.
    pub fn tunnel_url(&self) -> Option<String> {
        self.tunnel_port_check().ok().flatten().map(|p| format!("http://127.0.0.1:{p}"))
    }

    /// `tunnelPort` when usable: 1024–65535 and not `port`. Checked when remote access turns
    /// on, not when the file is read: a bad value is an error line and the server stays on.
    pub fn tunnel_port_check(&self) -> Result<Option<u16>, String> {
        match self.tunnel_port {
            Some(p) if p < 1024 || p == self.port => Err(format!("tunnelPort {p} 는 쓸 수 없습니다 — 1024~65535 이고 port 와 달라야 합니다")),
            p => Ok(p),
        }
    }

    fn validate(&self) -> Result<(), String> {
        if self.port == 0 {
            return Err("port 는 1~65535 여야 합니다".into());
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

/// `startOn` as `remote.json` says now, read at app start: nothing is created, and a missing,
/// unreadable or broken file (one `load_or_create` would refuse) is off.
pub fn read_start_on(dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join(SETTINGS_FILE)) else { return false };
    serde_json::from_str::<RemoteSettings>(text.trim_start_matches('\u{feff}'))
        .ok()
        .filter(|s| s.validate().is_ok())
        .is_some_and(|s| s.start_on)
}

/// Set `startOn` in `remote.json` (created with defaults when missing). Only that key changes:
/// every other key keeps its value and its place (serde_json `preserve_order`); a new key goes
/// last. The removed Tailscale keys (`OLD_KEYS`) are left out of the rewrite. A file that does
/// not load is reported and left as it is.
pub fn set_start_on(dir: &Path, on: bool) -> Result<bool, String> {
    load_or_create(dir)?;
    let file = dir.join(SETTINGS_FILE);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}를 읽을 수 없습니다 — {e}", file.display()))?;
    let mut v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("{}:{}:{} — {e}", file.display(), e.line(), e.column()))?;
    let obj = v.as_object_mut().ok_or_else(|| format!("{} — JSON 객체가 아닙니다", file.display()))?;
    for k in OLD_KEYS {
        obj.shift_remove(k);
    }
    obj.insert("startOn".into(), serde_json::Value::Bool(on));
    let json = serde_json::to_string_pretty(&v).expect("settings serialize");
    let tmp = dir.join(format!("{SETTINGS_FILE}.tmp"));
    std::fs::write(&tmp, json + "\n")
        .and_then(|_| std::fs::rename(&tmp, &file))
        .map_err(|e| format!("{}를 쓸 수 없습니다 — {e}", file.display()))?;
    Ok(on)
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
        assert!(!text.contains("tsHost") && !text.contains("allowedLogins"), "no Tailscale keys (plan 261207): {text}");
        assert!(!text.contains("slack"), "no slack block by default: {text}");
    }

    #[test]
    fn slack_block_is_read() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join(SETTINGS_FILE),
            r#"{"slack": {"enabled": true, "holla": "C:/h/holla.exe", "workspace": "myteam", "channel": "D012"}}"#,
        )
        .unwrap();
        let s = load_or_create(d.path()).unwrap();
        let k = s.slack.unwrap();
        assert!(k.enabled);
        assert_eq!((k.holla.as_str(), k.workspace.as_str(), k.channel.as_str()), ("C:/h/holla.exe", "myteam", "D012"));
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
    fn bad_json_names_file_line_and_column() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(SETTINGS_FILE), "{\n  \"port\": 1,\n  oops\n}").unwrap();
        let e = load_or_create(d.path()).unwrap_err();
        assert!(e.contains("remote.json:3:"), "{e}");
    }

    #[test]
    fn unknown_field_and_port_zero_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(SETTINGS_FILE);
        std::fs::write(&f, r#"{"port": 1, "allowedLogin": []}"#).unwrap();
        assert!(load_or_create(d.path()).is_err());
        std::fs::write(&f, r#"{"port": 0}"#).unwrap();
        assert!(load_or_create(d.path()).unwrap_err().contains("port"));
    }

    /// plan 261207 §4.1: a remote.json written before Tailscale was removed still has `tsHost`
    /// and `allowedLogins`. It loads (any value, nothing kept — remote and the tunnel still start),
    /// a rewrite leaves the two keys out, and every other unknown key is still a start error.
    #[test]
    fn old_tailscale_keys_load_are_dropped_on_rewrite_and_other_unknown_keys_still_fail() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(SETTINGS_FILE);
        let old = r#"{"port": 47001, "tsHost": "pc.tn.ts.net", "allowedLogins": ["a@b.c"], "startOn": true, "tunnelPort": 50000}"#;
        std::fs::write(&f, old).unwrap();
        let s = load_or_create(d.path()).unwrap();
        assert_eq!((s.port, s.start_on, s.tunnel_port), (47001, true, Some(50000)));
        assert!(read_start_on(d.path()), "app start reads the old file and turns remote on");
        // any value, even one the old check refused: an old file never stops remote for these keys
        for v in [r#"{"tsHost": "pc.tn.ts.net:8443"}"#, r#"{"tsHost": 7, "allowedLogins": null}"#, r#"{"allowedLogins": [{"x": 1}]}"#] {
            std::fs::write(&f, v).unwrap();
            assert!(load_or_create(d.path()).is_ok(), "{v}");
        }
        // written back: the struct leaves them out, and so does the file rewrite (`set_start_on`)
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("tsHost") && !json.contains("allowedLogins"), "{json}");
        std::fs::write(&f, old).unwrap();
        assert_eq!(set_start_on(d.path(), false), Ok(false));
        let after = std::fs::read_to_string(&f).unwrap();
        let keys = serde_json::from_str::<serde_json::Value>(&after).unwrap().as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys, ["port", "startOn", "tunnelPort"], "{after}");
        assert!(!load_or_create(d.path()).unwrap().start_on);
        // any other unknown key is still refused, naming the line (deny_unknown_fields stays)
        std::fs::write(&f, "{\n  \"tsHost\": \"pc\",\n  \"tsHosts\": \"pc\"\n}").unwrap();
        assert!(load_or_create(d.path()).unwrap_err().contains("remote.json:3:"));
        std::fs::write(&f, r#"{"allowedLogins": [], "allowedLogin": []}"#).unwrap();
        assert!(load_or_create(d.path()).is_err());
        assert!(!read_start_on(d.path()));
    }

    /// The phone-login QR base (plan 261207 B1): the tunnel port's own address, only when usable.
    #[test]
    fn tunnel_url_is_the_tunnel_port_address_when_usable() {
        let with = |p: Option<u16>| RemoteSettings { port: 47001, tunnel_port: p, ..Default::default() }.tunnel_url();
        assert_eq!(with(Some(50000)), Some("http://127.0.0.1:50000".into()));
        assert_eq!(with(None), None, "no tunnelPort: no QR");
        assert_eq!(with(Some(1023)), None, "an unusable tunnelPort: no QR");
        assert_eq!(with(Some(47001)), None);
    }

    /// plan 261204 §4.1: `startOn` absent = off (existing files unchanged in meaning); a new file
    /// shows it (false) so it can be found.
    #[test]
    fn start_on_defaults_to_off_and_a_new_file_shows_it() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(SETTINGS_FILE), r#"{"port": 47001}"#).unwrap();
        assert!(!load_or_create(d.path()).unwrap().start_on);
        std::fs::write(d.path().join(SETTINGS_FILE), r#"{"port": 47001, "startOn": true}"#).unwrap();
        assert!(load_or_create(d.path()).unwrap().start_on);
        std::fs::write(d.path().join(SETTINGS_FILE), r#"{"startOn": "yes"}"#).unwrap();
        assert!(load_or_create(d.path()).is_err(), "a wrong type is a start error like the other keys");
        let e = tempfile::tempdir().unwrap();
        load_or_create(e.path()).unwrap();
        let text = std::fs::read_to_string(e.path().join(SETTINGS_FILE)).unwrap();
        assert!(text.contains("\"startOn\": false"), "{text}");
    }

    /// `tunnel` is read as written (checked only when it starts); a typo inside is a start error
    /// like the rest of the file; absent = none, and a new file has none.
    #[test]
    fn tunnel_block_is_read_and_unknown_keys_refused() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(SETTINGS_FILE);
        std::fs::write(&f, r#"{"tunnel": {"exe": "C:/t/tun.exe", "args": ["-c", "x.toml"], "cwd": "C:/t"}}"#).unwrap();
        let t = load_or_create(d.path()).unwrap().tunnel.unwrap();
        assert_eq!(t, TunnelSpec { exe: "C:/t/tun.exe".into(), args: vec!["-c".into(), "x.toml".into()], cwd: "C:/t".into() });
        std::fs::write(&f, r#"{"tunnel": {"exe": "relative.exe"}}"#).unwrap();
        let t = load_or_create(d.path()).unwrap().tunnel.unwrap();
        assert_eq!((t.args.len(), t.cwd.as_str()), (0, ""), "args and cwd are optional; values are checked at start");
        std::fs::write(&f, "{\n  \"tunnel\": {\"exe\": \"C:/t/tun.exe\", \"arg\": []}\n}").unwrap();
        assert!(load_or_create(d.path()).unwrap_err().contains("remote.json:2:"));
        std::fs::write(&f, r#"{"port": 47001}"#).unwrap();
        assert_eq!(load_or_create(d.path()).unwrap().tunnel, None);
        let e = tempfile::tempdir().unwrap();
        load_or_create(e.path()).unwrap();
        assert!(!std::fs::read_to_string(e.path().join(SETTINGS_FILE)).unwrap().contains("tunnel"));
    }

    #[test]
    fn tunnel_port_is_optional_and_checked_at_start() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(SETTINGS_FILE), r#"{"port": 47001, "tunnelPort": 50000}"#).unwrap();
        let s = load_or_create(d.path()).unwrap();
        assert_eq!((s.tunnel_port, s.tunnel_port_check()), (Some(50000), Ok(Some(50000))));
        let with = |p: Option<u16>| RemoteSettings { port: 47001, tunnel_port: p, ..Default::default() };
        assert_eq!(with(None).tunnel_port_check(), Ok(None));
        assert!(with(Some(1023)).tunnel_port_check().unwrap_err().contains("1024"));
        assert!(with(Some(47001)).tunnel_port_check().unwrap_err().contains("port 와 달라야"));
        assert_eq!(with(Some(1024)).tunnel_port_check(), Ok(Some(1024)));
        let e = tempfile::tempdir().unwrap();
        load_or_create(e.path()).unwrap();
        assert!(!std::fs::read_to_string(e.path().join(SETTINGS_FILE)).unwrap().contains("tunnelPort"));
    }

    /// App start asks without creating anything; anything but a readable `true` is off.
    #[test]
    fn read_start_on_never_creates_and_is_off_unless_true() {
        let d = tempfile::tempdir().unwrap();
        assert!(!read_start_on(d.path()));
        assert!(!d.path().join(SETTINGS_FILE).exists(), "read_start_on created remote.json");
        let f = d.path().join(SETTINGS_FILE);
        std::fs::write(&f, "{ broken").unwrap();
        assert!(!read_start_on(d.path()));
        std::fs::write(&f, r#"{"startOn": true, "unknownKey": 1}"#).unwrap();
        assert!(!read_start_on(d.path()), "a file that would not load does not turn remote on");
        std::fs::write(&f, "\u{feff}{\"startOn\": true}").unwrap();
        assert!(read_start_on(d.path()));
    }

    /// `remote_start_on_set`: only `startOn` changes; every other key, its value and its order stay
    /// (the removed Tailscale keys go: `old_tailscale_keys_…`).
    #[test]
    fn set_start_on_changes_only_that_key_and_keeps_the_order() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(SETTINGS_FILE);
        let before = r#"{"tunnelPort": 50000, "port": 47001, "slack": {"enabled": false, "holla": "C:/h/holla.exe", "workspace": "w", "channel": "D1"}}"#;
        std::fs::write(&f, before).unwrap();
        assert_eq!(set_start_on(d.path(), true), Ok(true));
        let keys = |t: &str| serde_json::from_str::<serde_json::Value>(t).unwrap().as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        let after = std::fs::read_to_string(&f).unwrap();
        assert_eq!(keys(&after), ["tunnelPort", "port", "slack", "startOn"]);
        let s = load_or_create(d.path()).unwrap();
        assert!(s.start_on);
        assert_eq!((s.port, s.tunnel_port), (47001, Some(50000)));
        assert_eq!(s.slack.unwrap().holla, "C:/h/holla.exe");
        // set again: the key keeps its place
        assert_eq!(set_start_on(d.path(), false), Ok(false));
        let again = std::fs::read_to_string(&f).unwrap();
        assert_eq!(keys(&again), ["tunnelPort", "port", "slack", "startOn"]);
        assert!(!load_or_create(d.path()).unwrap().start_on);
        assert!(!d.path().join(format!("{SETTINGS_FILE}.tmp")).exists());
    }

    #[test]
    fn set_start_on_creates_a_missing_file_and_never_overwrites_a_broken_one() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(set_start_on(d.path(), true), Ok(true));
        let s = load_or_create(d.path()).unwrap();
        assert!(s.start_on);
        assert_eq!(s.port, DEFAULT_PORT);
        let f = d.path().join(SETTINGS_FILE);
        std::fs::write(&f, "{\n  \"port\": 1,\n  oops\n}").unwrap();
        let e = set_start_on(d.path(), false).unwrap_err();
        assert!(e.contains("remote.json:3:"), "{e}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{\n  \"port\": 1,\n  oops\n}");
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
