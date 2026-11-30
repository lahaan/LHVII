//! (Local port, 2026-11-30, of nv 924911fb by Yorivel, with the GPU side of
//! d8ae70b3; `VICTORY_UPLOAD_POOL=1`, off by default; in diagnostics builds
//! on and off with `VICTORY_AB`) The copy sources of [`HostList::upload`]
//! come from a pool by size class (a power of two, 64 KiB at least) and go
//! back to it when their list is reset, its submissions run. Each was a
//! buffer of its own, made, waited for until resident and freed at the reset:
//! nv counted 19,324 of them made in five minutes of play against 93 with the
//! pool, and its waits for new memory to be resident fell from 17.3 s to 9.3 s
//! (RTX 4090, i9-14900K). Our log shows about 480 waits a second, 0.2 s of
//! them, for textures and buffers together.
//!
//! A pooled buffer may hold what an earlier list wrote. Every caller writes
//! what its copies read, and copies by offset, never the buffer whole: a
//! texture copy from a buffer footprint (`crate::list`, its bytes filled at
//! the submission from offset 0, by the CPU or by the card from the buffer's
//! beginning, `card_steps::FillTo::Buffer`), and zeros for a texture's
//! levels (`crate::texture::zeros`, `card_writes`), written before the
//! copies are recorded. A buffer is given back only with its list's
//! `Deferred`: at the list's reset, which comes after its last submission
//! ran (and with `late`, the bury lag after that), or when the list is
//! dropped. Buffers decay to the common state at the end of every
//! submission, so whatever the card did with one, the next list finds it as
//! a new one.
//!
//! The switch is looked at for each copy, and a buffer goes back where it
//! came from, so it may change while the title runs. With it off, what is
//! kept is freed within a second ([`super::sweep`]) and buffers given back
//! are freed.

use super::*;

/// Whether the copy sources of lists are pooled.
pub(super) fn on() -> bool {
    crate::draw::asked_switch!("VICTORY_UPLOAD_POOL") != 0
}

/// Copy sources no list holds, by size class: upload buffers, then shared
/// buffers (`VICTORY_CARD_STEPS=2`).
static KEPT: [Mutex<Spare<Chunk>>; 2] = [const { Mutex::new(Spare::new()) }; 2];

/// Since the start: list copy sources made one per copy (the pool off), made
/// for the pool, taken from the pool, freed from it (past its most, under
/// memory pressure, with the pool off, for a refused buffer), and buffers
/// made on a second try once the spares were freed.
pub(super) static COUNTS: [std::sync::atomic::AtomicU64; 5] = [const { std::sync::atomic::AtomicU64::new(0) }; 5];

/// The most bytes kept of each kind (`VICTORY_UPLOAD_POOL_MB`, 1024 as nv).
fn most() -> u64 {
    static MB: OnceLock<u64> = OnceLock::new();
    *MB.get_or_init(|| std::env::var("VICTORY_UPLOAD_POOL_MB").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1024)) << 20
}

/// The size class of a copy source of `size` bytes.
pub(super) fn class(size: u64) -> u64 {
    size.max(64 << 10).next_power_of_two()
}

/// A copy source of class `class`, a shared buffer or an upload buffer: one
/// kept, or a new one (asked once more after the spares were freed if it was
/// refused).
pub(super) fn take(host: &Host, shared: bool, class: u64) -> Option<Chunk> {
    if let Some(chunk) = KEPT[usize::from(shared)].lock().unwrap_or_else(|e| e.into_inner()).take(class) {
        COUNTS[2].fetch_add(1, Ordering::Relaxed);
        return Some(chunk);
    }
    let make = || if shared { host.shared_buffer(class) } else { host.upload_buffer(class) };
    let (buffer, data) = match make() {
        Some(made) => made,
        // (From nv d8ae70b3.) Spares are buffers in the same budget, which
        // may run out while the PC still has memory free.
        None => {
            if free_all_spares() == 0 {
                return None;
            }
            let made = make()?;
            COUNTS[4].fetch_add(1, Ordering::Relaxed);
            made
        }
    };
    name(&buffer, || format!("list upload, pooled {class:#x}"));
    COUNTS[1].fetch_add(1, Ordering::Relaxed);
    Some(Chunk { buffer, data: data as usize })
}

/// The pooled copy sources of a list whose submissions have run (it was reset
/// or dropped): its buffer, size class, and whether it is a shared buffer.
/// Kept for the next lists up to [`most`] of each kind while the pool is on;
/// else freed (outside the lock).
pub(super) fn give(pooled: Vec<(Chunk, u64, bool)>) {
    if pooled.is_empty() {
        return;
    }
    let (keep, most) = (on(), most());
    let mut freed = Vec::new();
    for (chunk, class, shared) in pooled {
        let back = if keep {
            KEPT[usize::from(shared)].lock().unwrap_or_else(|e| e.into_inner()).give(chunk, class, most)
        } else {
            Some(chunk)
        };
        freed.extend(back);
    }
    COUNTS[3].fetch_add(freed.len() as u64, Ordering::Relaxed);
    drop(freed);
}

/// Frees every kept copy source: under memory pressure, with the pool off,
/// and for a buffer refused for want of memory. The bytes freed.
pub(super) fn trim() -> u64 {
    let mut freed = Vec::new();
    let mut bytes = 0;
    for kept in &KEPT {
        let mut kept = kept.lock().unwrap_or_else(|e| e.into_inner());
        if kept.kept.is_empty() {
            continue;
        }
        bytes += std::mem::take(&mut kept.bytes);
        freed.append(&mut kept.kept);
    }
    COUNTS[3].fetch_add(freed.len() as u64, Ordering::Relaxed);
    drop(freed);
    bytes
}

/// The bytes kept now.
pub(super) fn kept_bytes() -> u64 {
    KEPT.iter().map(|k| k.lock().unwrap_or_else(|e| e.into_inner()).bytes).sum()
}

/// (From nv d8ae70b3) Every spare no list holds, freed at once: the scratch
/// chunks and the pooled copy sources, upload and shared buffers in the same
/// budget, which may run out while the PC still has memory free (on nv's
/// 16 GB PC 368 buffers of 256 KiB were refused in 4 s at world load, and
/// the run ended there). The bytes freed.
pub(super) fn free_all_spares() -> u64 {
    trim_spare_chunks() + trim()
}

thread_local! {
    /// An upload buffer is being asked for again on this thread ([`again`]).
    static AGAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For an upload buffer refused with `error` ([`Host::upload_buffer`]):
/// with the pool on, if it was for want of memory (`E_OUTOFMEMORY`) and the
/// spares gave some back, what `make` gives on a second try, not tried again
/// from within that try. `None`: not tried again.
pub(super) fn again<T>(error: &windows::core::Error, make: impl FnOnce() -> Option<T>) -> Option<Option<T>> {
    if AGAIN.get() {
        return None;
    }
    let made = retried(on() && error.code() == windows::Win32::Foundation::E_OUTOFMEMORY, free_all_spares, || {
        AGAIN.set(true);
        let made = make();
        AGAIN.set(false);
        made
    })?;
    if made.is_some() {
        let times = COUNTS[4].fetch_add(1, Ordering::Relaxed) + 1;
        if times.is_power_of_two() {
            tracing::warn!(times, "an upload buffer refused for want of memory (0x8007000E) was made once the spares were freed");
        }
    }
    Some(made)
}

/// [`again`]'s rule: asked again (`make`) only if `asked` and `free` gave
/// something back.
fn retried<T>(asked: bool, free: impl FnOnce() -> u64, make: impl FnOnce() -> Option<T>) -> Option<Option<T>> {
    if !asked || free() == 0 {
        return None;
    }
    Some(make())
}

#[cfg(test)]
mod tests {
    use super::{class, retried};

    /// Size classes are powers of two of 64 KiB and more, each holding its
    /// sizes.
    #[test]
    fn a_class_holds_its_size() {
        assert_eq!(class(0), 64 << 10);
        assert_eq!(class(1), 64 << 10);
        assert_eq!(class(64 << 10), 64 << 10);
        assert_eq!(class((64 << 10) + 1), 128 << 10);
        assert_eq!(class(5_592_405), 8 << 20);
        for size in [3u64, 4096, 65_537, 1 << 20, (1 << 20) + 3, 300_000_000] {
            let c = class(size);
            assert!(c >= size && c.is_power_of_two() && c / 2 < size.max(64 << 10), "{size}");
        }
    }

    /// (From nv d8ae70b3's test.) Asked again only when it was asked for and
    /// memory was given back, and then once.
    #[test]
    fn a_refused_buffer_is_asked_again_once_memory_is_given_back() {
        use std::cell::Cell;
        let (freed, made) = (Cell::new(0), Cell::new(0));
        let free = |bytes: u64| {
            freed.set(freed.get() + 1);
            bytes
        };
        let make = || {
            made.set(made.get() + 1);
            Some(7)
        };
        assert_eq!(retried(true, || free(4 << 20), make), Some(Some(7)));
        assert_eq!((freed.get(), made.get()), (1, 1));
        // Nothing given back: not asked again.
        assert_eq!(retried(true, || free(0), make), None);
        assert_eq!((freed.get(), made.get()), (2, 1));
        // Not for want of memory, or the pool off: nothing freed for it.
        assert_eq!(retried(false, || free(1), make), None);
        assert_eq!((freed.get(), made.get()), (2, 1));
        // Refused again: so it stays.
        assert_eq!(retried(true, || free(1), || None::<u32>), Some(None));
    }
}
