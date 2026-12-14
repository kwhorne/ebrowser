//! Cookies from a Chromium browser (Arc): what keeps a person signed in to sites. Read as Cra's
//! ChromiumImporter reads them: from a copy of each profile's Cookies database, only those not
//! expired and not partitioned under another site, values decrypted with the browser's "Safe
//! Storage" key. From database version 24 a value starts with SHA-256 of its host: a wrong key
//! can still unpad, so that digest is what proves the key right.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::passwords::{Key, ReadError, cc, chromium_profiles_with, decrypt_v10, snapshot};

/// Seconds from 1601 (Chromium's epoch) to 1970.
const EPOCH_DELTA: i64 = 11_644_473_600;

/// A cookie as read, its value in the clear. Never written to disk as it is.
#[derive(Clone, PartialEq, Eq)]
pub struct PlainCookie {
    /// Chromium's host_key: ".example.com" for a domain cookie, "example.com" for host-only.
    pub host: String,
    pub name: String,
    pub value: String,
    pub path: String,
    /// Chromium time (microseconds since 1601); 0 for a session cookie.
    pub expires: i64,
    pub last_access: i64,
    pub secure: bool,
    pub http_only: bool,
    /// Chromium's CookieSameSite: -1 unspecified, 0 none, 1 lax, 2 strict.
    pub same_site: i32,
}

impl PlainCookie {
    /// For a domain cookie (host ".example.com"): sent to subdomains too.
    pub fn is_domain(&self) -> bool {
        self.host.starts_with('.')
    }

    /// The host without the leading dot.
    pub fn site(&self) -> &str {
        self.host.trim_start_matches('.')
    }

    /// Seconds since 1970 it expires at; None for a session cookie.
    pub fn expires_unix(&self) -> Option<f64> {
        (self.expires > 0).then(|| unix_seconds(self.expires))
    }
}

impl Drop for PlainCookie {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.value.zeroize();
    }
}

impl std::fmt::Debug for PlainCookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The value never goes into a log: it is often a session.
        f.debug_struct("PlainCookie").field("host", &self.host).field("name", &self.name).field("path", &self.path).finish_non_exhaustive()
    }
}

pub fn unix_seconds(chromium: i64) -> f64 {
    chromium as f64 / 1_000_000.0 - EPOCH_DELTA as f64
}

pub fn chromium_now() -> i64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0);
    unix + EPOCH_DELTA * 1_000_000
}

/// SHA-256 of a host, as version 24 databases put before each value.
pub fn host_digest(host: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    unsafe { cc::CC_SHA256(host.as_ptr().cast(), host.len() as u32, out.as_mut_ptr()) };
    out
}

/// A profile's cookie database: "Cookies", or "Network/Cookies" in newer Chromium.
fn cookie_db(profile: &Path) -> Option<PathBuf> {
    [profile.join("Cookies"), profile.join("Network/Cookies")].into_iter().find(|p| p.is_file())
}

/// Every profile's cookies that may still be sent at `now` (Chromium time), decrypted with `key`.
/// One per host, name and path: when profiles share one, the most recently used wins, since
/// ebrowser has one cookie store. A profile that can't be read doesn't keep the others out.
pub fn read_chromium_cookies(user_data: &Path, key: &Key, now: i64) -> Result<Vec<PlainCookie>, ReadError> {
    Ok(merge_cookies(read_chromium_cookies_by_profile(user_data, key, now)?.into_iter().flat_map(|(_, c)| c)))
}

/// Cookies from several profiles going into one store: one per host, name and path, the most
/// recently used winning.
pub fn merge_cookies(cookies: impl IntoIterator<Item = PlainCookie>) -> Vec<PlainCookie> {
    let mut best: HashMap<(String, String, String), PlainCookie> = HashMap::new();
    for c in cookies {
        let k = (c.host.clone(), c.name.clone(), c.path.clone());
        match best.get(&k) {
            Some(have) if have.last_access >= c.last_access => {}
            _ => {
                best.insert(k, c);
            }
        }
    }
    let mut out: Vec<PlainCookie> = best.into_values().collect();
    out.sort_by(|a, b| (&a.host, &a.name, &a.path).cmp(&(&b.host, &b.name, &b.path)));
    out
}

/// Each profile's cookies, by its folder's name ("Default", "Profile 1").
pub fn read_chromium_cookies_by_profile(user_data: &Path, key: &Key, now: i64) -> Result<Vec<(String, Vec<PlainCookie>)>, ReadError> {
    let profiles = chromium_profiles_with(user_data, |p| cookie_db(p).is_some());
    if profiles.is_empty() {
        return Err(ReadError::NotFound);
    }
    let mut out = Vec::new();
    let mut failed = None;
    let mut read_any = false;
    for profile in profiles {
        let Some(db) = cookie_db(&profile) else { continue };
        match read_cookie_db(&db, key, now) {
            Ok(found) => {
                read_any = true;
                out.push((crate::passwords::folder_name(&profile), found));
            }
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        Some(e) if !read_any => Err(e),
        _ => Ok(out),
    }
}

/// How many cookies the profiles hold that may still be sent: no key needed, nothing decrypted.
pub fn count_chromium_cookies(user_data: &Path, now: i64) -> usize {
    chromium_profiles_with(user_data, |p| cookie_db(p).is_some())
        .iter()
        .filter_map(|p| cookie_db(p))
        .filter_map(|db| {
            let snap = snapshot(&db).ok()?;
            let filter = if has_column(&snap.conn, "top_frame_site_key") { " AND top_frame_site_key = ''" } else { "" };
            snap.conn
                .query_row(&format!("SELECT COUNT(*) FROM cookies WHERE (expires_utc = 0 OR expires_utc > ?1){filter}"), [now], |r| r.get::<_, i64>(0))
                .ok()
        })
        .map(|n| n.max(0) as usize)
        .sum()
}

fn has_column(conn: &rusqlite::Connection, column: &str) -> bool {
    conn.prepare("SELECT name FROM pragma_table_info('cookies')")
        .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().any(|c| c == column)))
        .unwrap_or(false)
}

fn read_cookie_db(db: &Path, key: &Key, now: i64) -> Result<Vec<PlainCookie>, ReadError> {
    let snap = snapshot(db)?;
    let conn = &snap.conn;
    let version: i64 = conn
        .query_row("SELECT value FROM meta WHERE key = 'version'", [], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    // Partitioned cookies (CHIPS) belong to one top site's frames: not to the site itself.
    let filter = if has_column(conn, "top_frame_site_key") { " AND top_frame_site_key = ''" } else { "" };
    let mut stmt = conn
        .prepare(&format!(
            "SELECT host_key, name, value, encrypted_value, path, expires_utc, last_access_utc, is_secure, is_httponly, samesite \
             FROM cookies WHERE (expires_utc = 0 OR expires_utc > ?1){filter}"
        ))
        .map_err(|e| ReadError::Unreadable(e.to_string()))?;
    let rows = stmt
        .query_map([now], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<Vec<u8>>>(3)?.unwrap_or_default(),
                r.get::<_, Option<String>>(4)?.unwrap_or_else(|| "/".into()),
                r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                r.get::<_, Option<i64>>(6)?.unwrap_or(0),
                r.get::<_, Option<i64>>(7)?.unwrap_or(0) != 0,
                r.get::<_, Option<i64>>(8)?.unwrap_or(0) != 0,
                r.get::<_, Option<i64>>(9)?.unwrap_or(-1) as i32,
            ))
        })
        .map_err(|e| ReadError::Unreadable(e.to_string()))?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        let (host, name, plain_value, blob, path, expires, last_access, secure, http_only, same_site) = row;
        if host.is_empty() || name.is_empty() && plain_value.is_empty() && blob.is_empty() {
            continue;
        }
        let value = if !plain_value.is_empty() || blob.is_empty() {
            plain_value
        } else {
            let Some(plain) = decrypt_v10(&blob, key) else { continue };
            let plain = zeroize::Zeroizing::new(plain);
            let body: &[u8] = if version >= 24 {
                if plain.len() < 32 || plain[..32] != host_digest(&host) {
                    continue;
                }
                &plain[32..]
            } else {
                &plain
            };
            let Ok(s) = std::str::from_utf8(body) else { continue };
            s.to_string()
        };
        out.push(PlainCookie { host, name, value, path, expires, last_access, secure, http_only, same_site });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::passwords::{chromium_key, encrypt_v10};

    const HOUR: i64 = 3_600_000_000;

    struct Row<'a> {
        host: &'a str,
        name: &'a str,
        value: &'a str,
        expires: i64,
        last_access: i64,
        top_frame: &'a str,
        /// Seal with this host's digest instead of the row's own (a version 24 mismatch).
        digest_of: Option<&'a str>,
        plain: bool,
    }

    fn row<'a>(host: &'a str, name: &'a str, value: &'a str, expires: i64) -> Row<'a> {
        Row { host, name, value, expires, last_access: 0, top_frame: "", digest_of: None, plain: false }
    }

    fn make_db(path: &Path, version: i64, key: &Key, rows: &[Row]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c = rusqlite::Connection::open(path).unwrap();
        c.execute_batch(
            "CREATE TABLE meta(key TEXT, value TEXT);
             CREATE TABLE cookies(creation_utc INTEGER, host_key TEXT, top_frame_site_key TEXT, name TEXT, value TEXT,
               encrypted_value BLOB, path TEXT, expires_utc INTEGER, is_secure INTEGER, is_httponly INTEGER,
               last_access_utc INTEGER, has_expires INTEGER, is_persistent INTEGER, priority INTEGER, samesite INTEGER);",
        )
        .unwrap();
        c.execute("INSERT INTO meta VALUES ('version', ?1)", [version.to_string()]).unwrap();
        for r in rows {
            let (value, blob) = if r.plain {
                (r.value.to_string(), Vec::new())
            } else {
                let mut plain = Vec::new();
                if version >= 24 {
                    plain.extend(host_digest(r.digest_of.unwrap_or(r.host)));
                }
                plain.extend(r.value.as_bytes());
                (String::new(), encrypt_v10(&plain, key).unwrap())
            };
            c.execute(
                "INSERT INTO cookies VALUES (0, ?1, ?2, ?3, ?4, ?5, '/', ?6, 1, 1, ?7, 1, 1, 1, 1)",
                rusqlite::params![r.host, r.top_frame, r.name, value, blob, r.expires, r.last_access],
            )
            .unwrap();
        }
    }

    fn folder() -> PathBuf {
        let d = std::env::temp_dir().join(format!("ebrowser-cookies-test-{}", crate::Id::new()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_live_cookies_and_proves_the_key() {
        let key = chromium_key("fixture-arc-secret").unwrap();
        let now = chromium_now();
        let dir = folder();
        make_db(
            &dir.join("Default/Cookies"),
            24,
            &key,
            &[
                row(".example.com", "sid", "s3ss10n", now + HOUR),
                row("app.example.com", "host_only", "h", now + HOUR),
                row(".example.com", "old", "gone", now - HOUR),
                row(".example.com", "session", "until-quit", 0),
                Row { top_frame: "https://other.example", ..row(".widget.example", "chips", "p", now + HOUR) },
                Row { digest_of: Some("evil.example"), ..row(".example.com", "forged", "x", now + HOUR) },
                Row { plain: true, ..row("plain.example", "clear", "in-the-clear", now + HOUR) },
            ],
        );
        let got = read_chromium_cookies(&dir, &key, now).unwrap();
        let names: Vec<&str> = got.iter().map(|c| c.name.as_str()).collect();
        // Sorted by host, name and path.
        assert_eq!(names, ["session", "sid", "host_only", "clear"]);
        let by = |n: &str| got.iter().find(|c| c.name == n).unwrap();
        assert_eq!(by("sid").value, "s3ss10n");
        assert!(by("sid").is_domain() && by("sid").secure && by("sid").http_only);
        assert_eq!(by("sid").same_site, 1);
        assert_eq!(by("host_only").site(), "app.example.com");
        assert!(!by("host_only").is_domain());
        assert_eq!(by("session").expires_unix(), None);
        assert_eq!(by("clear").value, "in-the-clear");
        // Expired, partitioned and wrongly sealed ones stay out.
        for out in ["old", "chips", "forged"] {
            assert!(!names.contains(&out), "{out} came in");
        }
        // The count reads no value, so the forged one is in it; expired and partitioned ones are not.
        assert_eq!(count_chromium_cookies(&dir, now), 5);
        // The wrong key opens nothing; the one in the clear still comes.
        let wrong = chromium_key("another-secret").unwrap();
        let got = read_chromium_cookies(&dir, &wrong, now).unwrap();
        assert_eq!(got.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["clear"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn older_databases_have_no_digest_and_profiles_keep_the_newest() {
        let key = chromium_key("fixture-arc-secret").unwrap();
        let now = chromium_now();
        let dir = folder();
        make_db(&dir.join("Default/Cookies"), 18, &key, &[Row { last_access: now - 2 * HOUR, ..row(".example.com", "sid", "from-default", now + HOUR) }]);
        make_db(&dir.join("Profile 2/Network/Cookies"), 24, &key, &[Row { last_access: now - HOUR, ..row(".example.com", "sid", "from-profile-2", now + HOUR) }]);
        let got = read_chromium_cookies(&dir, &key, now).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].value, "from-profile-2");
        // No profile with a cookie database: nothing found.
        let empty = folder();
        assert_eq!(read_chromium_cookies(&empty, &key, now), Err(ReadError::NotFound));
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(empty).unwrap();
    }

    #[test]
    fn the_fixture_arcs_cookies() {
        // fixtures/make-arc-cookies.py: Arc's layout, version 24, sealed as Chromium on macOS seals.
        let user_data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cra/arc/User Data");
        let key = chromium_key("fixture-arc-secret").unwrap();
        let got = read_chromium_cookies(&user_data, &key, chromium_now()).unwrap();
        let names: Vec<&str> = got.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["domain_wide", "for_now", "secure_only", "signed_in", "visible"]);
        let signed_in = got.iter().find(|c| c.name == "signed_in").unwrap();
        assert_eq!(signed_in.value, "s3ss10n-from-arc");
        assert!(signed_in.http_only && !signed_in.secure && !signed_in.is_domain());
        // Profile 2 has no cookies: it is passed over, not an error.
        assert!(format!("{signed_in:?}").contains("signed_in") && !format!("{signed_in:?}").contains("s3ss10n"));
    }

    #[test]
    fn times_and_digest() {
        // 1970-01-01 in Chromium time.
        assert_eq!(unix_seconds(EPOCH_DELTA * 1_000_000), 0.0);
        // SHA-256("example.com").
        let d = host_digest("example.com");
        assert_eq!(d[..4], [0xa3, 0x79, 0xa6, 0xf6]);
    }
}
