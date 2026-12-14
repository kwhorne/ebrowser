//! Where on the page a link was pressed, for a Peek to grow from the link itself (Cra's
//! PeekPage.sourceRect): a press on a link posts its rectangle, in the page's CSS pixels.

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{WKContentWorld, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript, WKUserScriptInjectionTime};

pub(crate) const HANDLER: &str = "ebrowserLinkRect";

const SCRIPT: &str = r#"(() => {
  if (window.top !== window) return;
  addEventListener('mousedown', e => {
    if (!e.isTrusted || e.button !== 0) return;
    const a = e.target && e.target.closest && e.target.closest('a[href]');
    if (!a) return;
    const r = a.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) return;
    window.webkit.messageHandlers.ebrowserLinkRect.postMessage({x: r.left, y: r.top, w: r.width, h: r.height});
  }, true);
})();"#;

pub(crate) fn link_script(mtm: MainThreadMarker) -> Retained<WKUserScript> {
    let world = unsafe { WKContentWorld::defaultClientWorld(mtm) };
    unsafe {
        WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            WKUserScript::alloc(mtm),
            &NSString::from_str(SCRIPT),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
            &world,
        )
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBLinkRectReporter"]
    pub(crate) struct LinkRectReporter;

    unsafe impl NSObjectProtocol for LinkRectReporter {}

    unsafe impl WKScriptMessageHandler for LinkRectReporter {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            let Some(dict) = body.downcast_ref::<objc2_foundation::NSDictionary>() else { return };
            let field = |name: &str| -> Option<f64> {
                let value = dict.objectForKey(&NSString::from_str(name))?;
                Some(value.downcast::<objc2_foundation::NSNumber>().ok()?.doubleValue())
            };
            let (Some(x), Some(y), Some(w), Some(h)) = (field("x"), field("y"), field("w"), field("h")) else { return };
            if ![x, y, w, h].iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
                return;
            }
            let Some(page) = (unsafe { message.webView() }) else { return };
            if let Some(app) = crate::little::app_delegate(self.mtm()) {
                app.note_link_rect(&page, x, y, w, h);
            }
        }
    }
);

impl LinkRectReporter {
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}
