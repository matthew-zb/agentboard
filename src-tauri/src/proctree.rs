//! The app's own process trees (dashboard D3b): a PTY child and its descendants, and process
//! creation times (to tell a live process from an earlier one that had the same id). Only ever
//! asked about pids the app itself started — with one exception, [`pids_of_program`]: the
//! tunnel's start looks for a copy of its own program started outside the app (looked at, never
//! ended — `remote/tunnel.rs`).
//!
//! Windows: one Toolhelp32 process snapshot per call, walked by parent id; a process counts as a
//! descendant only if it was created after its parent (a dead parent's id may have been reused).

/// `root` first, then its descendants (breadth first, at most [`MAX_DEPTH`] levels). Empty when
/// `root` is not a running process.
pub fn self_and_descendants(root: u32) -> Vec<u32> {
    imp::self_and_descendants(root)
}

/// Creation time of `pid` as the FILETIME value (100 ns since 1601), if the process exists.
pub fn creation_time(pid: u32) -> Option<u64> {
    imp::creation_time(pid)
}

/// Running processes whose program file is `exe` (compared by [`program_key`]), this process
/// excluded. Processes this user may not open are not seen.
pub fn pids_of_program(exe: &std::path::Path) -> Vec<u32> {
    imp::pids_of_program(exe)
}

/// A program path as [`pids_of_program`] compares it: the real path when the file exists (`..`,
/// short names and links resolved), without the `\\?\` prefix, `/` as `\`, lowercase.
pub fn program_key(p: &std::path::Path) -> String {
    let real = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = real.to_string_lossy().replace('/', "\\");
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_lowercase()
}

/// Levels below the PTY child that are searched (shell → claude → its helpers).
pub const MAX_DEPTH: usize = 4;

#[cfg(windows)]
mod imp {
    use super::MAX_DEPTH;
    use std::collections::{HashMap, HashSet};

    #[repr(C)]
    #[allow(non_snake_case)]
    struct ProcessEntry32W {
        dwSize: u32,
        cntUsage: u32,
        th32ProcessID: u32,
        th32DefaultHeapID: usize,
        th32ModuleID: u32,
        cntThreads: u32,
        th32ParentProcessID: u32,
        pcPriClassBase: i32,
        dwFlags: u32,
        szExeFile: [u16; 260],
    }

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Process32FirstW(snapshot: isize, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: isize, entry: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn GetProcessTimes(h: isize, created: *mut FileTime, exited: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
        fn GetExitCodeProcess(h: isize, code: *mut u32) -> i32;
        fn QueryFullProcessImageNameW(h: isize, flags: u32, name: *mut u16, size: *mut u32) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }

    const TH32CS_SNAPPROCESS: u32 = 0x2;
    const INVALID_HANDLE_VALUE: isize = -1;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;

    /// (pid, parent pid, program file name) of every process in one snapshot.
    fn snapshot() -> Vec<(u32, u32, String)> {
        let mut out = Vec::new();
        // SAFETY: plain Win32 calls on a struct of the documented layout; the handle is closed.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE || snap == 0 {
                return out;
            }
            let mut e: ProcessEntry32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<ProcessEntry32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e);
            while ok != 0 {
                let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..n])));
                ok = Process32NextW(snap, &mut e);
            }
            CloseHandle(snap);
        }
        out
    }

    pub fn creation_time(pid: u32) -> Option<u64> {
        // SAFETY: the handle is checked and closed; out-params are local.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h == 0 {
                return None;
            }
            let mut code = 0u32;
            let alive = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE;
            let (mut c, mut e, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
            let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0;
            CloseHandle(h);
            (alive && ok).then_some((u64::from(c.high) << 32) | u64::from(c.low))
        }
    }

    /// Full program path of `pid`, if this user may open it.
    fn image_path(pid: u32) -> Option<String> {
        // SAFETY: the handle is checked and closed; the buffer and its length are local.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h == 0 {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
            CloseHandle(h);
            ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    pub fn pids_of_program(exe: &std::path::Path) -> Vec<u32> {
        let Some(file) = exe.file_name().map(|f| f.to_string_lossy().to_lowercase()) else { return Vec::new() };
        let want = super::program_key(exe);
        let me = std::process::id();
        snapshot()
            .into_iter()
            // the name first: only same-named processes are opened
            .filter(|(pid, _, name)| *pid != me && name.to_lowercase() == file)
            .filter(|(pid, _, _)| image_path(*pid).is_some_and(|p| super::program_key(std::path::Path::new(&p)) == want))
            .map(|(pid, _, _)| pid)
            .collect()
    }

    pub fn self_and_descendants(root: u32) -> Vec<u32> {
        let Some(root_created) = creation_time(root) else { return Vec::new() };
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (pid, parent, _) in snapshot() {
            if pid != parent {
                children.entry(parent).or_default().push(pid);
            }
        }
        let mut out = vec![root];
        let mut seen: HashSet<u32> = HashSet::from([root]);
        let mut level = vec![(root, root_created)];
        for _ in 0..MAX_DEPTH {
            let mut next = Vec::new();
            for (pid, created) in &level {
                for kid in children.get(pid).into_iter().flatten() {
                    if !seen.insert(*kid) {
                        continue;
                    }
                    // a reused parent id: the "child" is older than this parent
                    if let Some(kc) = creation_time(*kid).filter(|kc| kc >= created) {
                        out.push(*kid);
                        next.push((*kid, kc));
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            level = next;
        }
        out
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn self_and_descendants(_root: u32) -> Vec<u32> {
        Vec::new()
    }
    pub fn creation_time(_pid: u32) -> Option<u64> {
        None
    }
    pub fn pids_of_program(_exe: &std::path::Path) -> Vec<u32> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_key_resolves_dots_and_ignores_case_and_slashes() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("Tun.exe"), b"x").unwrap();
        let a = program_key(&d.path().join("sub").join("..").join("tun.EXE"));
        let b = program_key(&d.path().join("Tun.exe"));
        assert_eq!(a, b);
        assert!(!a.starts_with(r"\\?\") && a == a.to_lowercase(), "{a}");
        // a missing file: compared as written
        assert_eq!(program_key(std::path::Path::new("C:/Nope/X.exe")), r"c:\nope\x.exe");
    }

    #[cfg(windows)]
    #[test]
    fn pids_of_program_never_lists_this_process() {
        let me = std::env::current_exe().unwrap();
        assert!(!pids_of_program(&me).contains(&std::process::id()));
        assert!(pids_of_program(std::path::Path::new("C:/nope/not-running-anywhere.exe")).is_empty());
    }
}
