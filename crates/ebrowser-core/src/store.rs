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
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Loaded::Fresh(fresh())),
        Err(e) => return Err(e),
    };
    match serde_json::from_str(&text) {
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
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = to_cra_json(value).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SidebarDocument;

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
