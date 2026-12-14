//! Downloads (Cra's WebKitBrowser, "Downloads"): a response marked as an attachment, or one WebKit
//! can't show, is saved into the Downloads folder under its own name, numbered when the name is
//! taken. Arc's toast at the bottom of the page says how far it has come and, when it is done,
//! shows the file in Finder on a click. The file is quarantined as a web download, so macOS
//! checks it before it opens, and marked with where it came from (kMDItemWhereFroms, as Chromium
//! marks it). Finished downloads are kept in downloads.json (Cra's DownloadHistory) for Library ▸
//! Downloads, which lists this session's running, failed and cancelled ones too.

use std::path::PathBuf;

use block2::RcBlock;
use ebrowser_core::codec::{Id, Timestamp};
use ebrowser_core::downloads::{self, Action, DownloadState, Entry, Listed, Live};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, Message, msg_send, sel};
use objc2_app_kit::{NSPasteboardWriting, NSWorkspace};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSFileManager, NSProgress, NSPropertyListSerialization, NSString, NSURL, NSURLResponse};
use objc2_web_kit::WKDownload;

use crate::AppDelegate;
use crate::library::ToastAction;

pub struct Download {
    pub id: u64,
    pub download: Retained<WKDownload>,
    pub name: String,
    pub path: PathBuf,
    pub source: String,
    /// The page it was downloaded from.
    pub page: String,
    /// The profile it came in ("Default", or a profile's id).
    pub profile: String,
    pub started: Timestamp,
    pub state: DownloadState,
}

/// The extended attribute Finder's "Where from" reads: a binary plist of addresses.
const WHERE_FROMS: &std::ffi::CStr = c"com.apple.metadata:kMDItemWhereFroms";

fn file_url(path: &str) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(path))
}

/// Where files go: the Downloads folder in the home folder.
pub fn downloads_folder() -> PathBuf {
    PathBuf::from(crate::home_directory()).join("Downloads")
}

impl AppDelegate {
    pub(crate) fn adopt_download(&self, download: &WKDownload) {
        unsafe { download.setDelegate(Some(ProtocolObject::from_ref(self))) };
    }

    pub(crate) fn download_destination(&self, download: &WKDownload, response: &NSURLResponse, suggested: &NSString, done: RcBlock<dyn Fn(*mut NSURL)>) {
        let folder = downloads_folder();
        if std::fs::create_dir_all(&folder).is_err() {
            return done.call((std::ptr::null_mut(),));
        }
        let name = downloads::safe_file_name(&suggested.to_string());
        let path = downloads::unique_path(&folder, &name, |p| p.exists());
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
        let source = response.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
        // The page shown when it started: the history's current item, since the view's own address
        // is already the download's while the navigation that became it is under way.
        let page = unsafe { download.webView() }
            .and_then(|w| unsafe { w.backForwardList().currentItem() }.map(|i| unsafe { i.URL() }))
            .and_then(|u| u.absoluteString())
            .map(|s| s.to_string())
            .filter(|p| *p != source)
            .unwrap_or_default();
        let profile = unsafe { download.webView() }
            .and_then(|w| self.profile_of_page(&w))
            .map_or_else(|| ebrowser_core::library::DEFAULT_PROFILE_KEY.to_string(), |id| id.to_string());
        let id = self.ivars().next_download.get() + 1;
        self.ivars().next_download.set(id);
        self.ivars().downloads.borrow_mut().push(Download {
            id,
            download: download.retain(),
            name: name.clone(),
            path: path.clone(),
            source,
            page,
            profile,
            started: Timestamp::now(),
            state: DownloadState::InProgress,
        });
        self.downloads_changed();
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        done.call((Retained::as_ptr(&url) as *mut NSURL,));
        self.show_download_toast(id);
        self.schedule_download_tick();
    }

    fn progress_of(download: &WKDownload) -> Option<f64> {
        let progress: Option<Retained<NSProgress>> = unsafe { msg_send![download, progress] };
        progress.map(|p| p.fractionCompleted())
    }

    /// Bytes received and expected (0 while unknown).
    fn bytes_of(download: &WKDownload) -> (i64, i64) {
        let progress: Option<Retained<NSProgress>> = unsafe { msg_send![download, progress] };
        progress.map_or((0, 0), |p| (p.completedUnitCount(), p.totalUnitCount().max(0)))
    }

    fn show_download_toast(&self, id: u64) {
        let (text, action) = {
            let list = self.ivars().downloads.borrow();
            let Some(d) = list.iter().find(|d| d.id == id) else { return };
            let fraction = if d.state == DownloadState::InProgress { Self::progress_of(&d.download) } else { None };
            let action = (d.state == DownloadState::Complete).then_some(ToastAction::RevealDownload(id));
            (downloads::toast_text(&d.name, d.state, fraction), action)
        };
        self.show_toast(&text, action);
    }

    fn schedule_download_tick(&self) {
        let _: () = unsafe { msg_send![self, performSelector: sel!(downloadTick:), withObject: None::<&AnyObject>, afterDelay: 0.5f64] };
    }

    /// While a file comes in, its toast counts up; the newest download has the toast.
    pub(crate) fn download_tick(&self) {
        let newest = self.ivars().downloads.borrow().iter().rev().find(|d| d.state == DownloadState::InProgress).map(|d| d.id);
        if let Some(id) = newest {
            self.show_download_toast(id);
            self.schedule_download_tick();
            self.downloads_changed();
        }
    }

    /// Library ▸ Downloads again, when it shows.
    fn downloads_changed(&self) {
        if self.library_page() == Some(ebrowser_core::library::LibraryPage::Downloads) {
            self.reload_library();
        }
    }

    pub(crate) fn save_downloads(&self) {
        crate::save_file(&crate::data_folder().join("downloads.json"), &*self.ivars().download_entries.borrow());
        self.downloads_changed();
    }

    /// This session's downloads that have no entry: running, failed or cancelled.
    pub(crate) fn live_downloads(&self) -> Vec<Live> {
        self.ivars()
            .downloads
            .borrow()
            .iter()
            .map(|d| {
                let (received, total) = if d.state == DownloadState::InProgress { Self::bytes_of(&d.download) } else { (0, 0) };
                Live { id: d.id, name: d.name.clone(), path: d.path.to_string_lossy().into_owned(), started: d.started, received, total, state: d.state, profile: Some(d.profile.clone()) }
            })
            .collect()
    }

    /// Library ▸ Downloads' rows for `query`.
    pub(crate) fn listed_downloads(&self, query: &str) -> Vec<Listed> {
        downloads::library(&self.ivars().download_entries.borrow(), &self.live_downloads(), query, |p| std::path::Path::new(p).exists())
    }

    /// The row a key names: an entry's id, or "live-<n>" for this session's download n.
    pub(crate) fn download_listed(&self, key: &str) -> Option<Listed> {
        if let Some(n) = key.strip_prefix("live-") {
            let n: u64 = n.parse().ok()?;
            return self.live_downloads().into_iter().find(|l| l.id == n).map(Listed::Live);
        }
        self.ivars().download_entries.borrow().iter().find(|e| e.id.to_string() == key).cloned().map(Listed::Finished)
    }

    /// A finished file's line: its kind and the site it came from.
    pub(crate) fn download_detail(&self, row: &Listed) -> String {
        match row {
            Listed::Finished(e) => downloads::library_detail(e.name(), &where_froms(&e.path)),
            Listed::Live(l) => downloads::live_subtitle(l),
        }
    }

    /// A click on a finished file opens it, as in Arc's Library.
    pub(crate) fn open_download(&self, key: &str) {
        if let Some(Listed::Finished(e)) = self.download_listed(key)
            && std::path::Path::new(&e.path).exists()
        {
            NSWorkspace::sharedWorkspace().openURL(&file_url(&e.path));
        }
    }

    /// An item of a download row's menu.
    pub(crate) fn download_action(&self, key: &str, action: Action) {
        let Some(row) = self.download_listed(key) else { return };
        let path = match &row {
            Listed::Finished(e) => e.path.clone(),
            Listed::Live(l) => l.path.clone(),
        };
        match action {
            Action::Open => self.open_download(key),
            Action::Copy => {
                let board = crate::owner::clipboard();
                board.clearContents();
                let url = file_url(&path);
                let object: Retained<ProtocolObject<dyn NSPasteboardWriting>> = ProtocolObject::from_retained(url);
                board.writeObjects(&NSArray::from_retained_slice(&[object]));
            }
            Action::ShowInFinder => {
                NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[file_url(&path)]));
            }
            Action::Cancel => {
                if let Listed::Live(l) = &row
                    && let Some(d) = self.ivars().downloads.borrow().iter().find(|d| d.id == l.id).map(|d| d.download.clone())
                {
                    unsafe { d.cancel(None) };
                }
            }
            Action::Hide => self.hide_download(&row),
            Action::MoveToTrash => {
                if NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&file_url(&path), None).is_ok() {
                    self.hide_download(&row);
                }
            }
        }
    }

    /// Off the list; the file stays where it is.
    fn hide_download(&self, row: &Listed) {
        match row {
            Listed::Finished(e) => {
                self.ivars().download_entries.borrow_mut().retain(|x| x.path != e.path);
                self.save_downloads();
            }
            Listed::Live(l) => {
                self.ivars().downloads.borrow_mut().retain(|d| d.id != l.id || d.state == DownloadState::InProgress);
                self.downloads_changed();
            }
        }
    }

    pub(crate) fn open_downloads_folder(&self) {
        let folder = downloads_folder();
        let _ = std::fs::create_dir_all(&folder);
        NSWorkspace::sharedWorkspace().openURL(&file_url(&folder.to_string_lossy()));
    }

    pub(crate) fn download_finished(&self, download: &WKDownload, state: DownloadState) {
        let found = {
            let mut list = self.ivars().downloads.borrow_mut();
            list.iter_mut().find(|d| &*d.download == download).map(|d| {
                d.state = state;
                (d.id, d.path.clone(), d.source.clone(), d.page.clone(), d.profile.clone())
            })
        };
        let Some((id, path, source, page, profile)) = found else { return };
        if state == DownloadState::Complete {
            quarantine(&path, &source);
            set_where_froms(&path, &[source, page]);
            let entry = Entry { id: Id::new(), path: path.to_string_lossy().into_owned(), date: Timestamp::now(), profile: Some(profile) };
            let entries = std::mem::take(&mut *self.ivars().download_entries.borrow_mut());
            *self.ivars().download_entries.borrow_mut() = downloads::added(entries, entry);
            self.save_downloads();
        } else if state == DownloadState::Failed {
            let _ = std::fs::remove_file(&path);
        }
        self.show_download_toast(id);
        self.downloads_changed();
    }

    pub(crate) fn download_failed(&self, download: &WKDownload, error: &NSError) {
        // NSURLErrorCancelled.
        let cancelled = error.domain().to_string() == "NSURLErrorDomain" && error.code() == -999;
        self.download_finished(download, if cancelled { DownloadState::Cancelled } else { DownloadState::Failed });
    }

    pub(crate) fn reveal_download(&self, id: u64) {
        let Some(path) = self.ivars().downloads.borrow().iter().find(|d| d.id == id).map(|d| d.path.clone()) else { return };
        if !path.exists() {
            return;
        }
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
    }
}

/// Where a file came from, as Finder shows it: the download's address, then the page's.
fn set_where_froms(path: &std::path::Path, addresses: &[String]) {
    let list: Vec<Retained<NSString>> = addresses.iter().filter(|a| !a.is_empty()).map(|a| NSString::from_str(a)).collect();
    if list.is_empty() {
        return;
    }
    let array = NSArray::from_retained_slice(&list);
    let Ok(data) = (unsafe { NSPropertyListSerialization::dataWithPropertyList_format_options_error(&array, objc2_foundation::NSPropertyListFormat::BinaryFormat_v1_0, 0) }) else {
        return;
    };
    let bytes = data.to_vec();
    let Ok(file) = std::ffi::CString::new(path.to_string_lossy().as_bytes()) else { return };
    unsafe { libc::setxattr(file.as_ptr(), WHERE_FROMS.as_ptr(), bytes.as_ptr().cast(), bytes.len(), 0, 0) };
}

/// The addresses a file says it came from (Finder's "Where from"); none when it says nothing.
pub fn where_froms(path: &str) -> Vec<String> {
    let Ok(file) = std::ffi::CString::new(path) else { return Vec::new() };
    let mut buf = vec![0u8; 4096];
    let n = unsafe { libc::getxattr(file.as_ptr(), WHERE_FROMS.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0, 0) };
    if n <= 0 {
        return Vec::new();
    }
    buf.truncate(n as usize);
    let data = NSData::with_bytes(&buf);
    let Ok(list) = (unsafe { NSPropertyListSerialization::propertyListWithData_options_format_error(&data, objc2_foundation::NSPropertyListMutabilityOptions::Immutable, std::ptr::null_mut()) }) else {
        return Vec::new();
    };
    let Ok(array) = list.downcast::<NSArray>() else { return Vec::new() };
    array.iter().filter_map(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string()).collect()
}

/// macOS's quarantine on a web download: Gatekeeper asks before it opens an app from it.
fn quarantine(path: &std::path::Path, source: &str) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let keys = [NSString::from_str("LSQuarantineAgentName"), NSString::from_str("LSQuarantineType"), NSString::from_str("LSQuarantineDataURL")];
    let mut values: Vec<Retained<AnyObject>> = vec![
        Retained::into_super(Retained::into_super(NSString::from_str("ebrowser"))),
        Retained::into_super(Retained::into_super(NSString::from_str("LSQuarantineTypeWebDownload"))),
    ];
    let mut key_refs: Vec<&NSString> = keys[..2].iter().map(|k| &**k).collect();
    if let Some(origin) = NSURL::URLWithString(&NSString::from_str(source)) {
        values.push(Retained::into_super(Retained::into_super(origin)));
        key_refs.push(&keys[2]);
    }
    let value_refs: Vec<&AnyObject> = values.iter().map(|v| &**v).collect();
    let properties = NSDictionary::from_slices(&key_refs, &value_refs);
    let _ = unsafe { url.setResourceValue_forKey_error(Some(&properties), objc2_foundation::NSURLQuarantinePropertiesKey) };
}
