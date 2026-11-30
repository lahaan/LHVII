//! The write watch asked for the next submission while this one is finished
//! (local, 2026-11-27; `VICTORY_ASK_NEXT=1`, off by default: each submission
//! asks for itself when its preparing begins, as before).
//!
//! A submission begins by asking the kernel which pages of everything its
//! lists refresh the title wrote (`crate::watch::ask_once`): a tenth of the
//! thread that prepares submissions, 6 to 9 ms a frame on one PC (Ryzen 7
//! 3700X), and its cost is the pages found written, not the calls. Once a
//! submission's refreshes are done its asking stands no longer, and what is
//! left of it (the list for the copies in the card's memory, the wait for the
//! heaps' records, the sending) asks nothing. Meanwhile a thread of its own
//! makes the asking of the submission that the line gives out next, if that
//! one is in the line already and stands at nothing the title's CPU has yet
//! to write (`crate::queue::behind`'s `foresee`): what its lists read the
//! title wrote before it submitted them, so before this asking.
//!
//! What changes: a page the title writes between that asking and the moment
//! the next submission's own asking would have been made is seen by the
//! submission after it, as every write during a submission's preparing
//! already is. Nothing else: an asking is a note in the journal under a
//! number of its own, whoever makes it. If another submission comes first
//! after all, it asks for itself as before and the asking made ahead was one
//! asking too many.

use super::{HostList, Step};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};

/// Whether it is done (`VICTORY_ASK_NEXT=1`; off unless asked for: switched
/// every 8 s in one run on one PC (`VICTORY_AB`) the frame was 47.0-50.3 ms
/// without and 48.6-49.6 ms with it, 21 of 30 askings a frame made ahead and
/// taken: the thread's time fell, the frame did not).
pub(crate) fn on() -> bool {
    let asked = {
        #[cfg(feature = "diagnostics")]
        if let Some(on) = crate::ab::pick("VICTORY_ASK_NEXT") {
            return on && crate::watch::once() && super::joins().0 < 2;
        }
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("VICTORY_ASK_NEXT").is_some_and(|v| v == "1"))
    };
    asked && crate::watch::once() && super::joins().0 < 2
}

#[derive(Default)]
struct State {
    /// The next submission, as the line foresaw it: not begun.
    offered: Option<(u64, Vec<(usize, usize)>)>,
    /// For the thread to make.
    job: Option<(u64, Vec<(usize, usize)>)>,
    running: bool,
    /// The asking made, until the submission it was for (or another) begins.
    made: Option<(u64, Vec<(usize, usize)>)>,
    started: bool,
}

static STATE: Mutex<State> =
    Mutex::new(State { offered: None, job: None, running: false, made: None, started: false });
static MOVED: Condvar = Condvar::new();

/// Since the last frame line: askings offered by the line, made ahead, and
/// taken by the submission they were for.
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What tells a submission of `runs` from every other in the line: its first
/// list, which stays where it is until the submission has run.
pub(super) fn token(runs: &[&HostList]) -> u64 {
    runs.first().map_or(0, |list| std::ptr::from_ref::<HostList>(list) as u64)
}

/// Per copy, the span of everything `runs` refresh of it that is asked about
/// ahead: what a submission's one asking is made of.
pub(super) fn spans(runs: &[&HostList]) -> Vec<(usize, usize)> {
    let mut spans: super::ByCopy<(usize, usize)> = super::ByCopy::default();
    for list in runs {
        for step in &list.deferred().copies {
            if let Step::Refresh(shadow, address, len) = step
                && shadow.asked_ahead()
            {
                let span = spans.entry(std::sync::Arc::as_ptr(shadow) as usize).or_insert((*address, *address + *len));
                *span = (span.0.min(*address), span.1.max(*address + *len));
            }
        }
    }
    spans.into_values().collect()
}

/// The line, on the thread that prepares submissions, before it gives out a
/// submission: `runs` is the one it will give out after that, as things stand.
pub(crate) fn offer(runs: &[&HostList]) {
    if !on() || runs.is_empty() {
        return;
    }
    // (Local, 2026-11-30) With `VICTORY_COMING_AT_SUBMIT=1` a closed list's
    // refreshes may still be to come (`super::coming_due`): not asked for
    // ahead without them; that submission asks for itself.
    if runs.iter().any(|list| list.coming_pending()) {
        return;
    }
    let offered = (token(runs), spans(runs));
    COUNTS[0].fetch_add(1, Relaxed);
    state().offered = Some(offered);
}

thread_local! {
    /// The submission being prepared is not the last of its entry of the line
    /// ([`more_follow`]): how deep.
    static MORE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// While what it returns lives, the submissions this thread prepares are not
/// the last of their entry of the line (one cut in two for the steps done on
/// the card): what was offered is the one behind all of them, and is not
/// asked for yet.
pub(super) fn more_follow() -> MoreFollow {
    MORE.set(MORE.get() + 1);
    MoreFollow
}

pub(super) struct MoreFollow;

impl Drop for MoreFollow {
    fn drop(&mut self) {
        MORE.set(MORE.get() - 1);
    }
}

/// The submission being prepared has made its refreshes: its asking stands no
/// longer, and the one offered is made beside the rest of it.
pub(super) fn begin() {
    if MORE.get() > 0 {
        return;
    }
    let mut s = state();
    let Some(job) = s.offered.take() else {
        return;
    };
    if !s.started {
        s.started = true;
        let made = std::thread::Builder::new().name("victory-ask".into()).spawn(|| {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
            // SAFETY: this thread's own priority. (A submission waits for it.)
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
            crate::cores::keep_on_fast_cores("victory-ask");
            loop {
                let (token, ranges) = {
                    let mut s = state();
                    loop {
                        if let Some(job) = s.job.take() {
                            s.running = true;
                            break job;
                        }
                        s = MOVED.wait(s).unwrap_or_else(|e| e.into_inner());
                    }
                };
                let _asking = crate::timeline::span("the write watch asked for the next submission");
                let asked = std::panic::catch_unwind(|| crate::watch::ask_once_for(&ranges, token));
                let mut s = state();
                s.running = false;
                s.made = asked.is_ok().then_some((token, ranges));
                drop(s);
                MOVED.notify_all();
            }
        });
        if made.is_err() {
            // (Nothing is offered again: `job` is never taken.)
            tracing::warn!("no thread to ask the write watch ahead: each submission asks for itself");
            return;
        }
    }
    COUNTS[1].fetch_add(1, Relaxed);
    s.job = Some(job);
    drop(s);
    MOVED.notify_all();
}

/// A submission begins: nothing is being asked ahead any more when this
/// returns.
pub(super) fn settle() {
    PREPARES.set(true);
    let mut s = state();
    while s.job.is_some() || s.running {
        s = MOVED.wait(s).unwrap_or_else(|e| e.into_inner());
    }
}

/// A thread that prepares submissions waited for flights to land
/// (`relay_wait`): title memory was written behind an asking made ahead, and
/// the thread goes on as it would after an asking of its own. The next
/// submission asks for itself. (Waits of the title's other threads, for a
/// read-back or a fence, change nothing a submission was to see.)
pub(super) fn spoil() {
    if PREPARES.get() {
        SPOILED.store(true, Relaxed);
    }
}

static SPOILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// This thread has prepared a submission ([`settle`]).
    static PREPARES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For the submission of `runs`, after [`settle`]: the ranges of the asking
/// made ahead for it, if one was and it still stands.
pub(super) fn taken(runs: &[&HostList]) -> Option<Vec<(usize, usize)>> {
    let spoiled = SPOILED.swap(false, Relaxed);
    let (token, ranges) = state().made.take()?;
    if spoiled || token != self::token(runs) || !crate::watch::asked_once_for(token) {
        return None;
    }
    COUNTS[2].fetch_add(1, Relaxed);
    Some(ranges)
}

/// For the frame line.
#[cfg(feature = "diagnostics")]
pub(super) fn line(frames: f64) {
    let [offered, made, taken] = [0, 1, 2].map(|i| COUNTS[i].swap(0, Relaxed) as f64 / frames);
    if offered > 0.0 {
        tracing::info!(
            "the write watch asked for the next submission while one is finished, per frame (VICTORY_ASK_NEXT=0: not): \
             {offered:.1} foreseen by the line, {made:.1} asked ahead, {taken:.1} of them taken by the submission they were for"
        );
    }
}
