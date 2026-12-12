//! A data-folder file on disk (Cra's `JSONStore`): written whole to a temporary file and moved
//! into place, so a crash never leaves half a file. A file that can't be read is set aside, never
//! overwritten, and the app starts from what `fresh` makes.

use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::codec::{Timestamp, to_cra_json};

/// What loading found.
#[derive(Debug)]
pub enum Loaded<T> {
    Read(T),
    /// No file yet.
    Fresh(T),
    /// The file couldn't be read; it was moved to the path given.
    SetAside(T, PathBuf),
}

impl<T> Loaded<T> {
    pub fn into_value(self) -> T {
        match self {
            Loaded::Read(v) | Loaded::Fresh(v) | Loaded::SetAside(v, _) => v,
        }
    }
}

pub fn load<T: DeserializeOwned>(path: &Path, fresh: impl FnOnce() -> T) -> io::Result<Loaded<T>> {
    // Bytes, so a file that isn't UTF-8 is set aside like any other unreadable one.
    let bytes = match std::fs::read(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Loaded::Fresh(fresh())),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice(&bytes) {
        Ok(v) => Ok(Loaded::Read(v)),
        Err(_) => {
            let stamp = Timestamp::now().to_string().replace(':', "-");
            let aside = path.with_extension(format!("corrupt-{stamp}.json"));
            std::fs::rename(path, &aside)?;
            Ok(Loaded::SetAside(fresh(), aside))
        }
    }
}

pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    write_atomically(path, &to_cra_json(value).map_err(io::Error::other)?, 0o644)
}

/// `save` in two halves: the file's text, made where the value is (the app's main thread), and
/// `save_text`, which writes it and may run elsewhere.
pub fn text_of<T: Serialize>(value: &T) -> io::Result<String> {
    to_cra_json(value).map_err(io::Error::other)
}

pub fn save_text(path: &Path, text: &str) -> io::Result<()> {
    write_atomically(path, text, 0o644)
}

/// `save` for a file only its owner may read (logins.json): the file is made 0600, so no copy of
/// it is ever readable by others, the temporary one included.
pub fn save_private<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    write_atomically(path, &to_cra_json(value).map_err(io::Error::other)?, 0o600)
}

/// Removes the temporary files a write left in `dir` when the process ended in the middle of it
/// (`.name.<id>.tmp`). Only at startup, before anything is saved: a write in progress has one too.
pub fn remove_leftovers(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with('.') && name.ends_with(".tmp") && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Written to a temporary file of its own beside `path` (two saves never share one), flushed to
/// disk, then renamed over it.
fn write_atomically(path: &Path, text: &str, mode: u32) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", crate::Id::new()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SidebarDocument;

    #[test]
    fn leftovers_go_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("ebrowser-store-{}", crate::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [".windows.json.1234.tmp", "windows.json", ".hidden", "notes.tmp"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        remove_leftovers(&dir);
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [".hidden", "notes.tmp", "windows.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_files_are_never_readable_by_others() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ebrowser-store-{}", crate::Id::new()));
        let path = dir.join("logins.json");
        save_private(&path, &serde_json::json!({"a": 1})).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // No temporary file is left behind.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(matches!(load(&path, || serde_json::json!({})).unwrap(), Loaded::SetAside(..)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saves_loads_and_sets_aside() {
        let dir = std::env::temp_dir().join(format!("ebrowser-store-{}", crate::Id::new()));
        let path = dir.join("sidebar.json");
        assert!(matches!(load(&path, SidebarDocument::fresh).unwrap(), Loaded::Fresh(_)));
        let doc = SidebarDocument::fresh();
        save(&path, &doc).unwrap();
        match load(&path, SidebarDocument::fresh).unwrap() {
            Loaded::Read(read) => assert_eq!(read, doc),
            other => panic!("{other:?}"),
        }
        std::fs::write(&path, "{ not json").unwrap();
        match load(&path, SidebarDocument::fresh).unwrap() {
            Loaded::SetAside(_, aside) => {
                assert!(!path.exists());
                assert_eq!(std::fs::read_to_string(aside).unwrap(), "{ not json");
            }
            other => panic!("{other:?}"),
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
