//! Arc's "Open Little Arc when I press ⌥⌘N" (Cra's GlobalHotkey): New Little Window's keys work
//! from every app while Settings ▸ Links says so. A Carbon hot key, as Arc and Cra use: it needs
//! no Accessibility permission and sees no other key presses. While ebrowser is in front the hot
//! key takes the press before the menu does; both open a Little Window.

use std::ffi::c_void;

use objc2::MainThreadMarker;

#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(target: *mut c_void, handler: Handler, count: u32, types: *const EventTypeSpec, user_data: *mut c_void, out: *mut *mut c_void) -> i32;
    fn RegisterEventHotKey(code: u32, modifiers: u32, id: EventHotKeyId, target: *mut c_void, options: u32, out: *mut *mut c_void) -> i32;
    fn UnregisterEventHotKey(hot_key: *mut c_void) -> i32;
    fn GetEventParameter(event: *mut c_void, name: u32, wanted: u32, actual: *mut u32, size: usize, actual_size: *mut usize, data: *mut c_void) -> i32;
}

const fn four(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

/// "EBLW": ebrowser's Little Window.
const SIGNATURE: u32 = four(b"EBLW");
/// kVK_ANSI_N, as the in-app ⌥⌘N takes it (a key, not a character: ⌥N is a dead key on Norwegian).
const KEY_N: u32 = 45;
/// Carbon's cmdKey | optionKey.
const COMMAND_OPTION: u32 = 0x100 | 0x800;

thread_local! {
    static STATE: std::cell::Cell<(bool, *mut c_void)> = const { std::cell::Cell::new((false, std::ptr::null_mut())) };
}

extern "C" fn pressed(_call: *mut c_void, event: *mut c_void, _data: *mut c_void) -> i32 {
    let mut id = EventHotKeyId::default();
    let status = unsafe {
        GetEventParameter(event, four(b"----"), four(b"hkid"), std::ptr::null_mut(), std::mem::size_of::<EventHotKeyId>(), std::ptr::null_mut(), (&raw mut id).cast())
    };
    // eventNotHandledErr: another hot key's.
    if status != 0 || id.signature != SIGNATURE {
        return -9874;
    }
    if let Some(mtm) = MainThreadMarker::new()
        && let Some(app) = crate::little::app_delegate(mtm)
    {
        // From another app ebrowser comes forward, so the window's command bar has the keys.
        objc2_app_kit::NSApplication::sharedApplication(mtm).activate();
        app.open_little_window(None, None);
    }
    0
}

/// ⌥⌘N from every app on or off.
pub(crate) fn set(on: bool) {
    let Some(_mtm) = MainThreadMarker::new() else { return };
    STATE.with(|state| {
        let (installed, mut hot_key) = state.get();
        if !installed {
            let spec = EventTypeSpec { event_class: four(b"keyb"), event_kind: 5 };
            let status = unsafe { InstallEventHandler(GetApplicationEventTarget(), pressed, 1, &spec, std::ptr::null_mut(), std::ptr::null_mut()) };
            if status != 0 {
                eprintln!("ebrowser: ⌥⌘N from other apps: no handler ({status})");
                return;
            }
        }
        if on == !hot_key.is_null() {
            state.set((true, hot_key));
            return;
        }
        if on {
            let status = unsafe { RegisterEventHotKey(KEY_N, COMMAND_OPTION, EventHotKeyId { signature: SIGNATURE, id: 1 }, GetApplicationEventTarget(), 0, &mut hot_key) };
            if status != 0 {
                eprintln!("ebrowser: ⌥⌘N from other apps: not registered ({status})");
                hot_key = std::ptr::null_mut();
            }
        } else {
            unsafe { UnregisterEventHotKey(hot_key) };
            hot_key = std::ptr::null_mut();
        }
        state.set((true, hot_key));
    });
}
