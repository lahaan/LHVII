//! The command allocators of ours that live at once, kept under what the
//! card's driver takes.
//!
//! Measured on an RX 6900 XT (2026-11-27, `tools\allocs.cpp`: allocators
//! made one after the other, each with a list that ran once): the device is
//! lost with 0x887A0007 at the 2,048th live allocator, whatever the lists
//! recorded; 1,900 live ones run and run again. A session of ours reached
//! 1,160 host lists and 735 preludes (one more allocator each) in a heavy
//! area and lost the device there with the same code, no page fault and no
//! breadcrumbs.
//!
//! Two things keep the count down. A prelude is no longer a list's own for
//! life: a list takes one when a submission of it first needs one and gives
//! it back at its reset ([`lend`], [`give_back`]; `VICTORY_PRELUDE_POOL=0`
//! for the old way). And host lists that have run are not kept idle while
//! more than [`most`] allocators live ([`room`], asked by `list::recycle`).

use super::Prelude;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Allocators alive that are counted here: host lists' own and preludes'.
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// The most there were, in hundreds (for the log).
static SEEN: AtomicUsize = AtomicUsize::new(0);

/// Where the driver gives up (see the module's text).
const DRIVERS_MOST: usize = 2048;

/// One live allocator of ours.
pub(crate) struct Live(());

impl Live {
    pub(crate) fn new() -> Self {
        let now = LIVE.fetch_add(1, Relaxed) + 1;
        let hundreds = now / 100;
        if hundreds > SEEN.fetch_max(hundreds, Relaxed) && hundreds >= 10 {
            if now + 150 >= DRIVERS_MOST {
                tracing::warn!(
                    "{now} command allocators alive: the card's driver loses the device at {DRIVERS_MOST} \
                     (VICTORY_ALLOCATORS_MOST={})",
                    most()
                );
            } else {
                tracing::info!("{now} command allocators alive (kept idle up to {}; spare preludes {})", most(), spare());
            }
        }
        Live(())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Relaxed);
    }
}

/// How many allocators may live before host lists that have run are let go
/// instead of kept (`VICTORY_ALLOCATORS_MOST`; 1,500: the title makes some
/// 630 lists at its start, and what is not counted here, the queues' own
/// lists and the copies' and checks', is a few dozen). (Local, 2026-11-29)
/// 1,300 with frame generation asked for (`crate::framegen::asked`): AMD's
/// proxy swap chain makes queues, lists and allocators of its own, which are
/// not counted here but count for the driver.
pub(crate) fn most() -> usize {
    static MOST: OnceLock<usize> = OnceLock::new();
    *MOST.get_or_init(|| {
        let default = if crate::framegen::asked() { 1300 } else { 1500 };
        std::env::var("VICTORY_ALLOCATORS_MOST")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(default)
            .clamp(256, DRIVERS_MOST - 100)
    })
}

/// Whether a list that has run may be kept for another use.
pub(crate) fn room() -> bool {
    LIVE.load(Relaxed) < most()
}

/// Whether lists share preludes.
pub(crate) fn shared() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_PRELUDE_POOL").is_none_or(|v| v != "0"))
}

/// A prelude in a list's hands or among the spare ones.
pub(crate) struct Lent(pub(super) Prelude, #[allow(dead_code)] Live);

// SAFETY: D3D12 objects are free-threaded, and a spare prelude is touched by
// nobody until a list takes it.
unsafe impl Send for Lent {}

/// Preludes no list holds, closed, their last run over.
static SPARE: Mutex<Vec<Lent>> = Mutex::new(Vec::new());
/// The most kept spare (lists reset several at a time when flights land).
const SPARE_MOST: usize = 64;

/// An allocator that lives as long as the process (the card plans' lists,
/// kept in pools of their own once made): counted, never given back.
pub(crate) fn kept() {
    std::mem::forget(Live::new());
}

fn spare() -> usize {
    SPARE.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// A prelude for a list: a spare one, or one from `make`.
pub(crate) fn lend(make: impl FnOnce() -> Option<Prelude>) -> Option<Lent> {
    let kept = SPARE.lock().unwrap_or_else(|e| e.into_inner()).pop();
    kept.or_else(|| make().map(|prelude| Lent(prelude, Live::new())))
}

/// A list's prelude at the list's reset, when its last run is over.
pub(crate) fn give_back(lent: Lent) {
    // (Not while too many live: it goes, as an idle list does.)
    if !room() {
        return;
    }
    let mut kept = SPARE.lock().unwrap_or_else(|e| e.into_inner());
    if kept.len() < SPARE_MOST {
        kept.push(lent);
    }
}
