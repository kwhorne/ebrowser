"""Writes a made-up Arc Cookies database (version 24) under fixtures/cra/arc/User Data/Default, or
under the "User Data" folder given, as Chromium on macOS stores it: each value SHA-256(host) +
value, then `v10` + AES-128-CBC under the "fixture-arc-secret" key, as make-arc-logins.py.
The cookies are for 127.0.0.1, so the app can be tried against a local server.
Run: python3 -I fixtures/make-arc-cookies.py [<User Data>]"""
import hashlib, os, sqlite3, subprocess, sys

SECRET = b"fixture-arc-secret"
key = hashlib.pbkdf2_hmac("sha1", SECRET, b"saltysalt", 1003, 16)
here = os.path.dirname(os.path.abspath(__file__))
user_data = sys.argv[1] if len(sys.argv) > 1 else os.path.join(here, "cra/arc/User Data")

def v10(host, value):
    plain = hashlib.sha256(host.encode()).digest() + value.encode()
    out = subprocess.run(["openssl", "enc", "-aes-128-cbc", "-K", key.hex(), "-iv", "20" * 16],
                         input=plain, capture_output=True, check=True).stdout
    return b"v10" + out

# Chromium time: microseconds since 1601. 16000000000000000 is in 2108; 13000000000000000 in 2012.
LATER, PAST = 16000000000000000, 13000000000000000
rows = [
    # host, name, value, expires, secure, httponly, samesite, top_frame_site_key
    ("127.0.0.1", "visible", "from-arc", LATER, 0, 0, 1, ""),
    ("127.0.0.1", "signed_in", "s3ss10n-from-arc", LATER, 0, 1, 1, ""),
    ("127.0.0.1", "secure_only", "https-only", LATER, 1, 0, 1, ""),
    ("127.0.0.1", "for_now", "session", 0, 0, 0, -1, ""),
    ("127.0.0.1", "expired", "gone", PAST, 0, 0, 1, ""),
    ("127.0.0.1", "partitioned", "chips", LATER, 0, 0, 0, "https://other.example"),
    (".example.com", "domain_wide", "everywhere", LATER, 1, 1, 2, ""),
]

path = os.path.join(user_data, "Default", "Cookies")
os.makedirs(os.path.dirname(path), exist_ok=True)
for suffix in ("", "-wal", "-journal"):
    if os.path.exists(path + suffix):
        os.remove(path + suffix)
db = sqlite3.connect(path)
db.executescript("""
CREATE TABLE meta(key LONGVARCHAR NOT NULL UNIQUE PRIMARY KEY, value LONGVARCHAR);
CREATE TABLE cookies(creation_utc INTEGER NOT NULL, host_key TEXT NOT NULL, top_frame_site_key TEXT NOT NULL,
  name TEXT NOT NULL, value TEXT NOT NULL, encrypted_value BLOB NOT NULL, path TEXT NOT NULL,
  expires_utc INTEGER NOT NULL, is_secure INTEGER NOT NULL, is_httponly INTEGER NOT NULL,
  last_access_utc INTEGER NOT NULL, has_expires INTEGER NOT NULL, is_persistent INTEGER NOT NULL,
  priority INTEGER NOT NULL, samesite INTEGER NOT NULL, source_scheme INTEGER NOT NULL,
  source_port INTEGER NOT NULL, last_update_utc INTEGER NOT NULL, source_type INTEGER NOT NULL,
  has_cross_site_ancestor INTEGER NOT NULL);
INSERT INTO meta VALUES ('version', '24');
""")
for host, name, value, expires, secure, httponly, samesite, top in rows:
    db.execute("INSERT INTO cookies VALUES (13400000000000000,?,?,?,'',?,'/',?,?,?,13400000000000000,?,?,1,?,1,80,13400000000000000,0,0)",
               (host, top, name, v10(host, value), expires, secure, httponly, int(expires > 0), int(expires > 0), samesite))
db.commit()
db.close()
print("ok")
