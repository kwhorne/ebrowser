//! Settings ▸ Search: the search engines with a keyword, which Tab (or Space, where asked) scopes
//! the command bar to. Cra edits them on Chromium's chrome://settings/searchEngines; ebrowser
//! has no Chromium, so they are listed here, added and removed, and kept in search_engines.json.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::{NSAlert, NSButton, NSColor, NSFont};
use objc2_foundation::NSString;

use crate::AppDelegate;
use crate::ui::{self, FlippedView, label, rect};

impl AppDelegate {
    pub(crate) fn save_search_engines(&self) {
        crate::save_file(&crate::data_folder().join("search_engines.json"), &*self.ivars().search_engines.borrow());
    }

    /// The list in Settings ▸ Search, drawn again after each change.
    pub(crate) fn refresh_search_pane(&self) {
        let mtm = self.mtm();
        let views = self.ivars().settings_ui.views.borrow();
        let Some(v) = views.as_ref() else { return };
        let list: &FlippedView = &v.keywords;
        for s in list.subviews().to_vec() {
            s.removeFromSuperview();
        }
        let width = v.keywords_scroll.contentSize().width;
        let engines = self.ivars().search_engines.borrow();
        let row_h = 40.0;
        let mut y = 0.0;
        for k in engines.listed() {
            let name = label(mtm, &k.name, &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
            name.setFrame(rect(12.0, y + 4.0, width - 220.0, 17.0));
            list.addSubview(&name);
            let shown = ebrowser_core::command_bar::human_url(&ebrowser_core::site_search::expand(&k.url, "QUERYMARK")).replace("QUERYMARK", "%s");
            let url = label(mtm, &shown, &NSFont::systemFontOfSize(11.0), &NSColor::secondaryLabelColor());
            url.setFrame(rect(12.0, y + 21.0, width - 220.0, 15.0));
            list.addSubview(&url);
            let key = label(mtm, &k.keyword, &NSFont::monospacedSystemFontOfSize_weight(12.0, unsafe { objc2_app_kit::NSFontWeightRegular }), &NSColor::labelColor());
            key.setFrame(rect(width - 200.0, y + 11.0, 100.0, 17.0));
            list.addSubview(&key);
            let remove = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Remove"), Some(self.as_any()), Some(sel!(settingsRemoveKeyword:)), mtm) };
            remove.setFrame(rect(width - 96.0, y + 6.0, 84.0, 28.0));
            ui::mark_control(&remove, &k.keyword);
            list.addSubview(&remove);
            y += row_h;
        }
        if y == 0.0 {
            let none = label(mtm, "No keywords. Add one, or import Arc's under Import.", &NSFont::systemFontOfSize(12.0), &NSColor::secondaryLabelColor());
            none.setFrame(rect(12.0, 12.0, width - 24.0, 18.0));
            list.addSubview(&none);
            y = 40.0;
        }
        let height = y.max(v.keywords_scroll.contentSize().height);
        list.setFrame(rect(0.0, 0.0, width, height));
    }

    /// Add…: a name, a keyword and an address with %s, asked again with the reason until right.
    pub(crate) fn keyword_add(&self) {
        let mtm = self.mtm();
        let mut values = vec![String::new(), String::new(), String::new()];
        let mut info = "Type the keyword in the command bar and press Tab to search there. Put %s in the URL where the search goes.".to_string();
        loop {
            let fields = [("Name", values[0].as_str()), ("Keyword", values[1].as_str()), ("URL with %s in place of the search", values[2].as_str())];
            let Some(answer) = ui::ask(mtm, "Add Search Engine", &info, "Add", &fields) else { return };
            values = answer;
            match self.ivars().search_engines.borrow_mut().add(&values[0], &values[1], &values[2]) {
                Ok(()) => break,
                Err(e) => info = e.message().to_string(),
            }
        }
        self.save_search_engines();
        self.refresh_search_pane();
    }

    /// Remove: the engine the row's button names, after asking.
    pub(crate) fn keyword_remove(&self, sender: &AnyObject) {
        let Some(keyword) = ui::mark_of(sender) else { return };
        let name = self.ivars().search_engines.borrow().keywords.iter().find(|k| k.keyword == keyword).map(|k| k.name.clone());
        let Some(name) = name else { return };
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(&format!("Remove “{name}”?")));
        alert.setInformativeText(&NSString::from_str(&format!("“{keyword}” will no longer search {name} from the command bar.")));
        alert.addButtonWithTitle(&NSString::from_str("Remove"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        if alert.runModal() != objc2_app_kit::NSAlertFirstButtonReturn {
            return;
        }
        if self.ivars().search_engines.borrow_mut().remove(&keyword) {
            self.save_search_engines();
            self.refresh_search_pane();
        }
    }

    pub(crate) fn keyword_space_toggled(&self, on: bool) {
        self.ivars().search_engines.borrow_mut().space_triggers = on;
        self.save_search_engines();
    }

    /// Settings ▸ Search's pane.
    pub(crate) fn search_pane(&self, target: &AnyObject) -> (Retained<FlippedView>, Retained<FlippedView>, Retained<objc2_app_kit::NSScrollView>) {
        let mtm = self.mtm();
        let (width, height, left) = (crate::settings::WIDTH, crate::settings::HEIGHT, crate::settings::LEFT);
        let pane = FlippedView::new(mtm, rect(0.0, 0.0, width - 40.0, height - 60.0));
        pane.addSubview(&crate::settings::heading(mtm, "Keyword Shortcuts", 20.0));
        pane.addSubview(&crate::settings::note(
            mtm,
            "Type a keyword in the command bar and press Tab to search that site: “yt cats” searches YouTube. Arc's sites (YouTube, GitHub, Wikipedia…) are offered as you type their name.",
            46.0,
            48.0,
        ));
        let space = self.ivars().search_engines.borrow().space_triggers;
        pane.addSubview(&crate::settings::checkbox(mtm, "Space after a keyword works as Tab", space, 0, target, sel!(settingsKeywordSpace:), 98.0));
        let scroll = objc2_app_kit::NSScrollView::initWithFrame(objc2_app_kit::NSScrollView::alloc(mtm), rect(left, 132.0, width - 2.0 * left - 20.0, height - 260.0));
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
        let list = FlippedView::new(mtm, rect(0.0, 0.0, width - 2.0 * left - 24.0, 10.0));
        scroll.setDocumentView(Some(&list));
        pane.addSubview(&scroll);
        let add = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Add…"), Some(target), Some(sel!(settingsAddKeyword:)), mtm) };
        add.setFrame(rect(left - 6.0, height - 120.0, 100.0, 32.0));
        pane.addSubview(&add);
        (pane, list, scroll)
    }
}
