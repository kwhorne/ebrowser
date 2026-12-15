//! The page view of a tab: WebKit's, with drags over it asked about first. A link dragged to a
//! pane's edge opens there as a pane (Cra's PageDropRouter, #419); anywhere else the page gets
//! the drag as before, with an enter and an exit each time the drag crosses between the two.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSDragOperation, NSDraggingInfo};
use objc2_foundation::NSRect;
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

#[derive(Default)]
pub struct PageViewIvars {
    /// ebrowser holds the drag now (a pane's edge is under it).
    held: Cell<bool>,
    /// ebrowser took the drop: its conclusion isn't the page's.
    dropped: Cell<bool>,
}

define_class!(
    #[unsafe(super(WKWebView, objc2_app_kit::NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBPageView"]
    #[ivars = PageViewIvars]
    pub struct PageView;

    impl PageView {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            self.route(info, true)
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            self.route(info, false)
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            if self.ivars().held.replace(false) {
                if let Some(app) = crate::drag::app_delegate(self.mtm()) {
                    app.page_drag_exited();
                }
                return;
            }
            unsafe { msg_send![super(self), draggingExited: info] }
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare_for_drag(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            self.ivars().held.get() || unsafe { msg_send![super(self), prepareForDragOperation: info] }
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            if self.ivars().held.replace(false) {
                self.ivars().dropped.set(true);
                crate::drag::app_delegate(self.mtm()).is_some_and(|app| app.page_drag_perform(info))
            } else {
                unsafe { msg_send![super(self), performDragOperation: info] }
            }
        }

        #[unsafe(method(concludeDragOperation:))]
        fn conclude_drag(&self, info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            if self.ivars().dropped.replace(false) {
                return;
            }
            unsafe { msg_send![super(self), concludeDragOperation: info] }
        }
    }
);

impl PageView {
    /// A page made with `config`, as WebKit's own.
    pub fn make(mtm: MainThreadMarker, config: &WKWebViewConfiguration) -> Retained<WKWebView> {
        let this = Self::alloc(mtm).set_ivars(PageViewIvars::default());
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO, configuration: config] };
        view.into_super()
    }

    /// Over a pane's edge ebrowser's proposal, elsewhere the page's; crossing between them tells
    /// the side that loses the drag it left, and the page that gets it back that it came in.
    fn route(&self, info: &ProtocolObject<dyn NSDraggingInfo>, entering: bool) -> NSDragOperation {
        let was_held = self.ivars().held.get();
        let app = crate::drag::app_delegate(self.mtm());
        if let Some(op) = app.as_ref().and_then(|a| a.page_drag_updated(self, info)) {
            if !was_held {
                self.ivars().held.set(true);
                if !entering {
                    let _: () = unsafe { msg_send![super(self), draggingExited: Some(info)] };
                }
            }
            return op;
        }
        if was_held {
            self.ivars().held.set(false);
            if let Some(app) = &app {
                app.page_drag_exited();
            }
            return unsafe { msg_send![super(self), draggingEntered: info] };
        }
        if entering { unsafe { msg_send![super(self), draggingEntered: info] } } else { unsafe { msg_send![super(self), draggingUpdated: info] } }
    }
}
