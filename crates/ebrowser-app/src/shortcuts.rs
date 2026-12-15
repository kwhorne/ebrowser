//! Settings ▸ Shortcuts and keybindings.json (Cra's KeyBindingRegistry and ShortcutsPane): every
//! menu bar command with its key, searched by name or by key, given another key by pressing it, or
//! none, or its own back. What changed is kept in keybindings.json, in Cra's format, and put on
//! the menu items, so the menus show it and the keys work at once.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::{NSButton, NSColor, NSEvent, NSEventModifierFlags, NSFont, NSMenu, NSMenuItem};
use objc2_foundation::{MainThreadMarker, NSString};

use ebrowser_core::key_bindings::{self as kb, KeyBindings, KeyChord, RecordingStep, ShortcutPriority};

use crate::AppDelegate;
use crate::ui::{self, FlippedView, label, rect};

/// A menu bar command Settings ▸ Shortcuts lists.
pub(crate) struct ShortcutAction {
    /// Its selector without the colon ("newTab", "closeTab"), Cra's ids where they agree.
    pub id: String,
    pub name: String,
    /// The menu it is in.
    pub section: String,
    /// The key it has when keybindings.json says nothing.
    pub defaults: Vec<KeyChord>,
    pub item: Retained<NSMenuItem>,
}

#[derive(Default)]
pub(crate) struct ShortcutState {
    pub actions: std::cell::RefCell<Vec<ShortcutAction>>,
    pub bindings: std::cell::RefCell<KeyBindings>,
    /// The action whose key is being recorded.
    pub recording: std::cell::RefCell<Option<String>>,
    /// The key recorded goes after the action's keys, not in their place.
    pub adding: std::cell::Cell<bool>,
    pub query: std::cell::RefCell<String>,
}

fn chord_of(item: &NSMenuItem) -> Option<KeyChord> {
    let key = item.keyEquivalent().to_string();
    if key.is_empty() {
        return None;
    }
    let mut mods = item.keyEquivalentModifierMask().0 as u64;
    // An upper-case key equivalent means Shift.
    if key.chars().any(|c| c.is_uppercase()) {
        mods |= kb::SHIFT;
    }
    Some(KeyChord::new(&key.to_lowercase(), mods))
}

fn put_chord(item: &NSMenuItem, chord: Option<&KeyChord>) {
    match chord {
        Some(c) => {
            item.setKeyEquivalent(&NSString::from_str(&c.key));
            item.setKeyEquivalentModifierMask(NSEventModifierFlags(c.modifiers as usize));
        }
        None => {
            item.setKeyEquivalent(&NSString::from_str(""));
            item.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
        }
    }
}

/// The commands of `menu` and the menus inside it. Inside an inner menu only those with a key
/// count (Go to Space 1–9), not its choices (Spaces ▸ Theme's presets).
fn collect(menu: &NSMenu, section: &str, inner: bool, out: &mut Vec<ShortcutAction>) {
    for item in menu.itemArray().iter() {
        if item.isSeparatorItem() {
            continue;
        }
        if let Some(sub) = item.submenu() {
            collect(&sub, section, true, out);
            continue;
        }
        let Some(action) = item.action() else { continue };
        if inner && chord_of(&item).is_none() {
            continue;
        }
        let name = item.title().to_string();
        if name.is_empty() {
            continue;
        }
        let selector = action.name().to_str().unwrap_or_default().trim_end_matches(':').to_string();
        // Cra's ids (space3, editURL…); several items on one action still each get their own.
        let base = kb::action_id(&selector, item.tag());
        let id = if out.iter().any(|a| a.id == base) { format!("{base}.{name}") } else { base };
        let mut defaults: Vec<KeyChord> = chord_of(&item).into_iter().collect();
        defaults.extend(crate::keys::second_keys(&id));
        out.push(ShortcutAction { id, name, section: section.to_string(), defaults, item: item.clone() });
    }
}

impl AppDelegate {
    /// After the menu bar is built: its commands, and keybindings.json's keys put on them.
    pub(crate) fn load_shortcuts(&self, bar: &NSMenu) {
        let mut actions = Vec::new();
        for top in bar.itemArray().iter() {
            let section = top.title().to_string();
            if let Some(menu) = top.submenu() {
                collect(&menu, if section.is_empty() { "ebrowser" } else { &section }, false, &mut actions);
            }
        }
        let (bindings, _) = crate::load_file(&crate::data_folder().join("keybindings.json"), KeyBindings::default);
        *self.ivars().shortcuts.actions.borrow_mut() = actions;
        *self.ivars().shortcuts.bindings.borrow_mut() = bindings;
        self.apply_shortcuts();
        self.watch_command_keys();
        self.watch_space_swipes();
    }

    fn apply_shortcuts(&self) {
        let bindings = self.ivars().shortcuts.bindings.borrow();
        for a in self.ivars().shortcuts.actions.borrow().iter() {
            // A menu item holds one key: the first.
            put_chord(&a.item, bindings.chords(&a.id, &a.defaults).first());
        }
    }

    fn save_shortcuts(&self) {
        crate::save_file(&crate::data_folder().join("keybindings.json"), &*self.ivars().shortcuts.bindings.borrow());
        self.apply_shortcuts();
        self.refresh_shortcuts_pane();
    }

    /// The Shortcuts pane: search over a list of every command.
    pub(crate) fn shortcuts_pane(&self, target: &AnyObject) -> (Retained<FlippedView>, Retained<FlippedView>, Retained<objc2_app_kit::NSScrollView>) {
        let mtm = self.mtm();
        let (width, height, left) = (crate::settings::WIDTH, crate::settings::HEIGHT, crate::settings::LEFT);
        let pane = FlippedView::new(mtm, rect(0.0, 0.0, width - 40.0, height - 60.0));
        pane.addSubview(&crate::settings::heading(mtm, "Shortcuts", 20.0));
        pane.addSubview(&crate::settings::note(mtm, "Click a shortcut and press the keys to give it, ⌫ for none, Esc to stop; + adds another key. The menu under it picks who gets the keys when a website wants them too. Kept in keybindings.json.", 46.0, 34.0));
        let search = objc2_app_kit::NSSearchField::initWithFrame(objc2_app_kit::NSSearchField::alloc(mtm), rect(left, 86.0, width - 2.0 * left - 20.0, 26.0));
        search.setPlaceholderString(Some(&NSString::from_str("Type a feature name or shortcut (like “Command E”)")));
        unsafe {
            search.setTarget(Some(target));
            search.setAction(Some(sel!(settingsShortcutSearch:)));
        }
        pane.addSubview(&search);
        let scroll = objc2_app_kit::NSScrollView::initWithFrame(objc2_app_kit::NSScrollView::alloc(mtm), rect(left, 122.0, width - 2.0 * left - 20.0, height - 200.0));
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
        let list = FlippedView::new(mtm, rect(0.0, 0.0, width - 2.0 * left - 24.0, 10.0));
        scroll.setDocumentView(Some(&list));
        pane.addSubview(&scroll);
        (pane, list, scroll)
    }

    pub(crate) fn shortcut_search(&self, query: &str) {
        *self.ivars().shortcuts.query.borrow_mut() = query.to_string();
        self.refresh_shortcuts_pane();
    }

    /// The list: changed commands first ("Customized Shortcuts"), then the rest, by name.
    pub(crate) fn refresh_shortcuts_pane(&self) {
        let mtm = self.mtm();
        let views = self.ivars().settings_ui.views.borrow();
        let Some(v) = views.as_ref() else { return };
        let list: &FlippedView = &v.shortcuts;
        for s in list.subviews().to_vec() {
            s.removeFromSuperview();
        }
        let width = v.shortcuts_scroll.contentSize().width;
        let actions = self.ivars().shortcuts.actions.borrow();
        let bindings = self.ivars().shortcuts.bindings.borrow();
        let query = self.ivars().shortcuts.query.borrow().clone();
        let recording = self.ivars().shortcuts.recording.borrow().clone();
        let chords_of = |a: &ShortcutAction| bindings.chords(&a.id, &a.defaults).to_vec();
        let mut shown: Vec<&ShortcutAction> = actions.iter().filter(|a| kb::search_matches(&query, &a.name, &chords_of(a))).collect();
        shown.sort_by_key(|a| a.name.to_lowercase());
        let all: Vec<(String, Vec<KeyChord>)> = actions.iter().map(|a| (a.id.clone(), chords_of(a))).collect();
        let name_of = |id: &str| actions.iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_default();
        let mut y = 6.0;
        for (title, changed) in [("Customized Shortcuts", true), ("Default Shortcuts", false)] {
            let group: Vec<&&ShortcutAction> = shown.iter().filter(|a| bindings.is_changed(&a.id) == changed).collect();
            if group.is_empty() {
                continue;
            }
            let head = label(mtm, title, &NSFont::boldSystemFontOfSize(11.0), &NSColor::secondaryLabelColor());
            head.setFrame(rect(12.0, y, width - 24.0, 16.0));
            list.addSubview(&head);
            y += 22.0;
            for a in group {
                let chords = chords_of(a);
                let name = label(mtm, &a.name, &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
                name.setFrame(rect(12.0, y + 3.0, width - 260.0, 17.0));
                list.addSubview(&name);
                let clash: Vec<String> = chords
                    .first()
                    .map(|c| kb::conflicts(c, &a.id, all.iter().map(|(id, cs)| (id.as_str(), cs.as_slice()))).into_iter().map(name_of).collect())
                    .unwrap_or_default();
                let (detail, colour) = if clash.is_empty() {
                    (a.section.clone(), NSColor::secondaryLabelColor())
                } else {
                    (format!("Also {}", clash.join(", ")), NSColor::systemRedColor())
                };
                let sub = label(mtm, &detail, &NSFont::systemFontOfSize(11.0), &colour);
                sub.setFrame(rect(12.0, y + 20.0, width - 260.0, 15.0));
                list.addSubview(&sub);
                let adding = self.ivars().shortcuts.adding.get();
                let shown_keys = if chords.is_empty() { "Record Shortcut".to_string() } else { chords.iter().map(|c| c.display()).collect::<Vec<_>>().join("  ") };
                let key_title = if recording.as_deref() == Some(a.id.as_str()) {
                    if adding { format!("{shown_keys}  …") } else { "Type Shortcut…".to_string() }
                } else {
                    shown_keys
                };
                let key = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(&key_title), Some(self.as_any()), Some(sel!(settingsRecordShortcut:)), mtm) };
                key.setFrame(rect(width - 244.0, y + 5.0, 150.0, 28.0));
                ui::mark_control(&key, &a.id);
                list.addSubview(&key);
                // + : another key besides these (Cra's defaults give some two, ⌥⌘↓ and ⇧⌘]).
                let add = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("+"), Some(self.as_any()), Some(sel!(settingsAddShortcut:)), mtm) };
                add.setFrame(rect(width - 94.0, y + 5.0, 30.0, 28.0));
                ui::mark_control(&add, &a.id);
                list.addSubview(&add);
                // Who gets the keys when the page wants them too (Arc 1.172.2, only with a key).
                if !chords.is_empty() {
                    let popup = objc2_app_kit::NSPopUpButton::initWithFrame_pullsDown(objc2_app_kit::NSPopUpButton::alloc(mtm), rect(width - 244.0, y + 36.0, 180.0, 22.0), false);
                    popup.setControlSize(objc2_app_kit::NSControlSize::Small);
                    popup.setFont(Some(&NSFont::systemFontOfSize(11.0)));
                    for p in ShortcutPriority::ALL {
                        popup.addItemWithTitle(&NSString::from_str(p.title()));
                    }
                    let current = bindings.priority(&a.id);
                    popup.selectItemAtIndex(ShortcutPriority::ALL.iter().position(|p| *p == current).unwrap_or(0) as isize);
                    popup.setToolTip(Some(&NSString::from_str(current.subtitle())));
                    unsafe {
                        popup.setTarget(Some(self.as_any()));
                        popup.setAction(Some(sel!(settingsShortcutPriority:)));
                    }
                    ui::mark_control(&popup, &a.id);
                    list.addSubview(&popup);
                }
                if changed {
                    let reset = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Reset"), Some(self.as_any()), Some(sel!(settingsResetShortcut:)), mtm) };
                    reset.setFrame(rect(width - 64.0, y + 5.0, 58.0, 28.0));
                    ui::mark_control(&reset, &a.id);
                    list.addSubview(&reset);
                }
                y += if chords.is_empty() { 40.0 } else { 64.0 };
            }
            y += 8.0;
        }
        if shown.is_empty() {
            let none = label(mtm, "No commands match.", &NSFont::systemFontOfSize(12.0), &NSColor::secondaryLabelColor());
            none.setFrame(rect(12.0, 12.0, width - 24.0, 18.0));
            list.addSubview(&none);
            y = 40.0;
        }
        let height = y.max(v.shortcuts_scroll.contentSize().height);
        list.setFrame(rect(0.0, 0.0, width, height));
    }

    /// A shortcut's button: the next key pressed in Settings becomes its key.
    pub(crate) fn record_shortcut(&self, sender: &AnyObject) {
        self.start_recording(sender, false);
    }

    /// +: the next key pressed is added to the action's keys.
    pub(crate) fn add_shortcut(&self, sender: &AnyObject) {
        self.start_recording(sender, true);
    }

    fn start_recording(&self, sender: &AnyObject, adding: bool) {
        let Some(id) = ui::mark_of(sender) else { return };
        let mut recording = self.ivars().shortcuts.recording.borrow_mut();
        let again = recording.as_deref() == Some(id.as_str()) && self.ivars().shortcuts.adding.get() == adding;
        *recording = if again { None } else { Some(id) };
        drop(recording);
        self.ivars().shortcuts.adding.set(adding);
        self.watch_shortcut_keys();
        self.refresh_shortcuts_pane();
    }

    /// The priority pop-up.
    pub(crate) fn shortcut_priority(&self, sender: &AnyObject) {
        let Some(id) = ui::mark_of(sender) else { return };
        let Some(popup) = sender.downcast_ref::<objc2_app_kit::NSPopUpButton>() else { return };
        let Some(p) = usize::try_from(popup.indexOfSelectedItem()).ok().and_then(|i| ShortcutPriority::ALL.get(i).copied()) else { return };
        let defaults = self.ivars().shortcuts.actions.borrow().iter().find(|a| a.id == id).map(|a| a.defaults.clone()).unwrap_or_default();
        self.ivars().shortcuts.bindings.borrow_mut().set_priority(&id, p, &defaults);
        self.save_shortcuts();
    }

    pub(crate) fn reset_shortcut(&self, sender: &AnyObject) {
        let Some(id) = ui::mark_of(sender) else { return };
        self.ivars().shortcuts.bindings.borrow_mut().reset(&id);
        self.save_shortcuts();
    }

    /// Settings' key presses while a shortcut is recorded, before any menu's key takes them.
    fn watch_shortcut_keys(&self) {
        thread_local!(static WATCHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if WATCHING.with(|w| w.replace(true)) {
            return;
        }
        let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let e = unsafe { event.as_ref() };
            if let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate)
                && app.shortcut_key(e)
            {
                return std::ptr::null_mut();
            }
            event.as_ptr()
        });
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(objc2_app_kit::NSEventMask::KeyDown, &block) };
        // Kept for the app's life.
        std::mem::forget(monitor);
    }

    /// True: the press was used up by the recording.
    fn shortcut_key(&self, event: &NSEvent) -> bool {
        let Some(id) = self.ivars().shortcuts.recording.borrow().clone() else { return false };
        let settings = self.ivars().settings_ui.views.borrow().as_ref().map(|v| v.window.clone());
        if event.window(self.mtm()).as_deref() != settings.as_deref() {
            return false;
        }
        let mods = (event.modifierFlags().0 as u64) & (kb::SHIFT | kb::CONTROL | kb::OPTION | kb::COMMAND);
        let code = event.keyCode();
        let defaults = self.ivars().shortcuts.actions.borrow().iter().find(|a| a.id == id).map(|a| a.defaults.clone()).unwrap_or_default();
        match kb::recording_step(code, mods) {
            RecordingStep::Cancel => {}
            RecordingStep::Clear => self.ivars().shortcuts.bindings.borrow_mut().set_keeping_priority(&id, Vec::new(), &defaults),
            RecordingStep::Record => {
                let chars = event.charactersIgnoringModifiers().map(|s| s.to_string()).unwrap_or_default();
                let key = kb::recorded_key(&chars, code, mods);
                if !kb::is_recordable(&key, mods) {
                    // A bare letter: not a shortcut; keep listening.
                    NSBeep();
                    return true;
                }
                let chord = KeyChord::new(&key, mods);
                let mut bindings = self.ivars().shortcuts.bindings.borrow_mut();
                let chords = if self.ivars().shortcuts.adding.get() {
                    let mut c = bindings.chords(&id, &defaults).to_vec();
                    if !c.contains(&chord) {
                        c.push(chord);
                    }
                    c
                } else {
                    vec![chord]
                };
                bindings.set_keeping_priority(&id, chords, &defaults);
            }
        }
        *self.ivars().shortcuts.recording.borrow_mut() = None;
        self.save_shortcuts();
        true
    }
}

#[allow(non_snake_case)]
fn NSBeep() {
    unsafe extern "C" {
        fn NSBeep();
    }
    unsafe { NSBeep() }
}
