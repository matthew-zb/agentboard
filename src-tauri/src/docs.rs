//! Document tabs (Task 14, spec §5-2) — backend side: path validation, reading, listing,
//! issue-folder file lists and the mtime polling watcher.
//!
//! **Paths are validated on every use.** A document must be an existing `.md` / `.txt` file inside
//! `workspaceRoot`: the path is canonicalized (every symlink / junction resolved) and the result
//! must lie strictly inside the canonical root. A path stored in workspace.json or sent by the
//! frontend is never trusted — `doc_read` / `doc_watch` run [`resolve_doc`] again each time.
//! Agents have no way to open a document tab (no MCP tool reaches `OpenDoc`).

use serde::Serialize;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// `PaneKind::Applet { kind }` of a document pane.
pub const DOC_APPLET: &str = "doc";
/// Most files `doc_list` returns.
pub const LIST_MAX: usize = 5000;
/// Directory names `doc_list` / `doc_complete` never descend into (case-insensitive; also any
/// name starting with `target-`, see [`list_skip`]).
pub const LIST_SKIP: [&str; 4] = [".agentboard", "node_modules", ".git", "target"];
/// Most names one `doc_complete` answers.
pub const COMPLETE_MAX: usize = 200;
/// Largest document `doc_read` returns (bytes).
pub const DOC_MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Watcher period.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Event emitted when a watched document changed: `{"paneId": "p7"}`.
pub const DOC_CHANGED: &str = "doc-changed";
/// Longest external URL handed to the system browser.
const URL_MAX: usize = 2048;
/// Most files listed per issue sub-folder.
pub(crate) const ISSUE_FILES_MAX: usize = 500;
/// Most directory entries one listing walk looks at (each `doc_list` walk, `issue_files`).
pub const WALK_BUDGET: usize = 50_000;
/// Longest a listing walk may take.
const WALK_TIME: Duration = Duration::from_secs(3);
/// Largest image `doc_image` returns (bytes).
pub const IMAGE_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Image extensions `doc_image` serves, with their MIME types.
const IMAGE_TYPES: [(&str, &str); 8] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("bmp", "image/bmp"),
    ("ico", "image/x-icon"),
    ("svg", "image/svg+xml"),
];
/// Top-level folders of workspaceRoot whose files are never served as images.
const IMAGE_DENY_TOP: [&str; 2] = [".agentboard", ".git"];

/// Folders a preview never shows a file from (any path segment, case-insensitive). Text files
/// opened as documents obey it too; `.md` documents keep the older rule (root only).
const VIEW_DENY: [&str; 2] = [".agentboard", ".git"];
/// Most candidates one `path_probe` call answers (the rest are `None`).
pub const PROBE_MAX: usize = 256;
/// Longest candidate `path_probe` looks at.
pub const PROBE_LEN_MAX: usize = 1024;

/// How a viewer shows a file (by extension): markdown rendered, text as is, image by bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewKind {
    Md,
    Txt,
    Image,
}

/// A validated document: `abs` = `<workspaceRoot>/<rel>` (not canonical, as the user sees it),
/// `rel` = path under the root with `/` separators and the on-disk spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocPath {
    pub abs: PathBuf,
    pub rel: String,
    pub kind: ViewKind,
}

impl DocPath {
    /// File name (the tab name).
    pub fn name(&self) -> String {
        self.rel.rsplit('/').next().unwrap_or(&self.rel).to_string()
    }
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// `.md`: the 「문서 열기」 list and the inbox's 「open as document」 stay markdown-only.
fn is_md(p: &Path) -> bool {
    has_ext(p, "md")
}

/// `.md` | `.txt`: what a document pane shows ([`resolve_doc`], its watcher, links inside a
/// document, the preview pane).
fn is_viewable(p: &Path) -> bool {
    is_md(p) || has_ext(p, "txt")
}

/// The viewer kind of a file name, or None (not shown at all).
pub fn view_kind(p: &Path) -> Option<ViewKind> {
    if is_md(p) {
        Some(ViewKind::Md)
    } else if is_viewable(p) {
        Some(ViewKind::Txt)
    } else if image_mime(p).is_some() {
        Some(ViewKind::Image)
    } else {
        None
    }
}

/// True when the first two segments of `rel` are exactly `.agentboard` / `manual` (plain
/// segments, ASCII case ignored): the app-managed copy of the user manual (`manual.rs`), the
/// one place under `.agentboard` that previews and document images may show (plan 261206
/// 설치판 사용설명서 M3). `.agentboard/manualx`, `.agentboard/x` and the rest of `.agentboard`
/// are not.
fn is_manual(rel: &Path) -> bool {
    let mut c = rel.components();
    match (c.next(), c.next()) {
        (Some(Component::Normal(a)), Some(Component::Normal(b))) => {
            a.to_string_lossy().eq_ignore_ascii_case(".agentboard") && b.to_string_lossy().eq_ignore_ascii_case(crate::manual::DIR)
        }
        _ => false,
    }
}

/// True when any segment of `rel` is one of [`VIEW_DENY`] — except the leading `.agentboard` of
/// the manual copy ([`is_manual`]); every segment below `.agentboard/manual` is still checked.
fn in_denied_dir(rel: &Path) -> bool {
    let manual = is_manual(rel);
    rel.components()
        .enumerate()
        .any(|(i, c)| !(manual && i == 0) && VIEW_DENY.iter().any(|d| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(d)))
}

/// True when a document image at `rel` (under the root) is refused by folder: the top segment
/// is one of [`IMAGE_DENY_TOP`], unless it is the manual copy ([`is_manual`]), where no segment
/// may be `.agentboard` / `.git` ([`in_denied_dir`]).
fn image_dir_denied(rel: &Path) -> bool {
    if is_manual(rel) {
        return in_denied_dir(rel);
    }
    rel.components().next().is_some_and(|c| IMAGE_DENY_TOP.iter().any(|d| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(d)))
}

/// `path` (absolute, or relative to `root`; `/` or `\`) as an existing file whose canonical
/// path is strictly inside the canonical `root` (checked after every link is resolved).
/// Returns the path as joined and its canonical path relative to the canonical root.
fn resolve_in_root(root: &Path, path: &str) -> Result<(PathBuf, PathBuf), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("문서 경로가 비어 있습니다".into());
    }
    if path.chars().any(char::is_control) {
        return Err("문서 경로에 제어 문자가 있습니다".into());
    }
    let p = Path::new(path);
    let joined = if p.is_absolute() { p.to_path_buf() } else { root.join(p) };
    let root_real = std::fs::canonicalize(root).map_err(|_| "workspaceRoot 폴더를 찾을 수 없습니다".to_string())?;
    let real = std::fs::canonicalize(&joined).map_err(|_| format!("파일을 찾을 수 없습니다: {path}"))?;
    // checked after every link is resolved: a junction inside the root pointing out is refused
    let rel = match real.strip_prefix(&root_real) {
        Ok(r) if !r.as_os_str().is_empty() && r.components().all(|c| matches!(c, Component::Normal(_))) => r.to_path_buf(),
        _ => return Err(format!("workspaceRoot 밖의 파일은 열 수 없습니다: {path}")),
    };
    if !real.is_file() {
        return Err(format!("문서 파일이 아닙니다: {path}"));
    }
    // the name as written and the real file must agree on the kind (a link cannot turn a .md
    // name into something else)
    if view_kind(&joined) != view_kind(&real) {
        return Err(format!("열 수 없는 파일 종류입니다: {path}"));
    }
    Ok((joined, rel))
}

/// `<root>/<rel>` in the user's spelling (never the `\\?\` canonical form): the same spelling
/// `OpenDoc` stores, so 「the same document」 comparisons match.
fn doc_path(root: &Path, rel: &Path, kind: ViewKind) -> DocPath {
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    DocPath { abs: root.join(rel), rel: parts.join("/"), kind }
}

/// Validate `path` (absolute, or relative to `root`; `/` or `\`) as a document: an existing
/// `.md` or `.txt` file whose canonical path is strictly inside the canonical `root`; a `.txt`
/// never inside `.agentboard` / `.git` (the manual copy excepted, [`in_denied_dir`]). Korean errors.
pub fn resolve_doc(root: &Path, path: &str) -> Result<DocPath, String> {
    let (joined, rel) = resolve_in_root(root, path)?;
    let path = path.trim();
    let kind = match view_kind(&joined) {
        Some(k @ (ViewKind::Md | ViewKind::Txt)) => k,
        _ => return Err(format!("문서 보기는 .md·.txt 파일만 열 수 있습니다: {path}")),
    };
    if kind == ViewKind::Txt && in_denied_dir(&rel) {
        return Err(format!("이 폴더의 파일은 열 수 없습니다: {path}"));
    }
    Ok(doc_path(root, &rel, kind))
}

/// Lexical check of a path to preview, **before any file system call** (paths come from
/// terminal output, which anyone can write): no UNC / device spelling (`\\host`, `//host`,
/// `\\?\`, `\\.\` — no network lookups) unless the root itself is spelled that way, no `:`
/// except a drive (`C:\` / `C:/`), no reserved device name segment.
fn view_path_lexical_ok(root: &Path, path: &str) -> bool {
    let p = path.trim();
    if p.is_empty() || p.len() > PROBE_LEN_MAX || p.chars().any(char::is_control) {
        return false;
    }
    let norm = |s: &str| s.replace('/', "\\").to_lowercase();
    if p.starts_with("\\\\") || p.starts_with("//") {
        let r = norm(&root.to_string_lossy());
        if !(r.starts_with("\\\\") && norm(p).starts_with(&r)) {
            return false;
        }
    }
    for (i, c) in p.char_indices() {
        if c == ':' {
            let b = p.as_bytes();
            let drive = i == 1 && b[0].is_ascii_alphabetic() && matches!(b.get(2), Some(b'\\' | b'/'));
            if !drive {
                return false;
            }
        }
    }
    !p.split(['/', '\\']).any(reserved_device)
}

/// A file the preview pane may show: [`resolve_doc`]'s root check for any [`ViewKind`]
/// (md · txt · image), never inside `.agentboard` / `.git` (any segment; the manual copy excepted, [`in_denied_dir`]), lexically checked
/// first ([`view_path_lexical_ok`]).
pub fn resolve_view(root: &Path, path: &str) -> Result<DocPath, String> {
    if !view_path_lexical_ok(root, path) {
        return Err(format!("이 경로는 열 수 없습니다: {}", path.chars().take(200).collect::<String>()));
    }
    let (joined, rel) = resolve_in_root(root, path)?;
    let path = path.trim();
    let Some(kind) = view_kind(&joined) else {
        return Err(format!("미리 보기는 .md·.txt·그림 파일만 열 수 있습니다: {path}"));
    };
    if in_denied_dir(&rel) {
        return Err(format!("이 폴더의 파일은 열 수 없습니다: {path}"));
    }
    Ok(doc_path(root, &rel, kind))
}

/// A path written in a terminal that the preview can show (`path_probe`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathHit {
    /// `<workspaceRoot>/<rel>` (the spelling `OpenPathSplit` and `OpenDoc` store).
    pub path: String,
    pub rel: String,
    pub kind: ViewKind,
}

/// MSYS spelling `/c/x` → `C:/x`; anything else unchanged.
fn msys_to_drive(p: &str) -> std::borrow::Cow<'_, str> {
    let b = p.as_bytes();
    if b.len() > 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b'/' {
        return format!("{}:/{}", (b[1] as char).to_ascii_uppercase(), &p[3..]).into();
    }
    p.into()
}

fn probe_one(root: &Path, cwd: Option<&Path>, cand: &str) -> Option<PathHit> {
    let c = cand.trim();
    if c.is_empty() || c.len() > PROBE_LEN_MAX || c.starts_with('~') {
        return None;
    }
    let c = msys_to_drive(c);
    let p = Path::new(c.as_ref());
    let mut tries: Vec<PathBuf> = Vec::new();
    if p.is_absolute() {
        tries.push(p.to_path_buf());
    } else if !c.starts_with(['/', '\\']) {
        // relative: the pane's working folder first, then the root
        if let Some(d) = cwd {
            tries.push(d.join(p));
        }
        if cwd != Some(root) {
            tries.push(root.join(p));
        }
    }
    tries.iter().find_map(|t| resolve_view(root, &t.to_string_lossy()).ok()).map(|d| PathHit {
        path: d.abs.to_string_lossy().into_owned(),
        rel: d.rel,
        kind: d.kind,
    })
}

/// `path_probe`: which paths written in a terminal are files the preview can show. Absolute
/// (`C:\…`, `C:/…`, MSYS `/c/…`) as is; anything else relative to `cwd` (the pane's working
/// folder) first, then `root`. Answers in the order of `cands`; `None` alike for a refused,
/// missing or outside path (it never tells whether a file exists outside the root), for `~`,
/// and for every candidate past [`PROBE_MAX`] or longer than [`PROBE_LEN_MAX`].
pub fn probe_paths(root: &Path, cwd: Option<&Path>, cands: &[String]) -> Vec<Option<PathHit>> {
    cands.iter().enumerate().map(|(i, c)| if i < PROBE_MAX { probe_one(root, cwd, c) } else { None }).collect()
}

/// `doc_read` result. `mtime` = milliseconds since the Unix epoch (0 if unknown).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocText {
    pub text: String,
    pub mtime: u64,
    /// Path under workspaceRoot (`/` separators): links and images resolve against it.
    pub rel: String,
    /// Absolute path (display).
    pub path: String,
    /// workspaceRoot as given in settings (images: `root` + `rel` → asset URL).
    pub root: String,
    /// `md` (rendered) or `txt` (shown as is).
    pub kind: ViewKind,
}

fn millis(t: Option<SystemTime>) -> u64 {
    t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64)
}

/// Validate (every call) and read a document. Invalid UTF-8 is replaced, a BOM dropped.
pub fn read_doc(root: &Path, path: &str) -> Result<DocText, String> {
    let d = resolve_doc(root, path)?;
    let meta = std::fs::metadata(&d.abs).map_err(|_| format!("파일을 찾을 수 없습니다: {}", d.rel))?;
    if meta.len() > DOC_MAX_BYTES {
        return Err(format!("문서가 너무 큽니다({} MB 초과): {}", DOC_MAX_BYTES / 1024 / 1024, d.rel));
    }
    let bytes = std::fs::read(&d.abs).map_err(|e| format!("문서를 읽을 수 없습니다: {} — {e}", d.rel))?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
    Ok(DocText {
        text,
        mtime: millis(meta.modified().ok()),
        rel: d.rel,
        path: d.abs.to_string_lossy().into_owned(),
        root: root.to_string_lossy().into_owned(),
        kind: d.kind,
    })
}

/// A folder `doc_list` / `doc_complete` never enters: [`LIST_SKIP`], or a name starting with
/// `target-` (build folders such as `target-ui-prefs`). Case-insensitive.
pub fn list_skip(name: &str) -> bool {
    LIST_SKIP.iter().any(|s| s.eq_ignore_ascii_case(name)) || name.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("target-"))
}

/// Where a 「문서 열기」 entry comes from — also the list's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DocFrom {
    /// Open in a document tab or a preview pane.
    Open,
    /// Opened lately (`Workspace::recent_docs`).
    Recent,
    /// Under the focused tab's folder.
    Tab,
    /// Anywhere else under workspaceRoot.
    Root,
}

/// One 「문서 열기」 entry: `rel` under workspaceRoot (`/` separators, on-disk spelling).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocItem {
    pub rel: String,
    pub kind: ViewKind,
    pub from: DocFrom,
}

/// `doc_list` result: one ordered list, each file once (the earlier source keeps it).
/// `partial` = a walk stopped (budget or time) or the cap was reached; `stopped` = the folder
/// where (rel, `.` = the root).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocList {
    pub items: Vec<DocItem>,
    pub partial: bool,
    pub stopped: Option<String>,
}

/// `rel` as `/`-joined components (on-disk spelling).
fn rel_string(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// `dir` as an existing folder inside the canonical `root` (or the root itself): its rel
/// (`""` = the root). Checked after every link is resolved.
fn dir_rel_in_root(root: &Path, dir: &Path) -> Option<String> {
    let root_real = std::fs::canonicalize(root).ok()?;
    let real = std::fs::canonicalize(dir).ok()?;
    if !real.is_dir() {
        return None;
    }
    let rel = real.strip_prefix(&root_real).ok()?;
    rel.components().all(|c| matches!(c, Component::Normal(_))).then(|| rel_string(rel))
}

/// One listing walk from `start` (`prefix` = its rel + `/`, `""` for the root), breadth-first,
/// each folder's entries in case-insensitive name order (an upper-case `RTCmod` is not walked
/// before every lower-case folder). [`list_skip`] folders, links (never followed: no loops,
/// nothing outside) and the folder `skip` (rel, walked already) are not entered. md|txt files
/// go to `add` until it says stop (the cap). Returns the folder it stopped in (budget, time or
/// cap: `.` = the root), if it did.
fn walk_docs(start: &Path, prefix: &str, skip: Option<&str>, budget: usize, add: &mut dyn FnMut(String, ViewKind) -> bool) -> Option<String> {
    let started = std::time::Instant::now();
    let here = |pre: &str| match pre.trim_end_matches('/') {
        "" => ".".to_string(),
        p => p.to_string(),
    };
    let mut seen = 0usize;
    let mut queue = VecDeque::from([(start.to_path_buf(), prefix.to_string())]);
    while let Some((dir, pre)) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let (mut files, mut dirs) = (Vec::new(), Vec::new());
        let mut stopped = false;
        for e in rd.flatten() {
            seen += 1;
            if seen > budget || started.elapsed() > WALK_TIME {
                stopped = true;
                break;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue; // junctions and symlinks: not followed
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if !list_skip(&name) {
                    dirs.push(name);
                }
            } else if ft.is_file() {
                if let Some(k @ (ViewKind::Md | ViewKind::Txt)) = view_kind(Path::new(&name)) {
                    files.push((name, k));
                }
            }
        }
        files.sort_by_cached_key(|(n, _)| n.to_lowercase());
        dirs.sort_by_cached_key(|n| n.to_lowercase());
        for (f, k) in files {
            if !add(format!("{pre}{f}"), k) {
                return Some(here(&pre));
            }
        }
        if stopped {
            return Some(here(&pre));
        }
        for d in dirs {
            let rel = format!("{pre}{d}");
            if skip.is_some_and(|s| s.eq_ignore_ascii_case(&rel)) {
                continue;
            }
            queue.push_back((dir.join(&d), format!("{rel}/")));
        }
    }
    None
}

/// The list being built: each file once (case-insensitive rel), at most `cap`.
struct DocCollect {
    list: DocList,
    seen: HashSet<String>,
    cap: usize,
    full: bool,
}

impl DocCollect {
    /// False once the cap is reached (that entry is not added).
    fn add(&mut self, rel: String, kind: ViewKind, from: DocFrom) -> bool {
        if !self.seen.insert(rel.to_lowercase()) {
            return true;
        }
        if self.list.items.len() >= self.cap {
            self.full = true;
            self.list.partial = true;
            return false;
        }
        self.list.items.push(DocItem { rel, kind, from });
        true
    }
    fn stopped(&mut self, at: Option<String>) {
        if at.is_some() {
            self.list.partial = true;
            self.list.stopped = at;
        }
    }
}

/// 「문서 열기」 (`doc_list`), in this order: `open` (documents open in panes) → `recent`
/// (opened lately) → the focused tab's folder `tab_dir` (its own walk, when it is a folder
/// inside the root other than the root) → the root breadth-first (the tab folder is not walked
/// again). `open` / `recent` are checked like any document ([`resolve_doc`]: gone files and
/// anything outside drop out); the walks list md|txt and never enter `.agentboard` / `.git`.
/// At most `cap` entries.
pub fn list_docs(root: &Path, tab_dir: Option<&Path>, open: &[String], recent: &[String], cap: usize) -> DocList {
    list_docs_budget(root, tab_dir, open, recent, cap, WALK_BUDGET)
}

/// [`list_docs`] whose walks each stop after `budget` directory entries (or [`WALK_TIME`]).
pub fn list_docs_budget(root: &Path, tab_dir: Option<&Path>, open: &[String], recent: &[String], cap: usize, budget: usize) -> DocList {
    let mut c = DocCollect { list: DocList::default(), seen: HashSet::new(), cap, full: false };
    for (paths, from) in [(open, DocFrom::Open), (recent, DocFrom::Recent)] {
        for p in paths {
            if let Ok(d) = resolve_doc(root, p) {
                if !c.add(d.rel, d.kind, from) {
                    return c.list;
                }
            }
        }
    }
    let tab_rel = tab_dir
        .and_then(|d| dir_rel_in_root(root, d))
        .filter(|r| !r.is_empty() && !in_denied_dir(Path::new(r)) && !Path::new(r).components().any(|s| list_skip(&s.as_os_str().to_string_lossy())));
    if let Some(rel) = &tab_rel {
        let at = walk_docs(&root.join(rel), &format!("{rel}/"), None, budget, &mut |r, k| c.add(r, k, DocFrom::Tab));
        c.stopped(at);
        if c.full {
            return c.list;
        }
    }
    let at = walk_docs(root, "", tab_rel.as_deref(), budget, &mut |r, k| c.add(r, k, DocFrom::Root));
    c.stopped(at);
    c.list
}

/// One name `doc_complete` offers: a folder (completed with a separator) or an md|txt file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompleteName {
    pub name: String,
    pub dir: bool,
}

/// `doc_complete` result. `open` = the typed text as a document 「문서 열기」 opens (md|txt, as
/// `path_probe` finds it: the tab folder, then the root). `text` = the text completed as far
/// as the candidates agree (unchanged when they do not). `names` = the candidates for the last
/// segment, folders first (at most [`COMPLETE_MAX`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocComplete {
    pub open: Option<PathHit>,
    pub text: String,
    pub names: Vec<CompleteName>,
}

/// Case-insensitive common start of the names (spelled as the first one).
fn common_start(names: &[CompleteName]) -> String {
    let first: Vec<char> = names[0].name.chars().collect();
    let mut n = first.len();
    for x in &names[1..] {
        n = n.min(first.iter().zip(x.name.chars()).take_while(|(a, b)| a.to_lowercase().eq(b.to_lowercase())).count());
    }
    first[..n].iter().collect()
}

/// 「문서 열기」 path input (`doc_complete`): `text` as typed or pasted (surrounding `"` and
/// spaces dropped, MSYS `/c/…` read as `C:/…`). Absolute → that folder; relative → the tab
/// folder `tab_dir` and the root (candidates of both, the tab folder's first). Only folders
/// inside the root, never `.agentboard` / `.git` / [`list_skip`] ones, lexically checked first
/// (no UNC / device paths: nothing is looked up on the network); links are not offered.
pub fn complete_doc(root: &Path, tab_dir: Option<&Path>, text: &str) -> DocComplete {
    let t = text.trim();
    let t = t.strip_prefix('"').and_then(|x| x.strip_suffix('"')).unwrap_or(t).trim();
    let mut out = DocComplete { text: t.to_string(), ..Default::default() };
    if !t.is_empty() {
        out.open = probe_paths(root, tab_dir, &[t.to_string()]).into_iter().next().flatten().filter(|h| h.kind != ViewKind::Image);
    }
    let t = msys_to_drive(t);
    if !t.is_empty() && !view_path_lexical_ok(root, &t) {
        return out;
    }
    let cut = t.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let (dir_part, prefix) = t.split_at(cut);
    let sep = if t.contains('\\') { '\\' } else { '/' };
    let low = prefix.to_lowercase();
    let bases: Vec<PathBuf> = if Path::new(dir_part).is_absolute() {
        vec![PathBuf::from(dir_part)]
    } else {
        tab_dir.map(|d| d.join(dir_part)).into_iter().chain([root.join(dir_part)]).collect()
    };
    let mut rels = HashSet::new();
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for base in bases {
        let Some(rel) = dir_rel_in_root(root, &base) else { continue };
        let blocked = Path::new(&rel).components().any(|s| list_skip(&s.as_os_str().to_string_lossy()));
        if blocked || !rels.insert(rel.to_lowercase()) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&base) else { continue };
        for e in rd.flatten().take(WALK_BUDGET) {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if ft.is_symlink() || !name.to_lowercase().starts_with(&low) {
                continue;
            }
            let dir = ft.is_dir();
            let doc = ft.is_file() && matches!(view_kind(Path::new(&name)), Some(ViewKind::Md | ViewKind::Txt));
            if ((dir && !list_skip(&name)) || doc) && seen.insert(name.to_lowercase()) {
                names.push(CompleteName { name, dir });
            }
        }
    }
    names.sort_by_cached_key(|n| (!n.dir, n.name.to_lowercase()));
    match names.len() {
        0 => {}
        1 => out.text = format!("{dir_part}{}{}", names[0].name, if names[0].dir { sep.to_string() } else { String::new() }),
        _ => {
            let common = common_start(&names);
            if common.chars().count() > prefix.chars().count() {
                out.text = format!("{dir_part}{common}");
            }
        }
    }
    names.truncate(COMPLETE_MAX);
    out.names = names;
    out
}

/// First argument of the `agentboard.exe --open-url <url>` mode (see [`open_external`]).
pub const OPEN_URL_FLAG: &str = "--open-url";

/// `Some(url)` when the process was started as `<exe> --open-url <url>` (`Some("")` without
/// a url): open it and exit, no Tauri/WebView.
pub fn open_url_arg(args: &[String]) -> Option<String> {
    match args.get(1).map(String::as_str) {
        Some(OPEN_URL_FLAG) => Some(args.get(2).cloned().unwrap_or_default()),
        _ => None,
    }
}

/// The `--open-url` process: checks the url again (a separate entry point of the exe), opens it
/// with `open`. Exit code: 0 opened, 1 the opener failed, 2 refused.
pub fn run_open_url_with(url: &str, open: impl FnOnce(&str) -> Result<(), String>) -> i32 {
    let url = match check_external_url(url) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("[agentboard] --open-url: {e}");
            return 2;
        }
    };
    match open(&url) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("[agentboard] --open-url: {e}");
            1
        }
    }
}

/// `doc_open_url`: a checked http(s) link goes to the system browser. The browser must
/// outlive the app, but whatever the app starts is in its kill-on-close job (winjob.rs), so the
/// opener runs in a process started outside that job (`spawn`: `<exe> --open-url <url>` with
/// CREATE_BREAKAWAY_FROM_JOB). If that start is refused (an outer job forbids breakaway), the
/// link is opened `direct`ly as before.
pub fn open_external(
    url: &str,
    spawn: impl FnOnce(&str) -> std::io::Result<()>,
    direct: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    let url = check_external_url(url)?;
    match spawn(&url) {
        Ok(()) => Ok(()),
        Err(e) => {
            eprintln!("[agentboard] opening outside the job failed ({e}); opening directly");
            direct(&url)
        }
    }
}

/// An http(s) URL for the system browser, or a Korean error (everything else is refused).
pub fn check_external_url(url: &str) -> Result<String, String> {
    let bad = || Err("http/https 주소만 브라우저로 열 수 있습니다".to_string());
    if url.len() > URL_MAX || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return bad();
    }
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://")) else {
        return bad();
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.starts_with('@') || host.contains('\\') {
        return bad();
    }
    Ok(url.to_string())
}

/// One file of an issue folder (`name` relative to its sub-folder, `/` separators).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IssueFile {
    pub name: String,
    pub path: PathBuf,
    pub is_md: bool,
}

/// `inbox_issue_files` result: received material (`input`) and what we made (`output`), and the
/// real names of those sub-folders (`01.입수자료` / `03.산출물`, or `input` / `output` in an
/// old-layout issue) for the screen. No issue → all empty.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct IssueFiles {
    pub input: Vec<IssueFile>,
    pub output: Vec<IssueFile>,
    pub input_dir: String,
    pub output_dir: String,
}

/// Files under the issue's two sub-folders ([`crate::issues::Layout::of`]; recursive, links
/// skipped, sorted by name, at most 500 each). A sub-folder that is itself a link, or does not
/// resolve to a direct child of the issue folder, lists nothing. `issue_dir` comes from
/// [`crate::issues::resolve`].
pub fn issue_files(issue_dir: &Path) -> Result<IssueFiles, String> {
    let issue_real = std::fs::canonicalize(issue_dir).map_err(|_| "이슈 폴더를 찾을 수 없습니다".to_string())?;
    let list = |sub: &str| issue_sub_files(issue_dir, &issue_real, sub, ISSUE_FILES_MAX, &|_| true);
    let layout = crate::issues::Layout::of(issue_dir);
    Ok(IssueFiles {
        input: list(layout.input()),
        output: list(layout.output()),
        input_dir: layout.input().to_string(),
        output_dir: layout.output().to_string(),
    })
}

/// Files under `<issue_dir>/<sub>` that `keep` accepts (recursive, links skipped, at most
/// `max`), depth-first in name order: the files of a folder, then its sub-folders. Stops at the
/// cap, [`WALK_BUDGET`] entries or [`WALK_TIME`], so the kept files are always the first ones in
/// that order. A sub-folder that is itself a link, or does not resolve to a direct child of
/// `issue_real` (the canonical issue folder), lists nothing. Shared by [`issue_files`] and
/// `issues::view_files`.
pub(crate) fn issue_sub_files(issue_dir: &Path, issue_real: &Path, sub: &str, max: usize, keep: &dyn Fn(&Path) -> bool) -> Vec<IssueFile> {
    let dir = issue_dir.join(sub);
    let linked = std::fs::symlink_metadata(&dir).map_or(true, |m| m.file_type().is_symlink());
    let inside = std::fs::canonicalize(&dir).is_ok_and(|r| r.parent() == Some(issue_real));
    if linked || !inside {
        return Vec::new();
    }
    let started = std::time::Instant::now();
    let mut seen = 0usize;
    let mut out = Vec::new();
    let mut stack = vec![(dir, String::new())];
    while let Some((d, prefix)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut ents: Vec<(String, bool)> = Vec::new();
        for e in rd.flatten() {
            seen += 1;
            if seen > WALK_BUDGET || started.elapsed() > WALK_TIME {
                break;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() || !(ft.is_dir() || ft.is_file()) {
                continue;
            }
            ents.push((e.file_name().to_string_lossy().into_owned(), ft.is_dir()));
        }
        ents.sort();
        let mut subdirs = Vec::new();
        for (name, is_dir) in ents {
            if is_dir {
                subdirs.push(name);
                continue;
            }
            let p = d.join(&name);
            if !keep(&p) {
                continue;
            }
            if out.len() >= max {
                return out;
            }
            out.push(IssueFile { name: format!("{prefix}{name}"), is_md: is_md(&p), path: p });
        }
        if seen > WALK_BUDGET || started.elapsed() > WALK_TIME {
            break;
        }
        for sd in subdirs.into_iter().rev() {
            stack.push((d.join(&sd), format!("{prefix}{sd}/")));
        }
    }
    out
}

// ───────── watch path for a document that may not exist (yet) ─────────

/// The path to watch for a document pane: [`resolve_doc`] when the file exists; otherwise a
/// missing `.md` whose parent folder exists and resolves inside the root (so a document
/// deleted before the app started is picked up when it is created again).
pub fn resolve_watch_path(root: &Path, path: &str) -> Result<PathBuf, String> {
    match resolve_doc(root, path) {
        Ok(d) => Ok(d.abs),
        Err(e) => {
            let p = Path::new(path.trim());
            let joined = if p.is_absolute() { p.to_path_buf() } else { root.join(p) };
            if joined.exists() || !is_viewable(&joined) || path.chars().any(char::is_control) {
                return Err(e);
            }
            let (Some(parent), Some(name)) = (joined.parent(), joined.file_name()) else { return Err(e) };
            let root_real = std::fs::canonicalize(root).map_err(|_| e.clone())?;
            let parent_real = std::fs::canonicalize(parent).map_err(|_| e.clone())?;
            match parent_real.strip_prefix(&root_real) {
                Ok(r) if r.components().all(|c| matches!(c, Component::Normal(_)))
                    && !(has_ext(&joined, "txt") && in_denied_dir(r)) =>
                {
                    Ok(root.join(r).join(name))
                }
                _ => Err(e),
            }
        }
    }
}

// ───────── document images (no asset protocol: validated, read, returned as data: URL) ─────────

fn image_err(src: &str) -> String {
    format!("이미지 경로를 쓸 수 없습니다: {}", src.chars().take(200).collect::<String>())
}

/// `%XX` decoding (once); None on a malformed escape or invalid UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3)?;
            let v = u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()?;
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn reserved_device(seg: &str) -> bool {
    let stem = seg.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit())
}

fn image_mime(p: &Path) -> Option<&'static str> {
    let ext = p.extension()?.to_str()?;
    IMAGE_TYPES.iter().find(|(e, _)| e.eq_ignore_ascii_case(ext)).map(|(_, m)| *m)
}

/// Lexical check of an `<img src>` written in a document, **before any file system call**:
/// percent-decoded once, `?query` / `#fragment` dropped, `\` treated as `/`. Refused: empty,
/// control characters, anything absolute or rooted (`/x`, `\x`, UNC `\\host` / `//host`,
/// device paths `\\?\` `\\.\`), any `:` (drive letters, drive-relative `C:x`, URL schemes,
/// NTFS streams), segments ending in `.` or space, reserved device names, extensions other
/// than images. Returns the relative path (`/` separators; `..` kept for [`resolve_image`]).
pub fn check_image_src(src: &str) -> Result<String, String> {
    let raw = src.trim();
    if raw.is_empty() || raw.len() > 2048 {
        return Err(image_err(src));
    }
    let raw = raw.split(['?', '#']).next().unwrap_or("");
    let d = percent_decode(raw).ok_or_else(|| image_err(src))?;
    if d.is_empty() || d.chars().any(|c| c.is_control()) {
        return Err(image_err(src));
    }
    let d = d.replace('\\', "/");
    if d.starts_with('/') || d.contains(':') {
        return Err(image_err(src));
    }
    let mut segs = Vec::new();
    for seg in d.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg != ".." && (seg.ends_with('.') || seg.ends_with(' ') || reserved_device(seg)) {
            return Err(image_err(src));
        }
        segs.push(seg);
    }
    let last = segs.last().copied().unwrap_or("");
    if last == ".." || image_mime(Path::new(last)).is_none() {
        return Err(image_err(src));
    }
    Ok(segs.join("/"))
}

/// The image `src` of document `doc` (validated by [`resolve_doc`]): lexically checked
/// ([`check_image_src`]), joined to the document's folder with `..` resolved lexically (never
/// above the root, never into `.agentboard` / `.git` but the manual copy, [`image_dir_denied`]), then canonicalized and prefix-checked
/// against the canonical root (junction-safe), an image extension on the real file too.
/// Returns the file and its MIME type.
pub fn resolve_image(root: &Path, doc: &str, src: &str) -> Result<(PathBuf, &'static str), String> {
    let rel_src = check_image_src(src)?;
    let doc = resolve_doc(root, doc)?;
    let mut parts: Vec<&str> = doc.rel.split('/').collect();
    parts.pop(); // the document's folder
    for seg in rel_src.split('/') {
        if seg == ".." {
            if parts.pop().is_none() {
                return Err(image_err(src));
            }
        } else {
            parts.push(seg);
        }
    }
    // the path as written, then the real one (a junction at `.agentboard/manual` pointing
    // elsewhere in `.agentboard` is refused by the second check)
    if image_dir_denied(&parts.iter().collect::<PathBuf>()) {
        return Err(image_err(src));
    }
    let joined = parts.iter().fold(root.to_path_buf(), |p, s| p.join(s));
    let root_real = std::fs::canonicalize(root).map_err(|_| "workspaceRoot 폴더를 찾을 수 없습니다".to_string())?;
    let real = std::fs::canonicalize(&joined).map_err(|_| format!("이미지를 찾을 수 없습니다: {src}"))?;
    let inside = match real.strip_prefix(&root_real) {
        Ok(r) => r.components().all(|c| matches!(c, Component::Normal(_))) && !image_dir_denied(r),
        Err(_) => false,
    };
    if !inside || !real.is_file() {
        return Err(image_err(src));
    }
    let mime = image_mime(&real).ok_or_else(|| image_err(src))?;
    Ok((real, mime))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

/// `doc_image`: the validated image as a `data:` URL (at most [`IMAGE_MAX_BYTES`]).
pub fn read_image(root: &Path, doc: &str, src: &str) -> Result<String, String> {
    let (path, mime) = resolve_image(root, doc, src)?;
    let len = std::fs::metadata(&path).map(|m| m.len()).map_err(|_| image_err(src))?;
    if len > IMAGE_MAX_BYTES {
        return Err(format!("이미지가 너무 큽니다({} MB 초과): {src}", IMAGE_MAX_BYTES / 1024 / 1024));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("이미지를 읽을 수 없습니다: {src} — {e}"))?;
    Ok(format!("data:{mime};base64,{}", base64(&bytes)))
}

/// `view_image` result: the picture a preview pane shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewImage {
    /// `data:<mime>;base64,…` (the MIME type from [`IMAGE_TYPES`]).
    pub url: String,
    /// Path under workspaceRoot (`/` separators): the header and the history.
    pub rel: String,
    /// `<workspaceRoot>/<rel>` (display: the header's tooltip).
    pub path: String,
}

/// `view_image`: an image file for the preview pane, checked like every preview path
/// ([`resolve_view`]: inside the root, never in `.agentboard` / `.git` but the manual copy, lexical check first),
/// as a `data:` URL of at most [`IMAGE_MAX_BYTES`]. An svg is only ever shown through `<img>`
/// (its scripts never run), never inlined.
pub fn read_view_image(root: &Path, path: &str) -> Result<ViewImage, String> {
    let d = resolve_view(root, path)?;
    let mime = match d.kind {
        ViewKind::Image => image_mime(&d.abs),
        _ => None,
    }
    .ok_or_else(|| format!("그림 파일이 아닙니다: {}", d.rel))?;
    let len = std::fs::metadata(&d.abs).map(|m| m.len()).map_err(|_| format!("그림을 찾을 수 없습니다: {}", d.rel))?;
    if len > IMAGE_MAX_BYTES {
        return Err(format!("그림이 너무 큽니다({} MB 초과): {}", IMAGE_MAX_BYTES / 1024 / 1024, d.rel));
    }
    let bytes = std::fs::read(&d.abs).map_err(|e| format!("그림을 읽을 수 없습니다: {} — {e}", d.rel))?;
    Ok(ViewImage { url: format!("data:{mime};base64,{}", base64(&bytes)), rel: d.rel, path: d.abs.to_string_lossy().into_owned() })
}

// ───────── watcher ─────────

/// Watched documents per pane (`AppState::docs`). Its lock is a leaf: nothing is acquired while
/// holding it, and file system calls happen outside it.
pub struct DocWatch {
    map: Mutex<BTreeMap<String, (PathBuf, Option<SystemTime>)>>,
}

impl Default for DocWatch {
    fn default() -> Self {
        Self::new()
    }
}

impl DocWatch {
    pub fn new() -> Self {
        DocWatch { map: Mutex::new(BTreeMap::new()) }
    }

    /// Watch `path` for `pane` (replacing what the pane watched), starting from `mtime`.
    pub fn watch(&self, pane: &str, path: PathBuf, mtime: Option<SystemTime>) {
        self.map.lock().unwrap().insert(pane.to_string(), (path, mtime));
    }

    pub fn unwatch(&self, pane: &str) {
        self.map.lock().unwrap().remove(pane);
    }

    /// Whether `pane` is watched.
    pub fn contains(&self, pane: &str) -> bool {
        self.map.lock().unwrap().contains_key(pane)
    }

    pub fn len(&self) -> usize {
        self.map.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// One polling round: stat every watched file with no lock held and return the panes whose
    /// mtime changed (a file appearing or disappearing counts), each once per change. A pane
    /// re-watched or unwatched during the round keeps its newer entry and is not reported.
    pub fn poll(&self, stat: impl Fn(&Path) -> Option<SystemTime>) -> Vec<String> {
        let list: Vec<(String, PathBuf, Option<SystemTime>)> =
            self.map.lock().unwrap().iter().map(|(k, (p, t))| (k.clone(), p.clone(), *t)).collect();
        let seen: Vec<(String, PathBuf, Option<SystemTime>)> = list
            .into_iter()
            .filter_map(|(k, p, old)| {
                let now = stat(&p);
                (now != old).then_some((k, p, now))
            })
            .collect();
        let mut changed = Vec::new();
        let mut map = self.map.lock().unwrap();
        for (k, p, now) in seen {
            if let Some(e) = map.get_mut(&k) {
                if e.0 == p {
                    e.1 = now;
                    changed.push(k);
                }
            }
        }
        changed
    }
}

/// Current modification time of a file (None when missing).
pub fn mtime_of(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    #[test]
    fn resolve_and_read_validate_every_call() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside");
        write(&root.join("billing/issues/x/output/보고서.md"), "\u{feff}# 결과\n");
        write(&root.join("a.json"), "x");
        write(&root.join("dir.md/inner.md"), "x");
        write(&outside.join("secret.md"), "s");

        // relative (forward or back slashes) and absolute spellings resolve to the same doc
        let d = resolve_doc(&root, "billing/issues/x/output/보고서.md").unwrap();
        assert_eq!(d.rel, "billing/issues/x/output/보고서.md");
        assert_eq!(d.abs, root.join("billing").join("issues").join("x").join("output").join("보고서.md"));
        assert_eq!(d.name(), "보고서.md");
        let d2 = resolve_doc(&root, &root.join("billing\\issues\\x\\..\\x\\output\\보고서.md").to_string_lossy()).unwrap();
        assert_eq!(d2, d);
        assert_eq!(resolve_doc(&root, "./billing/issues/x/output/보고서.md").unwrap(), d);

        let r = read_doc(&root, "billing/issues/x/output/보고서.md").unwrap();
        assert_eq!(r.text, "# 결과\n", "BOM stripped");
        assert_eq!(r.rel, d.rel);
        assert!(r.mtime > 0);

        for (bad, why) in [
            ("../outside/secret.md", "밖"),
            ("a.json", ".md·.txt"),
            ("dir.md", "파일"),
            ("nope.md", "찾을 수 없습니다"),
            ("", "비어"),
        ] {
            let e = resolve_doc(&root, bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
            assert!(read_doc(&root, bad).is_err());
        }
        let e = resolve_doc(&root, &outside.join("secret.md").to_string_lossy()).unwrap_err();
        assert!(e.contains("밖"), "{e}");
        // the root itself is not a document; a missing root is an error
        assert!(resolve_doc(&root, &root.to_string_lossy()).is_err());
        assert!(resolve_doc(&tmp.path().join("none"), "a.md").is_err());

        // a junction inside the root that points outside is refused (re-checked after resolving)
        if crate::issues::tests::link_dir(&root.join("link"), &outside) {
            let e = resolve_doc(&root, "link/secret.md").unwrap_err();
            assert!(e.contains("밖"), "{e}");
            assert!(read_doc(&root, "link/secret.md").is_err());
        } else {
            eprintln!("junction/symlink creation refused by the OS — skipping the junction part");
        }

        // oversized files are refused instead of freezing the viewer
        write(&root.join("big.md"), &"x".repeat(DOC_MAX_BYTES as usize + 1));
        assert!(read_doc(&root, "big.md").unwrap_err().contains("큽니다"));
    }

    fn rels(l: &DocList) -> Vec<(&str, DocFrom)> {
        l.items.iter().map(|i| (i.rel.as_str(), i.from)).collect()
    }

    #[test]
    fn doc_list_skips_excluded_dirs_walks_breadth_first_and_caps() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for f in [
            "HANDOVER.md",
            "billing/issues/x/output/보고서.md",
            "billing/notes.MD",
            "billing/a.txt",
            "api/README.md",
            ".agentboard/roles/manager.md",
            "node_modules/pkg/README.md",
            ".git/info.md",
            "api/target/doc.md",
            "api/node_modules/x.md",
            "srcs/build/target-ui-prefs/debug/a.md",
            "srcs/build/Target-X/b.md",
            "srcs/build/targets/kept.md",
            "billing/b.markdown",
            "billing/c.json",
        ] {
            write(&root.join(f), "x");
        }
        let all = list_docs(root, None, &[], &[], LIST_MAX);
        // breadth-first, each folder in case-insensitive order: the root's files, then each
        // first-level folder's files, then deeper; md and txt, nothing from skipped folders
        assert_eq!(
            rels(&all).into_iter().map(|r| r.0).collect::<Vec<_>>(),
            ["HANDOVER.md", "api/README.md", "billing/a.txt", "billing/notes.MD", "srcs/build/targets/kept.md", "billing/issues/x/output/보고서.md"]
        );
        assert!(all.items.iter().all(|i| i.from == DocFrom::Root));
        assert_eq!(all.items[2].kind, ViewKind::Txt);
        assert!(!all.partial && all.stopped.is_none());
        // capped: partial, stopped where it was
        for i in 0..30 {
            write(&root.join(format!("many/{i:02}.md")), "x");
        }
        let few = list_docs(root, None, &[], &[], 10);
        assert_eq!(few.items.len(), 10);
        assert!(few.partial && few.stopped.is_some());
        assert_eq!(LIST_MAX, 5000);
        // a junction is not followed (no loops, nothing outside the root)
        let outside = tempfile::tempdir().unwrap();
        write(&outside.path().join("out.md"), "x");
        if crate::issues::tests::link_dir(&root.join("lnk"), outside.path()) {
            assert!(!list_docs(root, None, &[], &[], LIST_MAX).items.iter().any(|i| i.rel.contains("out.md")));
        }
        assert!(list_docs(&root.join("missing"), None, &[], &[], LIST_MAX).items.is_empty());
        for (name, skip) in [("target", true), ("Target-ui", true), ("node_modules", true), (".GIT", true), ("targets", false), ("target_x", false), ("타깃", false)] {
            assert_eq!(list_skip(name), skip, "{name}");
        }
    }

    #[test]
    fn doc_list_order_is_open_recent_tab_folder_then_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        for f in ["A.md", "agentboard/plan.md", "agentboard/plan/261204/plan.md", "agentboard/notes.txt", "RTCmod/x.md", "zeta/z.md", ".agentboard/r.md"] {
            write(&root.join(f), "x");
        }
        write(&tmp.path().join("outside/o.md"), "x");
        let open = vec![root.join("zeta").join("z.md").to_string_lossy().into_owned()];
        // recent: rel spelling, the gone one and an outside one drop out, a repeat of an open one too
        let recent = vec!["RTCmod/x.md".to_string(), "gone.md".into(), "../outside/o.md".into(), "ZETA/z.md".into(), ".agentboard/r.md".into()];
        let l = list_docs(&root, Some(&root.join("agentboard")), &open, &recent, LIST_MAX);
        assert_eq!(
            rels(&l),
            [
                ("zeta/z.md", DocFrom::Open),
                ("RTCmod/x.md", DocFrom::Recent),
                (".agentboard/r.md", DocFrom::Recent), // md opened from .agentboard (the inbox's roles) keeps the older rule
                ("agentboard/notes.txt", DocFrom::Tab),
                ("agentboard/plan.md", DocFrom::Tab),
                ("agentboard/plan/261204/plan.md", DocFrom::Tab),
                ("A.md", DocFrom::Root),
            ]
        );
        // the tab folder's own walk has its own budget: with 1 entry per walk the root walk
        // still runs (and both stop: partial)
        let tight = list_docs_budget(&root, Some(&root.join("agentboard")), &[], &[], LIST_MAX, 1);
        assert!(tight.partial);
        // a tab folder outside the root, the root itself, a missing one: no tab walk
        for tab in [tmp.path().join("outside"), root.clone(), root.join("missing")] {
            let l = list_docs(&root, Some(&tab), &[], &[], LIST_MAX);
            assert!(l.items.iter().all(|i| i.from == DocFrom::Root), "{tab:?}");
            assert!(!l.items.iter().any(|i| i.rel.contains("o.md")));
        }
        // the cap counts every source
        let l = list_docs(&root, Some(&root.join("agentboard")), &open, &recent, 2);
        assert_eq!(rels(&l), [("zeta/z.md", DocFrom::Open), ("RTCmod/x.md", DocFrom::Recent)]);
        assert!(l.partial);
    }

    #[test]
    fn doc_complete_opens_typed_paths_and_completes_one_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        for f in [
            "agentboard/plan/261204_창분할/plan.md",
            "agentboard/plan/261204_창분할/progress.md",
            "agentboard/plan/261130_원격/plan.md",
            "agentboard/Plan.md",
            "agentboard/pic.png",
            "agentboard/target-x/t.md",
            "agentboard/.git/g.md",
            "RTCmod/readme.md",
            "readme.txt",
        ] {
            write(&root.join(f), "x");
        }
        write(&tmp.path().join("outside/o.md"), "x");
        let tab = root.join("agentboard");
        let c = |t: &str| complete_doc(&root, Some(&tab), t);

        // a document the text names: the tab folder first, then the root; pasted quotes dropped
        let hit = c("Plan.md").open.unwrap();
        assert_eq!(hit.rel, "agentboard/Plan.md");
        assert_eq!(c("RTCmod/readme.md").open.unwrap().rel, "RTCmod/readme.md");
        let abs = root.join("agentboard").join("Plan.md").to_string_lossy().into_owned();
        assert_eq!(c(&format!("  \"{abs}\" ")).open.unwrap().rel, "agentboard/Plan.md");
        for bad in ["pic.png", "../outside/o.md", ".git/g.md", "missing.md", "\\\\host\\share\\a.md", "plan"] {
            assert!(c(bad).open.is_none(), "{bad}");
        }

        // one candidate: completed, a folder with the user's separator
        assert_eq!(c("plan/2611").text, "plan/261130_원격/");
        assert_eq!(c("plan\\2611").text, "plan\\261130_원격\\");
        assert_eq!(c("plan/261204_창분할/pr").text, "plan/261204_창분할/progress.md");
        // several: as far as they agree (case-insensitive), names listed folders first
        let many = c("plan/26");
        assert_eq!(many.text, "plan/261");
        assert_eq!(many.names.iter().map(|n| (n.name.as_str(), n.dir)).collect::<Vec<_>>(), [("261130_원격", true), ("261204_창분할", true)]);
        // plan/ and Plan.md agree on 「plan」 (pic.png is not offered)
        let pl = c("pl");
        assert_eq!(pl.text, "plan");
        assert_eq!(pl.names.iter().map(|n| (n.name.as_str(), n.dir)).collect::<Vec<_>>(), [("plan", true), ("Plan.md", false)]);
        assert_eq!(c("p").text, "plan");
        assert_eq!(c("zz").text, "zz", "nothing matches: unchanged");
        assert!(c("zz").names.is_empty());
        // relative: the tab folder and the root both offer names (the tab folder's first)
        let top = c("r");
        assert!(top.names.iter().any(|n| n.name == "RTCmod" && n.dir) && top.names.iter().any(|n| n.name == "readme.txt"));
        // absolute, inside the root
        let abs_dir = format!("{}/", root.join("agentboard").to_string_lossy());
        assert!(c(&abs_dir).names.iter().any(|n| n.name == "plan"));
        // never offered: skipped folders, images, anything outside or via UNC
        let all = c("");
        assert!(!all.names.iter().any(|n| n.name.starts_with("target-") || n.name == ".git" || n.name == "pic.png"), "{:?}", all.names);
        assert!(!c("../").names.iter().any(|n| n.name == "outside"), "../ from the tab folder is the root, never above it");
        assert!(c(&format!("{}/", tmp.path().join("outside").to_string_lossy())).names.is_empty());
        assert!(c("\\\\host\\share\\").names.is_empty());
        assert!(c("target-x/").names.is_empty() && c(".git/").names.is_empty());
    }

    #[test]
    fn watcher_reports_mtime_changes_once() {
        let w = DocWatch::new();
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let t1 = t0 + Duration::from_secs(1);
        w.watch("p1", PathBuf::from("a.md"), Some(t0));
        w.watch("p2", PathBuf::from("b.md"), Some(t0));
        fn stat<'a>(m: &'a std::collections::HashMap<&'static str, Option<SystemTime>>) -> impl Fn(&Path) -> Option<SystemTime> + 'a {
            move |p: &Path| m.get(p.to_str().unwrap()).copied().flatten()
        }
        let mut fs = std::collections::HashMap::from([("a.md", Some(t0)), ("b.md", Some(t0))]);
        assert!(w.poll(stat(&fs)).is_empty());
        fs.insert("a.md", Some(t1));
        assert_eq!(w.poll(stat(&fs)), ["p1"]);
        assert!(w.poll(stat(&fs)).is_empty(), "reported once");
        // deleted, then re-created: both are changes
        fs.insert("b.md", None);
        assert_eq!(w.poll(stat(&fs)), ["p2"]);
        fs.insert("b.md", Some(t1));
        assert_eq!(w.poll(stat(&fs)), ["p2"]);
        // re-watching a pane replaces its path; unwatch stops reports
        w.watch("p1", PathBuf::from("b.md"), Some(t1));
        assert_eq!(w.len(), 2);
        w.unwatch("p2");
        fs.insert("b.md", Some(t1 + Duration::from_secs(5)));
        assert_eq!(w.poll(stat(&fs)), ["p1"]);
        w.unwatch("p1");
        assert_eq!(w.len(), 0);
        assert_eq!(POLL_INTERVAL, Duration::from_secs(1));
    }

    #[test]
    fn external_urls_are_http_only() {
        assert_eq!(check_external_url("https://example.com/a?b=1").unwrap(), "https://example.com/a?b=1");
        assert!(check_external_url("HTTP://example.com").is_ok());
        for bad in [
            "javascript:alert(1)",
            "file:///C:/Windows/notepad.exe",
            "C:\\Windows\\notepad.exe",
            "ms-settings:privacy",
            "https://",
            "http://exa mple.com",
            "https://example.com/\u{0}",
            "",
        ] {
            assert!(check_external_url(bad).is_err(), "{bad}");
        }
        assert!(check_external_url(&format!("https://e.com/{}", "a".repeat(3000))).is_err());
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn open_url_mode_is_detected_from_args() {
        assert_eq!(open_url_arg(&args(&["agentboard.exe", "--open-url", "https://e.com"])).as_deref(), Some("https://e.com"));
        assert_eq!(open_url_arg(&args(&["agentboard.exe", "--open-url"])).as_deref(), Some(""));
        assert_eq!(open_url_arg(&args(&["agentboard.exe"])), None);
        assert_eq!(open_url_arg(&args(&["agentboard.exe", "--hook", "Stop"])), None);
        assert_eq!(open_url_arg(&args(&["agentboard.exe", "x", "--open-url", "https://e.com"])), None, "only as the first argument");
    }

    /// The `--open-url` process validates again: it is a separate entry point of the exe.
    #[test]
    fn open_url_mode_refuses_non_http_before_opening() {
        for bad in ["file:///C:/Windows/notepad.exe", "ms-settings:privacy", ""] {
            let mut opened = Vec::new();
            assert_ne!(run_open_url_with(bad, |u| { opened.push(u.to_string()); Ok(()) }), 0, "{bad}");
            assert!(opened.is_empty(), "{bad} must not reach the opener");
        }
        let mut opened = Vec::new();
        assert_eq!(run_open_url_with("https://e.com/a?b=1", |u| { opened.push(u.to_string()); Ok(()) }), 0);
        assert_eq!(opened, ["https://e.com/a?b=1"]);
        assert_ne!(run_open_url_with("https://e.com", |_| Err("no handler".into())), 0);
    }

    /// A document link starts the browser outside the app's job object (it must outlive the
    /// app); when that start is refused (an outer job forbids breakaway), it opens directly.
    #[test]
    fn doc_open_url_falls_back_when_breakaway_is_refused() {
        let (mut spawned, mut direct) = (Vec::new(), Vec::new());
        open_external(
            "https://e.com",
            |u| { spawned.push(u.to_string()); Ok(()) },
            |u| { direct.push(u.to_string()); Ok(()) },
        )
        .unwrap();
        assert_eq!((spawned.as_slice(), direct.len()), (["https://e.com".to_string()].as_slice(), 0));

        let mut direct = Vec::new();
        open_external(
            "https://e.com",
            |_| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
            |u| { direct.push(u.to_string()); Ok(()) },
        )
        .unwrap();
        assert_eq!(direct, ["https://e.com"]);

        let err = open_external("javascript:alert(1)", |_| panic!("spawned"), |_| panic!("opened")).unwrap_err();
        assert!(err.contains("http"), "{err}");
        let err = open_external("https://e.com", |_| Err(std::io::ErrorKind::PermissionDenied.into()), |_| Err("x".into())).unwrap_err();
        assert!(err.contains("x"), "{err}");
    }

    #[test]
    fn image_src_is_checked_lexically_before_any_file_system_call() {
        for ok in ["img/a.png", "./a.PNG", "..\\img\\b.jpg", "sub/%ED%95%9C.webp", "a.png?x=1#y", "a b.svg"] {
            assert!(check_image_src(ok).is_ok(), "{ok}");
        }
        assert_eq!(check_image_src("..\\img\\./b.jpg").unwrap(), "../img/b.jpg");
        assert_eq!(check_image_src("sub/%ED%95%9C.webp").unwrap(), "sub/한.webp");
        for bad in [
            "\\\\attacker\\x.png",
            "//attacker/x.png",
            "%5C%5Cattacker%5Cx.png",
            "%2F%2Fattacker/x.png",
            "\\\\?\\C:\\x.png",
            "\\\\.\\pipe\\x.png",
            "C:\\x.png",
            "C:x.png",
            "c%3A/x.png",
            "/abs.png",
            "\\abs.png",
            "file:///C:/x.png",
            "http://asset.localhost/x.png",
            "a.png:stream",
            "a.txt",
            "img/",
            "..",
            "nul.png",
            "COM1.png",
            "a.png.",
            "dir./a.png",
            "x%00.png",
            "%ZZ.png",
            "",
            "  ",
        ] {
            assert!(check_image_src(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn images_resolve_inside_the_root_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside");
        write(&root.join("docs/t.md"), "x");
        std::fs::write(root.join("docs").join("a.png"), [0x89u8, b'P', b'N', b'G']).unwrap();
        write(&root.join("img/b.gif"), "GIF");
        write(&root.join(".git/x.png"), "x");
        write(&root.join(".agentboard/y.png"), "x");
        write(&outside.join("o.png"), "x");
        assert_eq!(read_image(&root, "docs/t.md", "a.png").unwrap(), "data:image/png;base64,iVBORw==");
        assert_eq!(read_image(&root, "docs/t.md", "../img/b.gif").unwrap(), format!("data:image/gif;base64,{}", base64(b"GIF")));
        for bad in ["../../outside/o.png", "../../../o.png", "../.git/x.png", "../.agentboard/y.png", "missing.png", "..\\..\\outside\\o.png"] {
            assert!(read_image(&root, "docs/t.md", bad).is_err(), "{bad}");
        }
        // the document itself must validate
        assert!(read_image(&root, "../outside/x.md", "o.png").is_err());
        // a junction inside the root pointing outside is refused after canonicalization
        if crate::issues::tests::link_dir(&root.join("docs").join("lnk"), &outside) {
            assert!(read_image(&root, "docs/t.md", "lnk/o.png").is_err());
        }
        // size cap
        let big = std::fs::File::create(root.join("docs").join("big.png")).unwrap();
        big.set_len(IMAGE_MAX_BYTES + 1).unwrap();
        assert!(read_image(&root, "docs/t.md", "big.png").unwrap_err().contains("큽니다"));
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
    }

    #[test]
    fn missing_documents_can_be_watched_inside_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        write(&root.join("docs/t.md"), "x");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        assert_eq!(resolve_watch_path(&root, "docs/t.md").unwrap(), root.join("docs").join("t.md"));
        assert_eq!(resolve_watch_path(&root, "docs/gone.md").unwrap(), root.join("docs").join("gone.md"));
        assert_eq!(resolve_watch_path(&root, "docs/gone.txt").unwrap(), root.join("docs").join("gone.txt"));
        std::fs::create_dir_all(root.join(".agentboard")).unwrap();
        assert!(resolve_watch_path(&root, ".agentboard/gone.md").is_ok(), "md keeps the older rule");
        for bad in ["nodir/gone.md", "docs/gone.json", "../outside/gone.md", "docs", ".agentboard/gone.txt"] {
            assert!(resolve_watch_path(&root, bad).is_err(), "{bad}");
        }
        assert!(resolve_watch_path(&root, &outside.join("gone.md").to_string_lossy()).is_err());
    }

    #[test]
    fn listing_walks_have_a_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for i in 0..40 {
            write(&root.join(format!("d{i:02}/x.md")), "x");
        }
        write(&root.join("Node_Modules/y.md"), "x");
        assert_eq!(list_docs(root, None, &[], &[], LIST_MAX).items.len(), 40, "skip names compare case-insensitively");
        let few = list_docs_budget(root, None, &[], &[], LIST_MAX, 10);
        assert!(few.items.len() < 10 && few.partial, "{}", few.items.len());
        assert_eq!(WALK_BUDGET, 50_000);
        // issue files: the first files in name order are kept when capped
        let issue = tmp.path().join("issue");
        for i in 0..(ISSUE_FILES_MAX + 20) {
            write(&issue.join(format!("output/f{i:04}.md")), "x");
        }
        std::fs::create_dir_all(issue.join("input")).unwrap();
        let f = issue_files(&issue).unwrap();
        assert_eq!(f.output.len(), ISSUE_FILES_MAX);
        assert_eq!(f.output[0].name, "f0000.md");
        assert_eq!(f.output[ISSUE_FILES_MAX - 1].name, format!("f{:04}.md", ISSUE_FILES_MAX - 1));
    }

    /// plan 261206 §4.2: `01.입수자료` / `03.산출물`, and `input` / `output` of an old-layout issue.
    #[test]
    fn issue_files_list_input_and_output() {
        let tmp = tempfile::tempdir().unwrap();
        let names = |v: &Vec<IssueFile>| v.iter().map(|f| (f.name.clone(), f.is_md)).collect::<Vec<_>>();
        let issue = tmp.path().join("issues").join("261025_x");
        write(&issue.join("01.입수자료/메일.md"), "x");
        write(&issue.join("01.입수자료/첨부.pdf"), "x");
        write(&issue.join("03.산출물/report.md"), "x");
        write(&issue.join("03.산출물/sub/b.md"), "x");
        write(&issue.join("02.회의/회의록.md"), "x");
        let f = issue_files(&issue).unwrap();
        assert_eq!((f.input_dir.as_str(), f.output_dir.as_str()), ("01.입수자료", "03.산출물"));
        assert_eq!(names(&f.input), [("메일.md".to_string(), true), ("첨부.pdf".to_string(), false)]);
        assert_eq!(names(&f.output), [("report.md".to_string(), true), ("sub/b.md".to_string(), true)]);
        assert_eq!(f.output[1].path, issue.join("03.산출물").join("sub").join("b.md"));

        let old = tmp.path().join("issues").join("20261025-x");
        write(&old.join("input/메일.md"), "x");
        write(&old.join("output/report.md"), "x");
        let f = issue_files(&old).unwrap();
        assert_eq!((f.input_dir.as_str(), f.output_dir.as_str()), ("input", "output"));
        assert_eq!(names(&f.input), [("메일.md".to_string(), true)]);
        assert_eq!(names(&f.output), [("report.md".to_string(), true)]);
        assert_eq!(f.output[0].path, old.join("output").join("report.md"));

        // a junction at the output folder pointing elsewhere is not listed (either layout)
        let outside = tmp.path().join("outside");
        write(&outside.join("o.md"), "x");
        for (name, input, output) in [("20261025-y", "input", "output"), ("261025_y", "01.입수자료", "03.산출물")] {
            let issue2 = tmp.path().join("issues").join(name);
            std::fs::create_dir_all(issue2.join(input)).unwrap();
            if crate::issues::tests::link_dir(&issue2.join(output), &outside) {
                let f = issue_files(&issue2).unwrap();
                assert!(f.output.is_empty(), "{name}");
                assert_eq!(f.output_dir, output, "a link never switches the layout");
            }
        }
    }

    #[test]
    fn text_documents_open_but_never_from_agentboard_or_git() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        write(&root.join("notes/로그.txt"), "\u{feff}<b>그대로</b>\n");
        write(&root.join(".agentboard/x.txt"), "x");
        write(&root.join("sub/.Git/y.txt"), "x");
        write(&root.join(".agentboard/roles/r.md"), "x");
        let d = resolve_doc(&root, "notes/로그.txt").unwrap();
        assert_eq!((d.rel.as_str(), d.kind), ("notes/로그.txt", ViewKind::Txt));
        let r = read_doc(&root, "notes\\로그.txt").unwrap();
        assert_eq!((r.text.as_str(), r.kind), ("<b>그대로</b>\n", ViewKind::Txt));
        assert_eq!(read_doc(&root, ".agentboard/roles/r.md").unwrap().kind, ViewKind::Md, "md keeps the older rule");
        for bad in [".agentboard/x.txt", "sub/.Git/y.txt"] {
            assert!(resolve_doc(&root, bad).unwrap_err().contains("폴더"), "{bad}");
        }
        // the 「문서 열기」 list shows the text too, never from .agentboard / .git
        let rels: Vec<String> = list_docs(&root, None, &[], &[], LIST_MAX).items.into_iter().map(|i| i.rel).collect();
        assert_eq!(rels, ["notes/로그.txt"]);
    }

    const PNG: [u8; 4] = [0x89, b'P', b'N', b'G'];

    fn write_png(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, PNG).unwrap();
    }

    /// Plan 261206 설치판 사용설명서 M3: `.agentboard/manual` (the first two segments exactly,
    /// ASCII case ignored) is the only part of `.agentboard` that previews (txt · image) and
    /// document images may show; below it `.agentboard` / `.git` are refused again.
    #[test]
    fn manual_copy_is_the_only_agentboard_exception() {
        assert!(is_manual(Path::new(".agentboard/manual/docs/guide/images/x.png")));
        assert!(is_manual(Path::new(".AgentBoard/Manual/x")));
        for no in [".agentboard/manualx/x", ".agentboard/x.png", ".agentboard", "manual/x", "x/.agentboard/manual/y", "./.agentboard/manual/x", "../.agentboard/manual/x"] {
            assert!(!is_manual(Path::new(no)), "{no}");
        }

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let guide = ".agentboard/manual/docs/guide";
        write(&root.join(guide).join("README.md"), "# 설명서");
        write_png(&root.join(guide).join("images/x.png"));
        write(&root.join(guide).join("notes.txt"), "t");
        let refused = [
            ".agentboard/inbox/i",
            ".agentboard/x",
            ".agentboard/manualx/m",
            ".agentboard/manual/.git/g",
            ".agentboard/manual/.agentboard/a",
            ".agentboard/manual/docs/.GIT/h",
        ];
        for f in refused {
            write_png(&root.join(format!("{f}.png")));
            write(&root.join(format!("{f}.txt")), "secret");
        }

        // document images from a guide page
        let readme = format!("{guide}/README.md");
        assert_eq!(read_image(&root, &readme, "images/x.png").unwrap(), "data:image/png;base64,iVBORw==");
        for bad in ["../../../inbox/i.png", "../../../x.png", "../../../manualx/m.png", "../../.git/g.png", "../../.agentboard/a.png", "../.GIT/h.png"] {
            assert!(read_image(&root, &readme, bad).is_err(), "{bad}");
        }
        // the preview pane: the manual's images and text, never its neighbours
        let v = read_view_image(&root, &format!("{guide}/images/x.png")).unwrap();
        assert_eq!(v.rel, format!("{guide}/images/x.png"));
        assert_eq!(resolve_view(&root, &format!("{guide}/notes.txt")).unwrap().kind, ViewKind::Txt);
        assert_eq!(resolve_doc(&root, &format!("{guide}/notes.txt")).unwrap().kind, ViewKind::Txt);
        for f in refused {
            assert!(read_view_image(&root, &format!("{f}.png")).unwrap_err().contains("폴더"), "{f}.png");
            assert!(resolve_view(&root, &format!("{f}.txt")).unwrap_err().contains("폴더"), "{f}.txt");
            assert!(resolve_doc(&root, &format!("{f}.txt")).unwrap_err().contains("폴더"), "{f}.txt doc");
        }
        // still never listed in 「문서 열기」 (LIST_SKIP unchanged): the palette opens it
        let listed = list_docs(&root, None, &[], &[], LIST_MAX).items;
        assert!(listed.iter().all(|i| !i.rel.starts_with(".agentboard")), "{:?}", listed.iter().map(|i| &i.rel).collect::<Vec<_>>());

        // ASCII case ignored (the names as they are on disk)
        let cased = tmp.path().join("cased");
        write(&cased.join(".AgentBoard/Manual/docs/guide/README.md"), "x");
        write_png(&cased.join(".AgentBoard/Manual/docs/guide/images/x.png"));
        assert!(read_image(&cased, ".AgentBoard/Manual/docs/guide/README.md", "images/x.png").is_ok());
        assert!(read_view_image(&cased, ".AgentBoard/Manual/docs/guide/images/x.png").is_ok());
    }

    /// The exception is checked on the real path too: a junction at (or under)
    /// `.agentboard/manual` pointing elsewhere in `.agentboard` is refused.
    #[test]
    fn manual_exception_is_not_a_way_around_by_junction() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        write_png(&root.join(".agentboard/inbox/i.png"));
        write(&root.join(".agentboard/inbox/i.txt"), "secret");
        write(&root.join(".agentboard/inbox/d.md"), "x");
        write(&root.join("docs/t.md"), "x");
        if !crate::issues::tests::link_dir(&root.join(".agentboard/manual"), &root.join(".agentboard/inbox")) {
            eprintln!("junction/symlink creation refused by the OS — skipping");
            return;
        }
        // written as the manual, real path in the inbox
        assert!(read_view_image(&root, ".agentboard/manual/i.png").unwrap_err().contains("폴더"));
        assert!(resolve_view(&root, ".agentboard/manual/i.txt").unwrap_err().contains("폴더"));
        assert!(resolve_doc(&root, ".agentboard/manual/i.txt").unwrap_err().contains("폴더"));
        // the as-written check passes (`.agentboard/manual/…`), the real path is refused
        assert!(read_image(&root, "docs/t.md", "../.agentboard/manual/i.png").is_err());
        assert!(read_image(&root, ".agentboard/manual/d.md", "i.png").is_err());
        // a junction below the manual folder
        let root2 = tmp.path().join("root2");
        write_png(&root2.join(".agentboard/inbox/i.png"));
        write(&root2.join(".agentboard/manual/docs/guide/README.md"), "x");
        assert!(crate::issues::tests::link_dir(&root2.join(".agentboard/manual/docs/guide/images"), &root2.join(".agentboard/inbox")));
        assert!(read_image(&root2, ".agentboard/manual/docs/guide/README.md", "images/i.png").is_err());
        assert!(read_view_image(&root2, ".agentboard/manual/docs/guide/images/i.png").unwrap_err().contains("폴더"));
    }

    #[test]
    fn view_paths_are_documents_and_images_inside_the_root_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside");
        write(&root.join("docs/t.md"), "x");
        write(&root.join("docs/n.txt"), "x");
        write(&root.join("docs/a.png"), "x");
        write(&root.join("docs/s.svg"), "<svg/>");
        write(&root.join("docs/x.json"), "x");
        write(&root.join(".agentboard/i.png"), "x");
        write(&root.join(".agentboard/r.md"), "x");
        write(&root.join("sub/.GIT/q.md"), "x");
        write(&outside.join("o.md"), "x");

        let v = resolve_view(&root, "docs/t.md").unwrap();
        assert_eq!((v.rel.as_str(), v.kind), ("docs/t.md", ViewKind::Md));
        // the spelling OpenDoc stores (root + rel, never the \\?\ canonical form)
        assert_eq!(v.abs, root.join("docs").join("t.md"));
        assert_eq!(v.abs, resolve_doc(&root, "docs/t.md").unwrap().abs);
        assert!(!v.abs.to_string_lossy().starts_with("\\\\?\\"));
        let png = root.join("docs/a.png").to_string_lossy().replace('\\', "/");
        assert_eq!(resolve_view(&root, &png).unwrap().kind, ViewKind::Image);
        assert_eq!(resolve_view(&root, "docs\\n.txt").unwrap().kind, ViewKind::Txt);
        assert_eq!(resolve_view(&root, "docs/s.svg").unwrap().kind, ViewKind::Image);
        assert_eq!(resolve_view(&root, "docs/../docs/t.md").unwrap().rel, "docs/t.md");

        let outside_abs = outside.join("o.md").to_string_lossy().into_owned();
        for bad in [
            "../outside/o.md",
            outside_abs.as_str(),
            "docs/x.json",
            ".agentboard/i.png",
            ".agentboard/r.md",
            "sub/.GIT/q.md",
            "docs/missing.md",
            "docs",
            "\\\\host\\share\\a.md",
            "//host/share/a.md",
            "\\\\?\\C:\\a.md",
            "docs/t.md:12",
            "C:docs/t.md",
            "docs/con.md",
            "",
        ] {
            assert!(resolve_view(&root, bad).is_err(), "{bad:?}");
        }
        // a junction inside the root pointing outside is refused after canonicalization
        if crate::issues::tests::link_dir(&root.join("lnk"), &outside) {
            assert!(resolve_view(&root, "lnk/o.md").unwrap_err().contains("밖"));
        }
    }

    #[test]
    fn preview_images_are_data_urls_checked_like_every_preview_path() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/a.png"), [0x89, b'P', b'N', b'G']).unwrap();
        write(&root.join("docs/s.svg"), "<svg/>");
        write(&root.join("docs/그림.JPG"), "J");
        write(&root.join("docs/t.md"), "x");
        write(&root.join("docs/n.txt"), "x");
        write(&root.join(".agentboard/i.png"), "x");
        write(&root.join("sub/.git/q.png"), "x");
        write(&outside.join("o.png"), "x");

        let v = read_view_image(&root, "docs/a.png").unwrap();
        assert_eq!(v.url, format!("data:image/png;base64,{}", base64(&[0x89, b'P', b'N', b'G'])));
        assert_eq!(v.rel, "docs/a.png");
        // the absolute spelling OpenPathSplit stores answers the same rel, never \\?\
        let abs = root.join("docs").join("a.png");
        let w = read_view_image(&root, &abs.to_string_lossy()).unwrap();
        assert_eq!((w.rel.as_str(), w.path.as_str()), ("docs/a.png", abs.to_string_lossy().as_ref()));
        // svg: its own MIME type (shown through <img> only)
        assert_eq!(read_view_image(&root, "docs/s.svg").unwrap().url, format!("data:image/svg+xml;base64,{}", base64(b"<svg/>")));
        assert!(read_view_image(&root, "docs/그림.JPG").unwrap().url.starts_with("data:image/jpeg;base64,"));

        let outside_abs = outside.join("o.png").to_string_lossy().into_owned();
        for bad in [
            "../outside/o.png",
            outside_abs.as_str(),
            ".agentboard/i.png",
            "sub/.git/q.png",
            "docs/t.md",
            "docs/n.txt",
            "docs/missing.png",
            "\\\\host\\share\\a.png",
            "docs/a.png:3",
            "",
        ] {
            assert!(read_view_image(&root, bad).is_err(), "{bad:?}");
        }
        assert!(read_view_image(&root, "docs/t.md").unwrap_err().contains("그림 파일이 아닙니다"));
        if crate::issues::tests::link_dir(&root.join("lnk"), &outside) {
            assert!(read_view_image(&root, "lnk/o.png").unwrap_err().contains("밖"));
        }
        // the size cap of document images
        let big = std::fs::File::create(root.join("docs/big.png")).unwrap();
        big.set_len(IMAGE_MAX_BYTES + 1).unwrap();
        drop(big);
        assert!(read_view_image(&root, "docs/big.png").unwrap_err().contains("너무 큽니다"));
        let edge = std::fs::File::create(root.join("docs/edge.png")).unwrap();
        edge.set_len(IMAGE_MAX_BYTES).unwrap();
        drop(edge);
        assert!(read_view_image(&root, "docs/edge.png").is_ok(), "exactly the cap is shown");
    }

    #[test]
    fn probe_answers_in_order_and_says_none_alike() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        write(&root.join("agentboard/plan.md"), "x");
        write(&root.join("agentboard/notes.txt"), "x");
        write(&root.join("agentboard/그림.png"), "x");
        write(&root.join("README.md"), "x");
        write(&root.join("plan.md"), "x");
        write(&root.join(".agentboard/r.md"), "x");
        write(&tmp.path().join("outside/o.md"), "x");
        let cwd = root.join("agentboard");
        let abs_png = root.join("agentboard").join("그림.png").to_string_lossy().replace('\\', "/");
        // MSYS spelling of the README: /c/…/root/README.md
        let readme = root.join("README.md").to_string_lossy().into_owned();
        let msys = format!("/{}/{}", readme[..1].to_lowercase(), readme[3..].replace('\\', "/"));
        let cands: Vec<String> = [
            "plan.md",                  // the pane's folder first
            "README.md",                // then the root
            "agentboard\\notes.txt",    // root-relative
            abs_png.as_str(),           // absolute C:/…
            msys.as_str(),              // /c/…
            "missing.md",
            "~/x.md",
            "../outside/o.md",
            ".agentboard/r.md",
            "\\\\host\\share\\x.md",
            "/plan.md",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let got = probe_paths(&root, Some(&cwd), &cands);
        let rels: Vec<Option<(&str, ViewKind)>> = got.iter().map(|h| h.as_ref().map(|h| (h.rel.as_str(), h.kind))).collect();
        assert_eq!(
            rels,
            [
                Some(("agentboard/plan.md", ViewKind::Md)),
                Some(("README.md", ViewKind::Md)),
                Some(("agentboard/notes.txt", ViewKind::Txt)),
                Some(("agentboard/그림.png", ViewKind::Image)),
                Some(("README.md", ViewKind::Md)),
                None,
                None,
                None,
                None,
                None,
                None,
            ]
        );
        let first = got[0].as_ref().unwrap();
        assert_eq!(first.path, root.join("agentboard").join("plan.md").to_string_lossy());
        // no pane folder: the root only
        assert_eq!(probe_paths(&root, None, &["plan.md".to_string()])[0].as_ref().unwrap().rel, "plan.md");
        // caps: candidates past PROBE_MAX and over-long ones are None
        let many = vec!["README.md".to_string(); PROBE_MAX + 10];
        let got = probe_paths(&root, None, &many);
        assert_eq!(got.len(), PROBE_MAX + 10);
        assert!(got[..PROBE_MAX].iter().all(Option::is_some));
        assert!(got[PROBE_MAX..].iter().all(Option::is_none));
        let long = format!("{}README.md", "./".repeat(PROBE_LEN_MAX));
        assert!(probe_paths(&root, None, &[long])[0].is_none());
    }
}
