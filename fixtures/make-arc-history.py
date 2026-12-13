"""Writes a made-up Arc History database under fixtures/cra/arc/User Data/Default, or under the
"User Data" folder given: Chromium's urls table, with typed and visited pages, one hidden, one
not on the web and one with a password in its address, which an import leaves out.
Run: python3 -I fixtures/make-arc-history.py [<User Data>]"""
import os, sqlite3, sys

here = os.path.dirname(os.path.abspath(__file__))
user_data = sys.argv[1] if len(sys.argv) > 1 else os.path.join(here, "cra/arc/User Data")

# Chromium time: microseconds since 1601. 13410000000000000 is 2025-12-12 08:00 UTC.
T = 13410000000000000
DAY = 86400 * 1000000
rows = [
    # url, title, visit_count, typed_count, last_visit_time, hidden
    ("https://arc-typed.example.com/", "Typed Often", 40, 12, T, 0),
    ("https://arc-typed.example.com/reports/q4", "Q4 Report", 5, 0, T - DAY, 0),
    ("https://news.example.org/story", "A Story", 2, 0, T - 2 * DAY, 0),
    ("https://redirect.example.net/hop", "", 1, 0, T - DAY, 1),
    ("chrome://settings/", "Settings", 3, 0, T - DAY, 0),
    ("https://user:secret@creds.example/", "With a password", 1, 0, T - DAY, 0),
]

path = os.path.join(user_data, "Default", "History")
os.makedirs(os.path.dirname(path), exist_ok=True)
for suffix in ("", "-wal", "-journal"):
    if os.path.exists(path + suffix):
        os.remove(path + suffix)
db = sqlite3.connect(path)
db.executescript("""
CREATE TABLE meta(key LONGVARCHAR NOT NULL UNIQUE PRIMARY KEY, value LONGVARCHAR);
INSERT INTO meta VALUES ('version', '69');
CREATE TABLE urls(id INTEGER PRIMARY KEY AUTOINCREMENT, url LONGVARCHAR, title LONGVARCHAR,
  visit_count INTEGER DEFAULT 0 NOT NULL, typed_count INTEGER DEFAULT 0 NOT NULL,
  last_visit_time INTEGER NOT NULL, hidden INTEGER DEFAULT 0 NOT NULL);
""")
db.executemany("INSERT INTO urls(url, title, visit_count, typed_count, last_visit_time, hidden) VALUES (?,?,?,?,?,?)", rows)
db.commit()
db.close()
print("ok")
