//! Where a download goes and what the window says about it. WebKit names the file from the
//! response; it goes into the Downloads folder under that name, made safe, and numbered as
//! Chromium numbers it when the name is taken: "report.pdf", "report (1).pdf".

use std::path::{Path, PathBuf};

/// A suggested name made safe for one file in one folder: no path, no hidden file, no
/// characters Finder can't show.
pub fn safe_file_name(suggested: &str) -> String {
    let last = suggested.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last.chars().map(|c| if c == ':' || c.is_control() { '-' } else { c }).collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    if trimmed.is_empty() { "download".into() } else { trimmed.chars().take(200).collect() }
}

/// "name.ext" split where Chromium numbers it: before the extension, a ".tar.gz" kept whole.
fn split_extension(name: &str) -> (&str, &str) {
    for double in [".tar.gz", ".tar.bz2", ".tar.xz"] {
        if name.len() > double.len() && name.to_lowercase().ends_with(double) {
            let at = name.len() - double.len();
            return (&name[..at], &name[at..]);
        }
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// The first of "name", "name (1)", "name (2)"… in `folder` that `exists` says is free.
pub fn unique_path(folder: &Path, name: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let first = folder.join(name);
    if !exists(&first) {
        return first;
    }
    let (stem, ext) = split_extension(name);
    (1..10_000).map(|n| folder.join(format!("{stem} ({n}){ext}"))).find(|p| !exists(p)).unwrap_or(first)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadState {
    InProgress,
    Complete,
    Failed,
    Cancelled,
}

/// What the toast says while a file comes in and after.
pub fn toast_text(name: &str, state: DownloadState, fraction: Option<f64>) -> String {
    match state {
        DownloadState::InProgress => match fraction.filter(|f| f.is_finite() && *f > 0.0) {
            Some(f) => format!("Downloading “{name}” – {} %", (f * 100.0).floor().min(99.0) as u32),
            None => format!("Downloading “{name}”…"),
        },
        DownloadState::Complete => format!("Downloaded “{name}” – Show in Finder"),
        DownloadState::Failed => format!("“{name}” couldn’t be downloaded"),
        DownloadState::Cancelled => format!("Download of “{name}” stopped"),
    }
}

/// A response WebKit is to save rather than show: one marked as an attachment, or one it can't show.
pub fn saves(content_disposition: Option<&str>, can_show: bool) -> bool {
    content_disposition.is_some_and(|d| d.trim().to_lowercase().starts_with("attachment")) || !can_show
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_file_name("report.pdf"), "report.pdf");
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("a\\b.txt"), "b.txt");
        assert_eq!(safe_file_name(".hidden"), "hidden");
        assert_eq!(safe_file_name("  "), "download");
        assert_eq!(safe_file_name("x:y\n.txt"), "x-y-.txt");
    }

    #[test]
    fn a_taken_name_is_numbered_before_its_extension() {
        let taken: HashSet<PathBuf> = ["/d/report.pdf", "/d/report (1).pdf", "/d/a.tar.gz", "/d/README"].iter().map(PathBuf::from).collect();
        let exists = |p: &Path| taken.contains(p);
        let folder = Path::new("/d");
        assert_eq!(unique_path(folder, "new.pdf", exists), PathBuf::from("/d/new.pdf"));
        assert_eq!(unique_path(folder, "report.pdf", exists), PathBuf::from("/d/report (2).pdf"));
        assert_eq!(unique_path(folder, "a.tar.gz", exists), PathBuf::from("/d/a (1).tar.gz"));
        assert_eq!(unique_path(folder, "README", exists), PathBuf::from("/d/README (1)"));
    }

    #[test]
    fn the_toast_follows_the_download() {
        assert_eq!(toast_text("a.zip", DownloadState::InProgress, None), "Downloading “a.zip”…");
        assert_eq!(toast_text("a.zip", DownloadState::InProgress, Some(0.426)), "Downloading “a.zip” – 42 %");
        assert_eq!(toast_text("a.zip", DownloadState::InProgress, Some(1.0)), "Downloading “a.zip” – 99 %");
        assert_eq!(toast_text("a.zip", DownloadState::Complete, None), "Downloaded “a.zip” – Show in Finder");
    }

    #[test]
    fn attachments_and_what_webkit_cant_show_are_saved() {
        assert!(saves(Some("attachment; filename=a.pdf"), true));
        assert!(saves(Some(" Attachment"), true));
        assert!(!saves(Some("inline"), true));
        assert!(!saves(None, true));
        assert!(saves(None, false));
    }
}
