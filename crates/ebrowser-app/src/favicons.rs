//! Favicons in the app: the cache (in memory and as PNGs in `Favicons/`, as Cra keeps them), the
//! icon a loaded page names, and site icons fetched for rows whose page isn't loaded. Fetching
//! runs on background threads through an ephemeral NSURLSession without cookies; the rules for
//! what may be fetched are ebrowser-core's `favicon`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::net::ToSocketAddrs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use block2::{DynBlock, RcBlock};
use ebrowser_core::Id;
use ebrowser_core::favicon::{self, IconRow, key};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSCompositingOperation, NSDeviceRGBColorSpace, NSGraphicsContext, NSImage,
    NSImageInterpolation,
};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSOperationQueue, NSRect, NSSize, NSString, NSURL, NSURLRequest,
    NSURLSession, NSURLSessionConfiguration, NSURLSessionDataDelegate, NSURLSessionDataTask, NSURLSessionDelegate,
    NSURLSessionTask, NSURLSessionTaskDelegate,
};
use objc2_web_kit::{WKContentWorld, WKWebView};

use crate::AppDelegate;

/// The largest side a stored icon keeps, in pixels.
const STORED_SIDE: f64 = 64.0;
/// Icons wider or taller than this are not decoded.
const LARGEST_SOURCE: isize = 1024;
/// How long one site's icon may take, page and icons together.
const SITE_DEADLINE: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: f64 = 10.0;

/// The page's own icon: the largest it declares, bitmaps before SVG, else /favicon.ico.
const PAGE_ICON_JS: &str = r#"(() => {
  const links = [...document.querySelectorAll('link[rel~="icon"], link[rel="apple-touch-icon"], link[rel="shortcut icon"]')];
  const size = l => Math.max(0, ...(l.getAttribute('sizes') || '').split(/\s+/).map(s => parseInt(s, 10) || 0));
  links.sort((a, b) => size(b) - size(a));
  const svgless = links.filter(l => !/\.svg(\?|$)/i.test(l.href));
  return (svgless[0] || links[0])?.href || new URL('/favicon.ico', location.href).href;
})()"#;

// MARK: - Cache

/// A row's icon, and the ink it is drawn in when it is a glyph that would vanish.
pub type RowIcon = (Retained<NSImage>, Option<Retained<NSColor>>);

pub struct FaviconCache {
    folder: PathBuf,
    images: RefCell<HashMap<String, Retained<NSImage>>>,
    tried_disk: RefCell<HashSet<String>>,
    glyph_tone: RefCell<HashMap<String, Option<bool>>>,
}

impl Default for FaviconCache {
    fn default() -> Self {
        FaviconCache::new(crate::data_folder().join("Favicons"))
    }
}

impl FaviconCache {
    pub fn new(folder: PathBuf) -> FaviconCache {
        let _ = std::fs::create_dir_all(&folder);
        FaviconCache { folder, images: RefCell::default(), tried_disk: RefCell::default(), glyph_tone: RefCell::default() }
    }

    /// The icon stored under exactly `key`, from memory or disk.
    pub fn stored(&self, key: &str) -> Option<Retained<NSImage>> {
        if let Some(image) = self.images.borrow().get(key) {
            return Some(image.clone());
        }
        if !self.tried_disk.borrow_mut().insert(key.to_string()) {
            return None;
        }
        let data = std::fs::read(self.folder.join(key::file_name(key))).ok()?;
        let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&data))?;
        self.images.borrow_mut().insert(key.to_string(), image.clone());
        Some(image)
    }

    /// The icon a row with `key` shows: the first of its chain that is stored.
    pub fn image(&self, key: Option<&str>) -> Option<Retained<NSImage>> {
        key::chain(key?).iter().find_map(|k| self.stored(k))
    }

    /// Whether the row's icon is a one-gray glyph, dark (true) or light (false).
    pub fn glyph_is_dark(&self, key: Option<&str>) -> Option<bool> {
        let key = key?;
        if let Some(v) = self.glyph_tone.borrow().get(key) {
            return *v;
        }
        let side = 32;
        let v = self.image(Some(key)).and_then(|image| {
            let rep = draw(&image, side as isize, side as isize)?;
            let (data, stride) = (rep.bitmapData(), rep.bytesPerRow() as usize);
            if data.is_null() || stride < side * 4 {
                return None;
            }
            let mut pixels = Vec::with_capacity(side * side * 4);
            for row in 0..side {
                // SAFETY: the rep holds `side` rows of `stride` bytes.
                let line = unsafe { std::slice::from_raw_parts(data.add(row * stride), side * 4) };
                pixels.extend_from_slice(line);
            }
            favicon::glyph_is_dark(&pixels, side)
        });
        self.glyph_tone.borrow_mut().insert(key.to_string(), v);
        v
    }

    /// The icon a row shows on a fill that is dark or not, and the ink a one-gray glyph is drawn
    /// in when it would vanish against it (Cra: white on dark fills, black on light ones).
    pub fn for_row(&self, key: Option<&str>, on_dark: bool, side: f64) -> Option<RowIcon> {
        let source = self.image(key)?;
        let image = crate::ui::sized(&source, side);
        if self.glyph_is_dark(key) == Some(on_dark) {
            image.setTemplate(true);
            let ink = if on_dark { NSColor::colorWithWhite_alpha(1.0, 0.92) } else { NSColor::colorWithWhite_alpha(0.0, 0.85) };
            return Some((image, Some(ink)));
        }
        Some((image, None))
    }

    /// Keeps a PNG under `key`, on disk too when `persist`.
    pub fn store(&self, png: &[u8], key: &str, persist: bool) {
        let Some(image) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(png)) else { return };
        self.images.borrow_mut().insert(key.to_string(), image);
        // Rows falling back to this key may show another icon now.
        self.glyph_tone.borrow_mut().clear();
        if !persist {
            return;
        }
        let file = self.folder.join(key::file_name(key));
        let tmp = file.with_extension("png.tmp");
        // Written whole, then moved into place: a half-written icon never replaces one.
        if std::fs::write(&tmp, png).is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }
}

/// An image's bytes as a PNG at most `STORED_SIDE` wide, from its largest bitmap (an .ico holds
/// several), or None when it isn't one AppKit draws.
pub fn png(data: &[u8]) -> Option<Vec<u8>> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(data))?;
    let size = image.size();
    if size.width <= 0.0 || size.height <= 0.0 {
        return None;
    }
    let reps = image.representations();
    let widest = reps.iter().map(|r| r.pixelsWide().max(r.pixelsHigh())).max().unwrap_or(0);
    if widest > LARGEST_SOURCE && reps.iter().all(|r| r.pixelsWide().max(r.pixelsHigh()) > LARGEST_SOURCE) {
        return None;
    }
    // A vector image (pixelsWide 0) is drawn at the stored size.
    let source = if widest > 0 { (widest.min(LARGEST_SOURCE)) as f64 } else { STORED_SIDE };
    let side = source.min(STORED_SIDE);
    let scale = side / size.width.max(size.height);
    let (w, h) = (((size.width * scale).round() as isize).max(1), ((size.height * scale).round() as isize).max(1));
    let rep = draw(&image, w, h)?;
    let data = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(data.to_vec())
}

/// `image` drawn into a new premultiplied RGBA bitmap of `w`×`h` pixels.
fn draw(image: &NSImage, w: isize, h: isize) -> Option<Retained<NSBitmapImageRep>> {
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            w,
            h,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    context.setImageInterpolation(NSImageInterpolation::High);
    image.drawInRect_fromRect_operation_fraction(
        NSRect::new(objc2_foundation::NSPoint::new(0.0, 0.0), NSSize::new(w as f64, h as f64)),
        NSRect::ZERO,
        NSCompositingOperation::Copy,
        1.0,
    );
    NSGraphicsContext::restoreGraphicsState_class();
    Some(rep)
}

/// The bytes of a `data:` address, base64 or percent-encoded.
fn data_url(url: &str) -> Option<Vec<u8>> {
    let (head, body) = url.strip_prefix("data:")?.split_once(',')?;
    if head.ends_with(";base64") {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.decode(body.trim()).ok()
    } else {
        Some(percent_decode(body))
    }
}

fn percent_decode(s: &str) -> Vec<u8> {
    percent_encoding::percent_decode_str(s).collect()
}

// MARK: - Fetching

/// A response's body and final address; None when it isn't 2xx, Err when refused or failed.
type Fetched = Result<Option<(Vec<u8>, String)>, ()>;

struct Pending {
    origin: String,
    limit: usize,
    data: Vec<u8>,
    full: bool,
    done: Sender<Fetched>,
}

/// Requests under way, by their task's identifier in the one session.
static PENDING: LazyLock<Mutex<HashMap<usize, Pending>>> = LazyLock::new(Mutex::default);

define_class!(
    /// The icon session's delegate: it refuses redirects to where an icon may not come from, and
    /// stops reading past the limit.
    #[unsafe(super(NSObject))]
    #[name = "EBIconFetchDelegate"]
    struct FetchDelegate;

    unsafe impl NSObjectProtocol for FetchDelegate {}
    unsafe impl NSURLSessionDelegate for FetchDelegate {}

    unsafe impl NSURLSessionTaskDelegate for FetchDelegate {
        #[unsafe(method(URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:))]
        unsafe fn redirect(
            &self,
            _session: &NSURLSession,
            task: &NSURLSessionTask,
            _response: &NSHTTPURLResponse,
            request: &NSURLRequest,
            done: &DynBlock<dyn Fn(*mut NSURLRequest)>,
        ) {
            let origin = PENDING.lock().ok().and_then(|p| p.get(&task.taskIdentifier()).map(|p| p.origin.clone()));
            let to = request.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string());
            let allowed = match (origin, to) {
                (Some(origin), Some(to)) => allowed(&to, &origin),
                _ => false,
            };
            // Refused, the redirect itself is the response, and it is no 2xx.
            done.call((if allowed { request as *const NSURLRequest as *mut NSURLRequest } else { std::ptr::null_mut() },));
        }

        #[unsafe(method(URLSession:task:didCompleteWithError:))]
        fn complete(&self, _session: &NSURLSession, task: &NSURLSessionTask, error: Option<&NSError>) {
            let Some(p) = PENDING.lock().ok().and_then(|mut p| p.remove(&task.taskIdentifier())) else { return };
            let http = task.response().and_then(|r| r.downcast::<NSHTTPURLResponse>().ok());
            let Some(http) = http.filter(|_| error.is_none() || p.full) else {
                let _ = p.done.send(Err(()));
                return;
            };
            let url = http.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string());
            let result = match url {
                Some(url) if (200..300).contains(&http.statusCode()) => Some((p.data, url)),
                _ => None,
            };
            let _ = p.done.send(Ok(result));
        }
    }

    unsafe impl NSURLSessionDataDelegate for FetchDelegate {
        #[unsafe(method(URLSession:dataTask:didReceiveData:))]
        fn received(&self, _session: &NSURLSession, task: &NSURLSessionDataTask, data: &NSData) {
            let over = PENDING.lock().ok().is_some_and(|mut pending| {
                let Some(p) = pending.get_mut(&task.taskIdentifier()) else { return false };
                p.data.extend_from_slice(&data.to_vec());
                p.full = p.data.len() > p.limit;
                p.full
            });
            if over {
                task.cancel();
            }
        }
    }
);

impl FetchDelegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

struct Session(Retained<NSURLSession>);
// NSURLSession is thread-safe; its delegate keeps its state behind a lock.
unsafe impl Send for Session {}
unsafe impl Sync for Session {}

static SESSION: LazyLock<Session> = LazyLock::new(|| {
    let config = NSURLSessionConfiguration::ephemeralSessionConfiguration();
    config.setHTTPCookieStorage(None);
    config.setHTTPShouldSetCookies(false);
    config.setTimeoutIntervalForRequest(REQUEST_TIMEOUT);
    let agent = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";
    let value = NSString::from_str(agent);
    let headers: Retained<NSDictionary<AnyObject, AnyObject>> = unsafe {
        Retained::cast_unchecked(NSDictionary::from_slices(&[&*NSString::from_str("User-Agent")], &[&*value]))
    };
    unsafe { config.setHTTPAdditionalHeaders(Some(&headers)) };
    let delegate = FetchDelegate::new();
    let queue = NSOperationQueue::new();
    let session = unsafe {
        NSURLSession::sessionWithConfiguration_delegate_delegateQueue(&config, Some(ProtocolObject::from_ref(&*delegate)), Some(&queue))
    };
    Session(session)
});

/// Where `url` may be fetched from for a page of `origin`, its host's addresses included. Blocks
/// on name resolution: never call it on the main thread.
fn allowed(url: &str, origin: &str) -> bool {
    if !favicon::may_fetch(url, origin) {
        return false;
    }
    // The host both parsers agree on; a name that doesn't resolve is refused (may_connect).
    let Some(host) = favicon::fetch_host(url) else { return false };
    let addresses: Vec<String> =
        (host.as_str(), 0u16).to_socket_addrs().map(|a| a.map(|a| a.ip().to_string()).collect()).unwrap_or_default();
    favicon::may_connect(&addresses, origin)
}

/// GETs `url` for a page of `origin`, at most `limit` bytes. Err for a refused or failed request,
/// Ok(None) for a response that isn't 2xx. Blocks: background threads only.
fn get(url: &str, origin: &str, limit: usize, until: Instant) -> Fetched {
    if !allowed(url, origin) {
        return Err(());
    }
    let ns_url = NSURL::URLWithString(&NSString::from_str(url)).ok_or(())?;
    let task = SESSION.0.dataTaskWithURL(&ns_url);
    let (tx, rx) = mpsc::channel();
    PENDING
        .lock()
        .map_err(|_| ())?
        .insert(task.taskIdentifier(), Pending { origin: origin.to_string(), limit, data: Vec::new(), full: false, done: tx });
    task.resume();
    let wait = until.saturating_duration_since(Instant::now());
    match rx.recv_timeout(wait) {
        Ok(r) => r,
        Err(_) => {
            task.cancel();
            PENDING.lock().map_err(|_| ())?.remove(&task.taskIdentifier());
            Err(())
        }
    }
}

/// A site's icon: the best its page names that is one, else /favicon.ico. Raw bytes.
fn site_icon(origin: &str) -> Option<Vec<u8>> {
    let until = Instant::now() + SITE_DEADLINE;
    let page = get(origin, origin, favicon::PAGE_LIMIT, until).ok()?;
    let (html, base) = match &page {
        Some((data, url)) => (String::from_utf8_lossy(&data[..data.len().min(favicon::PAGE_LIMIT)]).into_owned(), url.clone()),
        None => (String::new(), origin.to_string()),
    };
    favicon::candidates(&html, &base)
        .into_iter()
        .filter(|u| favicon::may_fetch(u, origin))
        .take(favicon::CANDIDATE_LIMIT)
        .find_map(|url| {
            if Instant::now() >= until {
                return None;
            }
            let (data, _) = get(&url, origin, favicon::ICON_LIMIT, until).ok()??;
            (data.len() <= favicon::ICON_LIMIT && favicon::is_icon(&data)).then_some(data)
        })
}

/// Runs `f` on the main thread with the app's delegate.
fn on_main(f: impl FnOnce(&AppDelegate) + 'static) {
    let f = Cell::new(Some(f));
    let block = RcBlock::new(move || {
        let Some(f) = f.take() else { return };
        let Some(mtm) = MainThreadMarker::new() else { return };
        let delegate = objc2_app_kit::NSApplication::sharedApplication(mtm).delegate();
        let Some(delegate) = delegate else { return };
        let any: &AnyObject = ProtocolObject::as_ref(&*delegate);
        if let Some(app) = any.downcast_ref::<AppDelegate>() {
            f(app);
        }
    });
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
}

// MARK: - The app's side

impl AppDelegate {
    /// The icon a row with `key` shows, if one is stored.
    pub(crate) fn favicon(&self, key: Option<&str>, on_dark: bool, side: f64) -> Option<RowIcon> {
        self.ivars().favicons.for_row(key, on_dark, side)
    }

    /// A row on screen has no icon of its own site yet: fetch it.
    pub(crate) fn want_site_icon(&self, row: IconRow) {
        if let Some(k) = favicon::SiteIconQueue::key(&row) {
            if self.ivars().favicons.stored(&k).is_some() {
                return;
            }
        }
        if !self.ivars().icon_queue.borrow_mut().want(&row) {
            return;
        }
        if !self.ivars().icon_pump_queued.replace(true) {
            on_main(|app| app.pump_site_icons());
        }
    }

    fn pump_site_icons(&self) {
        self.ivars().icon_pump_queued.set(false);
        while let Some(fetch) = self.ivars().icon_queue.borrow_mut().next_fetch() {
            std::thread::spawn(move || {
                let icon = site_icon(&fetch.origin);
                on_main(move |app| app.site_icon_arrived(&fetch.host, icon));
            });
        }
    }

    fn site_icon_arrived(&self, host: &str, icon: Option<Vec<u8>>) {
        self.ivars().icon_queue.borrow_mut().finished(host);
        // The page's own icon, if it arrived meanwhile, stays.
        if let Some(png) = icon.as_deref().and_then(png) {
            if self.ivars().favicons.stored(host).is_none() {
                self.ivars().favicons.store(&png, host, true);
                self.icons_changed();
            }
        }
        self.pump_site_icons();
    }

    /// A page finished loading: ask it which icon it names, and fetch that for its tab.
    pub(crate) fn load_page_icon(&self, web_view: &WKWebView, tab: Id) {
        let Some(page) = unsafe { web_view.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()) else { return };
        if !page.starts_with("http") {
            return;
        }
        let world = unsafe { WKContentWorld::defaultClientWorld(self.mtm()) };
        let block = RcBlock::new(move |result: *mut AnyObject, _error: *mut NSError| {
            let href = unsafe { result.as_ref() }.and_then(|r| r.downcast_ref::<NSString>()).map(|s| s.to_string());
            let Some(href) = href else { return };
            let page = page.clone();
            if href.starts_with("data:") {
                // As big as a fetched icon may be, and decoded off the main thread.
                if href.len() > favicon::ICON_LIMIT * 4 / 3 + 256 {
                    return;
                }
                std::thread::spawn(move || {
                    let icon = data_url(&href).filter(|d| d.len() <= favicon::ICON_LIMIT && favicon::is_icon(d));
                    on_main(move |app| app.page_icon_arrived(tab, &page, icon));
                });
                return;
            }
            if !matches!(href.split(':').next(), Some("http" | "https")) {
                return;
            }
            std::thread::spawn(move || {
                let until = Instant::now() + SITE_DEADLINE;
                let icon = get(&href, &page, favicon::ICON_LIMIT, until)
                    .ok()
                    .flatten()
                    .map(|(d, _)| d)
                    .filter(|d| d.len() <= favicon::ICON_LIMIT && favicon::is_icon(d));
                on_main(move |app| app.page_icon_arrived(tab, &page, icon));
            });
        });
        unsafe {
            web_view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(PAGE_ICON_JS),
                None,
                &world,
                Some(&block),
            )
        };
    }

    /// Cra's `didLoadFavicon`: the icon goes under the tab's own key, its section's and its
    /// host's, and the tab shows it from then on.
    fn page_icon_arrived(&self, tab: Id, page: &str, icon: Option<Vec<u8>>) {
        let Some(png) = icon.as_deref().and_then(png) else { return };
        let site = self.with_doc(|d| {
            let t = d.item(tab)?.tab()?;
            // The tab went elsewhere since: this icon isn't its page's.
            (key::for_url(&t.url) == key::for_url(page)).then_some(())?;
            key::section(&t.url).or_else(|| t.favicon_key.as_deref().map(|k| key::site_of(k).to_string()))
        });
        let Some(site) = site else { return };
        let own = key::for_tab(&site, tab);
        for k in key::chain(&own).iter().rev() {
            self.ivars().favicons.store(&png, k, true);
        }
        let changed = self.with_doc(|d| {
            let t = d.tab_mut(tab)?;
            (t.favicon_key.as_deref() != Some(own.as_str())).then(|| t.favicon_key = Some(own.clone()))
        });
        if changed.is_some() {
            self.save();
        }
        self.icons_changed();
    }

    /// Icons arrived: the rows showing them are drawn again.
    fn icons_changed(&self) {
        self.reload_sidebar();
        if self.bar_is_open() {
            self.draw_command_bar_rows();
        }
    }
}
