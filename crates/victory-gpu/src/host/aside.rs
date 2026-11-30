//! Work for a list that a thread of ours does while the title records on:
//! the pass over the heap's buffer views (`crate::draw`), which took 12 to 17
//! ms of one recording thread at the frame's first list that needs it, with
//! the submission of that list, and of those behind it, waiting.
//! `VICTORY_HEAP_PASS_ASIDE=0`: done where it is needed, as before.
//!
//! What it finds are refreshes of host copies, which are steps of the list
//! for its submission, and what it makes are descriptors, which the card
//! reads when the list runs: both are there when the list is closed
//! (`HostList::close` waits; with `VICTORY_COMING_AT_SUBMIT=1` when it is
//! submitted instead, `Host::coming_due`), and the refreshes stand at the
//! place in the list's steps where the pass was begun.

use super::*;

/// A host copy, and the title memory of it (from, to).
pub(crate) type Refresh = (std::sync::Arc<crate::shadow::Shadow>, u64, u64);

/// What is being found, until it is.
pub(crate) struct Coming(Mutex<Option<Vec<Refresh>>>, std::sync::Condvar);

/// Since the last frame line: microseconds lists waited at their close (or
/// submission: `VICTORY_COMING_AT_SUBMIT`).
pub(crate) static WAITED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// (Local port, 2026-11-30, of nv 0a55f7f2) Since the last frame line:
/// microseconds submissions waited for passes (`Host::coming_due`).
pub(crate) static WAITED_AT_SUBMIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// (Local, 2026-11-30, for `VICTORY_COMING_AT_SUBMIT`) Passes given to the
/// thread, and of them those done: the thread does them in the order they
/// were given, so the first `done` of them are.
static SEQ: Mutex<(u64, u64)> = Mutex::new((0, 0));
static ENDED: std::sync::Condvar = std::sync::Condvar::new();

/// The passes given to the thread so far: [`wait_done`] with this waits for
/// each of them.
pub(crate) fn begun() -> u64 {
    SEQ.lock().unwrap_or_else(|e| e.into_inner()).0
}

/// Until the first `n` passes given to the thread are done (and what they
/// found is with their lists' [`Coming`]).
pub(crate) fn wait_done(n: u64) {
    let mut seq = SEQ.lock().unwrap_or_else(|e| e.into_inner());
    while seq.1 < n {
        seq = ENDED.wait(seq).unwrap_or_else(|e| e.into_inner());
    }
}

fn ended() {
    SEQ.lock().unwrap_or_else(|e| e.into_inner()).1 += 1;
    ENDED.notify_all();
}

impl Coming {
    /// What was found.
    pub(crate) fn wait(&self) -> Vec<Refresh> {
        let began = std::time::Instant::now();
        let _waiting = crate::timeline::span("a list's close waits for the heap's views");
        let mut found = self.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(found) = found.take() {
                WAITED.fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
                return found;
            }
            found = self.1.wait(found).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn found(&self, what: Vec<Refresh>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(what);
        self.1.notify_all();
    }
}

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_HEAP_PASS_ASIDE").is_none_or(|v| v != "0"))
}

type Job = Box<dyn FnOnce() + Send>;

/// `work` begins on the thread for it, one after another; here and now if
/// there is no such thread.
pub(crate) fn begin(work: impl FnOnce() -> Vec<Refresh> + Send + 'static) -> std::sync::Arc<Coming> {
    static THREAD: OnceLock<Option<Mutex<std::sync::mpsc::Sender<Job>>>> = OnceLock::new();
    let coming = std::sync::Arc::new(Coming(Mutex::new(None), std::sync::Condvar::new()));
    let told = coming.clone();
    let job: Job = Box::new(move || {
        // (However it ends, the list that waits goes on.)
        let _aside = crate::timeline::span("beside: the heap's views");
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_default();
        told.found(found);
    });
    let thread = THREAD.get_or_init(|| {
        let (send, jobs) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("victory-aside".into())
            .spawn(move || {
                crate::cores::keep_on_fast_cores("victory-aside");
                // (Local, 2026-11-28, from nv 80c70b7) The submitting thread
                // waits for its pass at the lists' close (`VICTORY_HELPERS_RAISED`).
                let mut priority = crate::cores::Priority::new();
                jobs.into_iter().for_each(|job| {
                    priority.keep();
                    job()
                })
            })
            .ok()
            .map(|_| Mutex::new(send))
    });
    match thread {
        Some(send) => {
            let send = send.lock().unwrap_or_else(|e| e.into_inner());
            // (Numbered under the lock they are given under: in the order the
            // thread takes them, or done here, in turn, without the thread.)
            let numbered: Job = Box::new(move || {
                job();
                ended();
            });
            SEQ.lock().unwrap_or_else(|e| e.into_inner()).0 += 1;
            if let Err(job) = send.send(numbered) {
                (job.0)();
            }
        }
        None => job(),
    }
    coming
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_found_is_waited_for_and_a_panic_lets_the_list_go_on() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let coming = begin(move || {
            let _ = wait.recv();
            Vec::new()
        });
        assert!(coming.0.lock().unwrap().is_none());
        go.send(()).unwrap();
        assert!(coming.wait().is_empty());
        assert!(begin(|| panic!("a panic of the work")).wait().is_empty());
        assert!(begin(Vec::new).wait().is_empty());
    }

    /// (Local, 2026-11-30) Passes are done in the order given: one given after
    /// another that waits is not done before it, and a wait for both sees what
    /// both found.
    #[test]
    fn passes_are_done_in_the_order_given() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let before = begun();
        let first = begin(move || {
            let _ = wait.recv();
            Vec::new()
        });
        let second = begin(Vec::new);
        let given = begun();
        assert!(given >= before + 2);
        assert!(second.0.lock().unwrap().is_none());
        go.send(()).unwrap();
        wait_done(given);
        assert!(first.0.lock().unwrap().is_some() && second.0.lock().unwrap().is_some());
        // A panic of the work ends its pass all the same.
        let _ = begin(|| panic!("a panic of the work"));
        wait_done(begun());
    }
}
