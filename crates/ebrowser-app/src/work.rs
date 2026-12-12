//! Work off the main thread: a small pool of threads for short jobs (icons), a thread of its own
//! for a long one (an import), and the way back to the main thread with the result.

use std::cell::Cell;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, LazyLock, Mutex};

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_foundation::NSOperationQueue;

use crate::AppDelegate;

type Job = Box<dyn FnOnce() + Send>;

/// How many jobs run at once. Icon fetches wait on the network (up to 30 s each), so a few more
/// than the cores of a small Mac, but never one thread per page load.
const WORKERS: usize = 6;

struct Pool {
    jobs: Mutex<Sender<Job>>,
}

static POOL: LazyLock<Pool> = LazyLock::new(|| Pool::new("work", WORKERS));
/// Files written one at a time, in the order asked: a later icon never loses to an earlier one.
static DISK: LazyLock<Pool> = LazyLock::new(|| Pool::new("disk", 1));

impl Pool {
    fn new(name: &str, workers: usize) -> Pool {
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for n in 0..workers {
            let rx = Arc::clone(&rx);
            let spawned = std::thread::Builder::new()
                .name(format!("ebrowser-{name}-{n}"))
                .spawn(move || {
                    loop {
                        // The lock is held only to take a job, never while running one.
                        let job = match rx.lock() {
                            Ok(rx) => rx.recv(),
                            Err(_) => return,
                        };
                        match job {
                            Ok(job) => run_job(job),
                            Err(_) => return,
                        }
                    }
                });
            if let Err(e) = spawned {
                eprintln!("ebrowser: could not start a {name} thread: {e}");
            }
        }
        Pool {
            jobs: Mutex::new(tx),
        }
    }

    fn run(&self, job: Job) {
        if let Ok(jobs) = self.jobs.lock() {
            let _ = jobs.send(job);
        }
    }
}

/// One job on a thread of ours. A job that panics takes only itself down, not the thread; and
/// what AppKit and Foundation autorelease in it (icons are drawn here) is let go when it ends,
/// as a thread of our own has no pool that would drain.
fn run_job(job: Job) {
    objc2::rc::autoreleasepool(|_| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    });
}

/// Runs `job` on one of the pool's threads, after the ones queued before it.
pub fn background(job: impl FnOnce() + Send + 'static) {
    POOL.run(Box::new(job));
}

/// Set by `finish_disk`: the process is quitting, and a write no longer waits for the disk thread.
static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Runs `job` on the disk thread, after every write queued before it; once the app is quitting
/// (`finish_disk`), right here, since the process may end before the disk thread gets to it.
pub fn on_disk(job: impl FnOnce() + Send + 'static) {
    if FINISHED.load(std::sync::atomic::Ordering::SeqCst) {
        job();
    } else {
        DISK.run(Box::new(job));
    }
}

/// At quit: waits, up to `limit`, for the files handed to `on_disk` so far to be written, and
/// from then on has `on_disk` write in place (a window closing after the app's last save still
/// saves). Returns whether the queue finished in time; when it didn't, writes stay queued behind
/// the ones still going, as one in place could be overwritten by an older one after it.
pub fn finish_disk(limit: std::time::Duration) -> bool {
    let (tx, rx) = mpsc::channel();
    on_disk(move || {
        let _ = tx.send(());
    });
    let done = rx.recv_timeout(limit).is_ok();
    if done {
        FINISHED.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    done
}

/// Runs `job` on a thread of its own: for long work that would hold a pool thread up. False
/// when no thread could be started; the job is then dropped, not run.
pub fn alone(name: &str, job: impl FnOnce() + Send + 'static) -> bool {
    match std::thread::Builder::new().name(format!("ebrowser-{name}")).spawn(move || run_job(Box::new(job))) {
        Ok(_) => true,
        Err(e) => {
            eprintln!("ebrowser: could not start the {name} thread: {e}");
            false
        }
    }
}

/// Runs `f` on the main thread with the app's delegate, when the main run loop gets to it.
pub fn on_main(f: impl FnOnce(&AppDelegate) + Send + 'static) {
    let f = Cell::new(Some(f));
    let block = RcBlock::new(move || {
        let Some(f) = f.take() else { return };
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let delegate = objc2_app_kit::NSApplication::sharedApplication(mtm).delegate();
        let Some(delegate) = delegate else { return };
        let any: &AnyObject = ProtocolObject::as_ref(&*delegate);
        if let Some(app) = any.downcast_ref::<AppDelegate>() {
            f(app);
        }
    });
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_every_job_and_survives_a_panic() {
        let (tx, rx) = mpsc::channel();
        background(|| panic!("a job that fails"));
        for i in 0..20 {
            let tx = tx.clone();
            background(move || tx.send(i).unwrap());
        }
        let mut got: Vec<i32> = (0..20)
            .map(|_| rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap())
            .collect();
        got.sort();
        assert_eq!(got, (0..20).collect::<Vec<_>>());
    }
}
