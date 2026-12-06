//! Shell panes start again in their last folder (plan 261204 창분할_경로열기 §6, H5).
//!
//! The app cannot ask a shell where it is (PowerShell's `cd` does not even move the process's
//! own current directory), so a plain shell pane is started with a small prompt tail that
//! reports the folder at every prompt, and the app keeps the last one:
//!
//! * `pwsh` / `powershell`: `-NoExit -EncodedCommand <script>` — the script wraps the prompt the
//!   user's profile set and puts OSC 7 (`ESC ] 7 ; file://localhost/<path> ESC \`) in front of
//!   its text. Not added when the profile or the pane already passes a command, a file or
//!   `-NoExit` (the user's own setting wins). The profile file itself is never edited.
//! * `cmd`: `PROMPT` = `$e]9;9;$P$e\` + the original prompt (OSC 9;9, ConEmu / Windows Terminal).
//! * `bash` (Git Bash / MSYS): `PROMPT_COMMAND` = a function printing OSC 7 with `pwd -W`
//!   (`C:/…`), then `;` and the pane's / profile's own `PROMPT_COMMAND`. Another bash (WSL)
//!   reports `/home/…`, which [`dir_of`] refuses. A `.bashrc` that sets `PROMPT_COMMAND` outright
//!   replaces the tail (no reports then).
//! * Anything else (Claude Code, other agents, role panes): unchanged.
//!
//! The OSC in the output is data: it is parsed strictly ([`dir_of`]) and only ever used as the
//! folder a shell starts in — never run. The output path does no file system call; whether the
//! folder still exists is checked when the shell is started ([`start_dir`]).
//!
//! Flow: the PTY flush path feeds [`ShellDirs`] (a leaf lock, like `title::Titles`), which
//! remembers a changed folder; the prompt timer moves those into `Pane::last_dir` under `ws` and
//! asks the saver to write workspace.json (`launcher::apply_shell_dirs`).

use crate::title::OscReader;
use crate::workspace::Pane;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Longest folder kept (characters).
pub const PATH_MAX: usize = 1024;
/// Longest OSC body read (bytes); a longer one is dropped.
pub const BODY_MAX: usize = 4096;

/// The shells that get a prompt tail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    /// `pwsh` (PowerShell 7) or `powershell` (Windows PowerShell 5.1).
    Pwsh,
    /// `cmd`.
    Cmd,
    /// `bash` (Git Bash / MSYS; WSL's reports are refused).
    Bash,
}

/// The shell a resolved command is, by its file name (stem, case-insensitive).
pub fn shell_kind(cmd: &Path) -> Option<ShellKind> {
    let stem = cmd.file_stem()?.to_str()?.to_ascii_lowercase();
    match stem.as_str() {
        "pwsh" | "powershell" => Some(ShellKind::Pwsh),
        "cmd" => Some(ShellKind::Cmd),
        "bash" => Some(ShellKind::Bash),
        _ => None,
    }
}

/// The shell of `pane` running `cmd` when it is a plain terminal pane (no role, not an applet)
/// whose command is a known shell; `None` leaves the pane as it always was.
pub fn target(pane: &Pane, cmd: &Path) -> Option<ShellKind> {
    if pane.role.is_some() || pane.kind.is_applet() {
        return None;
    }
    shell_kind(cmd)
}

/// Where a shell pane starts: its last folder when that is still a valid local path and an
/// existing folder, else its working folder.
pub fn start_dir(pane: &Pane) -> PathBuf {
    pane.last_dir
        .as_deref()
        .and_then(Path::to_str)
        .and_then(check_path)
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| pane.cwd.clone())
}

// ───────────────────────── prompt tails ─────────────────────────

/// PowerShell script of the pwsh/powershell tail (Windows PowerShell 5.1 and PowerShell 7).
/// The original prompt is called first, so it still sees the last command's `$?`; the host's
/// rules are kept (its first output object as text, `PS>` when empty); OSC 7 goes in front only
/// for a FileSystem location, every path segment percent-encoded (spaces, Hangul, `%`, `#`).
pub const PWSH_PROMPT: &str = r#"$global:__agentboard_prompt = $function:prompt
function global:prompt {
    $r = & $global:__agentboard_prompt
    $t = "$(@($r)[0])"
    if ($t -eq '') { $t = 'PS>' }
    try {
        $l = $executionContext.SessionState.Path.CurrentLocation
        if ($l.Provider.Name -eq 'FileSystem') {
            $u = ($l.ProviderPath -split '\\' | ForEach-Object { if ($_ -match '^[A-Za-z]:$') { $_ } else { [Uri]::EscapeDataString($_) } }) -join '/'
            $t = "$([char]27)]7;file://localhost/$u$([char]27)\" + $t
        }
    } catch {}
    $t
}
"#;

/// The cmd tail: OSC 9;9 with the current folder, in front of the original prompt.
pub const CMD_PROMPT_HEAD: &str = "$e]9;9;$P$e\\";

/// The bash tail (`PROMPT_COMMAND`): OSC 7 with `pwd -W` (MSYS: `C:/…`; elsewhere `$PWD`),
/// every byte but `A-Za-z0-9/._~:-` percent-encoded; the last command's `$?` is given back, so a
/// `PROMPT_COMMAND` or `PS1` after it still sees it.
pub const BASH_PROMPT_COMMAND: &str = r#"__agentboard_osc7(){ local r=$? LC_ALL=C p u c h i; p=$(builtin pwd -W 2>/dev/null) || p=$PWD; u=; for ((i=0;i<${#p};i++)); do c=${p:i:1}; case $c in [a-zA-Z0-9/._~:-]) u+=$c;; *) printf -v h '%%%02X' "'$c"; u+=$h;; esac; done; printf '\033]7;file://localhost/%s\033\\' "${u#/}"; return $r; }; __agentboard_osc7"#;

/// `PROMPT_COMMAND` for a bash pane: [`BASH_PROMPT_COMMAND`], then `;` and `original` (not twice).
pub fn bash_prompt_command(original: Option<&str>) -> String {
    match original.map(str::trim).filter(|o| !o.is_empty()) {
        Some(o) if o.contains("__agentboard_osc7") => o.to_string(),
        Some(o) => format!("{BASH_PROMPT_COMMAND};{o}"),
        None => BASH_PROMPT_COMMAND.to_string(),
    }
}

/// `-EncodedCommand` value of `script`: base64 of its UTF-16LE bytes.
pub fn encoded_command(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&bytes)
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// True when `args` already give PowerShell something to run or keep it open: `-Command`,
/// `-File`, `-EncodedCommand`, `-CommandWithArgs`, `-NoExit`, written with `-`, `--` or `/`, in
/// any case, or abbreviated the way PowerShell accepts (`-c`, `-f`, `-e`, `-ec`, `-noe`, `-cwa`).
pub fn has_user_command(args: &[String]) -> bool {
    args.iter().any(|a| {
        let name = if let Some(n) = a.strip_prefix("--").or_else(|| a.strip_prefix('-')).or_else(|| a.strip_prefix('/')) {
            n.to_ascii_lowercase()
        } else {
            return false;
        };
        let prefix_of = |full: &str, min: usize| name.len() >= min && full.starts_with(name.as_str());
        prefix_of("command", 1)
            || prefix_of("file", 1)
            || prefix_of("encodedcommand", 1)
            || name == "ec"
            || name == "cwa"
            || prefix_of("commandwithargs", 8)
            || prefix_of("noexit", 3)
    })
}

/// `PROMPT` for a cmd pane: [`CMD_PROMPT_HEAD`] + `original` (not twice).
pub fn cmd_prompt(original: &str) -> String {
    if original.starts_with(CMD_PROMPT_HEAD) {
        original.to_string()
    } else {
        format!("{CMD_PROMPT_HEAD}{original}")
    }
}

fn get_ci(env: &BTreeMap<String, String>, key: &str) -> Option<String> {
    env.iter().find(|(k, v)| k.eq_ignore_ascii_case(key) && !v.is_empty()).map(|(_, v)| v.clone())
}

/// Adds the tail of `kind` to a plain shell pane's merged `args` / `env` (`launcher::plan_spawn`).
/// cmd's original prompt is the pane's `PROMPT`, else the profile's, else the app's own
/// (`parent_prompt`), else `$P$G` (cmd's default); bash's `PROMPT_COMMAND` follows the tail: the
/// pane's, else the profile's. Environment names are case-insensitive.
pub fn add_tail(
    kind: ShellKind,
    args: &mut Vec<String>,
    env: &mut BTreeMap<String, String>,
    profile_env: &BTreeMap<String, String>,
    pane_env: &BTreeMap<String, String>,
    parent_prompt: Option<String>,
) {
    match kind {
        ShellKind::Pwsh => {
            if !has_user_command(args) {
                args.push("-NoExit".to_string());
                args.push("-EncodedCommand".to_string());
                args.push(encoded_command(PWSH_PROMPT));
            }
        }
        ShellKind::Cmd => {
            let original = get_ci(pane_env, "PROMPT")
                .or_else(|| get_ci(profile_env, "PROMPT"))
                .or(parent_prompt.filter(|p| !p.is_empty()))
                .unwrap_or_else(|| "$P$G".to_string());
            env.retain(|k, _| !k.eq_ignore_ascii_case("PROMPT"));
            env.insert("PROMPT".to_string(), cmd_prompt(&original));
        }
        ShellKind::Bash => {
            let original = get_ci(pane_env, "PROMPT_COMMAND").or_else(|| get_ci(profile_env, "PROMPT_COMMAND"));
            env.retain(|k, _| !k.eq_ignore_ascii_case("PROMPT_COMMAND"));
            env.insert("PROMPT_COMMAND".to_string(), bash_prompt_command(original.as_deref()));
        }
    }
}

// ───────────────────────── parsing ─────────────────────────

/// The folder an OSC body reports, or `None` for anything else or anything not accepted:
/// * `7;file://<host>/<X:/…>` — host empty or `localhost`, percent-decoded to UTF-8;
/// * `9;9;"X:\…"` or `9;9;X:\…`.
///
/// Refused: UNC paths and other hosts (no network path is touched at start), `\\?\`, relative
/// or drive-relative paths, control characters and NUL, other schemes, a raw `#` / `?` in the
/// URL, bad percent escapes, a path over [`PATH_MAX`] characters, a body over [`BODY_MAX`] bytes.
pub fn dir_of(body: &[u8]) -> Option<PathBuf> {
    if body.len() > BODY_MAX {
        return None;
    }
    if let Some(url) = body.strip_prefix(b"7;") {
        from_file_url(url)
    } else if let Some(rest) = body.strip_prefix(b"9;9;") {
        let s = std::str::from_utf8(rest).ok()?;
        let s = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s);
        check_path(s)
    } else {
        None
    }
}

fn from_file_url(url: &[u8]) -> Option<PathBuf> {
    let url = std::str::from_utf8(url).ok()?;
    if !url.get(..7)?.eq_ignore_ascii_case("file://") {
        return None;
    }
    let rest = &url[7..];
    let slash = rest.find('/')?;
    let host = &rest[..slash];
    if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
        return None;
    }
    let path = &rest[slash..];
    if path.contains(['#', '?']) {
        return None;
    }
    let decoded = String::from_utf8(percent_decode(path.as_bytes())?).ok()?;
    check_path(decoded.strip_prefix('/')?)
}

fn percent_decode(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            let hex = std::str::from_utf8(hex).ok()?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    Some(out)
}

/// A local absolute folder (`X:\…` or `X:/…`) as a Windows path, or `None`: empty, longer than
/// [`PATH_MAX`] characters, a control character, a character Windows does not allow in a path
/// (`"<>|?*`, a `:` past the drive), no drive letter (relative, UNC, `\\?\`) or drive-relative.
pub fn check_path(s: &str) -> Option<PathBuf> {
    if s.is_empty() || s.chars().count() > PATH_MAX || s.chars().any(|c| c.is_control()) {
        return None;
    }
    let b = s.as_bytes();
    if !(b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')) {
        return None;
    }
    if s[2..].contains(['"', '<', '>', '|', '?', '*', ':']) {
        return None;
    }
    Some(PathBuf::from(s.replace('/', "\\")))
}

// ───────────────────────── per pane ─────────────────────────

#[derive(Debug, Default)]
struct Slot {
    /// Generation being read; `None` until the first output after [`ShellDirs::arm`].
    gen: Option<u64>,
    reader: OscReader,
    /// Last folder seen (a repeat is not reported again).
    last: Option<PathBuf>,
    /// Changed folder not yet taken by the timer.
    pending: Option<PathBuf>,
}

/// The folders the shell panes report (`AppState::shell_dirs`; leaf lock). Only armed panes
/// (shells, [`target`]) are read; other panes' output costs one map lookup.
#[derive(Debug, Default)]
pub struct ShellDirs {
    inner: Mutex<HashMap<String, Slot>>,
}

impl ShellDirs {
    /// `pane` is about to start a shell: read its output from the next generation on. A folder
    /// not taken yet stays pending.
    pub fn arm(&self, pane: &str) {
        let mut g = self.inner.lock().unwrap();
        let slot = g.entry(pane.to_string()).or_default();
        slot.gen = None;
        slot.reader = OscReader::default();
    }

    /// The pane is not a shell (anymore), or it left the model: stop reading it.
    pub fn forget(&self, pane: &str) {
        self.inner.lock().unwrap().remove(pane);
    }

    /// Output `chunk` of `pane`'s generation `gen` (PTY flush path: parsing only, no file
    /// system). A new generation starts with a fresh reader.
    pub fn feed(&self, pane: &str, gen: u64, chunk: &[u8]) {
        let mut g = self.inner.lock().unwrap();
        let Some(slot) = g.get_mut(pane) else { return };
        if slot.gen != Some(gen) {
            if slot.gen.is_some() {
                slot.reader = OscReader::default();
            }
            slot.gen = Some(gen);
        }
        let mut found = None;
        slot.reader.feed_with(chunk, |body| {
            if let Some(d) = dir_of(body) {
                found = Some(d);
            }
        });
        if let Some(d) = found {
            if slot.last.as_ref() != Some(&d) {
                slot.last = Some(d.clone());
                slot.pending = Some(d);
            }
        }
    }

    /// The changed folders since the last call, `(pane, folder)`.
    pub fn take_pending(&self) -> Vec<(String, PathBuf)> {
        let mut g = self.inner.lock().unwrap();
        g.iter_mut().filter_map(|(id, s)| s.pending.take().map(|d| (id.clone(), d))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn osc7(url: &str) -> Vec<u8> {
        format!("7;{url}").into_bytes()
    }

    fn p(s: &str) -> Option<PathBuf> {
        Some(PathBuf::from(s))
    }

    #[test]
    fn osc7_file_urls_hangul_space_percent_hash_and_hosts() {
        assert_eq!(dir_of(&osc7("file://localhost/C:/Users/me")), p(r"C:\Users\me"));
        assert_eq!(dir_of(&osc7("file:///C:/")), p(r"C:\"), "empty host, drive root");
        assert_eq!(dir_of(&osc7("FILE://LocalHost/d:/x")), p(r"d:\x"), "scheme and host in any case");
        assert_eq!(
            dir_of(&osc7("file://localhost/C:/%ED%95%9C%EA%B8%80%20%ED%8F%B4%EB%8D%94/a%25b%23c")),
            p(r"C:\한글 폴더\a%b#c"),
            "percent-encoded Hangul, space, % and #"
        );
        assert_eq!(dir_of(&osc7("file://localhost/C%3A/x")), p(r"C:\x"), "an encoded drive colon");
        assert_eq!(dir_of(&osc7("file://localhost/C:/한글 raw")), p(r"C:\한글 raw"), "raw UTF-8 too");
    }

    #[test]
    fn osc7_refuses_other_hosts_schemes_and_bad_urls() {
        for bad in [
            "file://server/C:/x",          // another host
            "file://localhost//server/share", // UNC
            "file://localhost/%5C%5Cserver%5Cshare", // UNC, encoded
            "file://localhost/%5C%5C%3F%5CC:%5Cx", // \\?\
            "http://localhost/C:/x",
            "file:/C:/x",
            "file:/한글",                   // a multi-byte character where the scheme ends
            "",
            "file://localhost",            // no path
            "file://localhost/",
            "file://localhost/x/y",        // no drive
            "file://localhost/C:x",        // drive-relative
            "file://localhost/C:/a#frag",  // raw # = a fragment
            "file://localhost/C:/a?q",
            "file://localhost/C:/a%2",     // cut escape
            "file://localhost/C:/a%zz",
            "file://localhost/C:/a%FF",    // not UTF-8
            "file://localhost/C:/a%00b",   // NUL
            "file://localhost/C:/a%1Bb",   // ESC
            "file://localhost/C:/a%0Ab",
            "file://localhost/C:/a%22b",   // a quote
            "file://localhost/C:/a:b",
        ] {
            assert_eq!(dir_of(&osc7(bad)), None, "{bad}");
        }
        assert_eq!(dir_of(b"7;file://localhost/C:/\xff"), None, "invalid UTF-8 body");
    }

    #[test]
    fn osc_9_9_quoted_and_bare() {
        assert_eq!(dir_of(br#"9;9;"C:\Program Files""#), p(r"C:\Program Files"));
        assert_eq!(dir_of("9;9;C:\\한글 폴더".as_bytes()), p(r"C:\한글 폴더"));
        assert_eq!(dir_of(br"9;9;C:\"), p(r"C:\"));
        for bad in [r"9;9;\\server\share", r"9;9;\\?\C:\x", r"9;9;relative\x", r"9;9;C:x", "9;9;", r#"9;9;"C:\a"b""#,
                    "9;9;C:\\a\u{7}", r"9;4;1;50", r"9;C:\x", "0;C:\\title", "8;;file:///C:/x"] {
            assert_eq!(dir_of(bad.as_bytes()), None, "{bad:?}");
        }
    }

    #[test]
    fn length_limits() {
        let ok = format!("C:\\{}", "a".repeat(PATH_MAX - 3));
        assert_eq!(check_path(&ok), Some(PathBuf::from(&ok)));
        let long = format!("C:\\{}", "a".repeat(PATH_MAX - 2));
        assert_eq!(check_path(&long), None, "over {PATH_MAX} characters");
        assert_eq!(dir_of(format!("9;9;{long}").as_bytes()), None);
        // a body over BODY_MAX bytes is dropped before parsing
        let body = format!("7;file://localhost/C:/{}", "%41".repeat(BODY_MAX / 3));
        assert!(body.len() > BODY_MAX);
        assert_eq!(dir_of(body.as_bytes()), None);
    }

    #[test]
    fn shell_dirs_read_cut_oscs_bel_and_st_and_report_changes_once() {
        let d = ShellDirs::default();
        d.feed("p1", 1, b"\x1b]9;9;C:\\x\x1b\\");
        assert!(d.take_pending().is_empty(), "not armed: not read");

        d.arm("p1");
        let whole = "PS> \x1b]7;file://localhost/C:/%ED%95%9C%EA%B8%80\x1b\\PS C:\\한글> ".as_bytes().to_vec();
        for cut in 1..whole.len() {
            let d = ShellDirs::default();
            d.arm("p1");
            d.feed("p1", 1, &whole[..cut]);
            d.feed("p1", 1, &whole[cut..]);
            assert_eq!(d.take_pending(), vec![("p1".to_string(), PathBuf::from(r"C:\한글"))], "cut at {cut}");
        }
        d.feed("p1", 1, b"\x1b]9;9;\"C:\\a\"\x07"); // BEL
        assert_eq!(d.take_pending(), vec![("p1".to_string(), PathBuf::from(r"C:\a"))]);
        d.feed("p1", 1, b"\x1b]9;9;C:\\a\x07");
        assert!(d.take_pending().is_empty(), "the same folder again: nothing");
        d.feed("p1", 1, b"\x1b]9;9;C:\\b\x07 \x1b]9;9;C:\\c\x07 \x1b]9;9;\\\\srv\\s\x07");
        assert_eq!(d.take_pending(), vec![("p1".to_string(), PathBuf::from(r"C:\c"))], "the last good one of a chunk");
        assert!(d.take_pending().is_empty(), "taken once");

        // a new generation reads afresh (a cut OSC of the old one is not completed by it)
        d.feed("p1", 1, b"\x1b]9;9;C:\\old");
        d.feed("p1", 2, b"er\x07\x1b]9;9;C:\\new\x07");
        assert_eq!(d.take_pending(), vec![("p1".to_string(), PathBuf::from(r"C:\new"))]);
        // arm keeps a pending folder; forget drops everything
        d.feed("p1", 2, b"\x1b]9;9;C:\\kept\x07");
        d.arm("p1");
        assert_eq!(d.take_pending(), vec![("p1".to_string(), PathBuf::from(r"C:\kept"))]);
        d.feed("p1", 3, b"\x1b]9;9;C:\\gone\x07");
        d.forget("p1");
        assert!(d.take_pending().is_empty());
    }

    #[test]
    fn shell_kinds_by_command_stem() {
        for (cmd, kind) in [
            (r"C:\Program Files\PowerShell\7\pwsh.exe", Some(ShellKind::Pwsh)),
            (r"C:\Windows\System32\WindowsPowerShell\v1.0\PowerShell.EXE", Some(ShellKind::Pwsh)),
            (r"C:\Windows\system32\CMD.exe", Some(ShellKind::Cmd)),
            (r"C:\Users\me\.local\bin\claude.exe", None),
            (r"C:\Program Files\Git\bin\bash.exe", Some(ShellKind::Bash)),
            (r"C:\Windows\System32\BASH.EXE", Some(ShellKind::Bash)),
            (r"C:\tools\zsh.exe", None),
            (r"C:\tools\cmder.exe", None),
        ] {
            assert_eq!(shell_kind(Path::new(cmd)), kind, "{cmd}");
        }
    }

    #[test]
    fn base64_and_encoded_command() {
        for (raw, b64) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(raw.as_bytes()), b64);
        }
        assert_eq!(encoded_command("a"), "YQA=", "UTF-16LE");
        assert_eq!(encoded_command("가"), "AKw=", "U+AC00 little-endian");
    }

    #[test]
    fn user_commands_and_noexit_win() {
        let has = |a: &[&str]| has_user_command(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        for yes in [&["-Command", "x"][..], &["-c", "x"], &["-File", "a.ps1"], &["-f", "a.ps1"], &["-EncodedCommand", "AA"],
                    &["-e", "AA"], &["-ec", "AA"], &["-NoExit"], &["-noe"], &["/Command", "x"], &["--command", "x"],
                    &["-NoLogo", "-COMMAND", "x"], &["-cwa", "x"], &["-CommandWithArgs", "x"]] {
            assert!(has(yes), "{yes:?}");
        }
        for no in [&[][..], &["-NoLogo"], &["-NoProfile", "-ExecutionPolicy", "Bypass"], &["-nop"], &["-WorkingDirectory", "C:\\x"],
                   &["-Login"], &["-NonInteractive"], &["command"]] {
            assert!(!has(no), "{no:?}");
        }
    }

    #[test]
    fn tails_for_pwsh_and_cmd() {
        let env0 = BTreeMap::new();
        let mut args = vec!["-NoLogo".to_string()];
        let mut env = BTreeMap::new();
        add_tail(ShellKind::Pwsh, &mut args, &mut env, &env0, &env0, None);
        assert_eq!(args[..3], ["-NoLogo", "-NoExit", "-EncodedCommand"]);
        assert_eq!(args[3], encoded_command(PWSH_PROMPT));
        assert!(env.is_empty());
        let mut args = vec!["-Command".to_string(), "Get-Date".to_string()];
        add_tail(ShellKind::Pwsh, &mut args, &mut env, &env0, &env0, None);
        assert_eq!(args, ["-Command", "Get-Date"], "the user's command wins");

        let cmd_env = |pane: &[(&str, &str)], profile: &[(&str, &str)], parent: Option<&str>| {
            let m = |kv: &[(&str, &str)]| kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
            let mut env = m(profile);
            env.extend(m(pane));
            let mut args = Vec::new();
            add_tail(ShellKind::Cmd, &mut args, &mut env, &m(profile), &m(pane), parent.map(str::to_string));
            assert!(args.is_empty());
            env
        };
        let only = |v: &str| BTreeMap::from([("PROMPT".to_string(), v.to_string())]);
        assert_eq!(cmd_env(&[], &[], None), only("$e]9;9;$P$e\\$P$G"), "cmd's default");
        assert_eq!(cmd_env(&[], &[], Some("[$P]")), only("$e]9;9;$P$e\\[$P]"), "the app's own PROMPT");
        assert_eq!(cmd_env(&[], &[("prompt", "P>")], Some("[$P]")), only("$e]9;9;$P$e\\P>"), "the profile's, any case");
        assert_eq!(cmd_env(&[("Prompt", "W>")], &[("PROMPT", "P>")], Some("x")), only("$e]9;9;$P$e\\W>"), "the pane's first");
        assert_eq!(cmd_env(&[], &[], Some("$e]9;9;$P$e\\$P$G")), only("$e]9;9;$P$e\\$P$G"), "not twice");
        let mut other = cmd_env(&[("A", "1")], &[], None);
        assert_eq!(other.remove("A").as_deref(), Some("1"), "other variables kept");
    }

    #[test]
    fn bash_tail_goes_in_front_of_the_own_prompt_command_once() {
        let m = |kv: &[(&str, &str)]| kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
        let bash_env = |pane: &[(&str, &str)], profile: &[(&str, &str)]| {
            let mut env = m(profile);
            env.extend(m(pane));
            let mut args = vec!["--login".to_string(), "-i".to_string()];
            add_tail(ShellKind::Bash, &mut args, &mut env, &m(profile), &m(pane), Some("ignored".into()));
            assert_eq!(args, ["--login", "-i"], "no arguments added");
            env
        };
        let only = |v: String| BTreeMap::from([("PROMPT_COMMAND".to_string(), v)]);
        assert_eq!(bash_env(&[], &[]), only(BASH_PROMPT_COMMAND.to_string()));
        assert_eq!(bash_env(&[], &[("PROMPT_COMMAND", "history -a")]), only(format!("{BASH_PROMPT_COMMAND};history -a")));
        assert_eq!(
            bash_env(&[("prompt_command", " mine ")], &[("PROMPT_COMMAND", "profile's")]),
            only(format!("{BASH_PROMPT_COMMAND};mine")),
            "the pane's first, any case"
        );
        let once = format!("{BASH_PROMPT_COMMAND};history -a");
        assert_eq!(bash_env(&[("PROMPT_COMMAND", &once)], &[]), only(once.clone()), "not twice");
        assert!(BASH_PROMPT_COMMAND.contains("pwd -W") && BASH_PROMPT_COMMAND.contains("return $r"));
    }

    #[test]
    fn a_wsl_or_unix_folder_is_refused() {
        // WSL bash has no `pwd -W`: the tail reports `$PWD` without its leading slash
        for url in ["file://localhost/home/me/proj", "file://localhost/mnt/c/Users", "file:///home/me", "file://localhost//home/me"] {
            assert_eq!(dir_of(&osc7(url)), None, "{url}");
        }
        assert_eq!(dir_of(b"9;9;/home/me"), None);
    }
}
