//! Saved passwords, after Cra's CredentialImport: logins read from a Chromium browser's Login Data
//! (Arc's, decrypted with its "Arc Safe Storage" Keychain secret: Chromium's `v10`, AES-128-CBC
//! with a fixed IV and no MAC) and kept in ebrowser's own logins.json. ebrowser's own entries are
//! `v20`: AES-256-GCM under a key derived from ebrowser's Keychain secret, a random nonce each,
//! and the site and user bound in as associated data, so a blob can't be moved to another site
//! or changed unseen. The app gets the secrets from the Keychain; nothing here touches it.

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use crate::{Id, Timestamp};

// MARK: - Chromium crypto (CommonCrypto)

pub(crate) mod cc {
    use std::os::raw::{c_char, c_int, c_void};
    unsafe extern "C" {
        pub fn CCKeyDerivationPBKDF(
            algorithm: u32,
            password: *const c_char,
            password_len: usize,
            salt: *const u8,
            salt_len: usize,
            prf: u32,
            rounds: u32,
            derived_key: *mut u8,
            derived_key_len: usize,
        ) -> c_int;
        pub fn CCRandomGenerateBytes(bytes: *mut c_void, count: usize) -> c_int;
        pub fn CC_SHA256(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
        pub fn CCCrypt(
            op: u32,
            alg: u32,
            options: u32,
            key: *const c_void,
            key_length: usize,
            iv: *const c_void,
            data_in: *const c_void,
            data_in_length: usize,
            data_out: *mut c_void,
            data_out_available: usize,
            data_out_moved: *mut usize,
        ) -> c_int;
    }
    pub const PBKDF2: u32 = 2;
    pub const PRF_HMAC_SHA1: u32 = 1;
    pub const PRF_HMAC_SHA256: u32 = 3;
    pub const ENCRYPT: u32 = 0;
    pub const DECRYPT: u32 = 1;
    pub const AES: u32 = 0;
    pub const PKCS7_PADDING: u32 = 1;
}

pub type Key = [u8; 16];

fn pbkdf2(secret: &str, salt: &[u8], prf: u32, rounds: u32, out: &mut [u8]) -> bool {
    if secret.is_empty() {
        return false;
    }
    let status = unsafe {
        cc::CCKeyDerivationPBKDF(cc::PBKDF2, secret.as_ptr().cast(), secret.len(), salt.as_ptr(), salt.len(), prf, rounds, out.as_mut_ptr(), out.len())
    };
    status == 0
}

/// Chromium's key on macOS: PBKDF2-HMAC-SHA1 of the Keychain secret, salt "saltysalt", 1003
/// rounds. None when CommonCrypto refuses (an empty secret), never an all-zero key.
pub fn chromium_key(secret: &str) -> Option<Key> {
    let mut key = [0u8; 16];
    pbkdf2(secret, b"saltysalt", cc::PRF_HMAC_SHA1, 1003, &mut key).then_some(key)
}

/// Random bytes from CommonCrypto's generator.
fn random<const N: usize>() -> Option<[u8; N]> {
    let mut out = [0u8; N];
    (unsafe { cc::CCRandomGenerateBytes(out.as_mut_ptr().cast(), N) } == 0).then_some(out)
}

/// ebrowser's keys from its Keychain secret: AES-256-GCM for its own entries, and Chromium's
/// CBC key for entries written before `v20`.
#[derive(Clone)]
pub struct LoginKey {
    cbc: Key,
    gcm: [u8; 32],
}

/// Keys don't outlive their use in memory that is let go: a copy is wiped when dropped.
impl Drop for LoginKey {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.cbc.zeroize();
        self.gcm.zeroize();
    }
}

impl std::fmt::Debug for LoginKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LoginKey(…)")
    }
}

impl LoginKey {
    pub fn from_secret(secret: &str) -> Option<LoginKey> {
        let cbc = chromium_key(secret)?;
        let mut gcm = [0u8; 32];
        pbkdf2(secret, b"ebrowser logins v20", cc::PRF_HMAC_SHA256, 10_000, &mut gcm).then_some(LoginKey { cbc, gcm })
    }
}

/// What a `v20` blob is bound to: its site and user.
fn aad(realm: &str, username: &str) -> Vec<u8> {
    format!("{realm}\n{username}").into_bytes()
}

/// `v20` + 12-byte nonce + AES-256-GCM ciphertext and tag.
pub fn encrypt_v20(plain: &[u8], key: &LoginKey, realm: &str, username: &str) -> Option<Vec<u8>> {
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(&key.gcm).ok()?;
    let nonce_bytes: [u8; 12] = random()?;
    let nonce = aes_gcm::Nonce::from(nonce_bytes);
    let sealed = cipher.encrypt(&nonce, Payload { msg: plain, aad: &aad(realm, username) }).ok()?;
    let mut out = b"v20".to_vec();
    out.extend_from_slice(&nonce_bytes);
    out.extend(sealed);
    Some(out)
}

/// None for another version, a wrong key, or a blob that was changed or moved to another site.
pub fn decrypt_v20(blob: &[u8], key: &LoginKey, realm: &str, username: &str) -> Option<Vec<u8>> {
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    let body = blob.strip_prefix(b"v20")?;
    if body.len() < 12 + 16 {
        return None;
    }
    let (nonce_bytes, sealed) = body.split_at(12);
    let nonce = aes_gcm::Nonce::from(<[u8; 12]>::try_from(nonce_bytes).ok()?);
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(&key.gcm).ok()?;
    cipher.decrypt(&nonce, Payload { msg: sealed, aad: &aad(realm, username) }).ok()
}

const IV: [u8; 16] = [0x20; 16];

fn crypt(op: u32, input: &[u8], key: &Key) -> Option<Vec<u8>> {
    let mut out = vec![0u8; input.len() + 16];
    let mut moved = 0usize;
    let status = unsafe {
        cc::CCCrypt(
            op,
            cc::AES,
            cc::PKCS7_PADDING,
            key.as_ptr().cast(),
            key.len(),
            IV.as_ptr().cast(),
            input.as_ptr().cast(),
            input.len(),
            out.as_mut_ptr().cast(),
            out.len(),
            &mut moved,
        )
    };
    (status == 0).then(|| {
        out.truncate(moved);
        out
    })
}

/// `v10` + AES-128-CBC, as Chromium on macOS stores a password. None when CommonCrypto fails.
pub fn encrypt_v10(plain: &[u8], key: &Key) -> Option<Vec<u8>> {
    let mut out = b"v10".to_vec();
    out.extend(crypt(cc::ENCRYPT, plain, key)?);
    Some(out)
}

/// None when the blob is not `v10`, or the key is wrong (its padding doesn't check out).
pub fn decrypt_v10(blob: &[u8], key: &Key) -> Option<Vec<u8>> {
    let body = blob.strip_prefix(b"v10")?;
    if body.is_empty() || body.len() % 16 != 0 {
        return None;
    }
    crypt(cc::DECRYPT, body, key)
}

// MARK: - Logins

/// A login as read from a source, its password in the clear. Never written to disk as it is.
#[derive(Clone, PartialEq, Eq)]
pub struct PlainLogin {
    pub origin_url: String,
    pub signon_realm: String,
    pub username: String,
    pub username_element: String,
    pub password_element: String,
    pub password: String,
    /// Chromium time: microseconds since 1601.
    pub created: i64,
}

/// Its password is wiped when it is dropped.
impl Drop for PlainLogin {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

impl std::fmt::Debug for PlainLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The password never goes into a log.
        f.debug_struct("PlainLogin").field("signon_realm", &self.signon_realm).field("username", &self.username).finish_non_exhaustive()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    /// No Login Data in any profile.
    NotFound,
    /// A Login Data that could not be opened or read.
    Unreadable(String),
}

/// A Chromium browser's profiles that have a Login Data: Default, then "Profile <n>" in order.
pub fn chromium_profiles(user_data: &Path) -> Vec<PathBuf> {
    chromium_profiles_with(user_data, |p| p.join("Login Data").is_file())
}

/// A Chromium browser's profiles that `has` accepts: Default, then "Profile <n>" in order.
pub fn chromium_profiles_with(user_data: &Path, has: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(user_data)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            (name == "Default" || name.starts_with("Profile ")) && has(p)
        })
        .collect();
    out.sort_by_key(|p| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        (name != "Default", name.trim_start_matches("Profile ").parse::<u32>().unwrap_or(u32::MAX), name)
    });
    out
}

/// Every profile's saved logins, decrypted with `key`. Rows that never save ("Never for this
/// site"), have no password or don't decrypt are left out. Each database is read from a copy, so
/// a running browser's lock doesn't matter.
pub fn read_chromium_logins(user_data: &Path, key: &Key) -> Result<Vec<PlainLogin>, ReadError> {
    Ok(read_chromium_logins_by_profile(user_data, key)?.into_iter().flat_map(|(_, l)| l).collect())
}

/// Each profile's saved logins, by its folder's name ("Default", "Profile 1").
pub fn read_chromium_logins_by_profile(user_data: &Path, key: &Key) -> Result<Vec<(String, Vec<PlainLogin>)>, ReadError> {
    let profiles = chromium_profiles(user_data);
    if profiles.is_empty() {
        return Err(ReadError::NotFound);
    }
    // A profile that can't be read doesn't keep the others' logins out.
    let mut out = Vec::new();
    let mut failed = None;
    let mut read_any = false;
    for profile in profiles {
        match read_login_data(&profile.join("Login Data"), key) {
            Ok(l) => {
                read_any = true;
                out.push((folder_name(&profile), l));
            }
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        Some(e) if !read_any => Err(e),
        _ => Ok(out),
    }
}

/// A Chromium profile folder's name: "Default", "Profile 1".
pub fn folder_name(profile: &Path) -> String {
    profile.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A database another app may hold open, read from a copy in a folder of our own, so its lock
/// doesn't matter and nothing touches the original. The copy goes when this drops.
pub(crate) struct Snapshot {
    pub conn: rusqlite::Connection,
    _folder: Cleanup,
}

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn snapshot(db: &Path) -> Result<Snapshot, ReadError> {
    let copy = std::env::temp_dir().join(format!("ebrowser-import-{}", Id::new()));
    // Ours alone, and new: not one made (or linked) there before us.
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&copy).map_err(|e| ReadError::Unreadable(e.to_string()))?;
    }
    let folder = Cleanup(copy.clone());
    // The write-ahead log holds recent rows; -shm is rebuilt from it (a copy of a live one can be
    // torn), so it stays behind.
    for suffix in ["", "-wal", "-journal"] {
        let from = PathBuf::from(format!("{}{suffix}", db.display()));
        if from.is_file() {
            std::fs::copy(&from, copy.join(format!("db{suffix}"))).map_err(|e| ReadError::Unreadable(e.to_string()))?;
        }
    }
    let conn = rusqlite::Connection::open(copy.join("db")).map_err(|e| ReadError::Unreadable(e.to_string()))?;
    Ok(Snapshot { conn, _folder: folder })
}

fn read_login_data(db: &Path, key: &Key) -> Result<Vec<PlainLogin>, ReadError> {
    let snap = snapshot(db)?;
    let conn = &snap.conn;
    let mut stmt = conn
        .prepare("SELECT origin_url, username_element, username_value, password_element, password_value, signon_realm, date_created FROM logins WHERE blacklisted_by_user = 0")
        .map_err(|e| ReadError::Unreadable(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                r.get::<_, Option<Vec<u8>>>(4)?.unwrap_or_default(),
                r.get::<_, String>(5)?,
                r.get::<_, Option<i64>>(6)?.unwrap_or(0),
            ))
        })
        .map_err(|e| ReadError::Unreadable(e.to_string()))?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        let (origin_url, username_element, username, password_element, blob, signon_realm, created) = row;
        let Some(password) = decrypt_v10(&blob, key).and_then(|p| String::from_utf8(p).ok()).filter(|p| !p.is_empty()) else { continue };
        out.push(PlainLogin { origin_url, signon_realm, username, username_element, password_element, password, created });
    }
    Ok(out)
}

/// A sign-in page's address as a login keeps it (Chromium's origin_url): without the query and
/// fragment, which often carry session tokens or one-time codes, and without user and password.
pub fn page_address(url: &str) -> String {
    match ::url::Url::parse(url) {
        Ok(mut u) => {
            u.set_query(None);
            u.set_fragment(None);
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.to_string()
        }
        Err(_) => url.split(['?', '#']).next().unwrap_or("").to_string(),
    }
}

fn page_address_de<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let s = String::deserialize(d)?;
    Ok(page_address(&s))
}

/// The realm a page's logins are kept under: "https://example.com/", lower case, an IPv6 host in
/// brackets, with a port when it isn't the scheme's own.
pub fn realm(scheme: &str, host: &str, port: Option<u16>) -> String {
    let scheme = scheme.to_ascii_lowercase();
    let mut host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if host.contains(':') {
        host = format!("[{host}]");
    }
    let default = match scheme.as_str() {
        "https" => Some(443),
        "http" => Some(80),
        _ => None,
    };
    match port.filter(|p| Some(*p) != default && *p != 0) {
        Some(p) => format!("{scheme}://{host}:{p}/"),
        None => format!("{scheme}://{host}/"),
    }
}

/// A saved login: its password still encrypted under ebrowser's key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedLogin {
    pub id: Id,
    /// The sign-in page, without its query, fragment or credentials (`page_address`); an older
    /// file's full address is cut down when it is read.
    #[serde(rename = "originURL", deserialize_with = "page_address_de")]
    pub origin_url: String,
    pub signon_realm: String,
    pub username: String,
    #[serde(default)]
    pub username_element: String,
    #[serde(default)]
    pub password_element: String,
    /// Base64 of the `v20` blob (`v10` for entries from before it).
    pub encrypted_password: String,
    pub date_created: Timestamp,
    /// Where it came from: "Arc", or none when saved in ebrowser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The profile it was saved in; none is Default. Only pages on that profile are offered it,
    /// as each of Arc's Chromium profiles keeps its own passwords.
    #[serde(rename = "profileID", default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Id>,
}

impl SavedLogin {
    pub fn password(&self, key: &LoginKey) -> Option<String> {
        let blob = BASE64.decode(&self.encrypted_password).ok()?;
        let plain = if blob.starts_with(b"v20") { decrypt_v20(&blob, key, &self.signon_realm, &self.username) } else { decrypt_v10(&blob, &key.cbc) };
        plain.and_then(|p| String::from_utf8(p).ok())
    }

    fn seal(&mut self, password: &str, key: &LoginKey) -> bool {
        match encrypt_v20(password.as_bytes(), key, &self.signon_realm, &self.username) {
            Some(blob) => {
                self.encrypted_password = BASE64.encode(blob);
                true
            }
            None => false,
        }
    }

    /// The site as Settings lists it: "example.com".
    pub fn site(&self) -> String {
        url::Url::parse(&self.signon_realm).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string())).unwrap_or_else(|| self.signon_realm.clone())
    }
}

/// logins.json.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginStore {
    pub logins: Vec<SavedLogin>,
    /// Sites answered "Never" when a password was offered (Chromium: blacklisted_by_user).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub never_save: Vec<String>,
}

/// What to ask after a sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOffer {
    /// Saved already, or the site is never saved.
    Nothing,
    Save,
    /// The saved login for that user, with another password now.
    Update(Id),
}

/// How an import of logins went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoginImport {
    pub added: usize,
    /// Already saved for that site and user: the saved one wins.
    pub kept: usize,
    /// Could not be encrypted.
    pub failed: usize,
}

/// Chromium time (microseconds since 1601); a missing one (0, or before 1970) is now.
fn chromium_time(micros: i64) -> Timestamp {
    const EPOCH_DELTA: i64 = 11_644_473_600;
    let unix = (micros / 1_000_000).saturating_sub(EPOCH_DELTA);
    if unix <= 0 {
        return Timestamp::now();
    }
    chrono::DateTime::from_timestamp(unix, 0).map(Timestamp::from).unwrap_or_else(Timestamp::now)
}

impl LoginStore {
    /// Adds what isn't saved yet in `profile`, by site and user; a login already there wins, as in
    /// Cra.
    pub fn import(&mut self, logins: &[PlainLogin], key: &LoginKey, source: &str, profile: Option<Id>) -> LoginImport {
        let mut result = LoginImport::default();
        for l in logins {
            if self.logins.iter().any(|s| s.profile == profile && s.signon_realm == l.signon_realm && s.username == l.username) {
                result.kept += 1;
                continue;
            }
            let mut saved = SavedLogin {
                id: Id::new(),
                origin_url: page_address(&l.origin_url),
                signon_realm: l.signon_realm.clone(),
                username: l.username.clone(),
                username_element: l.username_element.clone(),
                password_element: l.password_element.clone(),
                encrypted_password: String::new(),
                date_created: chromium_time(l.created),
                source: Some(source.to_string()),
                profile,
            };
            if !saved.seal(&l.password, key) {
                result.failed += 1;
                continue;
            }
            self.logins.push(saved);
            result.added += 1;
        }
        self.logins.sort_by(|a, b| a.site().cmp(&b.site()).then(a.username.cmp(&b.username)));
        result
    }

    /// The logins for a page's realm on `profile`, most recent first.
    pub fn matching(&self, realm: &str, profile: Option<Id>) -> Vec<&SavedLogin> {
        let mut out: Vec<&SavedLogin> = self.logins.iter().filter(|l| l.signon_realm == realm && l.profile == profile).collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.date_created));
        out
    }

    /// After a sign-in to `realm` with this user and password: what to offer.
    pub fn offer(&self, realm: &str, username: &str, password: &str, key: &LoginKey, profile: Option<Id>) -> SaveOffer {
        if password.is_empty() || self.never_save.iter().any(|r| r == realm) {
            return SaveOffer::Nothing;
        }
        let same_site = self.matching(realm, profile);
        if let Some(l) = same_site.iter().find(|l| l.username == username) {
            return if l.password(key).as_deref() == Some(password) { SaveOffer::Nothing } else { SaveOffer::Update(l.id) };
        }
        // No user field on the form (a second step asking only for the password): a saved
        // login with that password is the one used.
        if username.is_empty() && same_site.iter().any(|l| l.password(key).as_deref() == Some(password)) {
            return SaveOffer::Nothing;
        }
        SaveOffer::Save
    }

    /// Saves a login typed into a page on `profile`; None when it could not be encrypted.
    #[allow(clippy::too_many_arguments)]
    pub fn save(&mut self, realm: &str, origin_url: &str, username: &str, password: &str, key: &LoginKey, profile: Option<Id>, now: Timestamp) -> Option<Id> {
        let id = Id::new();
        let mut saved = SavedLogin {
            id,
            origin_url: page_address(origin_url),
            signon_realm: realm.to_string(),
            username: username.to_string(),
            username_element: String::new(),
            password_element: String::new(),
            encrypted_password: String::new(),
            date_created: now,
            source: None,
            profile,
        };
        if !saved.seal(password, key) {
            return None;
        }
        self.logins.push(saved);
        self.never_save.retain(|r| r != realm);
        self.logins.sort_by(|a, b| a.site().cmp(&b.site()).then(a.username.cmp(&b.username)));
        Some(id)
    }

    pub fn update_password(&mut self, id: Id, password: &str, key: &LoginKey, now: Timestamp) -> bool {
        let Some(l) = self.logins.iter_mut().find(|l| l.id == id) else { return false };
        if !l.seal(password, key) {
            return false;
        }
        l.date_created = now;
        true
    }

    /// Re-encrypts entries from before `v20`; how many it moved over.
    pub fn migrate(&mut self, key: &LoginKey) -> usize {
        let mut moved = 0;
        for l in &mut self.logins {
            let old = BASE64.decode(&l.encrypted_password).ok().filter(|b| b.starts_with(b"v10"));
            let Some(plain) = old.and_then(|b| decrypt_v10(&b, &key.cbc)).and_then(|p| String::from_utf8(p).ok()) else { continue };
            if l.seal(&plain, key) {
                moved += 1;
            }
        }
        moved
    }

    /// "Never" for this site.
    pub fn never(&mut self, realm: &str) {
        if !self.never_save.iter().any(|r| r == realm) {
            self.never_save.push(realm.to_string());
            self.never_save.sort();
        }
    }

    pub fn forget_never(&mut self, realm: &str) -> bool {
        let before = self.never_save.len();
        self.never_save.retain(|r| r != realm);
        before != self.never_save.len()
    }

    pub fn remove(&mut self, id: Id) -> bool {
        let before = self.logins.len();
        self.logins.retain(|l| l.id != id);
        self.logins.len() != before
    }
}

/// Saves logins.json readable by its owner only, from the moment it is written.
pub fn save_store(path: &Path, store: &LoginStore) -> std::io::Result<()> {
    crate::store::save_private(path, store)
}

/// Which login to fill on a page: the one whose user is already typed, else the most recent.
pub fn pick<'a>(logins: &[&'a SavedLogin], typed_user: &str) -> Option<&'a SavedLogin> {
    let typed = typed_user.trim();
    if !typed.is_empty()
        && let Some(l) = logins.iter().find(|l| l.username.eq_ignore_ascii_case(typed)) {
            return Some(l);
        }
    logins.first().copied()
}

/// The accounts a fill question offers for a site, newest first, and which starts chosen: the one
/// whose user is typed, else the newest (`pick`). Chromium lists every saved login for the site
/// under the field; ebrowser puts them in its question.
pub fn fill_choices(logins: &[&SavedLogin], typed_user: &str) -> (Vec<(Id, String)>, usize) {
    let chosen = pick(logins, typed_user).map(|l| l.id);
    let list: Vec<(Id, String)> = logins.iter().map(|l| (l.id, l.username.clone())).collect();
    let at = list.iter().position(|(id, _)| Some(*id) == chosen).unwrap_or(0);
    (list, at)
}

/// How an account reads in the question: its user, or Chromium's "No username".
pub fn account_label(username: &str) -> &str {
    if username.trim().is_empty() { "No username" } else { username }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_offers_every_account_and_chooses_the_typed_one() {
        let at = |s: &str| -> Timestamp { s.parse().unwrap() };
        let login = |user: &str, when: &str| SavedLogin {
            id: Id::new(),
            origin_url: "https://example.com/login".into(),
            signon_realm: "https://example.com/".into(),
            username: user.into(),
            username_element: String::new(),
            password_element: String::new(),
            encrypted_password: String::new(),
            date_created: at(when),
            source: None,
            profile: None,
        };
        let (old, new, blank) = (login("ada@example.com", "2026-01-01T00:00:00Z"), login("bob@example.com", "2026-06-01T00:00:00Z"), login("", "2025-01-01T00:00:00Z"));
        let saved = vec![&new, &old, &blank];
        let (list, chosen) = fill_choices(&saved, "");
        assert_eq!(list.iter().map(|(_, u)| u.as_str()).collect::<Vec<_>>(), ["bob@example.com", "ada@example.com", ""]);
        assert_eq!(chosen, 0);
        assert_eq!(fill_choices(&saved, " ADA@example.com").1, 1);
        assert_eq!(fill_choices(&saved, "carol").1, 0);
        assert_eq!(account_label(""), "No username");
        assert_eq!(account_label("bob"), "bob");
    }

    fn user_data() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cra/arc/User Data")
    }

    #[test]
    fn derives_chromiums_key() {
        // python3: hashlib.pbkdf2_hmac("sha1", b"peanuts", b"saltysalt", 1003, 16).hex()
        let key = chromium_key("peanuts").unwrap();
        let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, pbkdf2_reference("peanuts"));
    }

    fn pbkdf2_reference(secret: &str) -> String {
        let out = std::process::Command::new("python3")
            .args(["-I", "-c", &format!("import hashlib;print(hashlib.pbkdf2_hmac('sha1',b'{secret}',b'saltysalt',1003,16).hex())")])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    #[test]
    fn round_trips_and_refuses_a_wrong_key() {
        let key = chromium_key("one").unwrap();
        let blob = encrypt_v10(b"hunter2", &key).unwrap();
        assert!(blob.starts_with(b"v10"));
        assert_eq!(decrypt_v10(&blob, &key).as_deref(), Some(&b"hunter2"[..]));
        assert_eq!(chromium_key(""), None);
        let other = chromium_key("two").unwrap();
        assert_ne!(decrypt_v10(&blob, &other).as_deref(), Some(&b"hunter2"[..]));
        assert_eq!(decrypt_v10(b"v11abc", &key), None);
    }

    #[test]
    fn reads_arcs_logins_from_every_profile() {
        let key = chromium_key("fixture-arc-secret").unwrap();
        let logins = read_chromium_logins(&user_data(), &key).unwrap();
        let found: Vec<(&str, &str, &str)> = logins.iter().map(|l| (l.signon_realm.as_str(), l.username.as_str(), l.password.as_str())).collect();
        assert_eq!(
            found,
            [
                ("https://example.com/", "ada@example.com", "correct horse"),
                ("https://accounts.example.org/", "ada", "battery staple"),
                ("https://work.example.com/", "ada.work", "work secret"),
                ("https://example.com/", "ada@example.com", "correct horse"),
            ]
        );
        assert!(!format!("{:?}", logins[0]).contains("correct horse"));
        assert_eq!(read_chromium_logins(Path::new("/nonexistent"), &key), Err(ReadError::NotFound));
    }

    #[test]
    fn imports_once_per_site_and_user_and_fills() {
        let arc = chromium_key("fixture-arc-secret").unwrap();
        let ours = LoginKey::from_secret("ebrowser").unwrap();
        let logins = read_chromium_logins(&user_data(), &arc).unwrap();
        let mut store = LoginStore::default();
        assert_eq!(store.import(&logins, &ours, "Arc", None), LoginImport { added: 3, kept: 1, failed: 0 });
        assert_eq!(store.import(&logins, &ours, "Arc", None), LoginImport { added: 0, kept: 4, failed: 0 });
        let saved = store.matching("https://example.com/", None);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].password(&ours).as_deref(), Some("correct horse"));
        assert!(!saved[0].encrypted_password.contains("correct"));
        assert_eq!(pick(&saved, "").map(|l| l.username.as_str()), Some("ada@example.com"));
        assert_eq!(saved[0].site(), "example.com");
        // A file holds no clear password.
        let json = serde_json::to_string(&store).unwrap();
        assert!(!json.contains("correct horse") && !json.contains("work secret"));
        // An imported login keeps its page without query or fragment.
        let mut odd = logins[0].clone();
        odd.signon_realm = "https://id.example/".into();
        odd.origin_url = "https://id.example/login?code=1#t=2".into();
        store.import(&[odd], &ours, "Arc", None);
        assert_eq!(store.matching("https://id.example/", None)[0].origin_url, "https://id.example/login");
    }

    #[test]
    fn logins_belong_to_a_profile() {
        let key = LoginKey::from_secret("ebrowser").unwrap();
        let realm = "https://example.com/";
        let work = Id::new();
        let mut store = LoginStore::default();
        store.save(realm, "https://example.com/login", "ada", "home pw", &key, None, Timestamp::now()).unwrap();
        assert_eq!(store.matching(realm, Some(work)).len(), 0, "Default's login isn't offered on Work");
        assert_eq!(store.offer(realm, "ada", "work pw", &key, Some(work)), SaveOffer::Save, "a login of its own on Work");
        store.save(realm, "https://example.com/login", "ada", "work pw", &key, Some(work), Timestamp::now()).unwrap();
        assert_eq!(store.matching(realm, None)[0].password(&key).as_deref(), Some("home pw"));
        assert_eq!(store.matching(realm, Some(work))[0].password(&key).as_deref(), Some("work pw"));
        let json = serde_json::to_string(&store).unwrap();
        assert_eq!(json.matches("profileID").count(), 1, "Default's has none");
        let back: LoginStore = serde_json::from_str(&json).unwrap();
        assert_eq!(back, store);
        let arc = chromium_key("fixture-arc-secret").unwrap();
        let by = read_chromium_logins_by_profile(&user_data(), &arc).unwrap();
        assert!(by.iter().any(|(f, _)| f == "Default"));
        let mut store = LoginStore::default();
        let all: Vec<PlainLogin> = by.iter().flat_map(|(_, l)| l.iter().cloned()).collect();
        let first = store.import(&all, &key, "Arc", None);
        assert_eq!(store.import(&all, &key, "Arc", Some(work)).added, first.added, "a profile imports its own copy");
    }

    #[test]
    fn offers_to_save_update_or_nothing() {
        let key = LoginKey::from_secret("ebrowser").unwrap();
        let realm = "https://example.com/";
        let mut store = LoginStore::default();
        assert_eq!(store.offer(realm, "ada", "pw1", &key, None), SaveOffer::Save);
        let id = store.save(realm, "https://example.com/login", "ada", "pw1", &key, None, Timestamp::now()).unwrap();
        assert_eq!(store.offer(realm, "ada", "pw1", &key, None), SaveOffer::Nothing);
        assert_eq!(store.offer(realm, "ada", "pw2", &key, None), SaveOffer::Update(id));
        assert_eq!(store.offer(realm, "bob", "pw1", &key, None), SaveOffer::Save);
        // A password-only second step with the saved password.
        assert_eq!(store.offer(realm, "", "pw1", &key, None), SaveOffer::Nothing);
        assert_eq!(store.offer(realm, "ada", "", &key, None), SaveOffer::Nothing);
        assert!(store.update_password(id, "pw2", &key, Timestamp::now()));
        assert_eq!(store.matching(realm, None)[0].password(&key).as_deref(), Some("pw2"));
        store.never("https://never.example.com/");
        assert_eq!(store.offer("https://never.example.com/", "ada", "x", &key, None), SaveOffer::Nothing);
        let json = serde_json::to_string(&store).unwrap();
        assert!(json.contains("neverSave") && !json.contains("pw2"));
        assert!(store.forget_never("https://never.example.com/"));
        // A file from before neverSave still reads.
        let old: LoginStore = serde_json::from_str(r#"{"logins":[]}"#).unwrap();
        assert!(old.never_save.is_empty());
    }

    #[test]
    fn own_entries_are_sealed_to_their_site_and_user() {
        let key = LoginKey::from_secret("ebrowser").unwrap();
        let a = encrypt_v20(b"same", &key, "https://a.example/", "ada").unwrap();
        let b = encrypt_v20(b"same", &key, "https://a.example/", "ada").unwrap();
        // A fresh nonce each time: equal passwords don't give equal blobs.
        assert_ne!(a, b);
        assert_eq!(decrypt_v20(&a, &key, "https://a.example/", "ada").as_deref(), Some(&b"same"[..]));
        // Moved to another site or user, or changed: refused.
        assert_eq!(decrypt_v20(&a, &key, "https://evil.example/", "ada"), None);
        assert_eq!(decrypt_v20(&a, &key, "https://a.example/", "bob"), None);
        let mut changed = a.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert_eq!(decrypt_v20(&changed, &key, "https://a.example/", "ada"), None);
        assert_eq!(decrypt_v20(&a, &LoginKey::from_secret("other").unwrap(), "https://a.example/", "ada"), None);
    }

    #[test]
    fn moves_old_entries_to_v20() {
        let key = LoginKey::from_secret("ebrowser").unwrap();
        let old = BASE64.encode(encrypt_v10(b"legacy", &chromium_key("ebrowser").unwrap()).unwrap());
        let mut store: LoginStore = serde_json::from_value(serde_json::json!({"logins": [{
            "id": "11111111-1111-1111-1111-111111111111", "originURL": "https://x.example/", "signonRealm": "https://x.example/",
            "username": "u", "encryptedPassword": old, "dateCreated": "2026-01-01T00:00:00Z"}]})).unwrap();
        assert_eq!(store.logins[0].password(&key).as_deref(), Some("legacy"));
        assert_eq!(store.migrate(&key), 1);
        assert!(BASE64.decode(&store.logins[0].encrypted_password).unwrap().starts_with(b"v20"));
        assert_eq!(store.logins[0].password(&key).as_deref(), Some("legacy"));
        assert_eq!(store.migrate(&key), 0);
    }

    #[test]
    fn realms_keep_only_unusual_ports() {
        assert_eq!(realm("HTTPS", "Example.COM", None), "https://example.com/");
        assert_eq!(realm("https", "::1", Some(8443)), "https://[::1]:8443/");
        assert_eq!(realm("https", "example.com", Some(443)), "https://example.com/");
        assert_eq!(realm("https", "example.com", None), "https://example.com/");
        assert_eq!(realm("http", "localhost", Some(3000)), "http://localhost:3000/");
    }

    #[test]
    fn a_login_keeps_its_page_without_query_fragment_or_credentials() {
        assert_eq!(page_address("https://id.example/login?session=abc&code=123#token=xyz"), "https://id.example/login");
        assert_eq!(page_address("https://ada:pw@id.example:8443/a/b"), "https://id.example:8443/a/b");
        assert_eq!(page_address("not a url?x=1"), "not a url");
        // An entry written before: its full address is cut down when read.
        let mut v = serde_json::to_value(SavedLogin {
            id: Id::new(),
            origin_url: String::new(),
            signon_realm: "https://id.example/".into(),
            username: "ada".into(),
            username_element: String::new(),
            password_element: String::new(),
            encrypted_password: String::new(),
            date_created: Timestamp::now(),
            source: None,
            profile: None,
        })
        .unwrap();
        v["originURL"] = "https://id.example/login?code=1".into();
        let l: SavedLogin = serde_json::from_value(v).unwrap();
        assert_eq!(l.origin_url, "https://id.example/login");
    }
}