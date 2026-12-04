//! This PC's terminal theme for Claude panes (plan 261202 상태바버튼 §5, T2).
//!
//! Claude Code draws its own RGB colours from its theme (dark/light), so a light terminal needs a
//! light Claude. Its `auto` theme asks the terminal's background (OSC 11), but ConPTY swallows
//! that question and any answer typed back (gate test 12-04, `teams/remote/term-theme`), so the
//! app starts each Claude pane with this PC's theme of that moment: role panes get `"theme"` in
//! their settings file, plain panes running `claude` a settings file with only `"theme"`. A
//! running Claude keeps the theme it started with; [`TermThemeState::launched`] tells the board
//! (`claudeThemes`), and the screen raises the contrast of a pane whose Claude theme no longer
//! matches its terminal.
//!
//! This PC's window says which theme it shows (`term_theme_set`; refused from remote clients —
//! a phone's theme is its own). Saved in `%APPDATA%/agentboard/ui.json` (`{"termTheme"}`), a file
//! only the app writes (settings.json is the user's). Missing or unreadable → dark, as before.
//! The state lock is a leaf.

use crate::workspace::PaneId;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The saved theme, in the app's data folder.
pub const FILE_NAME: &str = "ui.json";
/// Its key in [`FILE_NAME`].
pub const KEY: &str = "termTheme";

/// Wire / file / Claude Code settings form: `"dark"` | `"light"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TermTheme {
    #[default]
    Dark,
    Light,
}

impl TermTheme {
    pub fn parse(s: &str) -> Option<TermTheme> {
        match s {
            "dark" => Some(TermTheme::Dark),
            "light" => Some(TermTheme::Light),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TermTheme::Dark => "dark",
            TermTheme::Light => "light",
        }
    }
}

#[derive(Default)]
struct Inner {
    file: Option<PathBuf>,
    current: TermTheme,
    /// The Claude theme each pane was started with, per generation (the latest spawn only).
    launched: HashMap<PaneId, (u64, TermTheme)>,
}

/// `AppState::term_theme`.
#[derive(Default)]
pub struct TermThemeState {
    inner: Mutex<Inner>,
}

impl TermThemeState {
    /// Read the saved theme from `file` (missing / unreadable / another value → dark) and save
    /// there from now on.
    pub fn load(&self, file: PathBuf) {
        let saved = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get(KEY).and_then(|t| t.as_str()).and_then(TermTheme::parse));
        let mut g = self.inner.lock().unwrap();
        g.file = Some(file);
        g.current = saved.unwrap_or_default();
    }

    /// This PC's theme: the one new Claude panes start with.
    pub fn get(&self) -> TermTheme {
        self.inner.lock().unwrap().current
    }

    /// This PC's window shows `theme` now. Saved first (other keys of the file are kept); a save
    /// failure changes nothing. Returns whether it changed.
    pub fn set(&self, theme: TermTheme) -> Result<bool, String> {
        let mut g = self.inner.lock().unwrap();
        if g.current == theme {
            return Ok(false);
        }
        if let Some(file) = &g.file {
            let mut obj = std::fs::read_to_string(file)
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .filter(|v| v.is_object())
                .unwrap_or_else(|| serde_json::json!({}));
            obj[KEY] = serde_json::json!(theme.as_str());
            let text = serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())?;
            crate::memo::write_atomic(file, &text).map_err(|e| format!("터미널 테마를 저장할 수 없습니다 — {e}"))?;
        }
        g.current = theme;
        Ok(true)
    }

    /// Generation `gen` of `pane` started with Claude theme `theme` (`None`: not a Claude pane the
    /// app gave a theme to — any older record goes).
    pub fn note_spawn(&self, pane: &str, gen: u64, theme: Option<TermTheme>) {
        let mut g = self.inner.lock().unwrap();
        match theme {
            Some(t) => {
                g.launched.insert(pane.to_string(), (gen, t));
            }
            None => {
                g.launched.remove(pane);
            }
        }
    }

    /// The Claude theme generation `gen` of `pane` started with, if the app gave it one.
    pub fn launched(&self, pane: &str, gen: u64) -> Option<TermTheme> {
        self.inner.lock().unwrap().launched.get(pane).filter(|(g, _)| *g == gen).map(|(_, t)| *t)
    }

    /// A removed pane.
    pub fn forget(&self, pane: &str) {
        self.inner.lock().unwrap().launched.remove(pane);
    }
}

/// Whether the resolved command `cmd` is Claude Code itself: its file name is `claude`, with or
/// without an extension (`claude.exe`, the npm `claude.cmd` shim). Anything else — a wrapper
/// script, another agent — gets no theme: the app cannot tell what it runs.
pub fn is_claude_cmd(cmd: &Path) -> bool {
    cmd.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("claude"))
}

/// The settings file of a plain (no role) Claude pane: the theme only.
pub fn plain_settings_json(theme: TermTheme) -> serde_json::Value {
    serde_json::json!({ "theme": theme.as_str() })
}

/// Whether `args` already pass Claude Code a settings file (`--settings x` / `--settings=x`):
/// then the user's own wins and the app adds none.
pub fn has_settings_arg(args: &[String]) -> bool {
    args.iter().any(|a| a == "--settings" || a.starts_with("--settings="))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_names() {
        assert_eq!(TermTheme::parse("dark"), Some(TermTheme::Dark));
        assert_eq!(TermTheme::parse("light"), Some(TermTheme::Light));
        for junk in ["Light", "auto", "", "light-daltonized"] {
            assert_eq!(TermTheme::parse(junk), None, "{junk}");
        }
        assert_eq!(TermTheme::Light.as_str(), "light");
        assert_eq!(serde_json::to_value(TermTheme::Light).unwrap(), serde_json::json!("light"));
        assert_eq!(TermTheme::default(), TermTheme::Dark);
    }

    #[test]
    fn ui_file_missing_broken_or_odd_is_dark() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join(FILE_NAME);
        let s = TermThemeState::default();
        assert_eq!(s.get(), TermTheme::Dark, "before load");
        s.load(f.clone());
        assert_eq!(s.get(), TermTheme::Dark, "no file");
        for (text, want) in [
            ("not json", TermTheme::Dark),
            (r#"{"termTheme":"blue"}"#, TermTheme::Dark),
            (r#"{"termTheme":3}"#, TermTheme::Dark),
            (r#"["light"]"#, TermTheme::Dark),
            (r#"{"termTheme":"light"}"#, TermTheme::Light),
            (r#"{"other":1,"termTheme":"dark"}"#, TermTheme::Dark),
        ] {
            std::fs::write(&f, text).unwrap();
            let s = TermThemeState::default();
            s.load(f.clone());
            assert_eq!(s.get(), want, "{text}");
        }
    }

    #[test]
    fn set_saves_keeps_other_keys_and_reports_change() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("sub").join(FILE_NAME); // the folder is made on demand
        let s = TermThemeState::default();
        s.load(f.clone());
        assert_eq!(s.set(TermTheme::Dark), Ok(false), "unchanged: nothing written");
        assert!(!f.exists());
        assert_eq!(s.set(TermTheme::Light), Ok(true));
        assert_eq!(s.get(), TermTheme::Light);
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v, serde_json::json!({ "termTheme": "light" }));
        std::fs::write(&f, r#"{"later":true,"termTheme":"light"}"#).unwrap();
        assert_eq!(s.set(TermTheme::Dark), Ok(true));
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v, serde_json::json!({ "later": true, "termTheme": "dark" }), "other keys kept");
        let again = TermThemeState::default();
        again.load(f);
        assert_eq!(again.get(), TermTheme::Dark, "read back at the next start");
    }

    #[test]
    fn a_failed_save_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("a-file");
        std::fs::write(&blocker, "x").unwrap();
        let s = TermThemeState::default();
        s.load(blocker.join(FILE_NAME)); // its folder is a file: cannot be written
        let e = s.set(TermTheme::Light).unwrap_err();
        assert!(e.starts_with("터미널 테마를 저장할 수 없습니다"), "{e}");
        assert_eq!(s.get(), TermTheme::Dark);
        let memory_only = TermThemeState::default(); // no file (tests, before load)
        assert_eq!(memory_only.set(TermTheme::Light), Ok(true));
        assert_eq!(memory_only.get(), TermTheme::Light);
    }

    #[test]
    fn launch_records_follow_the_generation() {
        let s = TermThemeState::default();
        assert_eq!(s.launched("p1", 1), None);
        s.note_spawn("p1", 1, Some(TermTheme::Light));
        assert_eq!(s.launched("p1", 1), Some(TermTheme::Light));
        assert_eq!(s.launched("p1", 2), None, "another generation: unknown");
        s.note_spawn("p1", 2, Some(TermTheme::Dark));
        assert_eq!(s.launched("p1", 2), Some(TermTheme::Dark), "a respawn takes the new value");
        assert_eq!(s.launched("p1", 1), None);
        s.note_spawn("p1", 3, None);
        assert_eq!(s.launched("p1", 3), None, "no longer a themed Claude pane");
        s.note_spawn("p2", 1, Some(TermTheme::Light));
        s.forget("p2");
        assert_eq!(s.launched("p2", 1), None);
    }

    #[test]
    fn claude_is_known_by_its_command_name_only() {
        for yes in [r"C:\Users\u\.local\bin\claude.exe", r"C:\npm\claude.cmd", "CLAUDE.EXE", "claude", "/usr/bin/claude"] {
            assert!(is_claude_cmd(Path::new(yes)), "{yes}");
        }
        for no in [r"C:\x\claude-demo.cmd", r"C:\Windows\System32\cmd.exe", "pwsh.exe", "node.exe", r"C:\claude\run.cmd", "claudex.exe"] {
            assert!(!is_claude_cmd(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn plain_settings_and_the_users_own_settings_flag() {
        assert_eq!(plain_settings_json(TermTheme::Light), serde_json::json!({ "theme": "light" }));
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(has_settings_arg(&s(&["--resume", "--settings", "x.json"])));
        assert!(has_settings_arg(&s(&["--settings={\"a\":1}"])));
        assert!(!has_settings_arg(&s(&["--resume", "--setting-sources", "user"])));
        assert!(!has_settings_arg(&[]));
    }
}
