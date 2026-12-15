//! Settings ▸ Advanced, Privacy and Icon: the parts of Cra's panes that apply to ebrowser.
//! Cra's Chromium engine, updater, Boosts, sync, telemetry and content blocking are not here:
//! ebrowser has no such services (content blocking is still to come).

use crate::settings::{checkbox, heading, note, Switch, LEFT, WIDTH};
use crate::ui::{label, rect, FlippedView};
use crate::{data_folder, AppDelegate};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{sel, AnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication, NSButton, NSColor, NSFont, NSImage, NSImageView, NSPopUpButton, NSView};
use objc2_foundation::{NSArray, NSString};

/// Cra's CommandBarRowWindow choices.
pub(crate) const RECENT_ROWS: [i64; 4] = [5, 10, 15, 20];
pub(crate) const RESULT_ROWS: [i64; 3] = [15, 20, 30];
/// Clear browsing data's time ranges, in seconds; None is all time.
const CLEAR_RANGES: [(&str, Option<i64>); 5] =
    [("the last hour", Some(3600)), ("the last 24 hours", Some(86_400)), ("the last 7 days", Some(7 * 86_400)), ("the last 4 weeks", Some(28 * 86_400)), ("all time", None)];

fn popup(mtm: objc2::MainThreadMarker, items: &[String], selected: usize, target: &AnyObject, action: objc2::runtime::Sel, frame: objc2_foundation::NSRect) -> Retained<NSPopUpButton> {
    let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame, false);
    for i in items {
        p.addItemWithTitle(&NSString::from_str(i));
    }
    p.selectItemAtIndex(selected as isize);
    unsafe {
        p.setTarget(Some(target));
        p.setAction(Some(action));
    }
    p
}

fn text(mtm: objc2::MainThreadMarker, s: &str, x: f64, y: f64, w: f64) -> Retained<NSView> {
    let l = label(mtm, s, &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
    l.setFrame(rect(x, y, w, 20.0));
    l.into_super().into_super()
}

/// The line under My filters: how many of its lines work.
fn rule_count(text: &str) -> String {
    match ebrowser_core::my_filters::count(text) {
        0 => "No rules".to_string(),
        1 => "1 rule".to_string(),
        n => format!("{n} rules"),
    }
}

fn button(mtm: objc2::MainThreadMarker, title: &str, target: &AnyObject, action: objc2::runtime::Sel, x: f64, y: f64, w: f64) -> Retained<NSButton> {
    let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(target), Some(action), mtm) };
    b.setFrame(rect(x, y, w, 32.0));
    b
}

fn icon_file() -> std::path::PathBuf {
    data_folder().join("app-icon.png")
}

impl AppDelegate {
    pub(crate) fn advanced_pane(&self, target: &AnyObject) -> Retained<FlippedView> {
        let mtm = self.mtm();
        let s = self.ivars().settings.borrow().clone();
        let pane = FlippedView::new(mtm, rect(0.0, 0.0, WIDTH - 40.0, crate::settings::HEIGHT - 60.0));
        let full = WIDTH - 2.0 * LEFT - 20.0;
        pane.addSubview(&heading(mtm, "Command bar", 20.0));
        pane.addSubview(&checkbox(mtm, "Fill the command bar with the site’s color", s.command_bar_site_color, Switch::CommandBarSiteColor as isize, target, sel!(settingsToggle:), 48.0));
        pane.addSubview(&note(mtm, "When Tab starts a search on a site, like YouTube or GitHub, the command bar takes that site’s color for a moment.", 72.0, 20.0));
        pane.addSubview(&text(mtm, "Recent tabs", LEFT, 102.0, 160.0));
        let recent: Vec<String> = RECENT_ROWS.iter().map(|n| n.to_string()).collect();
        let at = RECENT_ROWS.iter().position(|n| *n == s.command_bar_recent_rows).unwrap_or(0);
        pane.addSubview(&popup(mtm, &recent, at, target, sel!(settingsRecentRows:), rect(LEFT + 170.0, 98.0, 90.0, 26.0)));
        pane.addSubview(&text(mtm, "Results", LEFT, 136.0, 160.0));
        let results: Vec<String> = RESULT_ROWS.iter().map(|n| n.to_string()).collect();
        let at = RESULT_ROWS.iter().position(|n| *n == s.command_bar_rows).unwrap_or(0);
        pane.addSubview(&popup(mtm, &results, at, target, sel!(settingsResultRows:), rect(LEFT + 170.0, 132.0, 90.0, 26.0)));
        pane.addSubview(&note(mtm, "How many rows the command bar lists before you type, and once you type. Five show at once; scroll or use the arrow keys for the rest.", 164.0, 20.0));
        pane.addSubview(&checkbox(mtm, "Only this space’s tabs", s.command_bar_current_space_only, Switch::CommandBarCurrentSpaceOnly as isize, target, sel!(settingsToggle:), 192.0));
        pane.addSubview(&note(mtm, "The command bar finds open tabs in the space you’re in, not in all your spaces on its profile.", 216.0, 20.0));

        pane.addSubview(&heading(mtm, "Opening and quitting", 260.0));
        pane.addSubview(&checkbox(mtm, "Start on a new tab", s.start_on_new_tab, Switch::StartOnNewTab as isize, target, sel!(settingsToggle:), 288.0));
        pane.addSubview(&note(mtm, "When ebrowser opens, it starts on a new tab instead of the tab you used last.", 312.0, 20.0));
        pane.addSubview(&checkbox(mtm, "Keep ebrowser in the menu bar", s.keep_in_menu_bar, Switch::KeepInMenuBar as isize, target, sel!(settingsToggle:), 340.0));
        pane.addSubview(&note(mtm, "⌘Q closes ebrowser’s windows but leaves it running in the menu bar, so a Little Window opens at once. Quit it from the menu bar.", 364.0, 34.0));

        pane.addSubview(&heading(mtm, "Your data", 412.0));
        pane.addSubview(&text(mtm, "Export spaces and pinned tabs", LEFT, 442.0, full - 140.0));
        pane.addSubview(&button(mtm, "Export…", target, sel!(settingsExportBookmarks:), WIDTH - LEFT - 150.0, 436.0, 110.0));
        pane.addSubview(&note(mtm, "Every space’s favorites, pinned tabs and folders as a bookmarks file that Chrome, Safari, Firefox and other browsers can import.", 466.0, 34.0));

        pane.addSubview(&heading(mtm, "About", 520.0));
        let version = label(mtm, &format!("ebrowser {}", env!("CARGO_PKG_VERSION")), &NSFont::boldSystemFontOfSize(14.0), &NSColor::labelColor());
        version.setFrame(rect(LEFT, 548.0, full, 20.0));
        pane.addSubview(&version);
        let folder = label(mtm, &data_folder().display().to_string(), &NSFont::systemFontOfSize(11.0), &NSColor::secondaryLabelColor());
        folder.setSelectable(true);
        folder.setFrame(rect(LEFT, 570.0, full, 18.0));
        pane.addSubview(&folder);
        pane
    }

    pub(crate) fn privacy_pane(&self, target: &AnyObject) -> Retained<FlippedView> {
        let mtm = self.mtm();
        let s = self.ivars().settings.borrow().clone();
        let pane = FlippedView::new(mtm, rect(0.0, 0.0, WIDTH - 40.0, crate::settings::HEIGHT - 60.0));
        pane.addSubview(&heading(mtm, "Connection security", 20.0));
        pane.addSubview(&checkbox(mtm, "Always use secure connections", s.https_only, Switch::HttpsOnly as isize, target, sel!(settingsToggle:), 48.0));
        pane.addSubview(&note(mtm, "Pages load over HTTPS. Before opening a public site that doesn’t support it, ebrowser warns you first. Addresses on your own network, such as 192.168… or a .local name, load as they are.", 72.0, 34.0));

        pane.addSubview(&heading(mtm, "Clear browsing data", 128.0));
        pane.addSubview(&text(mtm, "Clear from", LEFT, 158.0, 90.0));
        let ranges: Vec<String> = CLEAR_RANGES.iter().map(|(t, _)| t.to_string()).collect();
        let range = popup(mtm, &ranges, self.ivars().clear_range.get(), target, sel!(settingsClearRange:), rect(LEFT + 90.0, 154.0, 180.0, 26.0));
        pane.addSubview(&range);
        pane.addSubview(&button(mtm, "Clear…", target, sel!(settingsClearData:), LEFT + 290.0, 152.0, 100.0));
        pane.addSubview(&note(mtm, "History, cookies, cached files and site data for the profile of the space you’re in. History you clear also leaves the command bar. Passwords and the Archive stay.", 188.0, 34.0));

        pane.addSubview(&heading(mtm, "Data ebrowser sends", 244.0));
        pane.addSubview(&note(mtm, "None of its own: no usage stats, crash reports or accounts. Search suggestions send what you type in the command bar to your search engine, without cookies; turn them off in Settings ▸ Search. Site icons are fetched from the sites themselves.", 270.0, 52.0));

        // Cra's Content blocking: the built-in lists (AdAway, Anudeep's Blacklist), in the app.
        pane.addSubview(&heading(mtm, "Content blocking", 340.0));
        pane.addSubview(&checkbox(mtm, "Block ads and trackers", s.block_ads_and_trackers(), Switch::BlockAdsAndTrackers as isize, target, sel!(settingsToggle:), 368.0));
        pane.addSubview(&note(mtm, "Requests to known ad and tracker domains are cancelled, unless the domain belongs to the site you’re on. The lists come with ebrowser; nothing is downloaded. To let one site load everything, choose View ▸ Ad Blocking on This Site and reload the page.", 392.0, 52.0));

        // Cra's Custom filters: the person's own rules (ebrowser_core::my_filters).
        pane.addSubview(&heading(mtm, "Custom filters", 456.0));
        pane.addSubview(&checkbox(mtm, "Use my filters", s.personal_filters_enabled, Switch::PersonalFilters as isize, target, sel!(settingsToggle:), 484.0));
        pane.addSubview(&note(mtm, "One domain, network rule, exception or element filter per line. To allow network requests on a site, enter @@||example.org^$document.", 506.0, 34.0));
        let scroll = objc2_app_kit::NSScrollView::initWithFrame(objc2_app_kit::NSScrollView::alloc(mtm), rect(LEFT, 544.0, WIDTH - 40.0 - 2.0 * LEFT, 72.0));
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
        let size = scroll.contentSize();
        let editor = objc2_app_kit::NSTextView::initWithFrame(objc2_app_kit::NSTextView::alloc(mtm), rect(0.0, 0.0, size.width, size.height));
        editor.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(12.0, 0.0)));
        editor.setRichText(false);
        editor.setAutomaticQuoteSubstitutionEnabled(false);
        editor.setAutomaticDashSubstitutionEnabled(false);
        editor.setAutomaticTextReplacementEnabled(false);
        editor.setAutomaticSpellingCorrectionEnabled(false);
        editor.setString(&NSString::from_str(s.personal_block_filters.as_deref().unwrap_or("")));
        objc2_app_kit::NSAccessibility::setAccessibilityLabel(&*editor, Some(&NSString::from_str("Custom filters")));
        editor.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable);
        scroll.setDocumentView(Some(&editor));
        pane.addSubview(&scroll);
        let count = label(mtm, &rule_count(s.personal_block_filters.as_deref().unwrap_or("")), &NSFont::systemFontOfSize(12.0), &NSColor::secondaryLabelColor());
        count.setFrame(rect(LEFT, 628.0, 300.0, 18.0));
        pane.addSubview(&count);
        pane.addSubview(&button(mtm, "Save Changes", target, sel!(settingsSaveFilters:), WIDTH - 40.0 - LEFT - 140.0, 620.0, 140.0));
        *self.ivars().filter_views.borrow_mut() = Some((editor, count));
        pane
    }

    /// My filters' Save Changes: the text kept (nothing for only blank lines), the count shown
    /// again, and the pages block with it from their next load.
    pub(crate) fn settings_save_filters(&self) {
        let Some((editor, count)) = self.ivars().filter_views.borrow().clone() else { return };
        let text = editor.string().to_string();
        let kept = if text.trim().is_empty() { None } else { Some(text) };
        count.setStringValue(&NSString::from_str(&rule_count(kept.as_deref().unwrap_or(""))));
        self.ivars().settings.borrow_mut().personal_block_filters = kept;
        self.save_settings();
        self.update_content_blocking();
    }

    pub(crate) fn icon_pane(&self, target: &AnyObject) -> Retained<FlippedView> {
        let mtm = self.mtm();
        let pane = FlippedView::new(mtm, rect(0.0, 0.0, WIDTH - 40.0, crate::settings::HEIGHT - 60.0));
        pane.addSubview(&heading(mtm, "Icon", 20.0));
        let preview = NSImageView::new(mtm);
        preview.setFrame(rect(LEFT, 50.0, 128.0, 128.0));
        pane.addSubview(&preview);
        pane.addSubview(&button(mtm, "Choose Image…", target, sel!(settingsIconChoose:), LEFT + 150.0, 70.0, 150.0));
        let remove = button(mtm, "Use the Default Icon", target, sel!(settingsIconRemove:), LEFT + 150.0, 108.0, 190.0);
        pane.addSubview(&remove);
        pane.addSubview(&note(mtm, "Your own picture for ebrowser in the Dock and the app switcher. A PNG, JPEG, HEIC or PDF; square pictures look best.", 190.0, 34.0));

        // Cra's composed icons, with ebrowser's own "e": every mark goes with every background.
        use ebrowser_core::app_icon::{BACKGROUNDS, DEFAULT, MARKS, parse};
        pane.addSubview(&heading(mtm, "Mark and background", 244.0));
        let (mark, background) = parse(&crate::app_icon::saved_pick().unwrap_or_else(|| DEFAULT.to_string())).unwrap_or(("white", "classic"));
        pane.addSubview(&text(mtm, "Mark", LEFT, 278.0, 110.0));
        let names: Vec<String> = MARKS.iter().map(|m| m.name.to_string()).collect();
        let marks = popup(mtm, &names, MARKS.iter().position(|m| m.id == mark).unwrap_or(0), target, sel!(settingsIconMark:), rect(LEFT + 110.0, 274.0, 160.0, 26.0));
        pane.addSubview(&marks);
        pane.addSubview(&text(mtm, "Background", LEFT, 312.0, 110.0));
        let names: Vec<String> = BACKGROUNDS.iter().map(|b| b.name.to_string()).collect();
        let backgrounds = popup(mtm, &names, BACKGROUNDS.iter().position(|b| b.id == background).unwrap_or(0), target, sel!(settingsIconBackground:), rect(LEFT + 110.0, 308.0, 160.0, 26.0));
        pane.addSubview(&backgrounds);
        pane.addSubview(&note(mtm, "ebrowser’s “e” in one of four colours on one of ten backgrounds. Auto follows your Mac: sand in Light, midnight in Dark. The Dock and the app switcher show it; Finder keeps the icon in the app.", 344.0, 52.0));
        *self.ivars().icon_popups.borrow_mut() = Some((marks, backgrounds));
        *self.ivars().icon_views.borrow_mut() = Some((preview, remove));
        self.refresh_icon_pane();
        pane
    }

    pub(crate) fn refresh_icon_pane(&self) {
        let Some((preview, remove)) = self.ivars().icon_views.borrow().clone() else { return };
        let app = NSApplication::sharedApplication(self.mtm());
        let shown = self.ivars().icon_shown.borrow().clone();
        preview.setImage(shown.or_else(|| app.applicationIconImage()).as_deref());
        let pick = crate::app_icon::saved_pick();
        remove.setEnabled(icon_file().exists() || pick.is_some());
        if let Some((marks, backgrounds)) = self.ivars().icon_popups.borrow().as_ref() {
            use ebrowser_core::app_icon::{BACKGROUNDS, DEFAULT, MARKS, parse};
            let (mark, background) = parse(pick.as_deref().unwrap_or(DEFAULT)).unwrap_or(("white", "classic"));
            marks.selectItemAtIndex(MARKS.iter().position(|m| m.id == mark).unwrap_or(0) as isize);
            backgrounds.selectItemAtIndex(BACKGROUNDS.iter().position(|b| b.id == background).unwrap_or(0) as isize);
        }
    }

    /// A Mark or Background picked: the pair kept and shown in the Dock; the default pair is the
    /// icon in the app, so nothing is kept for it. A picture of one's own goes.
    pub(crate) fn settings_icon_compose(&self, mark: Option<isize>, background: Option<isize>) {
        use ebrowser_core::app_icon::{BACKGROUNDS, DEFAULT, MARKS, id, parse};
        let (now_mark, now_background) = parse(&crate::app_icon::saved_pick().unwrap_or_else(|| DEFAULT.to_string())).unwrap_or(("white", "classic"));
        let pick = |i: Option<isize>, parts: &[ebrowser_core::app_icon::Part], now: &'static str| {
            i.and_then(|i| usize::try_from(i).ok()).and_then(|i| parts.get(i)).map(|p| p.id).unwrap_or(now)
        };
        let chosen = id(pick(mark, &MARKS, now_mark), pick(background, &BACKGROUNDS, now_background));
        let _ = std::fs::remove_file(icon_file());
        if chosen == DEFAULT {
            let _ = std::fs::remove_file(crate::app_icon::pick_file());
        } else {
            if let Err(e) = std::fs::write(crate::app_icon::pick_file(), &chosen) {
                eprintln!("ebrowser: the icon pick couldn't be kept: {e}");
            }
        }
        self.apply_app_icon();
        self.refresh_icon_pane();
    }

    /// The icon chosen before, at launch.
    pub(crate) fn apply_app_icon(&self) {
        let app = NSApplication::sharedApplication(self.mtm());
        let image = self.chosen_icon();
        unsafe { app.setApplicationIconImage(image.as_deref()) };
        // What the Settings preview shows: AppKit hands back the icon it had until later.
        *self.ivars().icon_shown.borrow_mut() = image;
    }

    /// A picture of one's own, else a composed pick; None for the icon in the app.
    fn chosen_icon(&self) -> Option<Retained<NSImage>> {
        let path = NSString::from_str(&icon_file().display().to_string());
        icon_file()
            .exists()
            .then(|| NSImage::initWithContentsOfFile(NSImage::alloc(), &path))
            .flatten()
            .or_else(|| crate::app_icon::picked_image(self.mtm()))
    }

    pub(crate) fn settings_icon_choose(&self) {
        let panel = objc2_app_kit::NSOpenPanel::openPanel(self.mtm());
        panel.setAllowsMultipleSelection(false);
        panel.setCanChooseDirectories(false);
        #[allow(deprecated)]
        {
            let types: Vec<Retained<NSString>> = ["png", "jpg", "jpeg", "heic", "tiff", "pdf", "icns"].iter().map(|t| NSString::from_str(t)).collect();
            panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&types)));
        }
        panel.setMessage(Some(&NSString::from_str("Choose a picture for ebrowser’s icon")));
        panel.setPrompt(Some(&NSString::from_str("Choose")));
        if panel.runModal() != objc2_app_kit::NSModalResponseOK {
            return;
        }
        let Some(url) = panel.URL() else { return };
        let png = NSImage::initWithContentsOfURL(NSImage::alloc(), &url).and_then(|i| crate::icon_picker::png_of(&i, 1024.0));
        match png.and_then(|bytes| std::fs::write(icon_file(), bytes).ok()) {
            Some(()) => {
                // One's own picture takes the composed pick's place.
                let _ = std::fs::remove_file(crate::app_icon::pick_file());
                self.apply_app_icon();
                self.refresh_icon_pane();
            }
            None => {
                let alert = NSAlert::new(self.mtm());
                alert.setMessageText(&NSString::from_str("That picture can’t be used"));
                alert.setInformativeText(&NSString::from_str("Choose a PNG, JPEG, HEIC, TIFF or PDF file."));
                alert.runModal();
            }
        }
    }

    pub(crate) fn settings_icon_remove(&self) {
        let _ = std::fs::remove_file(icon_file());
        let _ = std::fs::remove_file(crate::app_icon::pick_file());
        self.apply_app_icon();
        self.refresh_icon_pane();
    }

    pub(crate) fn settings_rows(&self, results: bool, index: isize) {
        let Ok(i) = usize::try_from(index) else { return };
        {
            let mut s = self.ivars().settings.borrow_mut();
            if results {
                let Some(n) = RESULT_ROWS.get(i) else { return };
                s.command_bar_rows = *n;
            } else {
                let Some(n) = RECENT_ROWS.get(i) else { return };
                s.command_bar_recent_rows = *n;
            }
        }
        self.save_settings();
    }

    pub(crate) fn settings_export_bookmarks(&self) {
        let panel = objc2_app_kit::NSSavePanel::savePanel(self.mtm());
        panel.setNameFieldStringValue(&NSString::from_str("ebrowser bookmarks.html"));
        panel.setMessage(Some(&NSString::from_str("Export spaces, favorites, pinned tabs and folders as a bookmarks file")));
        if panel.runModal() != objc2_app_kit::NSModalResponseOK {
            return;
        }
        let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| p.to_string()) else { return };
        let html = self.with_doc(|d| ebrowser_core::bookmarks_export::netscape_html(d, ebrowser_core::Timestamp::now()));
        if let Err(e) = std::fs::write(&path, html) {
            let alert = NSAlert::new(self.mtm());
            alert.setMessageText(&NSString::from_str("The bookmarks file couldn’t be saved"));
            alert.setInformativeText(&NSString::from_str(&e.to_string()));
            alert.runModal();
        }
    }

    pub(crate) fn settings_clear_range(&self, index: isize) {
        if let Some(i) = usize::try_from(index).ok().filter(|i| *i < CLEAR_RANGES.len()) {
            self.ivars().clear_range.set(i);
        }
    }

    /// Clear…: the shown space's profile's history and website data from the chosen time on.
    pub(crate) fn settings_clear_data(&self) {
        let (label, seconds) = CLEAR_RANGES[self.ivars().clear_range.get().min(CLEAR_RANGES.len() - 1)];
        let profile = self.ivars().space.get().and_then(|sp| self.with_doc(|d| d.space(sp).and_then(|s| s.profile_id)));
        let name = self.with_doc(|d| d.profile_name(profile));
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(&format!("Clear browsing data from {label}?")));
        alert.setInformativeText(&NSString::from_str(&format!(
            "History, cookies, cached files and site data on the “{name}” profile will be deleted. You may be signed out of sites."
        )));
        alert.addButtonWithTitle(&NSString::from_str("Clear"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return;
        }
        let now = ebrowser_core::Timestamp::now();
        let since = match seconds {
            Some(s) => ebrowser_core::Timestamp::from(now.as_datetime() - chrono::Duration::seconds(s)),
            None => ebrowser_core::Timestamp::from(chrono::DateTime::<chrono::Utc>::UNIX_EPOCH),
        };
        let removed = self.ivars().history.borrow_mut().clear_since(profile, since);
        if removed > 0 {
            self.save_history();
        }
        let store = self.data_store(profile);
        let types = unsafe { objc2_web_kit::WKWebsiteDataStore::allWebsiteDataTypes(self.mtm()) };
        let date = match seconds {
            Some(s) => objc2_foundation::NSDate::dateWithTimeIntervalSinceNow(-(s as f64)),
            None => objc2_foundation::NSDate::distantPast(),
        };
        let done = block2::RcBlock::new(|| {});
        unsafe { store.removeDataOfTypes_modifiedSince_completionHandler(&types, &date, &done) };
    }
}
