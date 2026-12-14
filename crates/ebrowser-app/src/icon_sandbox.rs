//! Icons from the web are decoded in a process of their own under macOS's sandbox, not in the app:
//! the app runs without one, and an image decoder is where a crafted file would strike. The helper
//! is this same program started with `--icon-decoder`. It decodes one tiny image of each format
//! first, so ImageIO has loaded what it needs, then shuts itself into a sandbox that
//! denies everything (no files, no network, no other processes) and turns the bytes it reads into PNGs.
//! Frames are a 4-byte big-endian length and the bytes; a length of 0 back means "not an icon".
//! A helper that dies or takes longer than `DEADLINE` is killed and the icon skipped; the next
//! icon starts a new one.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub const FLAG: &str = "--icon-decoder";
const DEADLINE: Duration = Duration::from_secs(5);
/// The most bytes one icon may send either way.
const MOST: usize = 4 * 1024 * 1024;

struct Helper {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
}

static HELPER: Mutex<Option<Helper>> = Mutex::new(None);
/// The helper's pid while it decodes, and since when (ms after START); 0 while idle.
static BUSY_PID: AtomicI32 = AtomicI32::new(0);
static BUSY_SINCE: AtomicU64 = AtomicU64::new(0);
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn spawn() -> Option<Helper> {
    let exe = std::env::current_exe().ok()?;
    let mut child = Command::new(exe).arg(FLAG).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let input = child.stdin.take()?;
    let output = child.stdout.take()?;
    watchdog();
    Some(Helper { child, input, output })
}

/// Kills a helper stuck on one icon past the deadline; its reader then fails and lets it go.
fn watchdog() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("ebrowser-icon-watchdog".into()).spawn(|| loop {
            std::thread::sleep(Duration::from_millis(500));
            let pid = BUSY_PID.load(Ordering::SeqCst);
            let since = BUSY_SINCE.load(Ordering::SeqCst);
            if pid > 0 && now_ms().saturating_sub(since) > DEADLINE.as_millis() as u64 {
                unsafe { libc::kill(pid, libc::SIGKILL) };
                BUSY_PID.store(0, Ordering::SeqCst);
            }
        });
    });
}

fn exchange(h: &mut Helper, data: &[u8]) -> std::io::Result<Option<Vec<u8>>> {
    h.input.write_all(&(data.len() as u32).to_be_bytes())?;
    h.input.write_all(data)?;
    h.input.flush()?;
    let mut len = [0u8; 4];
    h.output.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 {
        return Ok(None);
    }
    if len > MOST {
        return Err(std::io::Error::other("too large"));
    }
    let mut out = vec![0u8; len];
    h.output.read_exact(&mut out)?;
    Ok(Some(out))
}

/// `data` as a PNG icon, decoded in the sandboxed helper; None when it isn't one, or the helper
/// failed.
pub fn decode(data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() > MOST {
        return None;
    }
    let mut slot = HELPER.lock().unwrap_or_else(|e| e.into_inner());
    // One that died while idle (killed, or out of memory) is replaced before it is asked.
    if slot.as_mut().is_some_and(|h| !matches!(h.child.try_wait(), Ok(None)))
        && let Some(mut h) = slot.take()
    {
        let _ = h.child.wait();
    }
    if slot.is_none() {
        *slot = spawn();
    }
    let helper = slot.as_mut()?;
    BUSY_SINCE.store(now_ms(), Ordering::SeqCst);
    BUSY_PID.store(helper.child.id() as i32, Ordering::SeqCst);
    let answer = exchange(helper, data);
    BUSY_PID.store(0, Ordering::SeqCst);
    match answer {
        Ok(png) => png.filter(|p| crate::favicons::is_png(p)),
        Err(_) => {
            if let Some(mut h) = slot.take() {
                let _ = h.child.kill();
                let _ = h.child.wait();
            }
            None
        }
    }
}

unsafe extern "C" {
    fn sandbox_init(profile: *const std::ffi::c_char, flags: u64, errorbuf: *mut *mut std::ffi::c_char) -> std::ffi::c_int;
}
/// The helper's sandbox: nothing at all. Its decoders are loaded before it closes, and the pipes
/// it was started with stay open. (The named built-in profiles are gone from recent macOS:
/// sandbox_init with one kills the process.)
const PROFILE: &std::ffi::CStr = c"(version 1)(deny default)";

/// The helper: never returns.
pub fn run_helper() -> ! {
    // Each format decoded once before the sandbox closes, so its decoder is loaded.
    for sample in crate::favicons::WARM_UP {
        let _ = crate::favicons::png_in_process(sample);
    }
    let mut error = std::ptr::null_mut();
    if unsafe { sandbox_init(PROFILE.as_ptr(), 0, &mut error) } != 0 {
        // No sandbox, no decoding.
        std::process::exit(2);
    }
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let mut len = [0u8; 4];
        if input.read_exact(&mut len).is_err() {
            std::process::exit(0);
        }
        let len = u32::from_be_bytes(len) as usize;
        if len > MOST {
            std::process::exit(3);
        }
        let mut data = vec![0u8; len];
        if input.read_exact(&mut data).is_err() {
            std::process::exit(0);
        }
        let png = objc2::rc::autoreleasepool(|_| crate::favicons::png_in_process(&data)).filter(|p| p.len() <= MOST).unwrap_or_default();
        if output.write_all(&(png.len() as u32).to_be_bytes()).and_then(|_| output.write_all(&png)).and_then(|_| output.flush()).is_err() {
            std::process::exit(0);
        }
    }
}
