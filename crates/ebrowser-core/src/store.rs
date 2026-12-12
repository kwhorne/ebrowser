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
    write_atomically(path, value, 0o644)
}

/// `save` for a file only its owner may read (logins.json): the file is made 0600, so no copy of
/// it is ever readable by others, the temporary one included.
pub fn save_private<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    write_atomically(path, value, 0o600)
}

/// Written to a temporary file of its own beside `path` (two saves never share one), flushed to
/// disk, then renamed over it.
fn write_atomically<T: Serialize>(path: &Path, value: &T, mode: u32) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = to_cra_json(value).map_err(io::Error::other)?;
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
