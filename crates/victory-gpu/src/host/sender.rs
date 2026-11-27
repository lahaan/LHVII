//! What is left of a submission sent ahead once it is prepared, done by a
//! thread of its own (local, 2026-11-27; `VICTORY_SEND_ASIDE=1`, off unless
//! asked for: the thread that prepares a submission sends it, as before).
//!
//! The thread that prepares submissions ends each one by recording and
//! sending the list that brings copies in the card's memory up to date,
//! recording the compare, waiting for the heaps' records and sending the
//! lists and the signal behind them: none of it reads or writes what the next
//! submission's preparing touches, and on one PC it was some 5 to 11 ms of the
//! thread's frame, D3D12 calls and waits. With the switch these go to a line
//! of their own ([`Job`]) that one thread ("victory-send") does in order, and
//! the preparing thread goes on to the next submission.
//!
//! What stays with the preparing thread, as it was: everything that reads or
//! writes the host copies (what changed is taken and numbered under
//! `QUEUE_ORDER`, the bytes taken out, the compare's results given out, the
//! ranges declared), the value signalled behind the submission (given under
//! the submission lock, in order), and the flight in the line of flights with
//! that value. The thread here only records and sends what it is handed,
//! COM objects and plain numbers: of the locks the host has it takes only its
//! own line's, the heaps' rounds and the slots that waited for a texture
//! (`crate::descriptor`, as the preparing thread did under the submission
//! lock) and the card's clock; never the submission lock, `QUEUE_ORDER`,
//! the compare's work or the line of flights, for which the preparing thread
//! may wait while it holds the submission lock.
//!
//! The order of the queue is kept: a submission's list for the copies in the
//! card's memory is handed over under `QUEUE_ORDER` ([`Job::Sync`]), its lists,
//! its compare and the signal after it ([`Job::Send`]); and whoever else puts
//! something on the queue (a submission sent the old way, a settle and what
//! follows it, the relay's fetch on the drawing queue) waits first until the
//! thread here has done what it was handed ([`drain`]). Nothing a flight holds
//! is let go before the card has run it: the flight lands only once its signal
//! is reached, which this thread sends after everything else of it, and what
//! it was handed is let go before that signal.
//!
//! Not with what puts work on the queue while a submission is prepared (the
//! levels on demand, `crate::tiles`), the up-copy check (`upcheck`), the
//! translating threads (`crate::list::thin`), or without the relay.

use super::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::Condvar;
use std::time::Instant;

/// Whether what is left of a submission sent ahead goes to the thread here:
/// `VICTORY_SEND_ASIDE=1` (with `VICTORY_AB` naming it: on and off while the
/// title runs, `crate::toggled`), with the relay, and a thread to do it.
/// Asked once per submission; it may change between two.
pub(super) fn wanted() -> bool {
    asked() && relay() && !upcheck::on() && !crate::tiles::wanted() && !crate::list::thin::wanted() && started()
}

fn asked() -> bool {
    #[cfg(feature = "diagnostics")]
    if crate::ab::bit("VICTORY_SEND_ASIDE").is_some() {
        return crate::toggled!("VICTORY_SEND_ASIDE");
    }
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| std::env::var_os("VICTORY_SEND_ASIDE").is_some_and(|v| v == "1")) && crate::toggled!("VICTORY_SEND_ASIDE")
}

/// The list that brings copies in the card's memory up to date, as
/// `Host::card_before` records it: what it was handed when the sends were
/// taken.
pub(super) struct SyncWork {
    /// The plan's list (its plan keeps it and gives it back).
    pub(super) list: Prelude,
    /// The bytes taken out of the CPU sides (`send`), if they were.
    pub(super) own: Option<send::Sends>,
    /// Per copy of the dirty list, in its order.
    pub(super) sides: Vec<SyncSide>,
    pub(super) root: ID3D12RootSignature,
    pub(super) pso: ID3D12PipelineState,
    pub(super) differs: ID3D12Resource,
}

/// One copy of a [`SyncWork`].
pub(super) struct SyncSide {
    /// Its buffer in the card's memory.
    pub(super) buffer: ID3D12Resource,
    /// Its CPU side and its "before", as they were when the sends were taken
    /// (`Shadow::card_sides`); `None` if it is not in the card's memory.
    pub(super) carded: Option<(ID3D12Resource, Option<ID3D12Resource>)>,
    /// What goes up, copied out of the CPU side: only without `own`.
    pub(super) ranges: Vec<(usize, usize)>,
    /// `Shadow::card_hash_size`.
    pub(super) size: u32,
    /// The pieces hashed again (`hash_runs`), with a "before".
    pub(super) runs: Vec<crate::shadow::CardSpan>,
}

/// The compare of a plan, as `Host::card_before` records it.
pub(super) struct CheckWork {
    pub(super) list: Prelude,
    pub(super) root: ID3D12RootSignature,
    pub(super) pso: ID3D12PipelineState,
    pub(super) differs: ID3D12Resource,
    pub(super) passes: Vec<CheckPass>,
}

/// One compared range: the copy's buffer, its "before", the span, the
/// buffer's hashed bytes, the first dword of its results and the shader's
/// `compare`.
pub(super) struct CheckPass {
    pub(super) buffer: ID3D12Resource,
    pub(super) before: ID3D12Resource,
    pub(super) span: crate::shadow::CardSpan,
    pub(super) size: u32,
    pub(super) at: u32,
    pub(super) mode: u32,
}

/// A submission's lists as `Host::submit` sends them, from its own list on.
pub(super) struct SendWork {
    pub(super) lists: Vec<Option<ID3D12CommandList>>,
    /// Where each run's lists start in `lists`.
    pub(super) firsts: Vec<usize>,
    /// The runs at which another call of `ExecuteCommandLists` begins.
    pub(super) parts: Vec<usize>,
    pub(super) check: Option<CheckWork>,
    /// The heaps' records it waits for.
    pub(super) heaps: Option<crate::descriptor::SyncedHeaps>,
    /// The value signalled on the host's fence behind it (its flight's).
    pub(super) fence: u64,
}

pub(super) enum Job {
    Sync(SyncWork),
    Send(SendWork),
}

// SAFETY: D3D12 objects (free-threaded) and plain data, touched by whoever
// made the job and then by the thread here alone.
unsafe impl Send for Job {}

/// A line of jobs that one thread does in order, and that others can wait
/// to see done.
pub(super) struct Line<J> {
    state: Mutex<State<J>>,
    /// Something was put in.
    given: Condvar,
    /// Something was done.
    done: Condvar,
}

struct State<J> {
    jobs: VecDeque<J>,
    /// Jobs put in and done, since the start.
    put: u64,
    finished: u64,
}

impl<J> Line<J> {
    pub(super) const fn new() -> Self {
        Line {
            state: Mutex::new(State {
                jobs: VecDeque::new(),
                put: 0,
                finished: 0,
            }),
            given: Condvar::new(),
            done: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State<J>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Puts `job` at the end; how many are in the line or being done now.
    pub(super) fn push(&self, job: J) -> u64 {
        let mut state = self.lock();
        state.jobs.push_back(job);
        state.put += 1;
        let depth = state.put - state.finished;
        drop(state);
        self.given.notify_one();
        depth
    }

    /// The first job, once there is one (the thread that does them).
    pub(super) fn take(&self) -> J {
        let mut state = self.lock();
        loop {
            if let Some(job) = state.jobs.pop_front() {
                return job;
            }
            state = self.given.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// The job taken last is done.
    pub(super) fn finish(&self) {
        self.lock().finished += 1;
        self.done.notify_all();
    }

    /// What [`Line::wait_for`] takes to wait for every job put in so far;
    /// `None` if they are all done.
    pub(super) fn ticket(&self) -> Option<u64> {
        let state = self.lock();
        (state.finished < state.put).then_some(state.put)
    }

    /// Waits until the jobs a [`Line::ticket`] was taken for are done (not
    /// those put in after it).
    pub(super) fn wait_for(&self, ticket: u64) {
        let mut state = self.lock();
        while state.finished < ticket {
            state = self.done.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Jobs in the line or being done, if the line can be looked at now.
    fn depth(&self) -> Option<u64> {
        let state = self.state.try_lock().ok()?;
        Some(state.put - state.finished)
    }
}

static LINE_OUT: Line<Job> = Line::new();

/// The thread runs.
static THREAD: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// This is that thread.
    static OURS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Starts the thread, once: whether there is one.
fn started() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let Some(host) = host() else {
            return false;
        };
        match std::thread::Builder::new().name("victory-send".into()).spawn(move || serve(host)) {
            Ok(_) => {
                THREAD.store(true, Ordering::Release);
                tracing::info!(
                    "what is left of a submission sent ahead once it is prepared (the card's lists, the heaps' records, the sending) \
                     is done by a thread of its own (VICTORY_SEND_ASIDE=1)"
                );
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "no thread to send submissions: the thread that prepares them sends them");
                false
            }
        }
    })
}

fn serve(host: &'static Host) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
    // SAFETY: this thread's own priority. (The card waits for it.)
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
    crate::cores::keep_on_fast_cores("victory-send");
    OURS.set(true);
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| serve_forever(host)));
    if ended.is_err() {
        // Nothing would be sent again, and every wait for a flight would
        // stand for good.
        fail(format_args!("the thread that sends submissions (VICTORY_SEND_ASIDE=1) panicked"));
    }
}

fn serve_forever(host: &Host) -> ! {
    loop {
        let job = LINE_OUT.take();
        let began = Instant::now();
        host.send_job(job);
        STATS[WORKED].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
        LINE_OUT.finish();
    }
}

/// Hands `job` to the thread (it was [`wanted`]); does it here if there is
/// no thread after all.
pub(super) fn push(host: &Host, job: Job) {
    if !THREAD.load(Ordering::Acquire) {
        host.send_job(job);
        return;
    }
    if matches!(job, Job::Send(_)) {
        STATS[SENT].fetch_add(1, Ordering::Relaxed);
    }
    let depth = LINE_OUT.push(job);
    STATS[DEEPEST].fetch_max(depth, Ordering::Relaxed);
}

/// Who waits in [`drain`]: a submission sent the old way, a settle, the
/// relay's fetch on the drawing queue.
pub(super) const FOR_INLINE: usize = 0;
pub(super) const FOR_SETTLE: usize = 1;
pub(super) const FOR_FETCH: usize = 2;

/// Before something else goes to the queue: what the thread was handed so
/// far is on it when this returns. Not on that thread.
pub(super) fn drain(who: usize) {
    if !THREAD.load(Ordering::Acquire) || OURS.get() {
        return;
    }
    let Some(ticket) = LINE_OUT.ticket() else {
        return;
    };
    let began = Instant::now();
    let _waiting = crate::timeline::span("waiting for the thread that sends");
    LINE_OUT.wait_for(ticket);
    STATS[DRAINS + who].fetch_add(1, Ordering::Relaxed);
    STATS[WAITED + who].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
}

/// For the report on a lost device: what the thread was at.
pub(super) fn note() -> String {
    if !THREAD.load(Ordering::Acquire) {
        return String::new();
    }
    let fence = AT[0].load(Ordering::Relaxed);
    let at = match fence {
        0 => "between submissions".to_owned(),
        fence => format!(
            "at the submission signalled with {fence} for {:.1} ms",
            now_us().saturating_sub(AT[1].load(Ordering::Relaxed)) as f64 / 1000.0
        ),
    };
    let depth = LINE_OUT.depth().map_or_else(|| "?".to_owned(), |d| d.to_string());
    format!("; the thread that sends (VICTORY_SEND_ASIDE) had {depth} things in its line and was {at}")
}

/// Of the thread: the fence value of the submission it is sending (0: none)
/// and since when ([`now_us`]).
static AT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Since the last frame line: submissions handed over; lists for copies in
/// the card's memory recorded there; microseconds the thread worked, of them
/// on those lists, on compares, waiting for the heaps' records, sending; the
/// most jobs in its line; drains that waited and their microseconds, by who
/// waited ([`FOR_INLINE`]..).
static STATS: [AtomicU64; 14] = [const { AtomicU64::new(0) }; 14];
const SENT: usize = 0;
const SYNCS: usize = 1;
const WORKED: usize = 2;
const SYNC_US: usize = 3;
const CHECK_US: usize = 4;
const HEAPS_US: usize = 5;
const SEND_US: usize = 6;
const DEEPEST: usize = 7;
const DRAINS: usize = 8;
const WAITED: usize = 11;

/// For the frame line.
#[cfg(feature = "diagnostics")]
pub(super) fn line(frames: f64) {
    if !THREAD.load(Ordering::Acquire) {
        return;
    }
    let s: Vec<f64> = STATS.iter().map(|s| s.swap(0, Ordering::Relaxed) as f64).collect();
    let ms = |i: usize| s[i] / 1000.0 / frames;
    tracing::info!(
        "submissions sent by a thread of their own per frame (VICTORY_SEND_ASIDE): {:.1} handed over, {:.1} lists for copies in \
         the card's memory; that thread worked {:.1} ms (those lists {:.1}, compares {:.1}, the heaps' records waited for {:.1}, \
         sending {:.1}), at most {:.0} in its line; waited for it: the thread that prepares, for a submission sent the old way, \
         {:.1} ms in {:.1}; settles {:.1} ms in {:.1}; the relay's fetches {:.1} ms in {:.1}",
        s[SENT] / frames,
        s[SYNCS] / frames,
        ms(WORKED),
        ms(SYNC_US),
        ms(CHECK_US),
        ms(HEAPS_US),
        ms(SEND_US),
        s[DEEPEST],
        ms(WAITED + FOR_INLINE),
        s[DRAINS + FOR_INLINE] / frames,
        ms(WAITED + FOR_SETTLE),
        s[DRAINS + FOR_SETTLE] / frames,
        ms(WAITED + FOR_FETCH),
        s[DRAINS + FOR_FETCH] / frames,
    );
}

/// A submission's lists in the order they go to the queue, and where each
/// call of `ExecuteCommandLists` ends, as `Host::submit` has them: the
/// compare behind the lists, then each pair of `around` (the timeline's
/// stamps, then the spans) ahead of everything and behind it; a call begins
/// at the first list of each run `parts` names.
fn in_order<T>(
    mut lists: Vec<T>,
    mut firsts: Vec<usize>,
    parts: &[usize],
    check: Option<T>,
    around: [Option<(T, T)>; 2],
) -> (Vec<T>, Vec<usize>) {
    lists.extend(check);
    for (ahead, behind) in around.into_iter().flatten() {
        lists.insert(0, ahead);
        lists.push(behind);
        firsts.iter_mut().for_each(|first| *first += 1);
    }
    let mut ends: Vec<usize> = parts.iter().filter_map(|&n| firsts.get(n).copied()).collect();
    ends.push(lists.len());
    (lists, ends)
}

impl Host {
    fn send_job(&self, job: Job) {
        match job {
            Job::Sync(work) => self.send_sync(work),
            Job::Send(work) => self.send_lists(work),
        }
    }

    /// [`SyncWork`]: recorded and sent, as `Host::card_before` does it.
    fn send_sync(&self, work: SyncWork) {
        let began = Instant::now();
        let _recording = crate::timeline::span("sending: copies in the card's memory, the list");
        let SyncWork {
            list: (allocator, list),
            own,
            sides,
            root,
            pso,
            differs,
        } = work;
        // SAFETY: the list's last run finished (its plan came back after its
        // submission had run); live buffers (the plan holds the copies, and
        // the job its own references), the ranges lie in them.
        let recorded = unsafe {
            (|| -> windows::core::Result<()> {
                allocator.Reset()?;
                list.Reset(&allocator, None)?;
                // Every copy first, then one barrier call, then every pass.
                let mut sent = Vec::new();
                let mut transitioned = Vec::new();
                if let Some(own) = &own {
                    let each: Vec<(&ID3D12Resource, bool)> = sides
                        .iter()
                        .map(|side| (&side.buffer, side.carded.as_ref().is_some_and(|(_, before)| before.is_some())))
                        .collect();
                    own.record(self, &list, &each);
                }
                for side in &sides {
                    let Some((staging, before)) = &side.carded else {
                        continue;
                    };
                    if own.is_none() {
                        for &(a, b) in &side.ranges {
                            list.CopyBufferRegion(&side.buffer, a as u64, staging, a as u64, (b - a) as u64);
                        }
                    }
                    if own.is_none() && before.is_some() && !side.ranges.is_empty() {
                        let raw = side.buffer.as_raw();
                        if !transitioned.contains(&raw) {
                            transitioned.push(raw);
                            sent.push(transition(
                                &side.buffer,
                                D3D12_RESOURCE_STATE_COPY_DEST,
                                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                            ));
                        }
                    }
                }
                if !sent.is_empty() {
                    list.ResourceBarrier(&sent);
                }
                list.SetComputeRootSignature(&root);
                list.SetPipelineState(&pso);
                list.SetComputeRootUnorderedAccessView(3, differs.GetGPUVirtualAddress());
                for side in &sides {
                    let Some((_, Some(before))) = &side.carded else {
                        continue;
                    };
                    list.SetComputeRootShaderResourceView(1, side.buffer.GetGPUVirtualAddress());
                    list.SetComputeRootUnorderedAccessView(2, before.GetGPUVirtualAddress());
                    for run in &side.runs {
                        card_pass(&list, run, side.size, 0, 0);
                    }
                }
                list.Close()?;
                self.queue.ExecuteCommandLists(&[Some(list.cast()?)]);
                Ok(())
            })()
        };
        if let Err(e) = recorded {
            fail(format_args!("host copies in the card's memory could not be brought up to date ({e}, VICTORY_SEND_ASIDE=1)"));
        }
        STATS[SYNCS].fetch_add(1, Ordering::Relaxed);
        STATS[SYNC_US].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
    }

    /// [`CheckWork`], recorded as `Host::card_before` does it.
    fn record_check(&self, work: CheckWork) -> ID3D12CommandList {
        let CheckWork {
            list: (allocator, list),
            root,
            pso,
            differs,
            passes,
        } = work;
        // SAFETY: the list's last run finished (its plan came back after its
        // submission had run); live buffers; the compare's own root
        // signature.
        let recorded = unsafe {
            (|| -> windows::core::Result<ID3D12CommandList> {
                allocator.Reset()?;
                list.Reset(&allocator, None)?;
                // What the submission's shaders wrote, first.
                list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                    Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                    Anonymous: D3D12_RESOURCE_BARRIER_0 {
                        UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                            pResource: std::mem::ManuallyDrop::new(None),
                        }),
                    },
                }]);
                list.SetComputeRootSignature(&root);
                list.SetPipelineState(&pso);
                list.SetComputeRootUnorderedAccessView(3, differs.GetGPUVirtualAddress());
                for pass in &passes {
                    list.SetComputeRootShaderResourceView(1, pass.buffer.GetGPUVirtualAddress());
                    list.SetComputeRootUnorderedAccessView(2, pass.before.GetGPUVirtualAddress());
                    card_pass(&list, &pass.span, pass.size, pass.at, pass.mode);
                }
                list.Close()?;
                list.cast()
            })()
        };
        match recorded {
            Ok(list) => list,
            Err(e) => fail(format_args!("the compare of host copies in the card's memory could not be recorded ({e}, VICTORY_SEND_ASIDE=1)")),
        }
    }

    /// [`SendWork`]: the compare recorded, the heaps' records waited for,
    /// and the lists sent with the signal behind them, as `Host::submit`
    /// sends a submission sent ahead. Everything it holds is let go before
    /// the signal: the flight may land as soon as the card reaches it.
    fn send_lists(&self, work: SendWork) {
        let SendWork {
            lists,
            firsts,
            parts,
            check,
            heaps,
            fence,
        } = work;
        AT[1].store(now_us(), Ordering::Relaxed);
        AT[0].store(fence, Ordering::Relaxed);
        let mut stage = crate::timeline::span("sending: the compare");
        let checking = Instant::now();
        let check = check.map(|check| Some(self.record_check(check)));
        STATS[CHECK_US].fetch_add(checking.elapsed().as_micros() as u64, Ordering::Relaxed);
        stage.next("sending: waiting for the heaps' records");
        let waiting = Instant::now();
        drop(heaps);
        // The slots that waited for a texture's host copy, before the lists
        // that may read them run.
        crate::descriptor::make_waiting();
        STATS[HEAPS_US].fetch_add(waiting.elapsed().as_micros() as u64, Ordering::Relaxed);
        stage.next("sending: the lists");
        let sending_began = Instant::now();
        #[cfg(feature = "diagnostics")]
        let stamp = stamps::take();
        #[cfg(feature = "diagnostics")]
        let stamped = stamp.and_then(stamps::lists).map(|(ahead, behind)| (Some(ahead), Some(behind)));
        #[cfg(not(feature = "diagnostics"))]
        let stamped = None;
        #[cfg(feature = "diagnostics")]
        let sending = crate::timeline::ticks();
        #[cfg(feature = "diagnostics")]
        let spanned = self.span_lists().map(|[front, behind]| (Some(front), Some(behind)));
        #[cfg(not(feature = "diagnostics"))]
        let spanned = None;
        let (lists, ends) = in_order(lists, firsts, &parts, check, [stamped, spanned]);
        // SAFETY: closed lists.
        unsafe {
            let mut from = 0;
            for to in ends {
                self.queue.ExecuteCommandLists(&lists[from..to]);
                from = to;
            }
        }
        drop(lists);
        // SAFETY: the host's fence; the value was given under the
        // submission lock, in order, and nobody else signals it while
        // something is in this line.
        let signalled = unsafe { self.queue.Signal(&self.fence, fence) };
        awake::sent(&self.device);
        #[cfg(feature = "diagnostics")]
        crate::timeline::sent(sending, fence, stamp);
        self.card_sent();
        if let Err(e) = signalled {
            fail(format_args!("a submission sent ahead could not be followed by a signal ({e}, VICTORY_SEND_ASIDE=1)"));
        }
        STATS[SEND_US].fetch_add(sending_began.elapsed().as_micros() as u64, Ordering::Relaxed);
        AT[0].store(0, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// The lists go in the order the old way sends them: the compare behind
    /// the submission's lists, the stamps around them, the spans around
    /// everything; each part's call begins at its run's first list, moved by
    /// what went in ahead.
    #[test]
    fn lists_go_in_the_order_the_old_way_sends_them() {
        // Runs: a (prelude a0, list a1), b (b1), c (prelude c0, list c1).
        let lists = vec!["a0", "a1", "b1", "c0", "c1"];
        let firsts = vec![0, 2, 3];
        // Without anything around them: one call, or one from each part on.
        let (all, ends) = in_order(lists.clone(), firsts.clone(), &[], None, [None, None]);
        assert_eq!((all, ends), (lists.clone(), vec![5]));
        let (all, ends) = in_order(lists.clone(), firsts.clone(), &[1, 2], Some("check"), [None, None]);
        assert_eq!(all, ["a0", "a1", "b1", "c0", "c1", "check"]);
        assert_eq!(ends, [2, 3, 6]);
        // With stamps and spans: each pair moves the cuts by one.
        let (all, ends) =
            in_order(lists.clone(), firsts.clone(), &[2], Some("check"), [Some(("stamp<", "stamp>")), Some(("span<", "span>"))]);
        assert_eq!(all, ["span<", "stamp<", "a0", "a1", "b1", "c0", "c1", "check", "stamp>", "span>"]);
        assert_eq!(ends, [5, 10]);
        // A part past the runs is no cut (as `firsts.get`).
        let (_, ends) = in_order(lists, firsts, &[7], None, [None, Some(("span<", "span>"))]);
        assert_eq!(ends, [7]);
    }

    /// The old way's arithmetic, for the test above: a list of the
    /// submission inserted ahead and pushed behind for each pair, the cuts
    /// taken from the firsts afterwards.
    #[test]
    fn the_cuts_are_those_of_the_old_way() {
        let lists: Vec<u32> = (0..9).collect();
        let firsts = vec![0, 1, 4, 6];
        let parts = [1, 3];
        let mut old = lists.clone();
        let mut old_firsts = firsts.clone();
        old.push(100);
        for (ahead, behind) in [(200, 201), (300, 301)] {
            old.insert(0, ahead);
            old.push(behind);
            old_firsts.iter_mut().for_each(|f| *f += 1);
        }
        let cuts: Vec<usize> = parts.iter().filter_map(|&n| old_firsts.get(n).copied()).collect();
        let old_ends: Vec<usize> = cuts.into_iter().chain([old.len()]).collect();
        let (new, ends) = in_order(lists, firsts, &parts, Some(100), [Some((200, 201)), Some((300, 301))]);
        assert_eq!((new, ends), (old, old_ends));
    }

    type Gate = Arc<(Mutex<bool>, Condvar)>;

    fn open(gate: &Gate) {
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
    }

    /// Jobs are done in the order they were put in, by a thread of their
    /// own; a wait for a ticket comes back once those are done.
    #[test]
    fn jobs_are_done_in_order_and_waited_for() {
        let line: &'static Line<(u32, Option<Gate>)> = Box::leak(Box::new(Line::new()));
        let log: Arc<Mutex<Vec<u32>>> = Arc::default();
        let done = log.clone();
        std::thread::spawn(move || {
            loop {
                let (n, gate) = line.take();
                if let Some(gate) = gate {
                    let mut open = gate.0.lock().unwrap();
                    while !*open {
                        open = gate.1.wait(open).unwrap();
                    }
                }
                done.lock().unwrap().push(n);
                line.finish();
            }
        });
        assert_eq!(line.ticket(), None, "nothing to wait for");
        let gate: Gate = Arc::default();
        line.push((1, None));
        line.push((2, Some(gate.clone())));
        assert_eq!(line.push((3, None)), 3);
        let opener = {
            let gate = gate.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(20));
                open(&gate);
            })
        };
        let ticket = line.ticket().expect("three to wait for");
        line.wait_for(ticket);
        assert_eq!(*log.lock().unwrap(), [1, 2, 3]);
        assert_eq!(line.depth(), Some(0));
        assert_eq!(line.ticket(), None);
        opener.join().unwrap();
    }

    /// A wait is for the jobs put in before its ticket was taken, not for
    /// those put in after.
    #[test]
    fn a_wait_is_not_for_what_came_after_its_ticket() {
        let line: Line<u32> = Line::new();
        line.push(1);
        line.push(2);
        let ticket = line.ticket().unwrap();
        line.push(3);
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| line.wait_for(ticket));
            assert_eq!(line.take(), 1);
            line.finish();
            assert_eq!(line.take(), 2);
            line.finish();
            // Job 3 is in the line, not done: the wait is over all the same.
            waiting.join().unwrap();
            assert_eq!(line.depth(), Some(1));
            assert_eq!(line.ticket(), Some(3));
            assert_eq!(line.take(), 3);
            line.finish();
        });
        assert_eq!(line.ticket(), None);
    }
}
