//! Who may talk to the remote server (spec §5). Pure functions + two small leaf-lock stores.
//! Every request is classified (Host and proxy headers) before anything else; the app token (as
//! a session cookie) is the common gate of both listeners — this PC's port and the SSH tunnel's.
//! Tailscale access was removed (plan 261207): a request a proxy passed on is refused on both.
use super::hub::Who;
use axum::http::{header, HeaderMap};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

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
}

impl Via {
    /// How this PC shows the path (`ClientInfo.via`, 「원격 입력 중 · …」, the input record).
    pub fn who(&self) -> Who {
        match self {
            Via::Local => Who::local(),
            Via::Tunnel => Who::tunnel(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deny {
    BadHost,
}

impl Deny {
    pub fn message(self) -> &'static str {
        match self {
            Deny::BadHost => "허용되지 않은 주소입니다",
        }
    }
}

/// The value of a header sent exactly once (trimmed); `None` when missing, repeated or not
/// visible ASCII — a repeated Host/Origin header is refused, never "first one wins".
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

/// A header a proxy adds: `x-forwarded-*`, `forwarded`, `tailscale-*` (names are lowercase).
/// Neither path has one — a browser on this PC and an SSH forward connect directly — so any of
/// them means something passed the request on (e.g. a Tailscale Serve still running).
fn proxied(h: &HeaderMap) -> bool {
    h.keys().any(|k| {
        let n = k.as_str();
        n == "forwarded" || n.starts_with("x-forwarded-") || n.starts_with("tailscale-")
    })
}

/// Only `127.0.0.1:<port>` / `localhost:<port>`, sent once, without proxy headers.
fn direct(h: &HeaderMap, port: u16) -> Result<(), Deny> {
    let host = host_of(h).ok_or(Deny::BadHost)?;
    let ours = host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}");
    if ours && !proxied(h) {
        Ok(())
    } else {
        Err(Deny::BadHost)
    }
}

/// Spec §5.1: this PC's port. Anything but its own Host without proxy headers is refused (an
/// old Tailscale `<name>.ts.net` Host, the tunnel port's Host).
pub fn classify(h: &HeaderMap, port: u16) -> Result<Via, Deny> {
    direct(h, port).map(|()| Via::Local)
}

/// The tunnel port's listener (plan 261204 §4.4): the same rule on `tunnel_port` — only its own
/// Host without proxy headers is `Via::Tunnel`. The main listener never answers `Tunnel`.
pub fn classify_tunnel(h: &HeaderMap, tunnel_port: u16) -> Result<Via, Deny> {
    direct(h, tunnel_port).map(|()| Via::Tunnel)
}

/// `Origin` present once and equal to `http://<the Host used>` (spec §5.3) — both paths are
/// plain http on 127.0.0.1.
pub fn origin_ok(h: &HeaderMap) -> bool {
    let Some(origin) = one(h, header::ORIGIN).map(str::to_ascii_lowercase) else { return false };
    host_of(h).is_some_and(|host| origin == format!("http://{host}"))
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

/// The session cookie. Both paths are http (127.0.0.1), so never `Secure`.
pub fn set_cookie(id: &str) -> String {
    format!("{SESSION_COOKIE}={id}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}", SESSION_TTL.as_secs())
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
    const TP: u16 = 50000;
    fn h(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut m = HeaderMap::new();
        for (k, v) in pairs {
            m.append(HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
        }
        m
    }
    /// What a proxy adds — the names Tailscale Serve sent and the usual forwarding ones.
    const PROXY_SAMPLES: [&str; 11] = [
        "x-forwarded-for",
        "x-forwarded-host",
        "x-forwarded-proto",
        "x-forwarded-port",
        "forwarded",
        "tailscale-user-login",
        "tailscale-user-name",
        "tailscale-user-profile-pic",
        "tailscale-funnel-request",
        "tailscale-app-capabilities",
        "tailscale-headers-info",
    ];

    #[test]
    fn local_hosts_without_proxy_headers_are_local() {
        assert_eq!(classify(&h(&[("host", "127.0.0.1:47615")]), PORT), Ok(Via::Local));
        assert_eq!(classify(&h(&[("host", "LOCALHOST:47615")]), PORT), Ok(Via::Local));
        assert_eq!(classify(&h(&[("host", "127.0.0.1:47615"), ("user-agent", "x"), ("accept", "*/*")]), PORT), Ok(Via::Local));
        assert_eq!(classify(&h(&[("host", "127.0.0.1:1")]), PORT), Err(Deny::BadHost), "other port");
        assert_eq!(classify(&h(&[("host", "127.0.0.1")]), PORT), Err(Deny::BadHost), "no port");
        assert_eq!(classify(&h(&[("host", "evil.com:47615")]), PORT), Err(Deny::BadHost));
        assert_eq!(classify(&h(&[]), PORT), Err(Deny::BadHost), "no Host");
    }

    /// plan 261207 §4.2: Tailscale access is gone. What Serve sent (a `<name>.ts.net` Host with
    /// identity and forwarding headers) is refused on both listeners, and any proxy header —
    /// `x-forwarded-*`, `forwarded`, `tailscale-*` — refuses even this PC's own Host.
    #[test]
    fn old_tailscale_requests_and_proxy_headers_are_refused_on_both_ports() {
        let serve = h(&[("host", "pc.tn.ts.net"), ("tailscale-user-login", "me@example.com"), ("tailscale-user-name", "Me"), ("x-forwarded-for", "100.64.0.2")]);
        assert_eq!(classify(&serve, PORT), Err(Deny::BadHost));
        assert_eq!(classify_tunnel(&serve, TP), Err(Deny::BadHost));
        for host in ["pc.tn.ts.net", "PC.tn.ts.net:443"] {
            assert_eq!(classify(&h(&[("host", host)]), PORT), Err(Deny::BadHost), "{host}");
            assert_eq!(classify_tunnel(&h(&[("host", host)]), TP), Err(Deny::BadHost), "{host}");
        }
        for p in PROXY_SAMPLES {
            assert_eq!(classify(&h(&[("host", "127.0.0.1:47615"), (p, "x")]), PORT), Err(Deny::BadHost), "{p}");
            assert_eq!(classify_tunnel(&h(&[("host", "127.0.0.1:50000"), (p, "x")]), TP), Err(Deny::BadHost), "{p}");
        }
        // header names are case-insensitive
        assert_eq!(classify(&h(&[("host", "127.0.0.1:47615"), ("Tailscale-User-Login", "x")]), PORT), Err(Deny::BadHost));
        assert_eq!(classify_tunnel(&h(&[("host", "127.0.0.1:50000"), ("X-Forwarded-For", "x")]), TP), Err(Deny::BadHost));
    }

    #[test]
    fn repeated_host_is_refused() {
        let local2 = h(&[("host", "127.0.0.1:47615"), ("host", "127.0.0.1:47615")]);
        assert_eq!(classify(&local2, PORT), Err(Deny::BadHost));
        let mixed = h(&[("host", "127.0.0.1:47615"), ("host", "evil.com")]);
        assert_eq!(classify(&mixed, PORT), Err(Deny::BadHost));
        let o = h(&[("host", "127.0.0.1:47615"), ("host", "127.0.0.1:47615"), ("origin", "http://127.0.0.1:47615")]);
        assert!(!origin_ok(&o), "no single Host to compare the Origin with");
    }

    #[test]
    fn origin_must_be_same_origin() {
        let local = |o: &str| origin_ok(&h(&[("host", "127.0.0.1:47615"), ("origin", o)]));
        assert!(local("http://127.0.0.1:47615"));
        assert!(!local("http://localhost:47615"), "Origin must match the Host used");
        assert!(!local("https://127.0.0.1:47615"));
        assert!(!local("https://pc.tn.ts.net"), "the old Tailscale origin");
        assert!(!local("http://evil.com"));
        assert!(!local("null"));
        assert!(!origin_ok(&h(&[("host", "127.0.0.1:47615")])), "missing Origin");
        let two = h(&[("host", "127.0.0.1:47615"), ("origin", "http://127.0.0.1:47615"), ("origin", "http://evil.com")]);
        assert!(!origin_ok(&two));
    }

    /// plan 261204 §4.4: the tunnel listener's matrix, its Origin and cookie, and its sessions.
    #[test]
    fn tunnel_listener_classification_origin_cookie_and_sessions() {
        assert_eq!(classify_tunnel(&h(&[("host", "127.0.0.1:50000")]), TP), Ok(Via::Tunnel));
        assert_eq!(classify_tunnel(&h(&[("host", "LOCALHOST:50000")]), TP), Ok(Via::Tunnel));
        for bad in ["127.0.0.1:47615", "127.0.0.1", "pc.tn.ts.net", "evil.com:50000"] {
            assert_eq!(classify_tunnel(&h(&[("host", bad)]), TP), Err(Deny::BadHost), "{bad}");
        }
        assert_eq!(classify_tunnel(&h(&[]), TP), Err(Deny::BadHost), "no Host");
        assert_eq!(classify_tunnel(&h(&[("host", "127.0.0.1:50000"), ("host", "127.0.0.1:50000")]), TP), Err(Deny::BadHost));
        // the main listener never answers Tunnel: the tunnel port's Host is a port mismatch there
        assert_eq!(classify(&h(&[("host", "127.0.0.1:50000")]), PORT), Err(Deny::BadHost));
        let o = |origin: &str| origin_ok(&h(&[("host", "127.0.0.1:50000"), ("origin", origin)]));
        assert!(o("http://127.0.0.1:50000"));
        assert!(!o("http://localhost:50000") && !o("https://127.0.0.1:50000") && !o("https://pc.tn.ts.net"));
        let ss = Sessions::new();
        let t = ss.create(&Via::Tunnel);
        let l = ss.create(&Via::Local);
        assert!(ss.check(&t, &Via::Tunnel) && !ss.check(&t, &Via::Local), "a tunnel session is not a local one");
        assert!(!ss.check(&l, &Via::Tunnel));
        assert_eq!(Via::Tunnel.who(), Who::tunnel());
        assert_eq!(Via::Local.who(), Who::local());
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
        let b = s.create(&Via::Tunnel);
        assert_eq!(a.len(), 64);
        assert!(s.check(&a, &Via::Local));
        assert!(!s.check(&a, &Via::Tunnel));
        assert!(s.check(&b, &Via::Tunnel));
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
        let c = set_cookie("id1");
        assert!(c.starts_with("ab_remote=id1; Path=/; HttpOnly; SameSite=Strict; Max-Age="), "{c}");
        assert!(!c.contains("Secure"), "http on both paths: {c}");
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
