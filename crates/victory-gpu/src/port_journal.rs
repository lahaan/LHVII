//! Renderer port #7: the submitting lane's last waits
//! (`VICTORY_PORT_JOURNAL=1`, off by default; the switch is
//! [`crate::watch::port_journal`]).
//!
//! (Local back-port (2026-11-27) of avatarmanz/VIctory-7900XTX renderer port
//! 7, upstream commit 2de9980's tree. Deliberate differences: the rounds of
//! the heaps' records are numbered as this fork numbers them since its own
//! `VICTORY_HEAP_SYNC_REUSE` (2026-11-27: every round the thread makes, early
//! ones too, `crate::descriptor` `Rounds`), so [`round_after`] takes the
//! highest round wanted and the last one begun, where upstream's takes the
//! rounds asked for and done; and with the switch on a submission with no
//! mark keeps this fork's round of before (begun after the title submitted
//! its lists, `crate::descriptor::heaps_stamp`), where upstream's begins a
//! round of its own.)
//!
//! What the lane ("victory-submit", `crate::queue`'s line) waited for most
//! upstream with ports 1, 2, 5 and 6 on (runs guard-4, guard-6, merge-4): the
//! heaps' records (4.5-5.2 ms a frame, `descriptor::SyncedHeaps` dropped
//! before the lists are sent), then the journal's lock (`crate::watch`,
//! ~2.8 ms; all threads 8-9 ms). Two parts, both under the one switch:
//!
//! - **The heaps' records** (this module; renderer patch #4's part 1,
//!   brought over upstream): a round of the heap-sync thread is asked for
//!   when the title submits ([`crate::descriptor::round_after_now`]), so it
//!   runs while the submission waits in the line, and the lane waits for
//!   that round, or for a later one if (a) a wait of its queue that was met
//!   in memory went since (the queue's floor, `queue/behind.rs`
//!   `State::floors`) or (b) a step of ours wrote, or may have written, a
//!   heap's title memory while preparing ([`prep_wrote`]).
//! - **The journal's lock** (`crate::watch`): the pages' notes are kept in
//!   parts of their own, each with its own lock; noting an answer that
//!   changes nothing of the standing asking takes the journal's lock
//!   shared, and the parts it notes in alone. See `watch::port_journal`.
//!
//! Why a submission's records are what they were: a round reads the title's
//! records as they are when it runs. The records a submission's lists use
//! are written by the title before its submit call, or, for a part behind a
//! wait for a memory value or a fence, before that wait is met. A round
//! asked for at the submit call (or, behind a wait, the first round to begin
//! after the lane saw the wait met) begins after those writes: it sees all
//! of them, as the round begun at the preparing did. What our own steps
//! write into a heap's title memory while preparing moves the floor up for
//! every submission prepared after it. Not covered (as not before, where the
//! round raced the steps): shader writes landing in a heap's memory.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the switch is on (`crate::watch::port_journal`).
pub(crate) fn on() -> bool {
    crate::watch::port_journal()
}

// ---------------------------------------------------------------------------
// The heaps' records: rounds asked for at the title's submit.

/// With rounds up to `want` wanted and round `begun` the last one begun (the
/// thread makes one at a time, in order, numbering each as it begins it,
/// those it makes unasked too; it goes on while a round above the last done
/// is wanted): the number of a round that begins after now, and whether it
/// has to be asked for. Round `begun` may be running already; round
/// `begun + 1` has not begun, and begins once it is wanted.
///
/// (Upstream's takes the rounds asked for and done, `(asked, done)`, and
/// gives `asked` when a round asked for has not begun; this fork numbers the
/// rounds as they begin, `crate::descriptor` `Rounds`.)
pub(crate) fn round_after(want: u64, begun: u64) -> (u64, bool) {
    let round = begun + 1;
    (round, want < round)
}

thread_local! {
    /// On the lane: the round of the heaps' records the submission being
    /// prepared needs (0: none known, a round is asked for as before).
    static MARK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The lane is about to do a submission that needs round `mark`.
pub(crate) fn set_mark(mark: u64) {
    MARK.set(mark);
}

/// The round the submission being prepared needs; 0 if none is known.
fn mark() -> u64 {
    MARK.get()
}

/// The round every submission prepared from now on needs at least: one that
/// began after a step of a submission being prepared wrote, or may have
/// written, title memory of a heap of descriptors ([`prep_wrote`]).
static PREP_FLOOR: AtomicU64 = AtomicU64::new(0);

/// A step of the submission being prepared wrote, or may have written, title
/// memory of a heap of descriptors: every submission prepared after it waits
/// for a round begun after now. (Whether the switch is on or not, if it may
/// change in an A/B run. Not at all while it is off for the whole run, where
/// upstream notes it always: with the switch off nothing of this is done.)
pub(crate) fn prep_wrote() {
    if !named() {
        return;
    }
    PREP_FLOOR.fetch_max(crate::descriptor::round_mark(), Relaxed);
    STATS[PREP_WRITES].fetch_add(1, Relaxed);
}

/// [`prep_wrote`] if a step of ours wrote `[at, at + len)` and that touches
/// the title memory of a heap of descriptors.
pub(crate) fn prep_wrote_to(at: usize, len: usize) {
    if named() && crate::descriptor::in_shader_heap(at, len) {
        prep_wrote();
    }
}

/// The round the submission about to be prepared needs ([`mark`], at least
/// [`PREP_FLOOR`]); 0 if none is known (or the switch is off).
pub(crate) fn needed() -> u64 {
    if !on() {
        return 0;
    }
    match mark() {
        0 => {
            STATS[NO_MARK].fetch_add(1, Relaxed);
            0
        }
        m => m.max(PREP_FLOOR.load(Relaxed)),
    }
}

// ---------------------------------------------------------------------------
// Counting.

/// Since the last frame line: rounds of the heaps' records asked for at a
/// submit; submissions that waited for a round asked earlier; preparings
/// that wrote a heap's memory (or may have); nanoseconds the lane waited for
/// the heaps' records, and how many times, with the switch and without.
/// Also preparings with no mark (a round asked then, as before) and those
/// whose round had to be asked for at the preparing (a wait's floor or our
/// own writes asked for a later one).
pub(crate) static STATS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
pub(crate) const ROUNDS_ASKED: usize = 0;
pub(crate) const EARLY_ROUNDS: usize = 1;
const PREP_WRITES: usize = 2;
const HEAPS_NS_ON: usize = 3;
const HEAPS_NS_OFF: usize = 4;
const HEAPS_ON: usize = 5;
const HEAPS_OFF: usize = 6;
const NO_MARK: usize = 7;
pub(crate) const LATE_ROUNDS: usize = 8;

/// The lane waited `ns` for the heaps' records; `on`: with the switch.
pub(crate) fn heaps_waited(ns: u64, on: bool) {
    let (time, count) = if on { (HEAPS_NS_ON, HEAPS_ON) } else { (HEAPS_NS_OFF, HEAPS_OFF) };
    STATS[time].fetch_add(ns, Relaxed);
    STATS[count].fetch_add(1, Relaxed);
}

/// Whether the switch is on, or changes in this run (`VICTORY_AB`).
fn named() -> bool {
    #[cfg(feature = "diagnostics")]
    if crate::ab::bit("VICTORY_PORT_JOURNAL").is_some() {
        return true;
    }
    on()
}

/// Renderer port #7's line of the frame lines, per frame.
pub(crate) fn line(frames: f64) {
    let s: Vec<f64> = STATS.iter().map(|s| s.swap(0, Relaxed) as f64).collect();
    let journal = crate::watch::port_journal_counts();
    if !named() {
        return;
    }
    let f = frames.max(1.0);
    // The heaps' wait per frame, with the switch and without (an A/B line
    // covers both).
    let (on_ms, off_ms) = (s[HEAPS_NS_ON] / 1e6 / f, s[HEAPS_NS_OFF] / 1e6 / f);
    tracing::info!(
        "renderer port 7 (VICTORY_PORT_JOURNAL=1) per frame: heaps' records: the lane waited {on_ms:.2} ms ({:.1} preparings) with \
         the switch, {off_ms:.2} ms ({:.1}) without; {:.1} rounds asked for at the title's submit, {:.1} preparings found theirs \
         asked earlier, {:.1} asked it at the preparing, {:.1} had no mark; {:.1} preparings wrote a heap's memory; journal: {}",
        s[HEAPS_ON] / f,
        s[HEAPS_OFF] / f,
        s[ROUNDS_ASKED] / f,
        s[EARLY_ROUNDS] / f,
        s[LATE_ROUNDS] / f,
        s[NO_MARK] / f,
        s[PREP_WRITES] / f,
        journal.per_frame(f),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The round given is the one after the last begun; it is asked for
    /// unless it is wanted already. (Upstream's test of its numbering, made
    /// for this fork's.)
    #[test]
    fn a_round_is_one_that_begins_after_now() {
        // Nothing begun or wanted: ask for round 1.
        assert_eq!(round_after(0, 0), (1, true));
        // Round 3 begun (it may be running), 3 wanted: ask for 4.
        assert_eq!(round_after(3, 3), (4, true));
        // Round 4 wanted already, 3 begun: 4 has not begun, and will.
        assert_eq!(round_after(4, 3), (4, false));
        // Round 7 begun of its own (an early one), 5 wanted: ask for 8.
        assert_eq!(round_after(5, 7), (8, true));
    }

    /// A simulation of the rounds' thread as `crate::descriptor` runs it
    /// (rounds numbered as they begin, early ones unasked among them):
    /// whatever the times of asking, the round a caller is given begins after
    /// its call, and every round given begins in the end.
    #[test]
    fn the_round_given_begins_after_the_call() {
        let (mut want, mut begun, mut done) = (0u64, 0u64, 0u64);
        // When each round began (in calls), and each caller's (call, round).
        let mut began: std::collections::HashMap<u64, u64> = Default::default();
        let mut given: Vec<(u64, u64)> = Vec::new();
        let mut running = false;
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut call = 0u64;
        for _ in 1..5000u64 {
            call += 1;
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            match seed % 4 {
                0 => {
                    let (round, ask) = round_after(want, begun);
                    if ask {
                        want = want.max(round);
                    }
                    given.push((call, round));
                }
                1 => {
                    if running {
                        done = begun;
                        running = false;
                    }
                }
                // A round begins: asked for, or (now and then) early.
                2 | 3 => {
                    if !running && (want > done || seed % 16 == 3) {
                        begun = done + 1;
                        began.insert(begun, call);
                        running = true;
                    }
                }
                _ => unreachable!(),
            }
        }
        // The thread goes on while a round is wanted.
        loop {
            if running {
                done = begun;
                running = false;
            }
            if want <= done {
                break;
            }
            call += 1;
            begun = done + 1;
            began.insert(begun, call);
            running = true;
        }
        for (call, round) in given {
            let at = began.get(&round).copied();
            assert!(at.is_some_and(|at| at > call), "round {round} began at {at:?}, not after the call at {call}");
        }
    }
}
