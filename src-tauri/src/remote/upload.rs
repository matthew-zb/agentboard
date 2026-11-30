//! Remote 「자료 저장」 (spec §10.3, §13 T8): the uploaded file's name is checked as a name — never
//! as a path — before `Inbox::add_bytes` writes it into the item's issue folder.
pub const UPLOAD_MAX: usize = 26_214_400;
pub const NAME_MAX: usize = 200;

/// Windows device names (any extension, any case). Besides CON…LPT9: the superscript-digit
/// COM¹…LPT³ forms and the console handles, which Windows also maps to devices.
const DEVICES: [&str; 30] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3",
    "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9", "com¹", "com²", "com³", "lpt¹", "lpt²", "lpt³", "conin$", "conout$",
];

/// The name itself is checked (no splitting into path parts): leading whitespace is dropped;
/// empty / `.` / `..`, over [`NAME_MAX`] characters, control characters, `/ \ : < > " | ? *`
/// (separators, drive-relative paths, NTFS streams), a trailing dot or space, and a device name
/// as the stem (the part before the first dot, trailing spaces ignored) are refused.
pub fn sanitize_name(raw: &str) -> Result<String, String> {
    let name = raw.trim_start();
    let bad = |why: &str| Err(format!("쓸 수 없는 파일 이름입니다({why}): {}", name.chars().take(60).collect::<String>()));
    if name.is_empty() || name == "." || name == ".." {
        return bad("빈 이름");
    }
    if name.chars().count() > NAME_MAX {
        return bad("너무 김");
    }
    if name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')) {
        return bad("경로·금지 문자");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return bad("끝의 점·공백");
    }
    let stem = name.split('.').next().unwrap_or("").trim_end().to_lowercase();
    if DEVICES.contains(&stem.as_str()) {
        return bad("장치 이름");
    }
    Ok(name.to_string())
}

/// `encodeURIComponent` reversed; `None` for a bad escape (not exactly two hex digits) or
/// non-UTF-8 bytes.
pub fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_pass() {
        assert_eq!(sanitize_name("보고서.md").unwrap(), "보고서.md");
        assert_eq!(sanitize_name("  photo 1.jpg").unwrap(), "photo 1.jpg", "leading spaces dropped");
        assert_eq!(sanitize_name("a.b.c").unwrap(), "a.b.c");
        assert_eq!(sanitize_name("console.log").unwrap(), "console.log", "stem 'console' is no device");
        assert_eq!(sanitize_name("com10.txt").unwrap(), "com10.txt");
    }

    #[test]
    fn escapes_and_windows_traps_are_refused() {
        for bad in [
            "", " ", ".", "..", "../x", "..\\x", "a/b", "a\\b", "C:x", "x:ads", "a\u{0}b", "a\nb", "a<b", "a>b", "a\"b", "a|b",
            "a?b", "a*b", "CON", "con.txt", "NUL", "Aux.md", "com1", "LPT9.log", "trail.", "trail ",
            // spec §13 T8 / review: device names with any extension, a stem with trailing spaces,
            // trailing space after an extension, superscript-digit and console devices
            "nul.tar.gz", "CON .txt", "photo 1.jpg ", "COM¹", "lpt³.txt", "CONIN$", "conout$.x",
        ] {
            assert!(sanitize_name(bad).is_err(), "{bad:?}");
        }
        assert!(sanitize_name(&"a".repeat(NAME_MAX + 1)).is_err());
        assert!(sanitize_name(&"a".repeat(NAME_MAX)).is_ok());
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("%EB%B3%B4%EA%B3%A0.md").as_deref(), Some("보고.md"));
        assert_eq!(percent_decode("a%20b").as_deref(), Some("a b"));
        assert_eq!(percent_decode("plain").as_deref(), Some("plain"));
        assert_eq!(percent_decode("%2"), None);
        assert_eq!(percent_decode("%zz"), None);
        assert_eq!(percent_decode("%FF"), None, "not UTF-8");
        assert_eq!(percent_decode("%+4"), None, "two hex digits, no sign");
        assert_eq!(percent_decode("%한"), None);
    }
}
