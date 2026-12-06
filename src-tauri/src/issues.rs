//! Issue folders, laid out like the workspace issue rule (plan 261206 §4.2, F5 = A):
//! `<tab workspace>/issues/<YYMMDD_요약>/{01.입수자료,03.산출물}` plus one row in
//! `issues/README.md`'s `| 디렉토리 | 이슈 | 상태 |` table. Folders of the old layout
//! (`<YYYYMMDD-slug>/{input,output}`) are still read: [`Layout::of`] picks the sub-folder names.
//!
//! The folder name never holds a path separator, `..`, a Windows-forbidden character, a control
//! or format character, and does not end in a dot or space, so joining it under `issues/` can
//! never leave the tab workspace; the `issues` directory itself is checked (canonicalized) to
//! still be inside the workspace, so a junction planted there is refused. A clash gets `_2`,
//! `_3`, … — claimed with `create_dir` (not `_all`), so two concurrent creations never share a
//! folder.

use chrono::NaiveDate;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Maximum summary length in characters.
pub const SUMMARY_MAX: usize = 60;
/// Summary used when the title has no usable character.
pub const EMPTY_SUMMARY: &str = "issue";
/// Received material (sub-folder of a new-layout issue).
pub const INPUT_DIR: &str = "01.입수자료";
/// What we made (sub-folder of a new-layout issue).
pub const OUTPUT_DIR: &str = "03.산출물";
/// Sub-folders of an old-layout issue (`YYYYMMDD-slug/{input,output}`), still read.
pub const OLD_INPUT_DIR: &str = "input";
pub const OLD_OUTPUT_DIR: &str = "output";
/// The issue list in `issues/`.
pub const README: &str = "README.md";
/// Rule line of a README made by [`add_to_readme`] (no path: the app is public).
pub const README_RULE: &str = "규칙 = 작업공간 CLAUDE.md 의 이슈 절";
/// Table head of the issue list.
pub const TABLE_HEAD: &str = "| 디렉토리 | 이슈 | 상태 |";
const TABLE_RULE: &str = "|---|---|---|";
/// Status of a new row.
pub const NEW_STATUS: &str = "⏳ 진행";
/// Characters Windows refuses in a file name.
const FORBIDDEN: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Unicode format characters (general category Cf): invisible, so never part of a name.
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{0600}'..='\u{0605}' | '\u{061C}' | '\u{06DD}' | '\u{070F}' | '\u{0890}'..='\u{0891}'
        | '\u{08E2}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}'
        | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0001}'
        | '\u{E0020}'..='\u{E007F}')
}

/// A character that may never be part of an issue folder name.
fn is_banned(c: char) -> bool {
    FORBIDDEN.contains(&c) || c.is_control() || is_format(c)
}

/// Summary of `title` for the folder name: forbidden, control and format characters removed,
/// every run of white space one `_`, at most [`SUMMARY_MAX`] characters, no dot, space or `_`
/// at the end; [`EMPTY_SUMMARY`] when nothing is left.
pub fn summary(title: &str) -> String {
    let kept: String = title.chars().filter(|&c| c.is_whitespace() || !is_banned(c)).collect();
    let joined = kept.split_whitespace().collect::<Vec<_>>().join("_");
    let cut: String = joined.chars().take(SUMMARY_MAX).collect();
    let s = cut.trim_end_matches(|c: char| c == '.' || c == '_' || c.is_whitespace());
    if s.is_empty() {
        EMPTY_SUMMARY.to_string()
    } else {
        s.to_string()
    }
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}')
}

/// Whether `id` is an issue folder name this module makes or still reads (used to validate
/// stored links): new `YYMMDD_<summary>[_N]` (no forbidden / control / format character, no
/// leading or trailing space, no trailing dot) or old `YYYYMMDD-<slug>[-N]` (ASCII
/// alphanumerics, Hangul and `-`). Never a path: no separator, never `.` or `..`.
pub fn is_valid_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 64 * 4 {
        return false;
    }
    // `n` ASCII digits, then `sep`: the rest (`get`, so a multi-byte id never panics)
    let after_date = |n: usize, sep: char| -> Option<&str> {
        let date = id.get(..n)?;
        let rest = id.get(n..)?.strip_prefix(sep)?;
        date.bytes().all(|b| b.is_ascii_digit()).then_some(rest)
    };
    if let Some(rest) = after_date(6, '_') {
        return !rest.is_empty() && !rest.chars().any(is_banned) && rest.trim() == rest && !rest.ends_with('.');
    }
    if let Some(rest) = after_date(8, '-') {
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || is_hangul(c) || c == '-');
    }
    false
}

/// Sub-folder layout of one issue folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// `01.입수자료` / `03.산출물` (made by [`create`]).
    Current,
    /// `input` / `output` (made before plan 261206).
    Old,
}

impl Layout {
    /// The old names when the folder has `input` or `output` and neither new folder; the new
    /// names otherwise (also for a folder that has none yet). A link counts as present (users
    /// of the folder refuse it), so a planted link never switches the layout.
    pub fn of(issue_dir: &Path) -> Layout {
        let has = |name: &str| std::fs::symlink_metadata(issue_dir.join(name)).is_ok();
        if (has(OLD_INPUT_DIR) || has(OLD_OUTPUT_DIR)) && !has(INPUT_DIR) && !has(OUTPUT_DIR) {
            Layout::Old
        } else {
            Layout::Current
        }
    }

    /// Folder for received material.
    pub fn input(self) -> &'static str {
        match self {
            Layout::Current => INPUT_DIR,
            Layout::Old => OLD_INPUT_DIR,
        }
    }

    /// Folder for what we made.
    pub fn output(self) -> &'static str {
        match self {
            Layout::Current => OUTPUT_DIR,
            Layout::Old => OLD_OUTPUT_DIR,
        }
    }
}

/// Canonical `<tab_workspace>/issues`, which must exist and lie inside the canonical
/// workspace (a junction/symlink at `issues` pointing elsewhere is refused). Returns
/// `(canonical workspace, canonical issues)`.
fn checked_issues_root(tab_workspace: &Path) -> Result<(PathBuf, PathBuf), String> {
    let ws_real = std::fs::canonicalize(tab_workspace)
        .map_err(|_| "담당 탭의 작업 폴더를 찾을 수 없습니다".to_string())?;
    let issues_real = std::fs::canonicalize(tab_workspace.join("issues"))
        .map_err(|_| "담당 탭의 issues 폴더를 찾을 수 없습니다".to_string())?;
    if !issues_real.starts_with(&ws_real) || issues_real == ws_real {
        return Err("issues 폴더가 작업 폴더 밖을 가리킵니다 — 사용하지 않습니다".into());
    }
    Ok((ws_real, issues_real))
}

/// The folder of issue `issue` in `tab_workspace`, validated at use time: `issue` must be a
/// valid id, `issues/` must be inside the workspace and `issues/<issue>` must resolve to a
/// direct child of it (a junction/symlink planted there is refused). Returns the plain
/// (non-canonical) path `<tab_workspace>/issues/<issue>`.
pub fn resolve(tab_workspace: &Path, issue: &str) -> Result<PathBuf, String> {
    if !is_valid_id(issue) {
        return Err(format!("잘못된 이슈 id입니다: {issue}"));
    }
    let (_, issues_real) = checked_issues_root(tab_workspace)?;
    let dir = tab_workspace.join("issues").join(issue);
    let dir_real = std::fs::canonicalize(&dir).map_err(|_| format!("이슈 폴더를 찾을 수 없습니다: {issue}"))?;
    if dir_real.parent() != Some(issues_real.as_path()) || !dir_real.is_dir() {
        return Err(format!("이슈 폴더가 issues 폴더 밖을 가리킵니다 — 사용하지 않습니다: {issue}"));
    }
    Ok(dir)
}

/// Create `<tab_workspace>/issues/<YYMMDD_요약>[_N]/{01.입수자료,03.산출물}` (YYMMDD = `today`);
/// returns the id (the folder name) and the issue folder. The tab workspace must exist.
/// `02.회의` is made by people when needed. The README row is [`add_to_readme`]'s job.
pub fn create(tab_workspace: &Path, title: &str, today: NaiveDate) -> Result<(String, PathBuf), String> {
    if !tab_workspace.is_dir() {
        return Err("담당 탭의 작업 폴더가 없어 이슈 폴더를 만들 수 없습니다".into());
    }
    let issues = tab_workspace.join("issues");
    std::fs::create_dir_all(&issues).map_err(|e| format!("issues 폴더를 만들 수 없습니다 — {e}"))?;
    checked_issues_root(tab_workspace)?;
    let base = format!("{}_{}", today.format("%y%m%d"), summary(title));
    for n in 1..=1000u32 {
        let id = if n == 1 { base.clone() } else { format!("{base}_{n}") };
        let dir = issues.join(&id);
        match std::fs::create_dir(&dir) {
            Ok(()) => {
                for sub in [INPUT_DIR, OUTPUT_DIR] {
                    std::fs::create_dir(dir.join(sub))
                        .map_err(|e| format!("이슈 폴더의 {sub} 폴더를 만들 수 없습니다 — {e}"))?;
                }
                return Ok((id, dir));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("이슈 폴더를 만들 수 없습니다: {id} — {e}")),
        }
    }
    Err(format!("같은 이름의 이슈 폴더가 너무 많습니다: {base}"))
}

/// One README table cell: no line break, `|` escaped.
fn cell(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "\\|")
}

/// Whether `line` is a table row whose first cell is `디렉토리` (the issue list head).
fn is_list_head(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t[1..].split('|').next().map(str::trim) == Some("디렉토리")
}

/// `text` (README without BOM) with `row` added: after the last row of the first table whose
/// head starts with `| 디렉토리 |`, else a new table at the end. Line breaks follow the file
/// (`\r\n` when its first line break is one).
fn with_row(text: &str, row: &str) -> String {
    let eol = match text.find('\n') {
        Some(i) if i > 0 && text.as_bytes()[i - 1] == b'\r' => "\r\n",
        _ => "\n",
    };
    // (start, end without the line break, end with it) of every line
    let mut lines = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let end = text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
        let body = text[at..end].trim_end_matches(['\n', '\r']);
        lines.push((at, at + body.len(), end));
        at = end;
    }
    let head = lines.iter().position(|&(s, e, _)| is_list_head(&text[s..e]));
    if let Some(h) = head {
        let mut last = h;
        while last + 1 < lines.len() && text[lines[last + 1].0..lines[last + 1].1].trim_start().starts_with('|') {
            last += 1;
        }
        let (_, body_end, end) = lines[last];
        return if end == body_end {
            // the table's last row ends the file with no line break: keep it that way
            format!("{text}{eol}{row}")
        } else {
            format!("{}{row}{eol}{}", &text[..end], &text[end..])
        };
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    if !out.is_empty() {
        out.push_str(eol);
    }
    out.push_str(&format!("{TABLE_HEAD}{eol}{TABLE_RULE}{eol}{row}{eol}"));
    out
}

/// One README update at a time (read-modify-write).
static README_LOCK: Mutex<()> = Mutex::new(());

/// Add `` | `<id>/` | <title> | ⏳ 진행 | `` to `<tab_workspace>/issues/README.md` (see
/// [`with_row`]); a missing README is made with the table head and [`README_RULE`]. The file's
/// BOM and line breaks stay as they were. A README that is a link, not UTF-8 or not a file is
/// left alone (error). Returns the README path.
pub fn add_to_readme(tab_workspace: &Path, id: &str, title: &str) -> Result<PathBuf, String> {
    if !is_valid_id(id) {
        return Err(format!("잘못된 이슈 id입니다: {id}"));
    }
    checked_issues_root(tab_workspace)?;
    let path = tab_workspace.join("issues").join(README);
    let row = format!("| `{id}/` | {} | {NEW_STATUS} |", cell(title));
    let _g = README_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("issues/{README}를 읽을 수 없습니다 — {e}")),
        Ok(m) if m.file_type().is_symlink() => return Err(format!("issues/{README}가 링크입니다 — 고치지 않습니다")),
        Ok(m) if !m.is_file() => return Err(format!("issues/{README}가 파일이 아닙니다 — 고치지 않습니다")),
        Ok(_) => Some(std::fs::read(&path).map_err(|e| format!("issues/{README}를 읽을 수 없습니다 — {e}"))?),
    };
    let out = match bytes {
        None => format!("{README_RULE}\n\n{TABLE_HEAD}\n{TABLE_RULE}\n{row}\n").into_bytes(),
        Some(b) => {
            let (bom, body) = match b.strip_prefix(b"\xEF\xBB\xBF") {
                Some(rest) => (true, rest),
                None => (false, b.as_slice()),
            };
            let text = std::str::from_utf8(body)
                .map_err(|_| format!("issues/{README}가 UTF-8이 아닙니다 — 고치지 않습니다"))?;
            let mut out = if bom { b"\xEF\xBB\xBF".to_vec() } else { Vec::new() };
            out.extend_from_slice(with_row(text, &row).as_bytes());
            out
        }
    };
    std::fs::write(&path, out).map_err(|e| format!("issues/{README}에 쓸 수 없습니다 — {e}"))?;
    Ok(path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 25).unwrap()
    }

    #[test]
    fn summary_cleans_the_title() {
        assert_eq!(summary("Billing 오류: 결제 실패!"), "Billing_오류_결제_실패!");
        assert_eq!(summary("  ../..\\evil/  "), "....evil");
        assert_eq!(summary("a<b>c:d\"e/f\\g|h?i*j"), "abcdefghij");
        assert_eq!(summary("탭\t과   줄\n바꿈\u{3000}전각"), "탭_과_줄_바꿈_전각");
        assert_eq!(summary("제어\u{0007}·서식\u{200B}\u{202E}\u{FEFF}글자"), "제어·서식글자");
        assert_eq!(summary("끝의 점과 공백 . . "), "끝의_점과_공백");
        assert_eq!(summary("???"), EMPTY_SUMMARY);
        assert_eq!(summary(" \u{200B} "), EMPTY_SUMMARY);
        assert_eq!(summary("..."), EMPTY_SUMMARY);
        let long = "가".repeat(80);
        assert_eq!(summary(&long).chars().count(), SUMMARY_MAX);
        // the cut never leaves a trailing `_` or dot
        assert!(!summary(&format!("{} x", "a".repeat(59))).ends_with('_'));
        assert!(!summary(&format!("{}.x", "a".repeat(59))).ends_with('.'));
        for t in ["a/b", "..", "C:\\x", "\u{202E}gpj.exe", "x\u{0000}y"] {
            let s = summary(t);
            assert!(!s.chars().any(is_banned) && s != ".." && s != ".", "{t:?} → {s:?}");
        }
    }

    #[test]
    fn ids_new_and_old_shapes() {
        for ok in ["261025_결제_실패", "261025_결제_실패_2", "261025_a.b", "261025_SVOC 845", "20261025-결제-실패-x-3", "20261025-x"] {
            assert!(is_valid_id(ok), "{ok:?}");
        }
        for bad in [
            "", ".", "..", "x", "a/b", "261025_", "261025_a/b", "261025_a\\b", "261025_..\\x", "261025_a.", "261025_a ",
            "261025_ a", "261025_a:b", "261025_a\u{0007}", "261025_a\u{202E}", "2610_x", "26102a_x", "20261025-", "20261025-a_b",
            "20261025-a.b", "20261025-../x", "2026102-x", "a가나", "가나다라", "26102가_x", "2026102가-x",
        ] {
            assert!(!is_valid_id(bad), "{bad:?}");
        }
        assert!(!is_valid_id(&format!("261025_{}", "가".repeat(100))), "too long");
        assert!(is_valid_id(&format!("261025_{}_1000", "가".repeat(SUMMARY_MAX))), "the longest name create can make");
    }

    #[test]
    fn create_names_dedupes_and_makes_the_sub_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("billing");
        std::fs::create_dir(&ws).unwrap();
        let (id, dir) = create(&ws, "결제 실패 / ../x", day()).unwrap();
        assert_eq!(id, "261025_결제_실패_..x");
        assert!(is_valid_id(&id));
        assert_eq!(dir, ws.join("issues").join(&id));
        assert!(dir.join(INPUT_DIR).is_dir() && dir.join(OUTPUT_DIR).is_dir());
        assert!(!dir.join("02.회의").exists() && !dir.join("input").exists() && !dir.join("output").exists());
        assert_eq!(Layout::of(&dir), Layout::Current);
        let (id2, dir2) = create(&ws, "결제 실패 ..x", day()).unwrap();
        assert_eq!(id2, "261025_결제_실패_..x_2");
        assert!(dir2.join(OUTPUT_DIR).is_dir());
        let (id3, _) = create(&ws, "결제  실패\t..x", day()).unwrap();
        assert_eq!(id3, "261025_결제_실패_..x_3");
        assert!(is_valid_id(&id3) && !is_valid_id("a/b") && !is_valid_id("..") && !is_valid_id(""));
        // never escapes: everything created lives under <ws>/issues
        for e in std::fs::read_dir(tmp.path()).unwrap() {
            assert_eq!(e.unwrap().file_name(), "billing");
        }
        let (id4, _) = create(&ws, "..", day()).unwrap();
        assert_eq!(id4, "261025_issue");
        // a missing workspace is an error (Korean), nothing is created
        let err = create(&tmp.path().join("nope"), "x", day()).unwrap_err();
        assert!(err.contains("작업 폴더"), "{err}");
        assert!(!tmp.path().join("nope").exists());

        // resolve: valid ids inside the workspace only
        assert_eq!(resolve(&ws, &id).unwrap(), dir);
        assert!(resolve(&ws, "..").is_err());
        assert!(resolve(&ws, "261025_..\\..\\x").unwrap_err().contains("잘못된"));
        assert!(resolve(&ws, "261025_none").is_err());
        assert!(resolve(&tmp.path().join("nope"), &id).is_err());
    }

    #[test]
    fn old_layout_folders_are_still_read() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("e2e");
        let old = ws.join("issues").join("20261025-결제-실패");
        std::fs::create_dir_all(old.join("input")).unwrap();
        std::fs::create_dir_all(old.join("output")).unwrap();
        assert_eq!(resolve(&ws, "20261025-결제-실패").unwrap(), old);
        assert_eq!(Layout::of(&old), Layout::Old);
        assert_eq!((Layout::Old.input(), Layout::Old.output()), ("input", "output"));
        // one old folder is enough; a new folder next to it means the new layout
        std::fs::remove_dir(old.join("output")).unwrap();
        assert_eq!(Layout::of(&old), Layout::Old);
        std::fs::create_dir(old.join(OUTPUT_DIR)).unwrap();
        assert_eq!(Layout::of(&old), Layout::Current);
        // an empty folder (nothing yet) takes the new names
        let empty = ws.join("issues").join("261025_x");
        std::fs::create_dir(&empty).unwrap();
        assert_eq!((Layout::of(&empty).input(), Layout::of(&empty).output()), (INPUT_DIR, OUTPUT_DIR));
    }

    #[test]
    fn readme_is_made_with_the_table_and_rule() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("billing");
        std::fs::create_dir(&ws).unwrap();
        let (id, _) = create(&ws, "결제 실패", day()).unwrap();
        let p = add_to_readme(&ws, &id, "결제 | 실패\n둘째 줄").unwrap();
        assert_eq!(p, ws.join("issues").join(README));
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(
            text,
            format!("{README_RULE}\n\n| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `261025_결제_실패/` | 결제 \\| 실패 둘째 줄 | ⏳ 진행 |\n")
        );
        assert!(!text.contains(":\\") && !text.contains(":/"), "no path in the rule line");
        let (id2, _) = create(&ws, "결제 실패", day()).unwrap();
        add_to_readme(&ws, &id2, "결제 실패").unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.ends_with("| ⏳ 진행 |\n| `261025_결제_실패_2/` | 결제 실패 | ⏳ 진행 |\n"), "{text}");
        // refused ids and a workspace without issues/ change nothing
        assert!(add_to_readme(&ws, "../x", "x").is_err());
        let bare = tmp.path().join("bare");
        std::fs::create_dir(&bare).unwrap();
        assert!(add_to_readme(&bare, &id, "x").is_err());
        assert!(!bare.join("issues").exists());
    }

    /// Existing README: BOM and CRLF / LF kept, row after the first `| 디렉토리 |` table's last
    /// row (text after the table untouched), or a new table at the end.
    #[test]
    fn readme_row_keeps_bom_and_line_breaks() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ha");
        std::fs::create_dir_all(ws.join("issues")).unwrap();
        let p = ws.join("issues").join(README);
        let id = "261025_새_이슈";
        let row = "| `261025_새_이슈/` | 새 이슈 | ⏳ 진행 |";
        // (before, after); `\u{feff}` = the UTF-8 BOM bytes
        let cases: [(&str, String); 6] = [
            // CRLF + BOM, table then more text (and a second table with the same head)
            (
                "\u{feff}# HA\r\n\r\n|  디렉토리 | 이슈 | 상태 |\r\n|----|----|----|\r\n| `a/` | A | ✅ |\r\n\r\n끝\r\n| 디렉토리 | x | y |\r\n|---|---|---|\r\n",
                format!("\u{feff}# HA\r\n\r\n|  디렉토리 | 이슈 | 상태 |\r\n|----|----|----|\r\n| `a/` | A | ✅ |\r\n{row}\r\n\r\n끝\r\n| 디렉토리 | x | y |\r\n|---|---|---|\r\n"),
            ),
            // LF, no BOM, the table ends the file without a line break
            (
                "# x\n\n| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | A | ⏳ |",
                format!("# x\n\n| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n| `a/` | A | ⏳ |\n{row}"),
            ),
            // only the head and rule so far
            ("| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n", format!("| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n{row}\n")),
            // no issue table: a new one at the end (CRLF, BOM kept)
            (
                "\u{feff}# x\r\n\r\n| a | b |\r\n|---|---|\r\n",
                format!("\u{feff}# x\r\n\r\n| a | b |\r\n|---|---|\r\n\r\n| 디렉토리 | 이슈 | 상태 |\r\n|---|---|---|\r\n{row}\r\n"),
            ),
            // no table, no final line break
            ("# x", format!("# x\n\n| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n{row}\n")),
            // empty file
            ("", format!("| 디렉토리 | 이슈 | 상태 |\n|---|---|---|\n{row}\n")),
        ];
        for (before, after) in cases {
            std::fs::write(&p, before).unwrap();
            add_to_readme(&ws, id, "새 이슈").unwrap();
            let got = std::fs::read(&p).unwrap();
            assert_eq!(got.starts_with(b"\xEF\xBB\xBF"), before.starts_with('\u{feff}'), "BOM kept as it was");
            assert_eq!(String::from_utf8(got).unwrap(), after);
        }
        // not UTF-8: left alone
        std::fs::write(&p, b"\xFF\xFE# x\n").unwrap();
        assert!(add_to_readme(&ws, id, "x").unwrap_err().contains("UTF-8"));
        assert_eq!(std::fs::read(&p).unwrap(), b"\xFF\xFE# x\n");
    }

    /// Junction (no privilege needed) or else a directory symlink; `false` if neither works.
    pub(crate) fn link_dir(link: &Path, target: &Path) -> bool {
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map_or(false, |o| o.status.success());
        #[cfg(windows)]
        let ok = ok || std::os::windows::fs::symlink_dir(target, link).is_ok();
        ok && link.exists()
    }

    #[test]
    fn junctions_out_of_the_workspace_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("billing");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(outside.join("x")).unwrap();
        std::fs::create_dir(&ws).unwrap();
        // issues/<id> is a junction to a folder outside the workspace
        std::fs::create_dir(ws.join("issues")).unwrap();
        if !link_dir(&ws.join("issues").join("261025_x"), &outside.join("x")) {
            eprintln!("junction/symlink creation refused by the OS — skipping");
            return;
        }
        let err = resolve(&ws, "261025_x").unwrap_err();
        assert!(err.contains("밖"), "{err}");
        // issues itself is a junction to outside
        let ws2 = tmp.path().join("api");
        std::fs::create_dir(&ws2).unwrap();
        assert!(link_dir(&ws2.join("issues"), &outside));
        assert!(resolve(&ws2, "261025_x").unwrap_err().contains("밖"));
        let err = create(&ws2, "y", day()).unwrap_err();
        assert!(err.contains("밖"), "{err}");
        assert!(!outside.join("261025_y").exists(), "nothing created outside");
        assert!(add_to_readme(&ws2, "261025_y", "y").unwrap_err().contains("밖"));
        assert!(!outside.join(README).exists(), "no README written outside");
    }
}
