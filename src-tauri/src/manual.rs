//! The user manual inside the installed app (plan 261206 설치판 사용설명서 M1·M2·M5).
//!
//! The bundle carries `manual/` as Tauri resources: `docs/guide/**`, `README.md` and
//! `History.md` in the repo's layout, so the guide's `../../README.md` links still resolve.
//! Document panes open files under workspaceRoot only, so at start [`sync`] copies it to
//! `<workspaceRoot>/.agentboard/manual/` (the one `.agentboard` folder previews may show,
//! `docs::is_manual`) when the copy's stamp differs. The copy is the app's: edits made there are
//! replaced by the next version.
//!
//! The copy is swapped in whole: built in `manual.tmp` (its `.stamp` written last), then
//! `manual` → `manual.old`, `manual.tmp` → `manual`, `manual.old` removed; a failed swap is put
//! back. A half-copied `manual` never exists: an interrupted run leaves at most `manual.tmp` or
//! `manual.old`, which the next run removes. Links are never followed: the source walk skips
//! them, and a `manual` / `manual.tmp` / `manual.old` that is a link or junction is removed as a
//! link (its target untouched).

use std::path::{Path, PathBuf};

/// The manual folder: under the resources, and under `<workspaceRoot>/.agentboard`.
pub const DIR: &str = "manual";
const TMP: &str = "manual.tmp";
const OLD: &str = "manual.old";
/// Version + content hash of the copy, written last.
pub const STAMP: &str = ".stamp";
/// Most files the manual may hold.
pub const FILES_MAX: usize = 500;
/// Largest the manual may be (bytes, all files).
pub const BYTES_MAX: u64 = 20 * 1024 * 1024;

/// What [`sync`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Synced {
    /// The copy was (re)made.
    Copied,
    /// The copy already had this version's stamp.
    UpToDate,
    /// The app carries no manual (`tauri dev`, tests): nothing was touched.
    NoResources,
}

/// One file of the resources' manual: `rel` under it, `key` = `rel` with `/` separators.
struct SourceFile {
    rel: PathBuf,
    key: String,
    abs: PathBuf,
}

/// Files under `src` (links skipped, found with `symlink_metadata`), sorted by `key`; at most
/// [`FILES_MAX`] files and [`BYTES_MAX`] bytes. A top-level `.stamp` is not taken (it is ours).
fn collect(src: &Path) -> Result<Vec<SourceFile>, String> {
    let read_err = |e: std::io::Error| format!("설명서 원본을 읽을 수 없습니다 — {e}");
    let mut out = Vec::new();
    let mut bytes = 0u64;
    let mut stack = vec![PathBuf::new()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(src.join(&dir)).map_err(read_err)? {
            let e = e.map_err(read_err)?;
            let rel = dir.join(e.file_name());
            let meta = std::fs::symlink_metadata(e.path()).map_err(read_err)?;
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(rel);
                continue;
            }
            if !meta.is_file() || rel == Path::new(STAMP) {
                continue;
            }
            bytes += meta.len();
            if out.len() >= FILES_MAX {
                return Err(format!("설명서 파일이 {FILES_MAX}개를 넘습니다"));
            }
            if bytes > BYTES_MAX {
                return Err(format!("설명서가 {} MB를 넘습니다", BYTES_MAX / 1024 / 1024));
            }
            let key = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            out.push(SourceFile { rel, key, abs: e.path() });
        }
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(out)
}

/// FNV-1a, 64 bit: the stamp only has to tell builds apart.
struct Fnv(u64);

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// `<app version> <hash of (path, size, bytes) of every file in key order> <file count>`.
fn stamp_of(files: &[SourceFile]) -> Result<String, String> {
    let mut h = Fnv(0xcbf2_9ce4_8422_2325);
    for f in files {
        let b = std::fs::read(&f.abs).map_err(|e| format!("설명서 원본을 읽을 수 없습니다: {} — {e}", f.key))?;
        h.write(f.key.as_bytes());
        h.write(&[0]);
        h.write(&(b.len() as u64).to_le_bytes());
        h.write(&b);
    }
    Ok(format!("{} {:016x} {}", env!("CARGO_PKG_VERSION"), h.0, files.len()))
}

/// Remove `p` whatever it is, never following a link: a link or junction is removed itself, a
/// folder with its contents (`remove_dir_all` does not follow links inside), a file. Missing is
/// fine.
fn remove_path(p: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.file_type().is_symlink() => std::fs::remove_dir(p).or_else(|_| std::fs::remove_file(p)),
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
    }
}

/// The stamp of the copy at `dest` (a real folder with a real `.stamp` file), else None.
fn current_stamp(dest: &Path) -> Option<String> {
    let m = std::fs::symlink_metadata(dest).ok()?;
    if m.file_type().is_symlink() || !m.is_dir() {
        return None;
    }
    let p = dest.join(STAMP);
    std::fs::symlink_metadata(&p).ok().filter(|m| m.is_file())?;
    std::fs::read_to_string(p).ok()
}

/// Copy the resources' `manual/` to `<root>/.agentboard/manual/` unless the copy already has this
/// version's stamp (module docs: built in `manual.tmp`, swapped in whole). `resource_manual` not a
/// folder → [`Synced::NoResources`] and nothing is touched. Korean errors; the app keeps running.
pub fn sync(resource_manual: &Path, root: &Path) -> Result<Synced, String> {
    if !std::fs::metadata(resource_manual).is_ok_and(|m| m.is_dir()) {
        return Ok(Synced::NoResources);
    }
    let files = collect(resource_manual)?;
    let stamp = stamp_of(&files)?;
    let base = root.join(".agentboard");
    std::fs::create_dir_all(&base).map_err(|e| format!(".agentboard 폴더를 만들 수 없습니다 — {e}"))?;
    remove_path(&base.join(TMP)).map_err(|e| format!("남은 {TMP} 폴더를 지울 수 없습니다 — {e}"))?;
    if current_stamp(&base.join(DIR)).as_deref() == Some(stamp.as_str()) {
        let _ = remove_path(&base.join(OLD)); // left by an interrupted run; tried again next time
        return Ok(Synced::UpToDate);
    }
    install(&files, &stamp, &base)?;
    Ok(Synced::Copied)
}

/// Build `<base>/manual.tmp` from `files` (+ `.stamp` last) and swap it in as `<base>/manual`.
/// On any failure `manual` is what it was and `manual.tmp` is gone.
fn install(files: &[SourceFile], stamp: &str, base: &Path) -> Result<(), String> {
    let (dest, tmp, old) = (base.join(DIR), base.join(TMP), base.join(OLD));
    let built = build(files, stamp, &tmp).and_then(|()| swap(&dest, &tmp, &old));
    if built.is_err() {
        let _ = remove_path(&tmp);
    }
    built
}

/// `tmp` (must not exist) with every file (bytes only: no read-only attribute is carried over),
/// then `.stamp`.
fn build(files: &[SourceFile], stamp: &str, tmp: &Path) -> Result<(), String> {
    let err = |e: std::io::Error| format!("설명서를 복사할 수 없습니다 — {e}");
    std::fs::create_dir(tmp).map_err(err)?;
    for f in files {
        let to = tmp.join(&f.rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(err)?;
        }
        let bytes = std::fs::read(&f.abs).map_err(|e| format!("설명서 원본을 읽을 수 없습니다: {} — {e}", f.key))?;
        std::fs::write(&to, bytes).map_err(err)?;
    }
    std::fs::write(tmp.join(STAMP), stamp).map_err(err)
}

/// `dest` → `old`, `tmp` → `dest`, `old` removed. A `dest` that is a link (or not a folder) is
/// removed instead of moved. If `tmp` cannot take its place, the old copy is put back.
fn swap(dest: &Path, tmp: &Path, old: &Path) -> Result<(), String> {
    let err = |e: std::io::Error| format!("설명서 사본을 바꿔 끼울 수 없습니다 — {e}");
    remove_path(old).map_err(err)?;
    let moved = match std::fs::symlink_metadata(dest) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(err(e)),
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
            remove_path(dest).map_err(err)?;
            false
        }
        Ok(_) => {
            std::fs::rename(dest, old).map_err(err)?;
            true
        }
    };
    if let Err(e) = std::fs::rename(tmp, dest) {
        if moved {
            let _ = std::fs::rename(old, dest);
        }
        return Err(err(e));
    }
    if moved {
        let _ = remove_path(old); // the new copy is in place; a leftover is removed next run
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    /// A resources `manual/` in the repo's layout.
    fn resources(at: &Path) -> PathBuf {
        let m = at.join("res").join(DIR);
        write(&m.join("docs/guide/README.md"), "# 설명서\n[01](01-install.md) [README](../../README.md)\n");
        write(&m.join("docs/guide/01-install.md"), "# 설치\n");
        write(&m.join("docs/guide/images/x.png"), "PNG");
        write(&m.join("README.md"), "# AgentBoard\n");
        write(&m.join("History.md"), "# History\n");
        m
    }

    /// Every file under `dir` (`/` separators), sorted.
    fn tree(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![PathBuf::new()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(dir.join(&d)).unwrap().flatten() {
                let rel = d.join(e.file_name());
                if e.file_type().unwrap().is_dir() {
                    stack.push(rel);
                } else {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        out.sort();
        out
    }

    fn agentboard(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(root.join(".agentboard")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn first_run_copies_then_up_to_date_then_a_new_version_replaces() {
        let tmp = tempfile::tempdir().unwrap();
        let res = resources(tmp.path());
        let root = tmp.path().join("root");
        write(&root.join(".agentboard/inbox/item.json"), "{}");
        assert_eq!(sync(&res, &root).unwrap(), Synced::Copied);
        let copy = root.join(".agentboard").join(DIR);
        assert_eq!(tree(&copy), [".stamp", "History.md", "README.md", "docs/guide/01-install.md", "docs/guide/README.md", "docs/guide/images/x.png"]);
        assert_eq!(std::fs::read_to_string(copy.join("docs/guide/README.md")).unwrap(), std::fs::read_to_string(res.join("docs/guide/README.md")).unwrap());
        let stamp = std::fs::read_to_string(copy.join(STAMP)).unwrap();
        assert!(stamp.starts_with(&format!("{} ", env!("CARGO_PKG_VERSION"))) && stamp.ends_with(" 5"), "{stamp}");
        // nothing else in .agentboard is touched, no tmp / old left
        assert_eq!(agentboard(&root), ["inbox", "manual"]);
        assert_eq!(std::fs::read_to_string(root.join(".agentboard/inbox/item.json")).unwrap(), "{}");

        // the same version: skipped (an edit of the copy stays until the next version)
        write(&copy.join("README.md"), "고친 사본");
        assert_eq!(sync(&res, &root).unwrap(), Synced::UpToDate);
        assert_eq!(std::fs::read_to_string(copy.join("README.md")).unwrap(), "고친 사본");

        // a new version (content changed, a file gone): the copy is replaced as a whole
        write(&res.join("docs/guide/01-install.md"), "# 설치 (새 판)\n");
        std::fs::remove_file(res.join("History.md")).unwrap();
        assert_eq!(sync(&res, &root).unwrap(), Synced::Copied);
        assert_eq!(tree(&copy), [".stamp", "README.md", "docs/guide/01-install.md", "docs/guide/README.md", "docs/guide/images/x.png"]);
        assert_eq!(std::fs::read_to_string(copy.join("README.md")).unwrap(), "# AgentBoard\n", "the edit is replaced");
        assert_eq!(std::fs::read_to_string(copy.join("docs/guide/01-install.md")).unwrap(), "# 설치 (새 판)\n");
        assert_ne!(std::fs::read_to_string(copy.join(STAMP)).unwrap(), stamp);
        assert_eq!(agentboard(&root), ["inbox", "manual"]);
        assert_eq!(sync(&res, &root).unwrap(), Synced::UpToDate);
    }

    #[test]
    fn no_resources_touches_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        assert_eq!(sync(&tmp.path().join("res").join(DIR), &root).unwrap(), Synced::NoResources);
        // a file where the folder should be is no manual either
        write(&tmp.path().join("res2").join(DIR), "x");
        assert_eq!(sync(&tmp.path().join("res2").join(DIR), &root).unwrap(), Synced::NoResources);
        assert!(!root.join(".agentboard").exists());
    }

    /// Never a half copy: leftovers of an interrupted run are removed; a failure before or during
    /// the build leaves the previous copy as it was and no `manual.tmp`.
    #[test]
    fn never_a_half_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let res = resources(tmp.path());
        let root = tmp.path().join("root");
        write(&root.join(".agentboard").join(TMP).join("half.md"), "half");
        write(&root.join(".agentboard").join(OLD).join("old.md"), "old");
        assert_eq!(sync(&res, &root).unwrap(), Synced::Copied);
        assert_eq!(agentboard(&root), ["manual"]);
        let copy = root.join(".agentboard").join(DIR);
        let before = tree(&copy);

        // over the file cap: an error, the copy untouched
        let many = tmp.path().join("many").join(DIR);
        for i in 0..=FILES_MAX {
            write(&many.join(format!("{i}.md")), "x");
        }
        assert!(sync(&many, &root).unwrap_err().contains("넘습니다"));
        // over the size cap
        let big = tmp.path().join("big").join(DIR);
        std::fs::create_dir_all(&big).unwrap();
        std::fs::File::create(big.join("big.md")).unwrap().set_len(BYTES_MAX + 1).unwrap();
        assert!(sync(&big, &root).unwrap_err().contains("MB"));
        assert_eq!(tree(&copy), before);
        assert_eq!(agentboard(&root), ["manual"]);

        // a source file that vanishes while the copy is built: the error leaves no manual.tmp
        let mut files = collect(&res).unwrap();
        files.push(SourceFile { rel: PathBuf::from("zz.md"), key: "zz.md".into(), abs: tmp.path().join("gone.md") });
        let err = install(&files, "stamp", &root.join(".agentboard")).unwrap_err();
        assert!(err.contains("zz.md"), "{err}");
        assert_eq!(tree(&copy), before, "the previous copy is untouched");
        assert_eq!(agentboard(&root), ["manual"]);
    }

    /// Links are never followed: in the resources they are skipped; a `manual` / `manual.tmp` /
    /// `manual.old` that is a junction is removed as a link, its target kept.
    #[test]
    fn links_are_never_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let res = resources(tmp.path());
        let outside = tmp.path().join("outside");
        write(&outside.join("secret.md"), "secret");
        if !crate::issues::tests::link_dir(&res.join("docs").join("linked"), &outside) {
            eprintln!("junction/symlink creation refused by the OS — skipping");
            return;
        }
        let root = tmp.path().join("root");
        std::fs::create_dir_all(root.join(".agentboard")).unwrap();
        for name in [DIR, TMP, OLD] {
            let other = tmp.path().join(format!("target-{name}"));
            write(&other.join("keep.md"), "keep");
            assert!(crate::issues::tests::link_dir(&root.join(".agentboard").join(name), &other));
        }
        assert_eq!(sync(&res, &root).unwrap(), Synced::Copied);
        let copy = root.join(".agentboard").join(DIR);
        assert!(!std::fs::symlink_metadata(&copy).unwrap().file_type().is_symlink(), "a real folder now");
        assert!(tree(&copy).iter().all(|f| !f.contains("linked") && !f.contains("secret") && !f.contains("keep")), "{:?}", tree(&copy));
        assert_eq!(agentboard(&root), ["manual"]);
        // the link targets are untouched
        assert_eq!(std::fs::read_to_string(outside.join("secret.md")).unwrap(), "secret");
        for name in [DIR, TMP, OLD] {
            assert_eq!(std::fs::read_to_string(tmp.path().join(format!("target-{name}")).join("keep.md")).unwrap(), "keep", "{name}");
        }
    }
}
