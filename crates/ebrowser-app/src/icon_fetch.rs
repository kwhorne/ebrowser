//! Icon requests that connect only to the addresses they checked.
//!
//! A site's name is looked up once, by the resolver here: when any address it gives is on this
//! machine or its network (`favicon::is_local`), the request is refused, and otherwise the
//! connection is made to exactly those addresses. There is no second lookup a name server could
//! answer differently (DNS rebinding), as there was when the check and the connection were made
//! by different parts (a lookup of ours, then NSURLSession's own).
//!
//! A page that is itself local may fetch from its network (`favicon::origin_is_local`), as before.
//! Redirects are followed here, one hop at a time, each checked like the first. No cookies are
//! sent or kept, and no proxy is used: through one, the name would be looked up where we can't
//! check it.

use std::io::Read;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use ebrowser_core::favicon;
use ureq::Agent;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// One request, at most.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Redirects followed before giving up, as browsers about do.
const MAX_REDIRECTS: usize = 10;
pub(crate) const USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

/// A response's body and final address; None when it isn't 2xx, Err when refused or failed.
pub(crate) type Fetched = Result<Option<(Vec<u8>, String)>, ()>;

/// How a name becomes addresses: the system's lookup, or a test's.
pub(crate) type Lookup = Arc<dyn Fn(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send + Sync>;

/// Which looked-up addresses a request may connect to.
pub(crate) type Allow = Arc<dyn Fn(&SocketAddr) -> bool + Send + Sync>;

fn system_lookup() -> Lookup {
    Arc::new(|host, port| (host, port).to_socket_addrs().map(Iterator::collect))
}

/// Public unicast addresses only: not this machine, its network or anything not global.
fn public_only() -> Allow {
    Arc::new(|a| !favicon::is_local(&a.ip().to_string()))
}

/// Looks a name up once and hands on its addresses only when every one is allowed.
struct CheckedResolver {
    lookup: Lookup,
    allow: Allow,
    /// Lookups under way, at most `MOST_LOOKUPS`.
    underway: Arc<AtomicUsize>,
}

/// At most this many lookups at once per agent: a name server that doesn't answer leaves each
/// thread waiting as long as macOS does (over a minute) after we stopped waiting.
const MOST_LOOKUPS: usize = 8;

impl std::fmt::Debug for CheckedResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CheckedResolver")
    }
}

impl CheckedResolver {
    /// The addresses `host` may be reached at, or why not. The lookup gets `limit`: a name
    /// server that doesn't answer must not hold a pool thread for as long as macOS would wait.
    fn checked(&self, host: &str, port: u16, limit: Duration) -> Result<Vec<SocketAddr>, ureq::Error> {
        let host = host.trim_start_matches('[').trim_end_matches(']').to_string();
        let found = if let Ok(ip) = host.parse::<std::net::IpAddr>() {
            // An address needs no lookup, and no thread.
            vec![SocketAddr::new(ip, port)]
        } else {
            if limit.is_zero() {
                return Err(ureq::Error::Timeout(ureq::Timeout::Resolve));
            }
            let underway = self.underway.clone();
            if underway.fetch_add(1, Ordering::SeqCst) >= MOST_LOOKUPS {
                underway.fetch_sub(1, Ordering::SeqCst);
                return Err(ureq::Error::Timeout(ureq::Timeout::Resolve));
            }
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let lookup = self.lookup.clone();
            // On a thread of its own, which ends when the system gives up if we stopped waiting.
            let spawned = std::thread::Builder::new().name("ebrowser-lookup".into()).spawn(move || {
                let found = lookup(&host, port);
                underway.fetch_sub(1, Ordering::SeqCst);
                let _ = tx.send(found);
            });
            if let Err(e) = spawned {
                self.underway.fetch_sub(1, Ordering::SeqCst);
                return Err(ureq::Error::Io(e));
            }
            match rx.recv_timeout(limit) {
                Ok(found) => found.map_err(|_| ureq::Error::HostNotFound)?,
                Err(_) => return Err(ureq::Error::Timeout(ureq::Timeout::Resolve)),
            }
        };
        if found.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        // One local address among public ones is enough to refuse: which is used is not ours to pick.
        if !found.iter().all(|a| (self.allow)(a)) {
            return Err(ureq::Error::Io(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "local address")));
        }
        Ok(found)
    }
}

impl Resolver for CheckedResolver {
    fn resolve(&self, uri: &Uri, _config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let host = uri.host().ok_or(ureq::Error::HostNotFound)?;
        let port = match uri.port_u16() {
            Some(p) => p,
            None if uri.scheme_str() == Some("https") => 443,
            None => 80,
        };
        let mut out = self.empty();
        let limit = if timeout.after.is_not_happening() { REQUEST_TIMEOUT } else { (*timeout.after).min(REQUEST_TIMEOUT) };
        for a in self.checked(host, port, limit)?.into_iter().take(16) {
            out.push(a);
        }
        Ok(out)
    }
}

fn agent(lookup: Lookup, allow: Allow) -> Agent {
    let config = Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        .timeout_global(Some(REQUEST_TIMEOUT))
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .build();
    Agent::with_parts(config, DefaultConnector::default(), CheckedResolver { lookup, allow, underway: Arc::default() })
}

/// For pages on the public internet, and for those on this machine or its network.
static PUBLIC: LazyLock<Agent> = LazyLock::new(|| agent(system_lookup(), public_only()));
static LOCAL: LazyLock<Agent> = LazyLock::new(|| agent(system_lookup(), Arc::new(|_| true)));

/// GETs `url` for a page of `origin`, at most `limit` bytes (one more says it was longer). Err
/// for a refused or failed request, Ok(None) for a response that isn't 2xx. Blocks: background
/// threads only.
pub(crate) fn get(url: &str, origin: &str, limit: usize, until: Instant) -> Fetched {
    let agent = if favicon::origin_is_local(origin) { &*LOCAL } else { &*PUBLIC };
    get_with(agent, url, origin, limit, until)
}

fn get_with(agent: &Agent, url: &str, origin: &str, limit: usize, until: Instant) -> Fetched {
    let mut url = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        // The scheme, and a host every parser reads the same; the resolver checks where it is.
        if !favicon::may_fetch(&url, origin) {
            return Err(());
        }
        let parsed = ::url::Url::parse(&url).map_err(|_| ())?;
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(());
        }
        let mut response =
            agent.get(parsed.as_str()).config().timeout_global(Some(left.min(REQUEST_TIMEOUT))).build().call().map_err(|_| ())?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            let to = response.headers().get("location").and_then(|v| v.to_str().ok()).and_then(|l| parsed.join(l).ok());
            match to {
                Some(to) => url = to.to_string(),
                None => return Ok(None),
            }
            continue;
        }
        if !(200..300).contains(&status) {
            return Ok(None);
        }
        let mut data = Vec::new();
        response.body_mut().as_reader().take(limit as u64 + 1).read_to_end(&mut data).map_err(|_| ())?;
        return Ok(Some((data, parsed.to_string())));
    }
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A server on 127.0.0.1 that answers each connection with the next of `replies`, and counts them.
    fn serve(replies: Vec<String>) -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        std::thread::spawn(move || {
            for (stream, reply) in listener.incoming().zip(replies) {
                let mut stream = stream.unwrap();
                counted.fetch_add(1, Ordering::SeqCst);
                let mut seen = Vec::new();
                let mut byte = [0u8; 1];
                while !seen.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                    seen.push(byte[0]);
                }
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (port, hits)
    }

    fn ok(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    fn redirect(to: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    /// Every name is at 127.0.0.1, on the port it is asked for; lookups are counted.
    fn loopback(count: Arc<AtomicUsize>) -> Lookup {
        Arc::new(move |_, port| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))])
        })
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    const PAGE: &str = "https://example.com/";

    #[test]
    fn a_name_at_a_local_address_is_refused_without_connecting() {
        let (port, hits) = serve(vec![ok("icon")]);
        let agent = agent(loopback(Arc::default()), public_only());
        let got = get_with(&agent, &format!("http://icons.example.net:{port}/favicon.ico"), PAGE, 100, soon());
        assert_eq!(got, Err(()));
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing reached the local server");
    }

    #[test]
    fn one_local_address_among_public_ones_is_refused() {
        let lookup: Lookup = Arc::new(|_, port| {
            Ok(vec![SocketAddr::from(([93, 184, 216, 34], port)), SocketAddr::from(([127, 0, 0, 1], port))])
        });
        let agent = agent(lookup, public_only());
        assert_eq!(get_with(&agent, "http://icons.example.net/favicon.ico", PAGE, 100, soon()), Err(()));
    }

    #[test]
    fn public_only_keeps_out_what_is_not_global() {
        let allow = public_only();
        for local in ["127.0.0.1:80", "10.1.2.3:80", "169.254.169.254:80", "[::1]:80", "[::ffff:127.0.0.1]:80", "[fe80::1]:80"] {
            assert!(!allow(&local.parse().unwrap()), "{local}");
        }
        assert!(allow(&"93.184.216.34:443".parse().unwrap()));
    }

    #[test]
    fn the_connection_goes_to_the_address_looked_up_once() {
        // A second lookup would answer with a port nothing listens on, as a rebinding server
        // would with another address: the request only works if none is made.
        let (port, hits) = serve(vec![ok("icon")]);
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let lookups = Arc::new(AtomicUsize::new(0));
        let counted = lookups.clone();
        let lookup: Lookup = Arc::new(move |_, _| {
            let first = counted.fetch_add(1, Ordering::SeqCst) == 0;
            Ok(vec![SocketAddr::from(([127, 0, 0, 1], if first { port } else { closed }))])
        });
        let agent = agent(lookup, Arc::new(|_| true));
        let got = get_with(&agent, &format!("http://rebind.example.net:{port}/favicon.ico"), PAGE, 100, soon());
        assert_eq!(got, Ok(Some((b"icon".to_vec(), format!("http://rebind.example.net:{port}/favicon.ico")))));
        assert_eq!(lookups.load(Ordering::SeqCst), 1);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn each_redirect_is_checked_like_the_first() {
        // The "public" server is the one on `outer`; a redirect to anything else is local.
        let (inner, inner_hits) = serve(vec![ok("secret")]);
        let (outer, outer_hits) = serve(vec![redirect(&format!("http://inner.example.net:{inner}/admin"))]);
        let allow: Allow = Arc::new(move |a| a.port() == outer);
        let agent = agent(loopback(Arc::default()), allow);
        let got = get_with(&agent, &format!("http://outer.example.net:{outer}/favicon.ico"), PAGE, 100, soon());
        assert_eq!(got, Err(()));
        assert_eq!(outer_hits.load(Ordering::SeqCst), 1);
        assert_eq!(inner_hits.load(Ordering::SeqCst), 0, "the redirect was not followed");
    }

    #[test]
    fn redirects_are_followed_to_where_they_may_go() {
        let (second, _) = serve(vec![ok("icon")]);
        let (first, _) = serve(vec![redirect(&format!("http://cdn.example.net:{second}/i.png")), redirect("file:///etc/passwd")]);
        let agent = agent(loopback(Arc::default()), Arc::new(|_| true));
        let got = get_with(&agent, &format!("http://site.example.net:{first}/favicon.ico"), PAGE, 100, soon());
        assert_eq!(got, Ok(Some((b"icon".to_vec(), format!("http://cdn.example.net:{second}/i.png")))));
        // Not to a file.
        assert_eq!(get_with(&agent, &format!("http://site.example.net:{first}/favicon.ico"), PAGE, 100, soon()), Err(()));
    }

    #[test]
    fn a_name_server_that_doesnt_answer_is_given_up_on() {
        let lookup: Lookup = Arc::new(|_, port| {
            std::thread::sleep(Duration::from_secs(3));
            Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))])
        });
        let agent = agent(lookup, Arc::new(|_| true));
        let started = Instant::now();
        let got = get_with(&agent, "http://slow.example.net/favicon.ico", PAGE, 100, Instant::now() + Duration::from_millis(300));
        assert_eq!(got, Err(()));
        assert!(started.elapsed() < Duration::from_secs(2), "waited {:?}", started.elapsed());
    }

    #[test]
    fn an_address_needs_no_lookup_and_lookups_are_capped() {
        // An address is checked as it is; the lookup is never asked.
        let never: Lookup = Arc::new(|_, _| panic!("looked up an address"));
        let r = CheckedResolver { lookup: never, allow: public_only(), underway: Arc::default() };
        assert!(r.checked("127.0.0.1", 80, Duration::from_secs(1)).is_err());
        assert!(r.checked("[::1]", 80, Duration::from_secs(1)).is_err());
        assert_eq!(r.checked("93.184.215.14", 80, Duration::ZERO).ok(), Some(vec![SocketAddr::from(([93, 184, 215, 14], 80))]));

        // A name server that never answers: eight lookups wait, the ninth is turned down at once.
        let stuck: Lookup = Arc::new(|_, _| {
            std::thread::sleep(Duration::from_secs(2));
            Err(std::io::Error::other("no answer"))
        });
        let r = Arc::new(CheckedResolver { lookup: stuck, allow: Arc::new(|_| true), underway: Arc::default() });
        let waiting: Vec<_> = (0..MOST_LOOKUPS)
            .map(|_| {
                let r = r.clone();
                std::thread::spawn(move || r.checked("slow.example.net", 80, Duration::from_millis(400)).is_err())
            })
            .collect();
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        assert!(r.checked("slow.example.net", 80, Duration::from_secs(1)).is_err());
        assert!(started.elapsed() < Duration::from_millis(50), "the ninth waited {:?}", started.elapsed());
        assert!(r.checked("slow.example.net", 80, Duration::ZERO).is_err());
        for w in waiting {
            assert!(w.join().unwrap());
        }
    }

    #[test]
    #[ignore = "reaches the internet"]
    fn an_icon_over_https_on_the_internet() {
        let got = get("https://www.wikipedia.org/static/favicon/wikipedia.ico", "https://www.wikipedia.org/", 100_000, soon());
        let (data, _) = got.expect("fetched").expect("2xx");
        assert!(favicon::is_icon(&data), "{} bytes, not an icon", data.len());
    }

    #[test]
    #[ignore = "needs a TLS server with a certificate macOS doesn't trust, on port EBROWSER_TLS_PORT"]
    fn an_untrusted_certificate_is_refused() {
        let port: u16 = std::env::var("EBROWSER_TLS_PORT").unwrap().parse().unwrap();
        let agent = agent(loopback(Arc::default()), Arc::new(|_| true));
        assert_eq!(get_with(&agent, &format!("https://localhost:{port}/"), "https://localhost/", 100, soon()), Err(()));
    }

    #[test]
    fn a_long_body_stops_one_past_the_limit_and_errors_are_none() {
        let (port, _) = serve(vec![ok(&"x".repeat(5000)), "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()]);
        let agent = agent(loopback(Arc::default()), Arc::new(|_| true));
        let url = format!("http://site.example.net:{port}/big");
        let (data, _) = get_with(&agent, &url, PAGE, 100, soon()).unwrap().unwrap();
        assert_eq!(data.len(), 101);
        assert_eq!(get_with(&agent, &url, PAGE, 100, soon()), Ok(None));
    }
}
