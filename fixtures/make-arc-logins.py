"""Writes the made-up Arc Login Data under fixtures/cra/arc/User Data, as Chromium on macOS stores
it: each password `v10` + AES-128-CBC (IV of 16 spaces) under PBKDF2-HMAC-SHA1(secret, "saltysalt",
1003). The Keychain secret is "fixture-arc-secret". Run: python3 -I fixtures/make-arc-logins.py"""
import hashlib, os, sqlite3, subprocess, sys

SECRET = b"fixture-arc-secret"
key = hashlib.pbkdf2_hmac("sha1", SECRET, b"saltysalt", 1003, 16)
here = os.path.dirname(os.path.abspath(__file__))

def v10(plain, k=key):
    out = subprocess.run(["openssl", "enc", "-aes-128-cbc", "-K", k.hex(), "-iv", "20" * 16],
                         input=plain.encode(), capture_output=True, check=True).stdout
    return b"v10" + out

def write(profile, rows):
    path = os.path.join(here, "cra/arc/User Data", profile, "Login Data")
    if os.path.exists(path):
        os.remove(path)
    db = sqlite3.connect(path)
    db.execute("""CREATE TABLE logins (origin_url VARCHAR NOT NULL, action_url VARCHAR, username_element VARCHAR,
        username_value VARCHAR, password_element VARCHAR, password_value BLOB, submit_element VARCHAR,
        signon_realm VARCHAR NOT NULL, date_created INTEGER NOT NULL, blacklisted_by_user INTEGER NOT NULL,
        scheme INTEGER NOT NULL, password_type INTEGER, times_used INTEGER, date_last_used INTEGER)""")
    for r in rows:
        db.execute("INSERT INTO logins VALUES (?,?,?,?,?,?,'',?,?,?,0,0,0,0)", r)
    db.commit()
    db.close()

# Chromium time: microseconds since 1601. 13400000000000000 is 2025-08-23.
write("Default", [
    ("https://example.com/login", "https://example.com/session", "email", "ada@example.com", "password",
     v10("correct horse"), "https://example.com/", 13400000000000000, 0),
    ("https://accounts.example.org/", "", "user", "ada", "pass", v10("battery staple"),
     "https://accounts.example.org/", 13400000000000001, 0),
    # Never save for this site: left out.
    ("https://never.example.com/", "", "", "", "", b"", "https://never.example.com/", 13400000000000002, 1),
    # Encrypted under another key: left out.
    ("https://other.example.com/", "", "u", "x", "p", v10("nope", hashlib.pbkdf2_hmac("sha1", b"other", b"saltysalt", 1003, 16)),
     "https://other.example.com/", 13400000000000003, 0),
])
write("Profile 2", [
    ("https://work.example.com/", "", "login", "ada.work", "pw", v10("work secret"),
     "https://work.example.com/", 13400000000000004, 0),
    # The same site and user as in Default: one login after an import.
    ("https://example.com/", "", "email", "ada@example.com", "password", v10("correct horse"),
     "https://example.com/", 13400000000000005, 0),
])
print("ok")
