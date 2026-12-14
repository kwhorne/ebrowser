//! Find in page after Cra's FindBarView: a 300 × 38 pt card in the page's top trailing corner —
//! the magnifier, "Find in page", the count, ▲ ▼ ✕ — over the tab, Peek's card or a Little Window's
//! page, whichever has the keys. The search runs in ebrowser's content world (core::find).

use crate::ui::{label, rect, symbol, FlippedView};
use crate::AppDelegate;
use block2::RcBlock;
use ebrowser_core::find::{self, FindCommand, FindEffect};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{sel, DefinedClass, MainThreadOnly, Message};
use objc2_app_kit::{
    NSButton, NSColor, NSFont, NSImageView, NSTextField, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSVisualEffectView, NSWindow,
};
use objc2_foundation::{NSError, NSString};
use objc2_web_kit::{
    WKContentWorld, WKFrameInfo, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
};
use objc2::MainThreadMarker;
use objc2_foundation::NSObjectProtocol;

pub struct FindBar {
    pub window: Retained<NSWindow>,
    pub page: Retained<WKWebView>,
    view: Retained<FlippedView>,
    field: Retained<NSTextField>,
    count: Retained<NSTextField>,
    /// Answers to older searches are dropped.
    generation: u64,
    /// The words last searched, the frames searched (None the top one) and the current match in
    /// them, which Next and Previous move from.
    query: String,
    frames: Vec<Option<Retained<WKFrameInfo>>>,
    at: Option<(usize, usize)>,
}

#[derive(Default)]
pub struct FindIvars {
    pub bars: std::cell::RefCell<Vec<FindBar>>,
    /// The words of the last search, which ⌘F and ⌘G open with (Chrome's).
    last_query: std::cell::RefCell<String>,
    after_load: std::cell::RefCell<Vec<usize>>,
    generation: std::cell::Cell<u64>,
    /// Each page's frames below the top one, as they reported (an id per document, and WebKit's
    /// frame to run scripts in), so find searches inside them too.
    frames: std::cell::RefCell<std::collections::HashMap<usize, Vec<PageFrame>>>,
}

/// A frame below the top one: the id its document gave, and WebKit's frame to run scripts in.
type PageFrame = (String, Retained<WKFrameInfo>);

/// A page shows no more frames than this to search (ads can bring dozens).
const MAX_FRAMES: usize = 40;

/// The handler the frame script reports to.
pub(crate) const FRAME_HANDLER: &str = "ebrowserFrame";

/// In every frame below the top one, in ebrowser's own world: the frame says it is there, with an
/// id for its document.
const FRAME_SCRIPT: &str = "(()=>{if(window.top===window)return;try{webkit.messageHandlers.ebrowserFrame.postMessage(Math.random().toString(36).slice(2))}catch(e){}})()";

pub(crate) fn frame_script(mtm: MainThreadMarker) -> Retained<WKUserScript> {
    let world = unsafe { WKContentWorld::defaultClientWorld(mtm) };
    unsafe {
        WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            WKUserScript::alloc(mtm),
            &NSString::from_str(FRAME_SCRIPT),
            WKUserScriptInjectionTime::AtDocumentEnd,
            false,
            &world,
        )
    }
}

objc2::define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBFrameReporter"]
    pub(crate) struct FrameReporter;

    unsafe impl NSObjectProtocol for FrameReporter {}

    unsafe impl WKScriptMessageHandler for FrameReporter {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let frame = unsafe { message.frameInfo() };
            if unsafe { frame.isMainFrame() } {
                return;
            }
            let Some(page) = (unsafe { message.webView() }) else { return };
            let Some(id) = unsafe { message.body() }.downcast::<NSString>().ok().map(|s| s.to_string()) else { return };
            if let Some(app) = crate::little::app_delegate(self.mtm()) {
                let mut all = app.ivars().find.frames.borrow_mut();
                let list = all.entry(key(&page)).or_default();
                if list.len() < MAX_FRAMES && !list.iter().any(|(i, _)| *i == id) {
                    list.push((id, frame));
                }
            }
        }
    }
);

impl FrameReporter {
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { objc2::msg_send![Self::alloc(mtm), init] }
    }
}

fn key(page: &WKWebView) -> usize {
    page as *const WKWebView as usize
}

fn run(page: &WKWebView, script: &str, done: impl Fn(Option<String>) + 'static) {
    run_in(page, None, script, done);
}

/// In one frame of the page (None: the top one); `done` gets None when the frame is gone.
fn run_in(page: &WKWebView, frame: Option<&WKFrameInfo>, script: &str, done: impl Fn(Option<String>) + 'static) {
    let world = unsafe { WKContentWorld::defaultClientWorld(page.mtm()) };
    let block = RcBlock::new(move |result: *mut AnyObject, _error: *mut NSError| {
        done(unsafe { result.as_ref() }.and_then(|r| r.downcast_ref::<NSString>()).map(|s| s.to_string()));
    });
    unsafe { page.evaluateJavaScript_inFrame_inContentWorld_completionHandler(&NSString::from_str(script), frame, &world, Some(&block)) };
}

/// Every frame of a find bar's page, the top one first.
fn run_everywhere(page: &WKWebView, frames: &[Option<Retained<WKFrameInfo>>], script: &str) {
    for f in frames {
        run_in(page, f.as_deref(), script, |_| {});
    }
}

impl AppDelegate {
    /// The page the key window's find bar searches: the Little Window's, Peek's, or the tab's.
    fn find_target(&self) -> Option<(Retained<NSWindow>, Retained<WKWebView>)> {
        let app = objc2_app_kit::NSApplication::sharedApplication(self.mtm());
        let window = app.keyWindow()?;
        if let Some(i) = self.little_index_of(&window) {
            let page = self.ivars().little.windows.borrow().get(i)?.page.clone()?;
            return Some((window, page));
        }
        let main = self.ivars().window.borrow().clone()?;
        if *main != *window {
            return None;
        }
        let page = self.peek_page().or_else(|| self.selected_page())?;
        Some((window, page))
    }

    fn bar_index(&self, window: &NSWindow) -> Option<usize> {
        self.ivars().find.bars.borrow().iter().position(|b| &*b.window == window)
    }

    /// Edit ▸ Find's commands (⌘F, ⌘G, ⇧⌘G, ⌘E) in the key window.
    pub(crate) fn find_command(&self, command: FindCommand) {
        let Some((window, page)) = self.find_target() else { return };
        self.place_find_bars();
        let shown = self.bar_index(&window).filter(|i| *self.ivars().find.bars.borrow()[*i].page == *page);
        let has_keys = shown.is_some_and(|i| self.ivars().find.bars.borrow()[i].field.currentEditor().is_some());
        match command.effect(shown.is_some()) {
            FindEffect::Search { forward } => self.find_step(&window, if forward { 1 } else { -1 }),
            FindEffect::ShowBar if command.shows_bar_with_selection(has_keys) => self.find_with_selection(window, page, false),
            FindEffect::ShowBar => self.show_find_bar(&window, &page, None),
            FindEffect::SearchSelection => self.find_with_selection(window, page, true),
        }
    }

    /// The page's selection read first; the bar opens searching it, else with the last words.
    fn find_with_selection(&self, window: Retained<NSWindow>, page: Retained<WKWebView>, only_selection: bool) {
        let at = key(&page);
        let w = &*window as *const NSWindow as usize;
        run(&page, find::SELECTION_SCRIPT, move |selection| {
            let query = selection.as_deref().and_then(find::query_from_selection);
            let window_at = w;
            crate::work::on_main(move |app| {
                let w = window_at;
                let target = app.find_target().filter(|(win, p)| &**win as *const NSWindow as usize == w && key(p) == at);
                let Some((window, page)) = target else { return };
                if only_selection && query.is_none() {
                    return;
                }
                app.show_find_bar(&window, &page, query);
            });
        });
    }

    /// The bar over `page`, with the keys and its words all selected; `query` replaces them.
    fn show_find_bar(&self, window: &NSWindow, page: &WKWebView, query: Option<String>) {
        if let Some(i) = self.bar_index(window).filter(|i| *self.ivars().find.bars.borrow()[*i].page != *page) {
            let old = self.ivars().find.bars.borrow_mut().remove(i);
            self.end_find(old);
        }
        if self.bar_index(window).is_none() {
            let bar = self.make_find_bar(window, page);
            self.ivars().find.bars.borrow_mut().push(bar);
        }
        self.place_find_bars();
        let Some(i) = self.bar_index(window) else { return };
        let field = self.ivars().find.bars.borrow()[i].field.clone();
        let words = query.clone().unwrap_or_else(|| {
            let typed = field.stringValue().to_string();
            if typed.is_empty() { self.ivars().find.last_query.borrow().clone() } else { typed }
        });
        let changed = field.stringValue().to_string() != words || query.is_some();
        field.setStringValue(&NSString::from_str(&words));
        window.makeFirstResponder(Some(&field));
        if let Some(editor) = field.currentEditor() {
            unsafe { editor.selectAll(None) };
        }
        if changed || self.ivars().find.bars.borrow()[i].count.stringValue().length() == 0 {
            self.find_search(window, 0);
        }
    }

    fn make_find_bar(&self, window: &NSWindow, page: &WKWebView) -> FindBar {
        let mtm = self.mtm();
        let target: &AnyObject = self.as_ref();
        let view = FlippedView::new(mtm, rect(0.0, 0.0, find::BAR_WIDTH, find::BAR_HEIGHT));
        let card = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), rect(0.0, 0.0, find::BAR_WIDTH, find::BAR_HEIGHT));
        card.setMaterial(NSVisualEffectMaterial::Popover);
        card.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        card.setState(NSVisualEffectState::Active);
        card.setWantsLayer(true);
        if let Some(layer) = card.layer() {
            layer.setCornerRadius(10.0);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(0.5);
            layer.setBorderColor(Some(&NSColor::separatorColor().CGColor()));
        }
        view.addSubview(&card);
        let glyph = NSImageView::new(mtm);
        glyph.setImage(symbol("magnifyingglass").as_deref());
        glyph.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        glyph.setFrame(rect(10.0, 0.0, 15.0, find::BAR_HEIGHT));
        view.addSubview(&glyph);
        let buttons_left = find::BAR_WIDTH - find::BUTTON_TRAILING_INSET - 3.0 * find::BUTTON_SIDE;
        let count = label(mtm, "", &NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe { objc2_app_kit::NSFontWeightRegular }), &NSColor::secondaryLabelColor());
        count.setAlignment(objc2_app_kit::NSTextAlignment::Right);
        count.setFrame(rect(buttons_left - 66.0, (find::BAR_HEIGHT - 14.0) / 2.0, 62.0, 14.0));
        view.addSubview(&count);
        let field = NSTextField::new(mtm);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        field.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        field.setPlaceholderString(Some(&NSString::from_str("Find in page")));
        field.setUsesSingleLineMode(true);
        if let Some(cell) = field.cell() {
            cell.setScrollable(true);
        }
        let fx = 10.0 + 15.0 + 6.0;
        field.setFrame(rect(fx, (find::BAR_HEIGHT - 18.0) / 2.0, buttons_left - 70.0 - fx, 18.0));
        unsafe {
            field.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(self)));
            // Its action searches the words afresh: what VoiceOver's confirm does.
            field.setTarget(Some(target));
            field.setAction(Some(sel!(findBarField:)));
        }
        view.addSubview(&field);
        let buttons: [(&str, &str, Sel); 3] =
            [("chevron.up", "Previous", sel!(findBarPrevious:)), ("chevron.down", "Next", sel!(findBarNext:)), ("xmark", "Close", sel!(findBarClose:))];
        for (i, (sym, help, action)) in buttons.into_iter().enumerate() {
            let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(target), Some(action), mtm) };
            b.setBordered(false);
            b.setImage(symbol(sym).as_deref());
            b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            b.setToolTip(Some(&NSString::from_str(help)));
            let square = rect(buttons_left + find::BUTTON_SIDE * i as f64, (find::BAR_HEIGHT - find::BUTTON_SIDE) / 2.0, find::BUTTON_SIDE, find::BUTTON_SIDE);
            // Arc's faint rounded square behind the glyph while the pointer is on it.
            view.addSubview(&HoverSquare::new(mtm, square));
            b.setFrame(square);
            view.addSubview(&b);
        }
        FindBar { window: window.retain(), page: page.retain(), view, field, count, generation: 0, query: String::new(), frames: vec![None], at: None }
    }

    /// Each bar in its page's top trailing corner; a bar whose page left the screen goes, its marks
    /// with it.
    pub(crate) fn place_find_bars(&self) {
        let gone: Vec<FindBar> = {
            let mut bars = self.ivars().find.bars.borrow_mut();
            let (keep, gone): (Vec<FindBar>, Vec<FindBar>) = bars.drain(..).partition(|b| unsafe { b.page.superview() }.is_some() && b.page.window().is_some());
            *bars = keep;
            gone
        };
        for bar in gone {
            self.end_find(bar);
        }
        for bar in self.ivars().find.bars.borrow().iter() {
            let Some(host) = (unsafe { bar.page.superview() }) else { continue };
            let f = bar.page.frame();
            let top = if host.isFlipped() { f.origin.y } else { f.origin.y + f.size.height - 2.0 * find::BAR_INSET - find::BAR_HEIGHT };
            let (x, y) = find::bar_origin(f.origin.x, top, f.size.width);
            let frame = rect(x, y, find::BAR_WIDTH, find::BAR_HEIGHT);
            let here = unsafe { bar.view.superview() }.is_some_and(|s| *s == *host);
            if !here {
                bar.view.removeFromSuperview();
                host.addSubview_positioned_relativeTo(&bar.view, objc2_app_kit::NSWindowOrderingMode::Above, Some(&bar.page));
            }
            bar.view.setFrame(frame);
        }
    }

    /// The bar goes: its page's marks too, and the page takes the keys back.
    fn end_find(&self, bar: FindBar) {
        let had_keys = bar.field.currentEditor().is_some();
        bar.view.removeFromSuperview();
        run_everywhere(&bar.page, &bar.frames, &find::clear_script());
        if had_keys && bar.page.window().is_some() {
            bar.window.makeFirstResponder(Some(&bar.page));
        }
    }

    pub(crate) fn close_find_bar(&self, window: &NSWindow) {
        let Some(i) = self.bar_index(window) else { return };
        let bar = self.ivars().find.bars.borrow_mut().remove(i);
        self.end_find(bar);
    }

    /// The bar's own close: the ✕, or Esc in its field.
    pub(crate) fn close_find_bar_of(&self, sender: &AnyObject) {
        let view = sender.downcast_ref::<NSView>().and_then(|v| v.window());
        if let Some(window) = view {
            self.close_find_bar(&window);
        }
    }

    /// A find bar's field has the keys.
    pub(crate) fn find_has_keys(&self) -> bool {
        self.ivars().find.bars.borrow().iter().any(|b| b.field.currentEditor().is_some())
    }

    pub(crate) fn is_find_field(&self, field: &NSTextField) -> bool {
        self.ivars().find.bars.borrow().iter().any(|b| *b.field == *field)
    }

    /// The field's words changed: search afresh.
    pub(crate) fn find_typed(&self, field: &NSTextField) {
        let window = self.ivars().find.bars.borrow().iter().find(|b| *b.field == *field).map(|b| b.window.clone());
        if let Some(window) = window {
            self.find_search(&window, 0);
        }
    }

    /// Return finds the next match, ⇧Return the one before, Esc closes.
    pub(crate) fn find_key(&self, field: &NSTextField, command: Sel) -> bool {
        let Some(window) = self.ivars().find.bars.borrow().iter().find(|b| *b.field == *field).map(|b| b.window.clone()) else { return false };
        if command == sel!(insertNewline:) {
            let back = objc2_app_kit::NSApplication::sharedApplication(self.mtm())
                .currentEvent()
                .is_some_and(|e| e.modifierFlags().contains(objc2_app_kit::NSEventModifierFlags::Shift));
            self.find_step(&window, if back { -1 } else { 1 });
            true
        } else if command == sel!(cancelOperation:) {
            self.close_find_bar(&window);
            true
        } else {
            false
        }
    }

    pub(crate) fn find_step(&self, window: &NSWindow, step: i32) {
        self.find_search(window, step);
    }

    /// Counts the words in every frame of the bar's page, then makes one match current: the frames
    /// answer one by one, and the last answer picks.
    fn find_search(&self, window: &NSWindow, step: i32) {
        let Some(i) = self.bar_index(window) else { return };
        let generation = self.ivars().find.generation.get() + 1;
        self.ivars().find.generation.set(generation);
        let (page, query, old_frames) = {
            let mut bars = self.ivars().find.bars.borrow_mut();
            let bar = &mut bars[i];
            bar.generation = generation;
            (bar.page.clone(), bar.field.stringValue().to_string(), bar.frames.clone())
        };
        if !query.is_empty() {
            *self.ivars().find.last_query.borrow_mut() = query.clone();
        }
        self.ivars().find.after_load.borrow_mut().retain(|k| *k != key(&page));
        let at = key(&page);
        let ids: Vec<String> = self.ivars().find.frames.borrow().get(&at).map(|l| l.iter().map(|(id, _)| id.clone()).collect()).unwrap_or_default();
        let mut frames: Vec<Option<Retained<WKFrameInfo>>> = vec![None];
        frames.extend(self.ivars().find.frames.borrow().get(&at).into_iter().flatten().map(|(_, f)| Some(f.clone())));
        // Frames searched last time and gone from the list since lose their marks.
        for old in old_frames.iter().flatten() {
            if !frames.iter().flatten().any(|f| std::ptr::eq(&**f, &**old)) {
                run_in(&page, Some(old), &find::clear_script(), |_| {});
            }
        }
        let answers: std::rc::Rc<std::cell::RefCell<Vec<Option<Option<find::FrameCount>>>>> = std::rc::Rc::new(std::cell::RefCell::new(vec![None; frames.len()]));
        let script = find::count_script(&query);
        for (n, frame) in frames.iter().enumerate() {
            let answers = answers.clone();
            let (query, ids) = (query.clone(), ids.clone());
            run_in(&page, frame.as_deref(), &script, move |answer| {
                let done = {
                    let mut a = answers.borrow_mut();
                    a[n] = Some(answer.as_deref().and_then(find::parse_frame_count));
                    a.iter().all(Option::is_some)
                };
                if done {
                    let counts: Vec<Option<find::FrameCount>> = answers.borrow().iter().map(|a| a.flatten()).collect();
                    let (query, ids) = (query.clone(), ids.clone());
                    crate::work::on_main(move |app| app.find_counted(at, generation, &query, step, &counts, &ids));
                }
            });
        }
        if let Some(bar) = self.ivars().find.bars.borrow_mut().get_mut(i) {
            bar.frames = frames;
        }
    }

    /// Every frame answered (None: gone, which leaves the page's list): one match current, the
    /// others none, and the count across them.
    fn find_counted(&self, page: usize, generation: u64, query: &str, step: i32, counts: &[Option<find::FrameCount>], ids: &[String]) {
        // Frames that didn't answer have gone with their document.
        let gone: Vec<&String> = counts.iter().skip(1).zip(ids).filter(|(c, _)| c.is_none()).map(|(_, id)| id).collect();
        if !gone.is_empty()
            && let Some(list) = self.ivars().find.frames.borrow_mut().get_mut(&page)
        {
            list.retain(|(id, _)| !gone.contains(&id));
        }
        let mut bars = self.ivars().find.bars.borrow_mut();
        let Some(bar) = bars.iter_mut().find(|b| key(&b.page) == page && b.generation == generation) else { return };
        let counts: Vec<find::FrameCount> = counts.iter().map(|c| c.unwrap_or_default()).collect();
        let previous = if bar.query == query { bar.at } else { None };
        let picked = find::pick(&counts, previous, step);
        bar.query = query.to_string();
        bar.at = picked.map(|(f, local, _, _)| (f, local));
        let (active, total) = picked.map_or((0, counts.iter().map(|c| c.total).sum()), |(_, _, a, t)| (a, t));
        bar.count.setStringValue(&NSString::from_str(&find::count_label(query, active, total)));
        for (n, frame) in bar.frames.iter().enumerate() {
            let current = picked.filter(|(f, ..)| *f == n).map(|(_, local, ..)| local);
            if counts.get(n).is_none_or(|c| c.total == 0) && current.is_none() {
                continue;
            }
            // A match inside a frame: the frame comes into view in the page first.
            if current.is_some()
                && let Some(f) = frame
                && let Some(url) = unsafe { f.request().URL() }.and_then(|u| u.absoluteString())
            {
                run(&bar.page, &find::frame_into_view_script(&url.to_string()), |_| {});
            }
            run_in(&bar.page, frame.as_deref(), &find::show_script(current), |_| {});
        }
    }

    /// A page with a bar started loading another document: its search ended, and runs again once
    /// that has loaded (Cra's FindAfterLoad).
    pub(crate) fn find_page_committed(&self, page: &WKWebView) {
        // The frames went with the document.
        self.ivars().find.frames.borrow_mut().remove(&key(page));
        let bars = self.ivars().find.bars.borrow();
        if let Some(bar) = bars.iter().find(|b| *b.page == *page) {
            bar.count.setStringValue(&NSString::from_str(""));
            self.ivars().find.after_load.borrow_mut().push(key(page));
        }
    }

    pub(crate) fn find_page_loaded(&self, page: &WKWebView) {
        let pending = {
            let mut list = self.ivars().find.after_load.borrow_mut();
            let had = list.contains(&key(page));
            list.retain(|k| *k != key(page));
            had
        };
        if !pending {
            return;
        }
        let window = self.ivars().find.bars.borrow().iter().find(|b| *b.page == *page && b.field.stringValue().length() > 0).map(|b| b.window.clone());
        if let Some(window) = window {
            self.find_search(&window, 0);
        }
    }

    /// A page that goes away takes its bar.
    pub(crate) fn forget_find_page(&self, page: &WKWebView) {
        self.ivars().find.frames.borrow_mut().remove(&key(page));
        let at = self.ivars().find.bars.borrow().iter().position(|b| *b.page == *page);
        if let Some(i) = at {
            let bar = self.ivars().find.bars.borrow_mut().remove(i);
            bar.view.removeFromSuperview();
        }
    }
}

objc2::define_class!(
    /// Behind a find bar button: Arc's hover square (Cra's FindBarButton). Clicks go through.
    #[unsafe(super(objc2_app_kit::NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "EBFindHoverSquare"]
    pub(crate) struct HoverSquare;

    impl HoverSquare {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: objc2_foundation::NSPoint) -> *mut objc2_app_kit::NSView {
            std::ptr::null_mut()
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &objc2_app_kit::NSEvent) {
            self.light(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &objc2_app_kit::NSEvent) {
            self.light(false);
        }
    }
);

impl HoverSquare {
    fn new(mtm: objc2::MainThreadMarker, frame: objc2_foundation::NSRect) -> objc2::rc::Retained<Self> {
        use objc2::AnyThread;
        use objc2_app_kit::{NSTrackingArea, NSTrackingAreaOptions};
        let view: objc2::rc::Retained<Self> = unsafe { objc2::msg_send![Self::alloc(mtm), initWithFrame: frame] };
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(find::HOVER_RADIUS);
        }
        let options = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
        let owner: &objc2::runtime::AnyObject = &view;
        let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), objc2_foundation::NSRect::ZERO, options, Some(owner), None) };
        view.addTrackingArea(&area);
        view
    }

    fn light(&self, on: bool) {
        let Some(layer) = self.layer() else { return };
        if !on {
            layer.setBackgroundColor(None);
            return;
        }
        let dark = {
            let view: &objc2_app_kit::NSView = self;
            objc2_app_kit::NSAppearanceCustomization::effectiveAppearance(view).name()
        }.to_string().contains("Dark");
        let (white, alpha) = find::hover_fill(dark);
        layer.setBackgroundColor(Some(&objc2_app_kit::NSColor::colorWithWhite_alpha(white, alpha).CGColor()));
    }
}
