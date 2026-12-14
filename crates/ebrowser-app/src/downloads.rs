//! Downloads (Cra's WebKitBrowser, "Downloads"): a response marked as an attachment, or one WebKit
//! can't show, is saved into the Downloads folder under its own name, numbered when the name is
//! taken. Arc's toast at the bottom of the page says how far it has come and, when it is done,
//! shows the file in Finder on a click. The file is quarantined as a web download, so macOS
//! checks it before it opens.

use std::path::PathBuf;

use block2::RcBlock;
use ebrowser_core::downloads::{self, DownloadState};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, Message, msg_send, sel};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSDictionary, NSError, NSProgress, NSString, NSURL, NSURLResponse};
use objc2_web_kit::WKDownload;

use crate::AppDelegate;
use crate::library::ToastAction;

pub struct Download {
    pub id: u64,
    pub download: Retained<WKDownload>,
    pub name: String,
    pub path: PathBuf,
    pub source: String,
    pub state: DownloadState,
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
        let id = self.ivars().next_download.get() + 1;
        self.ivars().next_download.set(id);
        self.ivars().downloads.borrow_mut().push(Download {
            id,
            download: download.retain(),
            name: name.clone(),
            path: path.clone(),
            source,
            state: DownloadState::InProgress,
        });
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        done.call((Retained::as_ptr(&url) as *mut NSURL,));
        self.show_download_toast(id);
        self.schedule_download_tick();
    }

    fn progress_of(download: &WKDownload) -> Option<f64> {
        let progress: Option<Retained<NSProgress>> = unsafe { msg_send![download, progress] };
        progress.map(|p| p.fractionCompleted())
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
        }
    }

    pub(crate) fn download_finished(&self, download: &WKDownload, state: DownloadState) {
        let found = {
            let mut list = self.ivars().downloads.borrow_mut();
            list.iter_mut().find(|d| &*d.download == download).map(|d| {
                d.state = state;
                (d.id, d.path.clone(), d.source.clone())
            })
        };
        let Some((id, path, source)) = found else { return };
        if state == DownloadState::Complete {
            quarantine(&path, &source);
        } else if state == DownloadState::Failed {
            let _ = std::fs::remove_file(&path);
        }
        self.show_download_toast(id);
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
