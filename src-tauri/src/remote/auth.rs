//! Who may talk to the remote server (spec §5). Pure functions + two small leaf-lock stores.
//! Every request is classified (Host, proxy and identity headers) before anything else; the
//! app token (as a session cookie) is the common gate of both paths.
use super::hub::{Source, Who};
use super::settings::RemoteSettings;
use axum::http::{header, HeaderMap};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const LOGIN_HEADER: &str = "tailscale-user-login";
pub const FUNNEL_HEADER: &str = "tailscale-funnel-request";
/// Any of these on a 127.0.0.1 request means it came through a proxy (Serve): not local.
const PROXY_HEADERS: [&str; 6] =
    ["x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "forwarded", LOGIN_HEADER, FUNNEL_HEADER];
pub const SESSION_COOKIE: &str = "ab_remote";
pub const SESSION_MAX: usize = 32;
pub const SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 3600);
pub const AUTH_FAIL_MAX: usize = 10;
pub const AUTH_WINDOW: Duration = Duration::from_secs(60);
pub const AUTH_BLOCK: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Via {
    Local,
    /// The tunnel port's listener (plan 261204 §4.4): what an SSH forward to it sends. A place,
    /// not a proof — another program on this PC can connect there too (the token is still needed).
    Tunnel,
    /// `login` lowercased.
    Tailnet { login: String },
}

impl Via {
    /// How this PC shows the path (`ClientInfo.via`, 「원격 입력 중 · …」, the input record).
    pub fn who(&self) -> Who {
        match self {
            Via::Local => Who::local(),
            Via::Tunnel => Who::tunnel(),
            Via::Tailnet { login } => Who { via: Source::Tailnet, login: Some(login.clone()) },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deny {
    BadHost,
    BadLogin,
}

impl Deny {
    pub fn message(self) -> &'static str {
        match self {
            Deny::BadHost => "허용되지 않은 주소입니다",
            Deny::BadLogin => "허용되지 않은 계정입니다",
        }
    }
}

/// The value of a header sent exactly once (trimmed); `None` when missing, repeated or not
/// visible ASCII — a repeated Host/Origin/identity header is refused, never "first one wins".
fn one<K: header::AsHeaderName>(h: &HeaderMap, name: K) -> Option<&str> {
    let mut it = h.get_all(name).iter();
    let v = it.next()?;
    if it.next().is_some() {
        return None; // repeated header: refuse
    }
    v.to_str().ok().map(str::trim)
}

fn host_of(h: &HeaderMap) -> Option<String> {
    one(h, header::HOST).map(str::to_ascii_lowercase).filter(|s| !s.is_empty())
}

/// Spec §5.1.
pub fn classify(h: &HeaderMap, s: &RemoteSettings, port: u16) -> Result<Via, Deny> {
    let host = host_of(h).ok_or(Deny::BadHost)?;
    if let Some(ts) = s.ts_host_norm() {
        let bare = host.strip_suffix(":443").unwrap_or(&host);
        if bare == ts {
            if s.allowed_logins.is_empty() || h.contains_key(FUNNEL_HEADER) {
                return Err(Deny::BadLogin);
            }
            let login = one(h, LOGIN_HEADER).filter(|v| !v.is_empty()).ok_or(Deny::BadLogin)?;
            let listed = s.allowed_logins.iter().any(|a| a.trim().eq_ignore_ascii_case(login));
            return if listed { Ok(Via::Tailnet { login: login.to_ascii_lowercase() }) } else { Err(Deny::BadLogin) };
        }
    }
    let local = host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}");
    if !local || PROXY_HEADERS.iter().any(|n| h.contains_key(*n)) {
        return Err(Deny::BadHost);
    }
    Ok(Via::Local)
}

/// The tunnel port's listener (plan 261204 §4.4): only `127.0.0.1:<tunnel_port>` /
/// `localhost:<tunnel_port>` without proxy headers is `Via::Tunnel`; anything else (a Tailscale
/// host, the main port's Host) is refused. The main listener never answers `Tunnel` (`classify`).
pub fn classify_tunnel(h: &HeaderMap, tunnel_port: u16) -> Result<Via, Deny> {
    let host = host_of(h).ok_or(Deny::BadHost)?;
    let ours = host == format!("127.0.0.1:{tunnel_port}") || host == format!("localhost:{tunnel_port}");
    if !ours || PROXY_HEADERS.iter().any(|n| h.contains_key(*n)) {
        return Err(Deny::BadHost);
    }
    Ok(Via::Tunnel)
}

/// `Origin` present once and equal to this server's own origin for `via` (spec §5.3).
pub fn origin_ok(h: &HeaderMap, via: &Via, s: &RemoteSettings) -> bool {
    let Some(origin) = one(h, header::ORIGIN).map(str::to_ascii_lowercase) else { return false };
    match via {
        Via::Local | Via::Tunnel => host_of(h).is_some_and(|host| origin == format!("http://{host}")),
        Via::Tailnet { .. } => s.ts_host_norm().is_some_and(|ts| origin == format!("https://{ts}")),
    }
}

/// Constant time for equal lengths (the token length is fixed).
pub fn token_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

struct Session {
    via: Via,
    created: Instant,
    /// Creation order — eviction picks the smallest, so equal `Instant`s cannot make it
    /// depend on the map's iteration order.
    seq: u64,
}

/// In-memory sessions (spec §5.2): id → (path it was made on, created). Leaf lock.
pub struct Sessions {
    map: Mutex<(HashMap<String, Session>, u64)>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self::new()
    }
}

impl Sessions {
    pub fn new() -> Self {
        Sessions { map: Mutex::new((HashMap::new(), 0)) }
    }

    pub fn create(&self, via: &Via) -> String {
        let id = super::settings::new_token();
        let now = Instant::now();
        let mut g = self.map.lock().unwrap();
        let (m, next) = &mut *g;
        m.retain(|_, s| now.duration_since(s.created) < SESSION_TTL);
        while m.len() >= SESSION_MAX {
            let oldest = m.iter().min_by_key(|(_, s)| s.seq).map(|(k, _)| k.clone()).expect("non-empty");
            m.remove(&oldest);
        }
        *next += 1;
        m.insert(id.clone(), Session { via: via.clone(), created: now, seq: *next });
        id
    }

    pub fn check(&self, id: &str, via: &Via) -> bool {
        let g = self.map.lock().unwrap();
        g.0.get(id).is_some_and(|s| s.via == *via && s.created.elapsed() < SESSION_TTL)
    }

    pub fn clear(&self) {
        self.map.lock().unwrap().0.clear();
    }

    pub fn len(&self) -> usize {
        self.map.lock().unwrap().0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// `ab_remote` from any `Cookie` header.
pub fn session_id(h: &HeaderMap) -> Option<String> {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == SESSION_COOKIE)
        .map(|(_, v)| v.to_string())
}

pub fn set_cookie(id: &str, via: &Via) -> String {
    let secure = if matches!(via, Via::Tailnet { .. }) { "; Secure" } else { "" };
    format!("{SESSION_COOKIE}={id}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}", SESSION_TTL.as_secs())
}

/// Global `/auth` failure limit (spec §5.2). Leaf lock.
pub struct AuthLimiter {
    inner: Mutex<(VecDeque<Instant>, Option<Instant>)>,
}

impl Default for AuthLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl AuthLimiter {
    pub fn new() -> Self {
        AuthLimiter { inner: Mutex::new((VecDeque::new(), None)) }
    }

    pub fn blocked(&self, now: Instant) -> bool {
        let g = self.inner.lock().unwrap();
        g.1.is_some_and(|until| now < until)
    }

    pub fn fail(&self, now: Instant) {
        let mut g = self.inner.lock().unwrap();
        while g.0.front().is_some_and(|t| now.duration_since(*t) >= AUTH_WINDOW) {
            g.0.pop_front();
        }
        g.0.push_back(now);
        if g.0.len() >= AUTH_FAIL_MAX {
            g.1 = Some(now + AUTH_BLOCK);
            g.0.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderName, HeaderValue};
    use std::time::{Duration, Instant};

    const PORT: u16 = 47615;
    fn settings() -> RemoteSettings {
        RemoteSettings { port: PORT, ts_host: "pc.tn.ts.net".into(), allowed_logins: vec!["Me@Example.com".into()], ..Default::default() }
    }
    fn h(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut m = HeaderMap::new();
        for (k, v) in pairs {
            m.append(HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
        }
        m
    }
    fn tail(login: &str) -> Via {
        Via::Tailnet { login: login.into() }
    }

    #[test]
    fn local_hosts_without_proxy_headers_are_local() {
        let s = settings();
        assert_eq!(classify(&h(&[("host", "127.0.0.1:47615")]), &s, PORT), Ok(Via::Local));
        assert_eq!(classify(&h(&[("host", "LOCALHOST:47615")]), &s, PORT), Ok(Via::Local));
        assert_eq!(classify(&h(&[("host", "127.0.0.1:1")]), &s, PORT), Err(Deny::BadHost), "other port");
        assert_eq!(classify(&h(&[("host", "127.0.0.1")]), &s, PORT), Err(Deny::BadHost), "no port");
        assert_eq!(classify(&h(&[("host", "evil.com:47615")]), &s, PORT), Err(Deny::BadHost));
        assert_eq!(classify(&h(&[]), &s, PORT), Err(Deny::BadHost), "no Host");
        for p in ["x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "forwarded", "tailscale-user-login", "tailscale-funnel-request"] {
            assert_eq!(classify(&h(&[("host", "127.0.0.1:47615"), (p, "x")]), &s, PORT), Err(Deny::BadHost), "{p}");
        }
    }

    #[test]
    fn repeated_host_is_refused() {
        let s = settings();
        let local2 = h(&[("host", "127.0.0.1:47615"), ("host", "127.0.0.1:47615")]);
        assert_eq!(classify(&local2, &s, PORT), Err(Deny::BadHost));
        let ts2 = h(&[("host", "pc.tn.ts.net"), ("host", "evil.com"), ("tailscale-user-login", "me@example.com")]);
        assert_eq!(classify(&ts2, &s, PORT), Err(Deny::BadHost));
        let o = h(&[("host", "127.0.0.1:47615"), ("host", "127.0.0.1:47615"), ("origin", "http://127.0.0.1:47615")]);
        assert!(!origin_ok(&o, &Via::Local, &s), "no single Host to compare the Origin with");
    }

    #[test]
    fn tailnet_needs_listed_login() {
        let s = settings();
        let ok = h(&[("host", "pc.tn.ts.net"), ("tailscale-user-login", "me@example.com"), ("x-forwarded-for", "100.64.0.2")]);
        assert_eq!(classify(&ok, &s, PORT), Ok(tail("me@example.com")));
        let port443 = h(&[("host", "PC.tn.ts.net:443"), ("tailscale-user-login", "ME@example.com")]);
        assert_eq!(classify(&port443, &s, PORT), Ok(tail("me@example.com")));
        assert_eq!(classify(&h(&[("host", "pc.tn.ts.net")]), &s, PORT), Err(Deny::BadLogin), "no identity (tagged device)");
        let other = h(&[("host", "pc.tn.ts.net"), ("tailscale-user-login", "you@example.com")]);
        assert_eq!(classify(&other, &s, PORT), Err(Deny::BadLogin));
        let funnel = h(&[("host", "pc.tn.ts.net"), ("tailscale-user-login", "me@example.com"), ("tailscale-funnel-request", "?1")]);
        assert_eq!(classify(&funnel, &s, PORT), Err(Deny::BadLogin));
        let two = h(&[("host", "pc.tn.ts.net"), ("tailscale-user-login", "me@example.com"), ("tailscale-user-login", "you@example.com")]);
        assert_eq!(classify(&two, &s, PORT), Err(Deny::BadLogin));
        let rfc2047 = h(&[("host", "pc.tn.ts.net"), ("tailscale-user-login", "=?utf-8?q?me@example.com?=")]);
        assert_eq!(classify(&rfc2047, &s, PORT), Err(Deny::BadLogin), "not decoded");
    }

    #[test]
    fn empty_list_or_empty_ts_host_refuses_every_tailnet_request() {
        let mut s = settings();
        s.allowed_logins.clear();
        let req = h(&[("host", "pc.tn.ts.net"), ("tailscale-user-login", "me@example.com")]);
        assert_eq!(classify(&req, &s, PORT), Err(Deny::BadLogin));
        let mut s = settings();
        s.ts_host.clear();
        assert_eq!(classify(&req, &s, PORT), Err(Deny::BadHost));
    }

    #[test]
    fn origin_must_be_same_origin() {
        let s = settings();
        let local = |o: &str| origin_ok(&h(&[("host", "127.0.0.1:47615"), ("origin", o)]), &Via::Local, &s);
        assert!(local("http://127.0.0.1:47615"));
        assert!(!local("http://localhost:47615"), "Origin must match the Host used");
        assert!(!local("https://127.0.0.1:47615"));
        assert!(!local("http://evil.com"));
        assert!(!local("null"));
        assert!(!origin_ok(&h(&[("host", "127.0.0.1:47615")]), &Via::Local, &s), "missing Origin");
        let ts = |o: &str| origin_ok(&h(&[("host", "pc.tn.ts.net"), ("origin", o)]), &tail("me@example.com"), &s);
        assert!(ts("https://pc.tn.ts.net"));
        assert!(ts("https://PC.tn.ts.net"));
        assert!(!ts("http://pc.tn.ts.net"));
        assert!(!ts("https://pc.tn.ts.net.evil.com"));
        let two = h(&[("host", "127.0.0.1:47615"), ("origin", "http://127.0.0.1:47615"), ("origin", "http://evil.com")]);
        assert!(!origin_ok(&two, &Via::Local, &s));
    }

    /// plan 261204 §4.4: the tunnel listener's matrix, its Origin and cookie, and its sessions.
    #[test]
    fn tunnel_listener_classification_origin_cookie_and_sessions() {
        const TP: u16 = 50000;
        assert_eq!(classify_tunnel(&h(&[("host", "127.0.0.1:50000")]), TP), Ok(Via::Tunnel));
        assert_eq!(classify_tunnel(&h(&[("host", "LOCALHOST:50000")]), TP), Ok(Via::Tunnel));
        for bad in ["127.0.0.1:47615", "127.0.0.1", "pc.tn.ts.net", "evil.com:50000"] {
            assert_eq!(classify_tunnel(&h(&[("host", bad)]), TP), Err(Deny::BadHost), "{bad}");
        }
        assert_eq!(classify_tunnel(&h(&[]), TP), Err(Deny::BadHost), "no Host");
        let ts = h(&[("host", "pc.tn.ts.net"), ("tailscale-user-login", "me@example.com")]);
        assert_eq!(classify_tunnel(&ts, TP), Err(Deny::BadHost), "Tailscale never on the tunnel port");
        for p in ["x-forwarded-for", "forwarded", "tailscale-user-login"] {
            assert_eq!(classify_tunnel(&h(&[("host", "127.0.0.1:50000"), (p, "x")]), TP), Err(Deny::BadHost), "{p}");
        }
        assert_eq!(classify_tunnel(&h(&[("host", "127.0.0.1:50000"), ("host", "127.0.0.1:50000")]), TP), Err(Deny::BadHost));
        // the main listener never answers Tunnel: the tunnel port's Host is a port mismatch there
        assert_eq!(classify(&h(&[("host", "127.0.0.1:50000")]), &settings(), PORT), Err(Deny::BadHost));
        let s = settings();
        let o = |origin: &str| origin_ok(&h(&[("host", "127.0.0.1:50000"), ("origin", origin)]), &Via::Tunnel, &s);
        assert!(o("http://127.0.0.1:50000"));
        assert!(!o("http://localhost:50000") && !o("https://127.0.0.1:50000") && !o("https://pc.tn.ts.net"));
        assert!(!set_cookie("id1", &Via::Tunnel).contains("Secure"), "http, like Local");
        let ss = Sessions::new();
        let t = ss.create(&Via::Tunnel);
        let l = ss.create(&Via::Local);
        assert!(ss.check(&t, &Via::Tunnel) && !ss.check(&t, &Via::Local), "a tunnel session is not a local one");
        assert!(!ss.check(&l, &Via::Tunnel));
        assert_eq!(Via::Tunnel.who(), Who::tunnel());
        assert_eq!(tail("me@example.com").who(), Who::tailnet("me@example.com"));
    }

    #[test]
    fn token_compare() {
        assert!(token_eq("abc", "abc"));
        assert!(!token_eq("abc", "abd"));
        assert!(!token_eq("abc", "abcd"));
        assert!(!token_eq("", "a"));
    }

    #[test]
    fn sessions_are_bound_to_their_path_and_cleared() {
        let s = Sessions::new();
        let a = s.create(&Via::Local);
        let b = s.create(&tail("me@example.com"));
        assert_eq!(a.len(), 64);
        assert!(s.check(&a, &Via::Local));
        assert!(!s.check(&a, &tail("me@example.com")));
        assert!(s.check(&b, &tail("me@example.com")));
        assert!(!s.check(&b, &tail("you@example.com")));
        assert!(!s.check("nope", &Via::Local));
        s.clear();
        assert!(!s.check(&a, &Via::Local));
        assert_eq!(s.len(), 0);
    }

    #[test]
    fn sessions_are_capped() {
        let s = Sessions::new();
        let first = s.create(&Via::Local);
        for _ in 0..SESSION_MAX {
            s.create(&Via::Local);
        }
        assert_eq!(s.len(), SESSION_MAX);
        assert!(!s.check(&first, &Via::Local), "oldest evicted");
    }

    #[test]
    fn cookie_parse_and_set_cookie() {
        assert_eq!(session_id(&h(&[("cookie", "a=1; ab_remote=xyz; b=2")])), Some("xyz".into()));
        assert_eq!(session_id(&h(&[("cookie", "a=1"), ("cookie", "ab_remote=q")])), Some("q".into()));
        assert_eq!(session_id(&h(&[("cookie", "ab_remotex=1")])), None);
        let local = set_cookie("id1", &Via::Local);
        assert!(local.starts_with("ab_remote=id1; Path=/; HttpOnly; SameSite=Strict; Max-Age="), "{local}");
        assert!(!local.contains("Secure"));
        assert!(set_cookie("id1", &tail("me@example.com")).ends_with("; Secure"));
    }

    #[test]
    fn limiter_blocks_after_ten_failures_for_a_minute() {
        let l = AuthLimiter::new();
        let t0 = Instant::now();
        for i in 0..9 {
            l.fail(t0 + Duration::from_secs(i));
        }
        assert!(!l.blocked(t0 + Duration::from_secs(9)));
        l.fail(t0 + Duration::from_secs(9));
        assert!(l.blocked(t0 + Duration::from_secs(10)));
        assert!(l.blocked(t0 + Duration::from_secs(68)));
        assert!(!l.blocked(t0 + Duration::from_secs(70)));
    }
}
