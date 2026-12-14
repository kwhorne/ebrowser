//! Favicons: the keys they are cached under, which icon a page names, which addresses may be
//! fetched for one, and the queue of sites whose icon is fetched. Ports Cra's `FaviconKey`,
//! `SiteIcon` and `SiteIconQueue`; the cache and the fetching are the app's.

use std::collections::HashSet;
use std::net::Ipv6Addr;
use std::sync::LazyLock;

use regex::Regex;

use crate::codec::Id;
use crate::url;

// MARK: - Keys

/// A key is a host ("github.com"), a section of it ("github.com/rust-lang"), and the icon a page
/// or tab of it loaded ("github.com/rust-lang#tab-<uuid>"). A row shows the first of its chain the
/// cache holds: its own icon, else its section's, else its host's.
pub mod key {
    use super::*;

    /// The host's key: its host, lowercased.
    pub fn for_url(url: &str) -> Option<String> {
        url::host(url).map(str::to_lowercase)
    }

    /// The icon a tab's own page loaded.
    pub fn for_tab(site: &str, tab: Id) -> String {
        format!("{site}#tab-{}", tab.to_string().to_lowercase())
    }

    /// The icon at `icon_url` on `site`: FNV-1a of its address, stable across launches.
    pub fn for_icon(site: &str, icon_url: &str) -> String {
        if icon_url.is_empty() {
            return site.to_string();
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in icon_url.bytes() {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
        format!("{site}#{hash:x}")
    }

    /// The site a key belongs to: the key up to its `#`.
    pub fn site_of(key: &str) -> &str {
        key.split_once('#').map_or(key, |(s, _)| s)
    }

    /// The key a tab keeps going to `url`: its own while it stays on the host, else the new
    /// page's section.
    pub fn after(current: Option<&str>, url: &str) -> Option<String> {
        let Some(site) = for_url(url) else { return current.map(str::to_string) };
        if let Some(c) = current.filter(|c| host_of(c) == site) {
            return Some(c.to_string());
        }
        section(url)
    }

    /// The section a page is in: its host, port when not the scheme's own, and first path segment.
    pub fn section(url: &str) -> Option<String> {
        let host = for_url(url)?;
        let mut section = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host };
        let scheme = url.split_once("://").map(|(s, _)| s.to_lowercase()).unwrap_or_default();
        let default = match scheme.as_str() {
            "http" => Some(80),
            "https" => Some(443),
            _ => None,
        };
        if let Some(port) = url::port(url).filter(|p| Some(*p) != default) {
            section.push_str(&format!(":{port}"));
        }
        let segment: String = first_segment(url)
            .chars()
            .take(64)
            .map(|c| if c == '#' || c == '/' { '_' } else { c })
            .collect();
        if !segment.is_empty() {
            section.push('/');
            section.push_str(&segment);
        }
        Some(section)
    }

    /// The first segment of the path, decoded, as Foundation's `pathComponents` gives it.
    fn first_segment(url: &str) -> String {
        let Some((_, rest)) = url.split_once("://") else { return String::new() };
        let Some(slash) = rest.find(['/', '?', '#']).filter(|i| rest[*i..].starts_with('/')) else {
            return String::new();
        };
        let path = &rest[slash..];
        let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
        let seg = path.trim_start_matches('/').split('/').next().unwrap_or("");
        percent_encoding::percent_decode_str(seg).decode_utf8_lossy().into_owned()
    }

    /// The key and those it falls back to, ending with the host's.
    pub fn chain(key: &str) -> Vec<String> {
        let mut keys = vec![key.to_string()];
        while let Some(next) = fallback(keys.last().expect("not empty")) {
            keys.push(next);
        }
        keys
    }

    /// The keys a row's own icon may be under: all but the host's, unless that's all there is.
    pub fn own(key: &str) -> Vec<String> {
        let mut keys = chain(key);
        if keys.len() > 1 {
            keys.pop();
        }
        keys
    }

    pub fn host_of(key: &str) -> String {
        chain(key).pop().unwrap_or_else(|| key.to_string())
    }

    fn fallback(key: &str) -> Option<String> {
        if let Some(i) = key.find('#') {
            return Some(key[..i].to_string());
        }
        if let Some(i) = key.find('/') {
            return Some(key[..i].to_string());
        }
        if key.starts_with('[')
            && let Some(close) = key.rfind(']') {
                // "[::1]:8080" → "[::1]" → "::1", the host as `for_url` gives it.
                let rest = &key[close + 1..];
                return Some(if rest.is_empty() { key[1..close].to_string() } else { key[..=close].to_string() });
            }
        let i = key.rfind(':')?;
        if i == 0 || key[..i].contains(':') {
            return None;
        }
        let port = &key[i + 1..];
        (!port.is_empty() && port.chars().all(|c| c.is_numeric())).then(|| key[..i].to_string())
    }

    /// The file a key's icon is kept in.
    /// Cra's name, unless it would pass macOS's 255-byte limit: then its first 200 bytes and
    /// a hash of the whole key, so long keys stay apart.
    pub fn file_name(key: &str) -> String {
        let safe: String = key.chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
        if safe.len() + 4 <= 255 {
            return format!("{safe}.png");
        }
        let mut cut = 200;
        while !safe.is_char_boundary(cut) {
            cut -= 1;
        }
        // FNV-1a: the same name on every run.
        let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
        format!("{}-{hash:016x}.png", &safe[..cut])
    }
}

// MARK: - A site's icon

/// How large a page and an icon may be.
pub const PAGE_LIMIT: usize = 512 * 1024;
pub const ICON_LIMIT: usize = 1024 * 1024;
/// Icons tried per site.
pub const CANDIDATE_LIMIT: usize = 4;

static ATTRIBUTES: LazyLock<[(&'static str, Regex); 4]> = LazyLock::new(|| {
    ["rel", "href", "sizes", "type"].map(|name| {
        let pattern = format!(r#"(?i)(?:^|\s){name}\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#);
        (name, Regex::new(&pattern).expect("valid pattern"))
    })
});

fn attribute<'a>(name: &str, tag: &'a str) -> Option<&'a str> {
    let re = &ATTRIBUTES.iter().find(|(n, _)| *n == name)?.1;
    let m = re.captures(tag)?;
    (1..=3).find_map(|i| m.get(i)).map(|g| g.as_str())
}

/// The icons a page's `<link>`s name, best first (bitmaps before SVG, larger first), then
/// `/favicon.ico`.
pub fn candidates(html: &str, base: &str) -> Vec<String> {
    let Ok(base) = ::url::Url::parse(base) else { return Vec::new() };
    let lower = html.to_ascii_lowercase();
    let mut links: Vec<(String, i64, bool)> = Vec::new();
    let mut from = 0;
    while let Some(open) = lower[from..].find("<link").map(|i| from + i) {
        let start = open + 5;
        let Some(close) = lower[start..].find('>').map(|i| start + i) else { break };
        let tag = &html[start..close];
        from = close + 1;
        let Some(rel) = attribute("rel", tag).map(str::to_lowercase) else { continue };
        if !rel.split(' ').any(|r| r == "icon" || r == "apple-touch-icon") {
            continue;
        }
        let Some(href) = attribute("href", tag) else { continue };
        let Ok(url) = base.join(&href.replace("&amp;", "&")) else { continue };
        if !matches!(url.scheme(), "http" | "https") {
            continue;
        }
        let size = attribute("sizes", tag)
            .unwrap_or("")
            .split(' ')
            .filter_map(|s| s.to_lowercase().split('x').next().and_then(|n| n.parse::<i64>().ok()))
            .max()
            .unwrap_or(0);
        let svg = url.path().to_lowercase().ends_with(".svg") || attribute("type", tag).is_some_and(|t| t.contains("svg"));
        links.push((url.to_string(), size, svg));
    }
    let mut ordered: Vec<(usize, (String, i64, bool))> = links.into_iter().enumerate().collect();
    ordered.sort_by(|(ai, a), (bi, b)| a.2.cmp(&b.2).then(b.1.cmp(&a.1)).then(ai.cmp(bi)));
    let mut out: Vec<String> = ordered.into_iter().map(|(_, l)| l.0).collect();
    if let Ok(ico) = base.join("/favicon.ico") {
        let ico = ico.to_string();
        if !out.contains(&ico) {
            out.push(ico);
        }
    }
    out
}

fn scheme(url: &str) -> String {
    url.split_once(':').map(|(s, _)| s.to_lowercase()).unwrap_or_default()
}

/// Whether an icon for a page of `origin` may be fetched from `url`: only from the web, and from
/// this machine or its network only for a page that is there itself.
pub fn may_fetch(url: &str, origin: &str) -> bool {
    if !matches!(scheme(url).as_str(), "http" | "https") {
        return false;
    }
    let Some(host) = fetch_host(url) else { return false };
    let port = ::url::Url::parse(url).ok().and_then(|u| u.port_or_known_default());
    if port.is_none_or(is_bad_port) {
        return false;
    }
    !is_local(&host) || origin_is_local(origin)
}

/// The Fetch standard's bad ports, which WebKit won't load a page's resources from either: mail,
/// shell, file sharing, chat and the like, where an HTTP request could do harm.
pub fn is_bad_port(port: u16) -> bool {
    const BAD: &[u16] = &[
        0, 1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101, 102, 103, 104, 109,
        110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427, 465, 512, 513, 514, 515, 526, 530,
        531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990, 993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190,
        5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668, 6669, 6679, 6697, 10080,
    ];
    BAD.contains(&port)
}

/// The host a request to `url` goes to, only when parsers can't disagree on it: WHATWG's (which
/// reads `\\` as `/`) and Foundation's must name the same host, and the address holds nothing
/// they treat differently.
pub fn fetch_host(url: &str) -> Option<String> {
    if url.contains('\\') || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let parsed = ::url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let whatwg = parsed.host_str()?.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let raw = url::host(url)?;
    // A name with letters past ASCII (bær.no) is compared as it goes on the wire, in punycode.
    let foundation = if raw.is_ascii() {
        raw.to_ascii_lowercase()
    } else {
        match ::url::Host::parse(raw).ok()? {
            ::url::Host::Domain(d) => d.to_ascii_lowercase(),
            _ => return None,
        }
    };
    (!whatwg.is_empty() && whatwg == foundation).then_some(whatwg)
}

/// A page that is on this machine or its network itself, by its own address. A page without a
/// host (about:blank, data:, file:) is not.
pub fn origin_is_local(origin: &str) -> bool {
    ::url::Url::parse(origin).ok().filter(|u| matches!(u.scheme(), "http" | "https")).and_then(|u| u.host_str().map(str::to_string)).is_some_and(|h| is_local(&h))
}

/// The same for the addresses a host resolved to: a public name may not lead to a local address,
/// and a name that resolved to nothing is refused.
pub fn may_connect(addresses: &[String], origin: &str) -> bool {
    if origin_is_local(origin) {
        return true;
    }
    !addresses.is_empty() && !addresses.iter().any(|a| is_local(a))
}

/// This machine, its network, a name only it can resolve, or an address that is not a public
/// unicast one. An address that can't be read is treated as local.
pub fn is_local(host: &str) -> bool {
    let mut name = host.to_lowercase();
    if name.is_empty() {
        return true;
    }
    if name.starts_with('[') && name.ends_with(']') {
        name = name[1..name.len() - 1].to_string();
    }
    while name.ends_with('.') {
        name.pop();
    }
    if name.contains(':') {
        // A resolved link-local address names its interface: fe80::1%en0.
        let bare = name.split('%').next().unwrap_or("");
        let Ok(v6) = bare.parse::<Ipv6Addr>() else { return true };
        return is_local_v6(v6.octets());
    }
    if let Some(v4) = inet_aton(&name) {
        return is_local_v4(v4);
    }
    name == "localhost" || name.ends_with(".localhost") || name.ends_with(".local") || !name.contains('.')
}

/// IPv4 as `inet_aton` reads it, short and numeric forms too (127.1, 2130706433, 0x7f.1).
fn inet_aton(s: &str) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() > 4 {
        return None;
    }
    let mut nums = Vec::with_capacity(parts.len());
    for p in &parts {
        let n = if let Some(h) = p.strip_prefix("0x").or_else(|| p.strip_prefix("0X")) {
            if h.is_empty() { 0 } else { u64::from_str_radix(h, 16).ok()? }
        } else if p.len() > 1 && p.starts_with('0') {
            u64::from_str_radix(&p[1..], 8).ok()?
        } else {
            p.parse::<u64>().ok()?
        };
        nums.push(n);
    }
    let (last, head) = nums.split_last()?;
    if head.iter().any(|n| *n > 255) || *last >= 1u64 << (8 * (4 - head.len())) {
        return None;
    }
    let mut v: u64 = 0;
    for (i, n) in head.iter().enumerate() {
        v |= n << (24 - 8 * i);
    }
    Some((v | last) as u32)
}

/// Every IPv4 range that is not public unicast: this network, private, loopback, link-local,
/// shared (CGNAT), IETF protocol, documentation, benchmarking, multicast, reserved and broadcast.
fn is_local_v4(a: u32) -> bool {
    const RANGES: [(u32, u32); 13] = [
        (0x0000_0000, 8),
        (0x0A00_0000, 8),
        (0x6440_0000, 10),
        (0x7F00_0000, 8),
        (0xA9FE_0000, 16),
        (0xAC10_0000, 12),
        (0xC000_0000, 24),
        (0xC000_0200, 24),
        (0xC0A8_0000, 16),
        (0xC612_0000, 15),
        (0xC633_6400, 24),
        (0xCB00_7100, 24),
        (0xE000_0000, 3),
    ];
    RANGES.iter().any(|(net, bits)| a >> (32 - bits) == net >> (32 - bits))
}

/// IPv6: unspecified, loopback, IPv4-mapped, -compatible and -translated (NAT64) addresses by
/// their IPv4 address, 6to4 by the one it carries, unique local, link- and site-local, multicast,
/// and documentation.
fn is_local_v6(b: [u8; 16]) -> bool {
    let v4 = |at: usize| u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    if b[..10].iter().all(|x| *x == 0) && ((b[10] == 0xff && b[11] == 0xff) || (b[10] == 0 && b[11] == 0)) {
        // ::ffff:a.b.c.d, ::a.b.c.d, and :: and ::1 (which read as 0.0.0.x).
        return is_local_v4(v4(12));
    }
    if b[..12] == [0x00, 0x64, 0xff, 0x9b, 0, 0, 0, 0, 0, 0, 0, 0] {
        return is_local_v4(v4(12));
    }
    if b[0] == 0x20 && b[1] == 0x02 {
        return is_local_v4(v4(2));
    }
    b[0] & 0xfe == 0xfc || (b[0] == 0xfe && b[1] & 0x80 == 0x80) || b[0] == 0xff || (b[0] == 0x20 && b[1] == 0x01 && b[2] == 0x0d && b[3] == 0xb8)
}

/// Whether the bytes are an icon: PNG, JPEG, GIF, ICO, WebP, BMP, or SVG.
pub fn is_icon(data: &[u8]) -> bool {
    image_type(data).is_some() || is_svg(data)
}

/// The bitmap formats an icon may be, by their first bytes.
pub fn image_type(data: &[u8]) -> Option<&'static str> {
    let starts = |p: &[u8]| data.starts_with(p);
    Some(if starts(b"\x89PNG\r\n\x1a\n") {
        "public.png"
    } else if starts(b"\xff\xd8\xff") {
        "public.jpeg"
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        "com.compuserve.gif"
    } else if starts(b"\x00\x00\x01\x00") && data.len() > 6 {
        "com.microsoft.ico"
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        "org.webmproject.webp"
    } else if starts(b"BM") && data.len() > 14 {
        "com.microsoft.bmp"
    } else {
        return None;
    })
}

/// An SVG document: `<svg` first, or after an XML declaration.
pub fn is_svg(data: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&data[..data.len().min(4096)]);
    let head = head.trim_start_matches('\u{FEFF}').trim_start();
    let element = |s: &str| s.starts_with("<svg") && s[4..].chars().next().is_some_and(|c| c.is_whitespace() || c == '>' || c == '/');
    if element(head) {
        return true;
    }
    if !head.starts_with("<?xml") {
        return false;
    }
    head.match_indices("<svg").any(|(i, _)| element(&head[i..]))
}

/// The page a site's icon is looked for on: its root, or its section's first segment.
pub fn origin_for(url: &str, key: &str) -> Option<String> {
    let parsed = ::url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = key::for_url(url)?;
    let host = if host.contains(':') { format!("[{host}]") } else { host };
    let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    let segment = parsed.path().split('/').find(|s| !s.is_empty()).unwrap_or("");
    let path = if key.contains('/') && !segment.is_empty() { format!("/{segment}") } else { "/".to_string() };
    Some(format!("{}://{host}{port}{path}", parsed.scheme()))
}

/// Cra's `glyphIsDark`: a mostly see-through icon whose visible pixels are almost all one dark
/// (true) or light (false) gray, like GitHub's. Such a glyph is drawn in the sidebar's ink when it
/// would vanish against the fill. `pixels` are premultiplied RGBA, `side`² of them.
pub fn glyph_is_dark(pixels: &[u8], side: usize) -> Option<bool> {
    let (mut opaque, mut dark, mut light) = (0usize, 0usize, 0usize);
    for px in pixels.as_chunks::<4>().0.iter().take(side * side) {
        if px[3] <= 128 {
            continue;
        }
        let a = f64::from(px[3]);
        let (r, g, b) = (f64::from(px[0]) / a, f64::from(px[1]) / a, f64::from(px[2]) / a);
        opaque += 1;
        if r.max(g).max(b) - r.min(g).min(b) >= 0.15 {
            continue;
        }
        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if l < 0.3 {
            dark += 1;
        } else if l > 0.75 {
            light += 1;
        }
    }
    if opaque <= 20 || opaque >= side * side * 85 / 100 {
        return None;
    }
    if dark as f64 / opaque as f64 > 0.92 {
        Some(true)
    } else if light as f64 / opaque as f64 > 0.92 {
        Some(false)
    } else {
        None
    }
}

// MARK: - The queue

/// A row that shows an icon.
#[derive(Clone, Debug)]
pub struct IconRow {
    pub url: String,
    pub icon_key: Option<String>,
    /// A site the bar offers on its own: never fetched for.
    pub preset: bool,
    pub visible: bool,
    pub incognito: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetch {
    /// The key the icon is stored under.
    pub host: String,
    pub origin: String,
}

/// Sites whose icon is fetched: rows on screen first, at most `cap` at a time, each site once.
#[derive(Debug)]
pub struct SiteIconQueue {
    pub cap: usize,
    asked: HashSet<String>,
    visible: Vec<Fetch>,
    margin: Vec<Fetch>,
    in_flight: HashSet<String>,
}

impl Default for SiteIconQueue {
    fn default() -> Self {
        SiteIconQueue::new(3)
    }
}

impl SiteIconQueue {
    pub fn new(cap: usize) -> SiteIconQueue {
        SiteIconQueue { cap, asked: HashSet::new(), visible: Vec::new(), margin: Vec::new(), in_flight: HashSet::new() }
    }

    /// The key a row's site icon is stored under: its site, when the row's key is on its host.
    pub fn key(row: &IconRow) -> Option<String> {
        let host = key::for_url(&row.url)?;
        let site = key::site_of(row.icon_key.as_deref()?);
        (key::host_of(site) == host).then(|| site.to_string())
    }

    /// The row wants its site's icon. True while it is waiting or being fetched.
    pub fn want(&mut self, row: &IconRow) -> bool {
        if row.preset || row.incognito {
            return false;
        }
        let Some(host) = Self::key(row) else { return false };
        if self.asked.contains(&host) {
            if row.visible
                && let Some(i) = self.margin.iter().position(|f| f.host == host) {
                    let f = self.margin.remove(i);
                    self.visible.push(f);
                }
            return self.in_flight.contains(&host)
                || self.visible.iter().any(|f| f.host == host)
                || self.margin.iter().any(|f| f.host == host);
        }
        let Some(origin) = origin_for(&row.url, &host) else { return false };
        self.asked.insert(host.clone());
        let fetch = Fetch { host, origin };
        if row.visible { self.visible.push(fetch) } else { self.margin.push(fetch) }
        true
    }

    pub fn next_fetch(&mut self) -> Option<Fetch> {
        if self.in_flight.len() >= self.cap {
            return None;
        }
        let fetch = if !self.visible.is_empty() {
            self.visible.remove(0)
        } else if !self.margin.is_empty() {
            self.margin.remove(0)
        } else {
            return None;
        };
        self.in_flight.insert(fetch.host.clone());
        Some(fetch)
    }

    pub fn finished(&mut self, host: &str) {
        self.in_flight.remove(host);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_fall_back_to_section_and_host() {
        assert_eq!(key::section("https://GitHub.com/rust-lang/rust").as_deref(), Some("github.com/rust-lang"));
        assert_eq!(key::section("https://example.com/").as_deref(), Some("example.com"));
        assert_eq!(key::section("http://localhost:3000/app?x").as_deref(), Some("localhost:3000/app"));
        assert_eq!(key::section("https://example.com:443/a%2Fb").as_deref(), Some("example.com/a_b"));
        assert_eq!(key::section("http://[::1]:8080/").as_deref(), Some("[::1]:8080"));
        let tab = Id::NIL;
        let k = key::for_tab("github.com/rust-lang", tab);
        assert_eq!(k, "github.com/rust-lang#tab-00000000-0000-0000-0000-000000000000");
        assert_eq!(key::chain(&k), vec![k.clone(), "github.com/rust-lang".into(), "github.com".into()]);
        assert_eq!(key::own(&k).len(), 2);
        assert_eq!(key::chain("[::1]:8080"), vec!["[::1]:8080", "[::1]", "::1"]);
        assert_eq!(key::chain("localhost:3000/x"), vec!["localhost:3000/x", "localhost:3000", "localhost"]);
        assert_eq!(key::after(Some(&k), "https://github.com/other"), Some(k.clone()), "same host keeps its icon");
        assert_eq!(key::after(Some(&k), "https://docs.rs/serde").as_deref(), Some("docs.rs/serde"));
        assert_eq!(key::after(Some("x"), "about:blank").as_deref(), Some("x"));
        assert_eq!(key::for_icon("a.com", "https://a.com/f.ico"), key::for_icon("a.com", "https://a.com/f.ico"));
        assert_eq!(key::for_icon("a.com", ""), "a.com");
        assert_eq!(key::file_name("github.com/rust-lang#tab-x"), "github.com_rust-lang_tab-x.png");
    }

    #[test]
    fn fnv_matches_cra() {
        // FNV-1a 64 of "a": af63dc4c8601ec8c.
        assert_eq!(key::for_icon("s", "a"), "s#af63dc4c8601ec8c");
    }

    #[test]
    fn a_page_names_its_icons() {
        let html = r#"<html><head>
            <link rel="stylesheet" href="/s.css">
            <LINK REL="icon" href="/small.png" sizes="16x16">
            <link rel='apple-touch-icon' href='/touch.png' sizes='180x180'>
            <link rel="icon" type="image/svg+xml" href="/logo.svg">
            <link rel="shortcut icon" href="https://cdn.example.net/f.ico?a=1&amp;b=2">
        </head>"#;
        assert_eq!(
            candidates(html, "https://example.com/page"),
            vec![
                "https://example.com/touch.png",
                "https://example.com/small.png",
                "https://cdn.example.net/f.ico?a=1&b=2",
                "https://example.com/logo.svg",
                "https://example.com/favicon.ico",
            ]
        );
        assert_eq!(candidates("", "https://example.com/a/b"), vec!["https://example.com/favicon.ico"]);
    }

    #[test]
    fn local_addresses_stay_local() {
        for local in ["localhost", "127.0.0.1", "127.1", "2130706433", "0x7f.1", "10.1.2.3", "192.168.1.1", "172.20.0.1",
            "169.254.1.1", "100.64.0.1", "::1", "[::1]", "fe80::1%en0", "fd00::1", "::ffff:10.0.0.1", "printer.local",
            "intranet", "app.localhost"]
        {
            assert!(is_local(local), "{local}");
        }
        for public in ["example.com", "8.8.8.8", "2606:4700::1111", "172.32.0.1", "::ffff:8.8.8.8"] {
            assert!(!is_local(public), "{public}");
        }
        assert!(may_fetch("https://example.com/f.ico", "https://example.com/"));
        assert!(!may_fetch("http://192.168.1.1/f.ico", "https://example.com/"));
        assert!(may_fetch("http://localhost:3000/f.ico", "http://localhost:3000/"));
        assert!(!may_fetch("file:///etc/passwd", "https://example.com/"));
        assert!(!may_connect(&["10.0.0.5".into()], "https://evil.example/"));
        assert!(may_connect(&["93.184.215.14".into()], "https://example.com/"));
    }

    #[test]
    fn one_gray_glyphs_are_found() {
        let side = 32;
        let mut px = vec![0u8; side * side * 4];
        // A black ring on a clear ground: half the pixels.
        for i in 0..side * side / 2 {
            px[i * 4 + 3] = 255;
        }
        assert_eq!(glyph_is_dark(&px, side), Some(true));
        for i in 0..side * side / 2 {
            px[i * 4..i * 4 + 3].copy_from_slice(&[240, 240, 240]);
        }
        assert_eq!(glyph_is_dark(&px, side), Some(false));
        for i in 0..side * side / 2 {
            px[i * 4..i * 4 + 3].copy_from_slice(&[230, 40, 40]);
        }
        assert_eq!(glyph_is_dark(&px, side), None, "a coloured icon keeps its colours");
        assert_eq!(glyph_is_dark(&vec![255u8; side * side * 4], side), None, "an opaque square is no glyph");
    }

    #[test]
    fn icons_by_their_bytes() {
        assert!(is_icon(b"\x89PNG\r\n\x1a\n...."));
        assert!(is_icon(b"\x00\x00\x01\x00\x01\x00\x10\x10"));
        assert!(is_icon(b"\xef\xbb\xbf  <svg xmlns='x'>"));
        assert!(is_icon(b"<?xml version='1.0'?><!-- --><svg>"));
        assert!(!is_icon(b"<!doctype html><html>"));
        assert!(!is_icon(b"<svgfoo>"));
    }

    #[test]
    fn the_queue_fetches_each_site_once_visible_first() {
        let row = |url: &str, visible: bool| IconRow {
            url: url.into(),
            icon_key: key::section(url),
            preset: false,
            visible,
            incognito: false,
        };
        let mut q = SiteIconQueue::new(1);
        assert!(q.want(&row("https://a.example/x", false)));
        assert!(q.want(&row("https://b.example/", true)));
        assert!(q.want(&row("https://b.example/", true)), "still waiting");
        assert!(!q.want(&IconRow { preset: true, ..row("https://c.example/", true) }));
        let first = q.next_fetch().unwrap();
        assert_eq!(first, Fetch { host: "b.example".into(), origin: "https://b.example/".into() });
        assert_eq!(q.next_fetch(), None, "one at a time");
        q.finished(&first.host);
        assert!(!q.want(&row("https://b.example/", true)), "asked once");
        assert_eq!(q.next_fetch().unwrap().origin, "https://a.example/x");
    }

    #[test]
    fn refuses_what_parsers_read_differently_and_every_non_public_address() {
        // WHATWG reads the backslash as a slash: the host would be 127.0.0.1.
        assert!(!may_fetch("http://127.0.0.1\\@example.com/favicon.ico", "https://example.com/"));
        assert!(fetch_host("http://127.0.0.1\\@example.com/").is_none());
        // Names past ASCII are fine, compared in punycode; a raw one that isn't a name is not.
        assert_eq!(fetch_host("https://bær.no/favicon.ico").as_deref(), Some("xn--br-1ia.no"));
        assert_eq!(fetch_host("https://MÜNCHEN.de/").as_deref(), Some("xn--mnchen-3ya.de"));
        assert!(may_fetch("https://bær.no/favicon.ico", "https://bær.no/"));
        // A page without a host is not local, so it can't reach this machine.
        for origin in ["", "about:blank", "data:text/html,x", "file:///Users/me/a.html"] {
            assert!(!may_fetch("http://127.0.0.1/x.ico", origin), "{origin}");
            assert!(!may_connect(&["127.0.0.1".into()], origin), "{origin}");
        }
        // A name that resolved to nothing is refused.
        assert!(!may_connect(&[], "https://example.com/"));
        assert!(may_connect(&["93.184.215.14".into()], "https://example.com/"));
        for local in ["224.0.0.1", "239.1.2.3", "255.255.255.255", "198.18.0.1", "192.0.0.8", "::127.0.0.1", "::", "64:ff9b::7f00:1", "2002:7f00:1::", "ff02::1", "fec0::1", "not:an:address", ""] {
            assert!(is_local(local), "{local}");
        }
        for public in ["8.8.8.8", "2606:4700:4700::1111", "64:ff9b::808:808", "2002:808:808::"] {
            assert!(!is_local(public), "{public}");
        }
        // A local page may fetch from its own network.
        assert!(may_fetch("http://192.168.1.10/favicon.ico", "http://192.168.1.1/"));
    }

    #[test]
    fn icon_file_names_fit_macos() {
        assert_eq!(key::file_name("github.com"), "github.com.png");
        let long = format!("example.com/{}", "a".repeat(400));
        let other = format!("example.com/{}b", "a".repeat(399));
        let (a, b) = (key::file_name(&long), key::file_name(&other));
        assert!(a.len() <= 255 && b.len() <= 255);
        assert_ne!(a, b);
        assert_eq!(a, key::file_name(&long));
    }

    #[test]
    fn bad_ports_are_never_fetched() {
        let page = "https://example.com/";
        assert!(!may_fetch("http://example.com:25/x.ico", page));
        assert!(!may_fetch("http://example.com:6667/x.ico", page));
        assert!(!may_fetch("http://example.com:10080/x.ico", page));
        assert!(!may_fetch("http://localhost:22/x.ico", "http://localhost:3000/"));
        assert!(may_fetch("https://example.com/x.ico", page));
        assert!(may_fetch("http://example.com:8080/x.ico", page));
    }
}
/// The icon's main colour, as Arc's FaviconDominantColorFetcher gives the open favorite's rim
/// (Cra's FavoriteSelectionTint.mainColor, GitHub #1048): the coloured pixels of the most common
/// hue (twelve 30° slices), averaged; None when colour covers under a tenth of the icon (a black
/// glyph, a white one, a small badge dot). `rgba` is premultiplied, `side`×`side`.
pub fn main_color(rgba: &[u8], side: usize) -> Option<crate::palette::Rgba> {
    if side == 0 || rgba.len() != side * side * 4 {
        return None;
    }
    let mut opaque = 0usize;
    let mut slices = [(0.0f64, 0.0f64, 0.0f64, 0.0f64); 12];
    for px in rgba.as_chunks::<4>().0 {
        let a = px[3] as f64;
        if a < 128.0 {
            continue;
        }
        opaque += 1;
        let (r, g, b) = ((px[0] as f64 / a).min(1.0), (px[1] as f64 / a).min(1.0), (px[2] as f64 / a).min(1.0));
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        if hi <= 0.15 || (hi - lo) / hi <= 0.25 {
            continue;
        }
        let hue = if hi == r {
            (g - b) / (hi - lo)
        } else if hi == g {
            2.0 + (b - r) / (hi - lo)
        } else {
            4.0 + (r - g) / (hi - lo)
        };
        let hue = (hue * 60.0 + 360.0) % 360.0;
        let w = a / 255.0;
        let k = ((hue / 30.0) as usize).min(11);
        slices[k].0 += w;
        slices[k].1 += r * w;
        slices[k].2 += g * w;
        slices[k].3 += b * w;
    }
    let top = slices.iter().copied().max_by(|x, y| x.0.total_cmp(&y.0))?;
    if opaque == 0 || top.0 < opaque as f64 * 0.1 {
        return None;
    }
    let byte = |v: f64| ((v / top.0) * 255.0).round() / 255.0;
    Some(crate::palette::Rgba::new(byte(top.1), byte(top.2), byte(top.3), 1.0))
}

/// The open favorite's 2 pt rim, Arc 1.175 (Cra's FavoriteRim): the icon's main colour at half
/// strength; an icon with no colour of its own keeps the neutral rim, black at 17 % on light
/// tiles, white at 14 % on dark.
pub fn favorite_rim(main: Option<crate::palette::Rgba>, dark: bool) -> crate::palette::Rgba {
    match main {
        Some(c) => crate::palette::Rgba::new(c.r, c.g, c.b, 0.5),
        None if dark => crate::palette::Rgba::new(1.0, 1.0, 1.0, 0.14),
        None => crate::palette::Rgba::new(0.0, 0.0, 0.0, 0.17),
    }
}

/// The open favorite's fill under its rim (Cra's FavoriteFill, #1396): plain white at 38 % on a
/// light space; on a dark one white taken 18 % of the way to the icon's colour, at 56 % (51 % with
/// no colour).
pub fn favorite_fill(main: Option<crate::palette::Rgba>, dark: bool) -> crate::palette::Rgba {
    if !dark {
        return crate::palette::Rgba::new(1.0, 1.0, 1.0, 0.38);
    }
    match main {
        None => crate::palette::Rgba::new(1.0, 1.0, 1.0, 0.51),
        Some(c) => {
            let toward = |v: f64| ((1.0 - 0.18 * (1.0 - v)) * 255.0).round() / 255.0;
            crate::palette::Rgba::new(toward(c.r), toward(c.g), toward(c.b), 0.56)
        }
    }
}

#[cfg(test)]
mod tint_tests {
    use super::*;

    fn icon(colour: [u8; 3], cover: usize, side: usize) -> Vec<u8> {
        let mut v = vec![0u8; side * side * 4];
        for (i, px) in v.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if i < cover {
                px.copy_from_slice(&[colour[0], colour[1], colour[2], 255]);
            } else {
                px.copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        v
    }

    #[test]
    fn spotify_green_rims_its_tile_at_half_strength() {
        let c = main_color(&icon([0x1E, 0xD7, 0x60], 400, 32), 32).unwrap();
        assert_eq!(c.hex(), "#1ED760");
        assert_eq!(favorite_rim(Some(c), false).a, 0.5);
        // A white icon with a small dot of colour: no colour of its own.
        assert!(main_color(&icon([0xFF, 0x00, 0x00], 50, 32), 32).is_none());
        assert_eq!(favorite_rim(None, true).a, 0.14);
        assert_eq!(favorite_fill(None, false).a, 0.38);
        let f = favorite_fill(Some(c), true);
        assert_eq!((f.hex(), f.a), ("#D7F8E2".to_string(), 0.56));
    }
}
