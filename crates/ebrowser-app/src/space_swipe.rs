//! Two fingers sideways over the sidebar: the space's list follows them and settles on the next
//! or previous space, past the first space into the Library, and past the last one on a rubber
//! band where a full ring makes a new space (Settings ▸ "Swipe between spaces"; the core's
//! `space_swipe` decides).

use std::cell::RefCell;

use ebrowser_core::space_swipe::{GestureAxis, Outcome, Phase, Route, SpaceSwipe};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class};
use objc2_app_kit::NSHapticFeedbackPerformer;
use objc2_app_kit::{NSAnimationContext, NSEvent, NSEventPhase, NSImageView, NSScrollView, NSView};
use objc2_foundation::{NSPoint, NSRect};

use crate::AppDelegate;

/// One swipe under way: the rule, the list's place before it, and the new space's disc.
struct Live {
    swipe: SpaceSwipe,
    base: NSRect,
    disc: Option<Retained<NSImageView>>,
    full: bool,
}

#[derive(Default)]
struct State {
    axis: GestureAxis,
    live: Option<Live>,
    /// The list is gliding to where the swipe let go: events wait.
    settling: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn phase(p: NSEventPhase) -> Phase {
    if p.contains(NSEventPhase::Began) {
        Phase::Began
    } else if p.contains(NSEventPhase::Changed) {
        Phase::Changed
    } else if p.contains(NSEventPhase::Ended) {
        Phase::Ended
    } else if p.contains(NSEventPhase::Cancelled) {
        Phase::Cancelled
    } else if p.contains(NSEventPhase::Stationary) {
        Phase::Stationary
    } else if p.contains(NSEventPhase::MayBegin) {
        Phase::MayBegin
    } else {
        Phase::None
    }
}

define_class!(
    /// The sidebar's list: AppKit's responsive scrolling would take a gesture's events off the
    /// main path once it starts over the list, and a swipe between spaces would never arrive
    /// (Cra's SidebarListScrollView).
    #[unsafe(super(NSScrollView, objc2_app_kit::NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBListScrollView"]
    pub struct ListScrollView;

    impl ListScrollView {
        #[unsafe(method(isCompatibleWithResponsiveScrolling))]
        fn responsive() -> bool {
            false
        }
    }
);

impl ListScrollView {
    pub fn make(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSScrollView> {
        let this = Self::alloc(mtm).set_ivars(());
        let view: Retained<Self> = unsafe { objc2::msg_send![super(this), initWithFrame: frame] };
        view.into_super()
    }
}

/// The disc's size and its places (Cra's NewSpaceSwipe): 5 pt past the sidebar's edge when in,
/// 12 pt inside it when out.
const DISC: f64 = 30.0;

impl AppDelegate {
    /// Watches scrolls for the app's life.
    pub(crate) fn watch_space_swipes(&self) {
        let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let e = unsafe { event.as_ref() };
            if let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate)
                && app.space_swipe_event(e)
            {
                return std::ptr::null_mut();
            }
            event.as_ptr()
        });
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(objc2_app_kit::NSEventMask::ScrollWheel, &block) };
        std::mem::forget(monitor);
    }

    /// The sidebar showing, docked or out, with the pointer over it.
    fn over_sidebar(&self, e: &NSEvent) -> Option<Retained<NSView>> {
        let window = self.ivars().window.borrow().clone()?;
        if e.window(self.mtm()).is_none_or(|w| *w != *window) {
            return None;
        }
        let sidebar = self.ivars().sidebar.borrow().clone()?;
        let shown = self.sidebar_visible() || self.ivars().float.out.get();
        let p = sidebar.convertPoint_fromView(e.locationInWindow(), None);
        let b = sidebar.bounds();
        (shown && !sidebar.isHidden() && p.x >= 0.0 && p.y >= 0.0 && p.x <= b.size.width && p.y <= b.size.height).then(|| sidebar.into_super())
    }

    /// One scroll event: true when the swipe took it.
    fn space_swipe_event(&self, e: &NSEvent) -> bool {
        let (ph, momentum) = (phase(e.phase()), phase(e.momentumPhase()));
        let busy = STATE.with(|s| s.borrow().live.is_some() || s.borrow().settling);
        // A gesture that started over the sidebar keeps going there wherever the pointer goes.
        if !busy {
            if !self.ivars().settings.borrow().swipe_between_spaces || self.library_page().is_some() || !e.hasPreciseScrollingDeltas() {
                return false;
            }
            if self.over_sidebar(e).is_none() {
                // Still let the axis see a new gesture start, so it decides afresh.
                if matches!(ph, Phase::Began | Phase::MayBegin) {
                    STATE.with(|s| s.borrow_mut().axis = GestureAxis::default());
                }
                return false;
            }
        }
        let route = STATE.with(|s| s.borrow_mut().axis.route(ph, momentum, e.scrollingDeltaX(), e.scrollingDeltaY()));
        if route == Route::List && !busy {
            return false;
        }
        // The swipe's own momentum, and anything while it settles: taken, and nothing more.
        if momentum != Phase::None || STATE.with(|s| s.borrow().settling) {
            return true;
        }
        let now = crate::keys::now();
        match ph {
            Phase::Began | Phase::Changed | Phase::Stationary => {
                if STATE.with(|s| s.borrow().live.is_none()) && !self.start_space_swipe() {
                    return route == Route::Swipe;
                }
                STATE.with(|s| {
                    if let Some(live) = s.borrow_mut().live.as_mut() {
                        live.swipe.moved(e.scrollingDeltaX(), now);
                    }
                });
                self.show_space_swipe();
            }
            Phase::Ended | Phase::Cancelled => {
                let outcome = STATE.with(|s| s.borrow().live.as_ref().map(|l| if ph == Phase::Cancelled { Outcome::Stay } else { l.swipe.ended(now) }));
                if let Some(outcome) = outcome {
                    self.end_space_swipe(outcome);
                }
            }
            _ => {}
        }
        true
    }

    fn start_space_swipe(&self) -> bool {
        let Some(scroll) = self.ivars().sidebar_scroll.borrow().clone() else { return false };
        let Some(current) = self.ivars().space.get() else { return false };
        let (previous, next) = self.with_doc(|d| (d.space_beside(current, -1).is_some(), d.space_beside(current, 1).is_some()));
        let width = scroll.frame().size.width;
        if let Some(sidebar) = self.ivars().sidebar.borrow().as_ref() {
            sidebar.setClipsToBounds(true);
        }
        STATE.with(|s| {
            s.borrow_mut().live = Some(Live { swipe: SpaceSwipe::new(width, previous, next), base: scroll.frame(), disc: None, full: false });
        });
        true
    }

    /// The list where the fingers have it, and the new space's disc.
    fn show_space_swipe(&self) {
        let Some(scroll) = self.ivars().sidebar_scroll.borrow().clone() else { return };
        let Some(sidebar) = self.ivars().sidebar.borrow().clone() else { return };
        let mtm = self.mtm();
        let haptics = self.ivars().settings.borrow().haptic_feedback_on_space_swipe;
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let Some(live) = s.live.as_mut() else { return };
            let offset = live.swipe.offset();
            let width = live.base.size.width.max(1.0);
            scroll.setFrameOrigin(NSPoint::new(live.base.origin.x + offset, live.base.origin.y));
            scroll.setAlphaValue(1.0 - (offset.abs() / width).min(1.0) * 0.7);
            let shown = live.swipe.disc_shown();
            if shown > 0.0 && live.disc.is_none() {
                let disc = NSImageView::new(mtm);
                disc.setContentTintColor(Some(&crate::ui::ns_color(self.palette().text_primary)));
                sidebar.addSubview(&disc);
                live.disc = Some(disc);
            }
            let full = live.swipe.ring() >= 1.0;
            if let Some(disc) = &live.disc {
                let sw = sidebar.bounds().size;
                let (start, rest) = (sw.width + 5.0, sw.width - 12.0 - DISC);
                disc.setFrame(crate::ui::rect(start + shown * (rest - start), (sw.height - DISC) / 2.0, DISC, DISC));
                disc.setAlphaValue((shown / 0.2).min(1.0));
                if full != live.full || disc.image().is_none() {
                    disc.setImage(crate::ui::symbol(if full { "plus.circle.fill" } else { "plus.circle" }).as_deref());
                    disc.setSymbolConfiguration(Some(&objc2_app_kit::NSImageSymbolConfiguration::configurationWithPointSize_weight(24.0, 0.0)));
                }
            }
            if full != live.full {
                live.full = full;
                if haptics {
                    tick();
                }
            }
        });
    }

    /// The fingers lifted: the list glides to where the swipe went, and that happens.
    fn end_space_swipe(&self, outcome: Outcome) {
        let Some(live) = STATE.with(|s| s.borrow_mut().live.take()) else { return };
        let Some(scroll) = self.ivars().sidebar_scroll.borrow().clone() else { return };
        if let Some(disc) = &live.disc {
            disc.removeFromSuperview();
        }
        let base = live.base;
        let width = base.size.width;
        let away = match outcome {
            Outcome::Next => -width,
            Outcome::Previous => width,
            _ => 0.0,
        };
        if away != 0.0 && self.ivars().settings.borrow().haptic_feedback_on_space_swipe {
            tick();
        }
        STATE.with(|s| s.borrow_mut().settling = true);
        let glide = scroll.clone();
        let to = NSPoint::new(base.origin.x + away, base.origin.y);
        let done = block2::RcBlock::new(move || {
            crate::work::on_main(move |app| app.space_swipe_landed(outcome, base));
        });
        NSAnimationContext::runAnimationGroup_completionHandler(
            &block2::RcBlock::new(move |ctx: std::ptr::NonNull<NSAnimationContext>| {
                unsafe { ctx.as_ref() }.setDuration(0.18);
                objc2_app_kit::NSAnimatablePropertyContainer::animator(&*glide).setFrameOrigin(to);
                objc2_app_kit::NSAnimatablePropertyContainer::animator(&*glide).setAlphaValue(if away == 0.0 { 1.0 } else { 0.3 });
            }),
            Some(&done),
        );
    }

    /// Where the swipe let go, once the list got there: the new space's list comes in from the
    /// other side, the Library opens, or a new space is asked for.
    fn space_swipe_landed(&self, outcome: Outcome, base: NSRect) {
        let Some(scroll) = self.ivars().sidebar_scroll.borrow().clone() else { return };
        let finish = |app: &AppDelegate| {
            STATE.with(|s| s.borrow_mut().settling = false);
            if let Some(sidebar) = app.ivars().sidebar.borrow().as_ref() {
                sidebar.setClipsToBounds(false);
            }
        };
        let step = match outcome {
            Outcome::Next => 1,
            Outcome::Previous => -1,
            _ => 0,
        };
        if step == 0 {
            scroll.setFrame(base);
            scroll.setAlphaValue(1.0);
            finish(self);
            match outcome {
                Outcome::Library => {
                    let page = self.ivars().library.borrow().last_page.unwrap_or(ebrowser_core::library::LibraryPage::Archive);
                    self.show_library(page);
                }
                Outcome::NewSpace => {
                    // After this turn, so the dialog doesn't come up inside the gesture.
                    crate::work::on_main(|app| {
                        let _: () = unsafe { objc2::msg_send![app, newSpace: Option::<&objc2::runtime::AnyObject>::None] };
                    });
                }
                _ => {}
            }
            return;
        }
        let Some(current) = self.ivars().space.get() else { return finish(self) };
        if let Some(next) = self.with_doc(|d| d.space_beside(current, step)) {
            self.focus_space(next);
        }
        // The new space's list in from the side the fingers came from.
        let width = base.size.width;
        scroll.setFrame(NSRect::new(NSPoint::new(base.origin.x + width * step as f64, base.origin.y), base.size));
        scroll.setAlphaValue(0.3);
        let glide = scroll.clone();
        let done = block2::RcBlock::new(move || {
            crate::work::on_main(move |app| {
                if let Some(scroll) = app.ivars().sidebar_scroll.borrow().as_ref() {
                    scroll.setFrame(base);
                    scroll.setAlphaValue(1.0);
                }
                STATE.with(|s| s.borrow_mut().settling = false);
                if let Some(sidebar) = app.ivars().sidebar.borrow().as_ref() {
                    sidebar.setClipsToBounds(false);
                }
            });
        });
        NSAnimationContext::runAnimationGroup_completionHandler(
            &block2::RcBlock::new(move |ctx: std::ptr::NonNull<NSAnimationContext>| {
                unsafe { ctx.as_ref() }.setDuration(0.2);
                objc2_app_kit::NSAnimatablePropertyContainer::animator(&*glide).setFrameOrigin(base.origin);
                objc2_app_kit::NSAnimatablePropertyContainer::animator(&*glide).setAlphaValue(1.0);
            }),
            Some(&done),
        );
    }
}

/// The trackpad's tick, as a page settles or the ring fills.
fn tick() {
    let performer = objc2_app_kit::NSHapticFeedbackManager::defaultPerformer();
    performer.performFeedbackPattern_performanceTime(objc2_app_kit::NSHapticFeedbackPattern::Alignment, objc2_app_kit::NSHapticFeedbackPerformanceTime::Now);
}
