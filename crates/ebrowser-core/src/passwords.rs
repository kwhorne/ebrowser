//! Saved passwords, after Cra's CredentialImport: logins read from a Chromium browser's Login Data
//! (Arc's, decrypted with its "Arc Safe Storage" Keychain secret) and kept in ebrowser's own
//! logins.json, each password encrypted the way Chromium does on macOS (`v10`, AES-128-CBC under
//! PBKDF2-SHA1 of ebrowser's own Keychain secret). The app gets the secrets from the Keychain;
//! nothing here touches it.

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use crate::{Id, Timestamp};

// MARK: - Chromium crypto (CommonCrypto)

mod cc {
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
    pub const ENCRYPT: u32 = 0;
    pub const DECRYPT: u32 = 1;
    pub const AES: u32 = 0;
    pub const PKCS7_PADDING: u32 = 1;
}

pub type Key = [u8; 16];

/// Chromium's key on macOS: PBKDF2-HMAC-SHA1 of the Keychain secret, salt "saltysalt", 1003 rounds.
pub fn chromium_key(secret: &str) -> Key {
    let mut key = [0u8; 16];
    let salt = b"saltysalt";
    unsafe {
        cc::CCKeyDerivationPBKDF(
            cc::PBKDF2,
            secret.as_ptr().cast(),
            secret.len(),
            salt.as_ptr(),
            salt.len(),
            cc::PRF_HMAC_SHA1,
            1003,
            key.as_mut_ptr(),
            key.len(),
        );
    }
    key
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

/// `v10` + AES-128-CBC, as Chromium on macOS stores a password.
pub fn encrypt_v10(plain: &[u8], key: &Key) -> Vec<u8> {
    let mut out = b"v10".to_vec();
    out.extend(crypt(cc::ENCRYPT, plain, key).unwrap_or_default());
    out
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
    let mut out: Vec<PathBuf> = std::fs::read_dir(user_data)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            (name == "Default" || name.starts_with("Profile ")) && p.join("Login Data").is_file()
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
    let profiles = chromium_profiles(user_data);
    if profiles.is_empty() {
        return Err(ReadError::NotFound);
    }
    let mut out = Vec::new();
    for profile in profiles {
        out.extend(read_login_data(&profile.join("Login Data"), key)?);
    }
    Ok(out)
}

fn read_login_data(db: &Path, key: &Key) -> Result<Vec<PlainLogin>, ReadError> {
    let copy = std::env::temp_dir().join(format!("ebrowser-import-{}", Id::new()));
    std::fs::create_dir_all(&copy).map_err(|e| ReadError::Unreadable(e.to_string()))?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(copy.clone());
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let from = PathBuf::from(format!("{}{suffix}", db.display()));
        if from.is_file() {
            std::fs::copy(&from, copy.join(format!("Login Data{suffix}"))).map_err(|e| ReadError::Unreadable(e.to_string()))?;
        }
    }
    let conn = rusqlite::Connection::open(copy.join("Login Data")).map_err(|e| ReadError::Unreadable(e.to_string()))?;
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

/// The realm a page's logins are kept under: "https://example.com/", with a port when it isn't
/// the scheme's own.
pub fn realm(scheme: &str, host: &str, port: Option<u16>) -> String {
    let default = match scheme {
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
    #[serde(rename = "originURL")]
    pub origin_url: String,
    pub signon_realm: String,
    pub username: String,
    #[serde(default)]
    pub username_element: String,
    #[serde(default)]
    pub password_element: String,
    /// Base64 of the `v10` blob.
    pub encrypted_password: String,
    pub date_created: Timestamp,
    /// Where it came from: "Arc", or none when saved in ebrowser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl SavedLogin {
    pub fn password(&self, key: &Key) -> Option<String> {
        let blob = BASE64.decode(&self.encrypted_password).ok()?;
        decrypt_v10(&blob, key).and_then(|p| String::from_utf8(p).ok())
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
}

fn chromium_time(micros: i64) -> Timestamp {
    const EPOCH_DELTA: i64 = 11_644_473_600;
    chrono::DateTime::from_timestamp(micros / 1_000_000 - EPOCH_DELTA, 0).map(Timestamp::from).unwrap_or_else(Timestamp::now)
}

impl LoginStore {
    /// Adds what isn't saved yet, by site and user; a login already there wins, as in Cra.
    pub fn import(&mut self, logins: &[PlainLogin], key: &Key, source: &str) -> LoginImport {
        let mut result = LoginImport::default();
        for l in logins {
            if self.logins.iter().any(|s| s.signon_realm == l.signon_realm && s.username == l.username) {
                result.kept += 1;
                continue;
            }
            self.logins.push(SavedLogin {
                id: Id::new(),
                origin_url: l.origin_url.clone(),
                signon_realm: l.signon_realm.clone(),
                username: l.username.clone(),
                username_element: l.username_element.clone(),
                password_element: l.password_element.clone(),
                encrypted_password: BASE64.encode(encrypt_v10(l.password.as_bytes(), key)),
                date_created: chromium_time(l.created),
                source: Some(source.to_string()),
            });
            result.added += 1;
        }
        self.logins.sort_by(|a, b| a.site().cmp(&b.site()).then(a.username.cmp(&b.username)));
        result
    }

    /// The logins for a page's realm, most recent first.
    pub fn matching(&self, realm: &str) -> Vec<&SavedLogin> {
        let mut out: Vec<&SavedLogin> = self.logins.iter().filter(|l| l.signon_realm == realm).collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.date_created));
        out
    }

    /// After a sign-in to `realm` with this user and password: what to offer.
    pub fn offer(&self, realm: &str, username: &str, password: &str, key: &Key) -> SaveOffer {
        if password.is_empty() || self.never_save.iter().any(|r| r == realm) {
            return SaveOffer::Nothing;
        }
        let same_site: Vec<&SavedLogin> = self.logins.iter().filter(|l| l.signon_realm == realm).collect();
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

    /// Saves a login typed into a page.
    pub fn save(&mut self, realm: &str, origin_url: &str, username: &str, password: &str, key: &Key, now: Timestamp) -> Id {
        let id = Id::new();
        self.logins.push(SavedLogin {
            id,
            origin_url: origin_url.to_string(),
            signon_realm: realm.to_string(),
            username: username.to_string(),
            username_element: String::new(),
            password_element: String::new(),
            encrypted_password: BASE64.encode(encrypt_v10(password.as_bytes(), key)),
            date_created: now,
            source: None,
        });
        self.never_save.retain(|r| r != realm);
        self.logins.sort_by(|a, b| a.site().cmp(&b.site()).then(a.username.cmp(&b.username)));
        id
    }

    pub fn update_password(&mut self, id: Id, password: &str, key: &Key, now: Timestamp) -> bool {
        let Some(l) = self.logins.iter_mut().find(|l| l.id == id) else { return false };
        l.encrypted_password = BASE64.encode(encrypt_v10(password.as_bytes(), key));
        l.date_created = now;
        true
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

/// Saves logins.json readable by its owner only.
pub fn save_store(path: &Path, store: &LoginStore) -> std::io::Result<()> {
    crate::store::save(path, store)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Which login to fill on a page: the one whose user is already typed, else the most recent.
pub fn pick<'a>(logins: &[&'a SavedLogin], typed_user: &str) -> Option<&'a SavedLogin> {
    let typed = typed_user.trim();
    if !typed.is_empty() {
        if let Some(l) = logins.iter().find(|l| l.username.eq_ignore_ascii_case(typed)) {
            return Some(l);
        }
    }
    logins.first().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user_data() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cra/arc/User Data")
    }

    #[test]
    fn derives_chromiums_key() {
        // python3: hashlib.pbkdf2_hmac("sha1", b"peanuts", b"saltysalt", 1003, 16).hex()
        let key = chromium_key("peanuts");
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
        let key = chromium_key("one");
        let blob = encrypt_v10(b"hunter2", &key);
        assert!(blob.starts_with(b"v10"));
        assert_eq!(decrypt_v10(&blob, &key).as_deref(), Some(&b"hunter2"[..]));
        let other = chromium_key("two");
        assert_ne!(decrypt_v10(&blob, &other).as_deref(), Some(&b"hunter2"[..]));
        assert_eq!(decrypt_v10(b"v11abc", &key), None);
    }

    #[test]
    fn reads_arcs_logins_from_every_profile() {
        let key = chromium_key("fixture-arc-secret");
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
        let arc = chromium_key("fixture-arc-secret");
        let ours = chromium_key("ebrowser");
        let logins = read_chromium_logins(&user_data(), &arc).unwrap();
        let mut store = LoginStore::default();
        assert_eq!(store.import(&logins, &ours, "Arc"), LoginImport { added: 3, kept: 1 });
        assert_eq!(store.import(&logins, &ours, "Arc"), LoginImport { added: 0, kept: 4 });
        let saved = store.matching("https://example.com/");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].password(&ours).as_deref(), Some("correct horse"));
        assert!(!saved[0].encrypted_password.contains("correct"));
        assert_eq!(pick(&saved, "").map(|l| l.username.as_str()), Some("ada@example.com"));
        assert_eq!(saved[0].site(), "example.com");
        // A file holds no clear password.
        let json = serde_json::to_string(&store).unwrap();
        assert!(!json.contains("correct horse") && !json.contains("work secret"));
    }

    #[test]
    fn offers_to_save_update_or_nothing() {
        let key = chromium_key("ebrowser");
        let realm = "https://example.com/";
        let mut store = LoginStore::default();
        assert_eq!(store.offer(realm, "ada", "pw1", &key), SaveOffer::Save);
        let id = store.save(realm, "https://example.com/login", "ada", "pw1", &key, Timestamp::now());
        assert_eq!(store.offer(realm, "ada", "pw1", &key), SaveOffer::Nothing);
        assert_eq!(store.offer(realm, "ada", "pw2", &key), SaveOffer::Update(id));
        assert_eq!(store.offer(realm, "bob", "pw1", &key), SaveOffer::Save);
        // A password-only second step with the saved password.
        assert_eq!(store.offer(realm, "", "pw1", &key), SaveOffer::Nothing);
        assert_eq!(store.offer(realm, "ada", "", &key), SaveOffer::Nothing);
        assert!(store.update_password(id, "pw2", &key, Timestamp::now()));
        assert_eq!(store.matching(realm)[0].password(&key).as_deref(), Some("pw2"));
        store.never("https://never.example.com/");
        assert_eq!(store.offer("https://never.example.com/", "ada", "x", &key), SaveOffer::Nothing);
        let json = serde_json::to_string(&store).unwrap();
        assert!(json.contains("neverSave") && !json.contains("pw2"));
        assert!(store.forget_never("https://never.example.com/"));
        // A file from before neverSave still reads.
        let old: LoginStore = serde_json::from_str(r#"{"logins":[]}"#).unwrap();
        assert!(old.never_save.is_empty());
    }

    #[test]
    fn realms_keep_only_unusual_ports() {
        assert_eq!(realm("https", "example.com", Some(443)), "https://example.com/");
        assert_eq!(realm("https", "example.com", None), "https://example.com/");
        assert_eq!(realm("http", "localhost", Some(3000)), "http://localhost:3000/");
    }
}
