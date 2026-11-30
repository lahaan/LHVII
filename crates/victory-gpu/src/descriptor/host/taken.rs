//! (Local port, 2026-11-30, of nv b60b3e2f; `VICTORY_DYNAMIC_BITS=1`, off by
//! default) Which dynamic slots of a host heap are taken
//! ([`super::HostHeap::dynamic`]): a flag each, searched slot by slot, as
//! before; or a bit each in words of 64, searched a word at a time. nv's
//! profile here: `HostHeap::dynamic` 51.5 ms/s running and 34.2 ms/s waiting
//! for its lock, some 300,000 tables a second from five threads. The search
//! finds the same run either way: the tests below drive both kinds with the
//! same takes and gives and compare every answer.
//!
//! The switch is looked at under the heap's lock at every take and give; when
//! it has changed, the flags become bits (or the bits flags) there and then,
//! a millisecond for a million slots, so it may change while the title runs.
//! (Not nv's later two-level bitmap of #704, which its hotfix b214e008 turned
//! off: draws on a character picked up another draw's descriptors.)

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Whether the taken slots are bits (`VICTORY_DYNAMIC_BITS=1`; in
/// diagnostics builds also on and off with `VICTORY_AB`).
pub(super) fn bits_wanted() -> bool {
    crate::draw::asked_switch!("VICTORY_DYNAMIC_BITS") != 0
}

/// The taken dynamic slots of a host heap.
pub(super) enum Taken {
    /// A flag a slot, as before.
    Flags(Vec<bool>),
    /// A bit a slot: slot `i` is bit `i % 64` of word `i / 64`; `len` slots
    /// (the bits past them are never looked at).
    Bits { words: Vec<u64>, len: usize },
}

impl Taken {
    /// `len` slots, none taken.
    pub(super) fn new(len: usize, bits: bool) -> Self {
        if bits {
            Taken::Bits { words: vec![0; len.div_ceil(64)], len }
        } else {
            Taken::Flags(vec![false; len])
        }
    }

    /// Of the kind `bits` asks for: made into it if it is the other.
    fn made(&mut self, bits: bool) {
        match self {
            Taken::Flags(flags) if bits => {
                let len = flags.len();
                let mut words = vec![0u64; len.div_ceil(64)];
                for (i, _) in flags.iter().enumerate().filter(|(_, t)| **t) {
                    words[i / 64] |= 1 << (i % 64);
                }
                *self = Taken::Bits { words, len };
            }
            Taken::Bits { words, len } if !bits => {
                let flags = (0..*len).map(|i| words[i / 64] >> (i % 64) & 1 != 0).collect();
                *self = Taken::Flags(flags);
            }
            _ => {}
        }
    }

    /// How many slots.
    pub(super) fn len(&self) -> usize {
        match self {
            Taken::Flags(flags) => flags.len(),
            Taken::Bits { len, .. } => *len,
        }
    }

    /// Whether slot `i` is taken (`None`: no such slot).
    pub(super) fn get(&self, i: usize) -> Option<bool> {
        match self {
            Taken::Flags(flags) => flags.get(i).copied(),
            Taken::Bits { words, len } => (i < *len).then(|| words[i / 64] >> (i % 64) & 1 != 0),
        }
    }

    /// The search of [`take`]: the first of `n` free slots in a row, looked
    /// for from `cursor` to `end`, then from the start to `n - 1` past the
    /// cursor (a run across it); a run does not wrap past the end.
    fn find(&self, cursor: usize, end: usize, n: usize) -> Option<usize> {
        match self {
            Taken::Flags(flags) => find_flags(flags, cursor, end, n),
            Taken::Bits { words, .. } => {
                let second_end = cursor.saturating_add(n.saturating_sub(1)).min(end);
                find_free_run(words, cursor, end, n).or_else(|| find_free_run(words, 0, second_end, n))
            }
        }
    }

    /// Takes `n` slots from `first`.
    fn set(&mut self, first: usize, n: usize) {
        match self {
            Taken::Flags(flags) => flags[first..first + n].fill(true),
            Taken::Bits { words, .. } => set_bits(words, first, n),
        }
    }

    /// Gives back the slots `[start, end)`: how many of them were taken;
    /// `None` (nothing done) where the range is not one of the slots, as the
    /// flags' slice was not.
    fn give(&mut self, start: usize, end: usize) -> Option<u32> {
        match self {
            Taken::Flags(flags) => {
                let slots = flags.get_mut(start..end)?;
                let given = slots.iter().filter(|taken| **taken).count() as u32;
                slots.fill(false);
                Some(given)
            }
            Taken::Bits { words, len } => {
                if start > end || end > *len {
                    return None;
                }
                Some(if start == end { 0 } else { clear_and_count_bits(words, start, end) })
            }
        }
    }
}

/// [`super::HostHeap::dynamic`] past its own checks: `n` free slots in a row
/// of `end` (`next`: where the search starts, and the slots taken), taken;
/// the first's place. `free` and `too_long` are the heap's (changed under
/// `next`'s lock): with fewer free than `n`, or `n` as long as a table that
/// found no room since slots were last given back, nothing is searched.
/// `bits`: the kind of [`Taken`] to search, made so first.
pub(super) fn take(
    next: &Mutex<(u32, Taken)>,
    free: &AtomicU32,
    too_long: &AtomicU32,
    end: u32,
    n: u32,
    bits: bool,
) -> Option<u32> {
    let mut guard = next.lock().unwrap_or_else(|e| e.into_inner());
    let (cursor, taken) = &mut *guard;
    taken.made(bits);
    let enough = free.load(Relaxed) >= n && n < too_long.load(Relaxed);
    let found = if enough { taken.find(*cursor as usize, end as usize, n as usize) } else { None };
    let Some(first) = found else {
        if enough {
            too_long.fetch_min(n, Relaxed);
        }
        return None;
    };
    taken.set(first, n as usize);
    free.fetch_sub(n, Relaxed);
    *cursor = ((first + n as usize) % end as usize) as u32;
    Some(first as u32)
}

/// [`super::HostHeap::release`] under one lock for all of `ranges` (place
/// among the dynamic slots, count), each cut at `end`: what was taken there
/// is free again.
pub(super) fn give(
    next: &Mutex<(u32, Taken)>,
    free: &AtomicU32,
    too_long: &AtomicU32,
    end: u32,
    ranges: impl IntoIterator<Item = (u32, u32)>,
    bits: bool,
) {
    let mut guard = next.lock().unwrap_or_else(|e| e.into_inner());
    let taken = &mut guard.1;
    taken.made(bits);
    for (at, n) in ranges {
        let to = (at + n).min(end) as usize;
        if let Some(given) = taken.give(at as usize, to) {
            free.fetch_add(given, Relaxed);
            too_long.store(u32::MAX, Relaxed);
        }
    }
}

/// The search over flags, as `HostHeap::dynamic` made it before.
fn find_flags(taken: &[bool], cursor: usize, end: usize, n: usize) -> Option<usize> {
    // Search from `cursor` on, then from the start (extending past cursor by
    // n - 1 so contiguous runs crossing the cursor are not missed).
    let second_end = cursor.saturating_add(n.saturating_sub(1)).min(end);
    let starts = (cursor..end).chain(0..second_end);
    let mut run = 0;
    let mut last = usize::MAX;
    for at in starts {
        // A run cannot wrap past the end.
        if at != last.wrapping_add(1) {
            run = 0;
        }
        last = at;
        run = if taken[at] { 0 } else { run + 1 };
        if run == n {
            return Some(at + 1 - n);
        }
    }
    None
}

/// The first of `n` clear bits in a row within `[lo, hi)` of `words` (nv
/// b60b3e2f, as it was): the lowest start.
fn find_free_run(words: &[u64], lo: usize, hi: usize, n: usize) -> Option<usize> {
    if lo >= hi || hi - lo < n {
        return None;
    }
    let first_word = lo / 64;
    let last_word = (hi - 1) / 64;
    let lo_bit = lo % 64;
    let hi_bit = hi % 64;
    // Clear bits at the top of the words before, in a row up to this one.
    let mut run = 0usize;
    for (w, &raw) in words.iter().enumerate().take(last_word + 1).skip(first_word) {
        let mut taken = raw;
        if w == first_word && lo_bit != 0 {
            taken |= (1u64 << lo_bit) - 1;
        }
        if w == last_word && hi_bit != 0 {
            taken |= !0u64 << hi_bit;
        }
        if taken == u64::MAX {
            run = 0;
            continue;
        }
        if taken == 0 {
            if n <= 64 {
                return Some(w * 64 - run);
            }
            run += 64;
            if run >= n {
                return Some((w + 1) * 64 - run);
            }
            continue;
        }
        let mut free = !taken;
        if run > 0 {
            let prefix = taken.trailing_zeros() as usize;
            if run + prefix >= n {
                return Some(w * 64 - run);
            }
            if prefix > 0 {
                free &= !((1u64 << prefix) - 1);
            }
            run = 0;
        }
        while free != 0 {
            let b = free.trailing_zeros() as usize;
            let len = (free >> b).trailing_ones() as usize;
            if len >= n {
                return Some(w * 64 + b);
            }
            if b + len == 64 {
                run = len;
                break;
            }
            free &= !(((1u64 << len) - 1) << b);
        }
    }
    None
}

/// Sets `n` bits (at least one) from `first`.
fn set_bits(words: &mut [u64], first: usize, n: usize) {
    let end = first + n;
    let first_word = first / 64;
    let last_word = (end - 1) / 64;
    let lo_mask = !0u64 << (first % 64);
    let hi_bit = end % 64;
    let hi_mask = if hi_bit == 0 { !0u64 } else { (1u64 << hi_bit) - 1 };
    if first_word == last_word {
        words[first_word] |= lo_mask & hi_mask;
    } else {
        words[first_word] |= lo_mask;
        words[first_word + 1..last_word].fill(!0u64);
        words[last_word] |= hi_mask;
    }
}

/// Clears the bits of `[start, end)` (not empty): how many were set.
fn clear_and_count_bits(words: &mut [u64], start: usize, end: usize) -> u32 {
    let first_word = start / 64;
    let last_word = (end - 1) / 64;
    let lo_mask = !0u64 << (start % 64);
    let hi_bit = end % 64;
    let hi_mask = if hi_bit == 0 { !0u64 } else { (1u64 << hi_bit) - 1 };
    if first_word == last_word {
        let mask = lo_mask & hi_mask;
        let given = (words[first_word] & mask).count_ones();
        words[first_word] &= !mask;
        given
    } else {
        let mut given = (words[first_word] & lo_mask).count_ones();
        words[first_word] &= !lo_mask;
        for w in &mut words[first_word + 1..last_word] {
            given += w.count_ones();
            *w = 0;
        }
        given += (words[last_word] & hi_mask).count_ones();
        words[last_word] &= !hi_mask;
        given
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small random number source (xorshift), the same in every run.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n.max(1)
        }
    }

    /// A heap's dynamic slots as `HostHeap` holds them.
    struct Ring {
        next: Mutex<(u32, Taken)>,
        free: AtomicU32,
        too_long: AtomicU32,
        len: u32,
    }

    impl Ring {
        fn new(len: u32, bits: bool) -> Self {
            Ring {
                next: Mutex::new((0, Taken::new(len as usize, bits))),
                free: AtomicU32::new(len),
                too_long: AtomicU32::new(u32::MAX),
                len,
            }
        }

        fn take(&self, n: u32, bits: bool) -> Option<u32> {
            if n == 0 || n > self.len {
                return None;
            }
            take(&self.next, &self.free, &self.too_long, self.len, n, bits)
        }

        fn give(&self, ranges: &[(u32, u32)], bits: bool) {
            give(&self.next, &self.free, &self.too_long, self.len, ranges.iter().copied(), bits);
        }

        fn state(&self) -> (u32, Vec<bool>, u32, u32) {
            let guard = self.next.lock().unwrap();
            let taken = (0..guard.1.len()).map(|i| guard.1.get(i).unwrap()).collect();
            (guard.0, taken, self.free.load(Relaxed), self.too_long.load(Relaxed))
        }
    }

    /// Against the plain answer: every run of `n` clear bits in `[lo, hi)`,
    /// the lowest start, over random words (sparse, dense and in between).
    #[test]
    fn a_free_run_is_the_lowest_one() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for round in 0..4000 {
            let len = 1 + rng.below(700) as usize;
            let density = [2, 8, 32, 64, 200][round % 5];
            let flags: Vec<bool> = (0..len).map(|_| rng.below(256) < density).collect();
            let mut words = vec![0u64; len.div_ceil(64)];
            for (i, _) in flags.iter().enumerate().filter(|(_, t)| **t) {
                words[i / 64] |= 1 << (i % 64);
            }
            // Bits past the slots, taken or not, change nothing.
            if len % 64 != 0 && rng.below(2) == 0 {
                *words.last_mut().unwrap() |= !0u64 << (len % 64);
            }
            // The free slots in a row from each slot on.
            let mut free_from = vec![0usize; len + 1];
            for i in (0..len).rev() {
                free_from[i] = if flags[i] { 0 } else { free_from[i + 1] + 1 };
            }
            for _ in 0..8 {
                let lo = rng.below(len as u64 + 1) as usize;
                let hi = lo + rng.below((len - lo) as u64 + 1) as usize;
                let most = if rng.below(4) == 0 { 300 } else { 70 };
                let n = 1 + rng.below(most) as usize;
                let want = (lo..hi).find(|&s| free_from[s].min(hi - s) >= n);
                assert_eq!(find_free_run(&words, lo, hi, n), want, "len {len} lo {lo} hi {hi} n {n}");
            }
        }
    }

    /// Bits set and cleared over word edges are those of the flags.
    #[test]
    fn bits_set_and_cleared_are_the_flags() {
        let mut rng = Rng(77);
        for _ in 0..2000 {
            let len = 1 + rng.below(500) as usize;
            let mut flags = Taken::new(len, false);
            let mut bits = Taken::new(len, true);
            for _ in 0..20 {
                let start = rng.below(len as u64) as usize;
                let end = start + rng.below((len - start) as u64 + 1) as usize;
                if rng.below(2) == 0 && end > start {
                    flags.set(start, end - start);
                    bits.set(start, end - start);
                } else {
                    assert_eq!(flags.give(start, end), bits.give(start, end));
                }
                assert!((0..len).all(|i| flags.get(i) == bits.get(i)));
            }
            // A range past the slots is no range (as the flags' slice).
            assert_eq!(flags.give(len, len + 1), None);
            assert_eq!(bits.give(len, len + 1), None);
            assert_eq!(flags.give(len, len), Some(0));
            assert_eq!(bits.give(len, len), Some(0));
            assert_eq!(bits.give(len.min(3), 0), None);
        }
    }

    /// A ring all taken but for one run, wherever it lies against the cursor
    /// (before it, across it, from it, at the end): bits find what flags
    /// find, and both find the run where it can be reached.
    #[test]
    fn a_run_across_the_cursor_is_found_as_before() {
        for len in [64usize, 130, 200] {
            for cursor in (0..len).step_by(3) {
                for n in 1..=70.min(len) {
                    for start in cursor.saturating_sub(n + 1)..(cursor + 2).min(len + 1 - n) {
                        let mut flags = vec![true; len];
                        flags[start..start + n].fill(false);
                        let mut words = vec![!0u64; len.div_ceil(64)];
                        for i in start..start + n {
                            words[i / 64] &= !(1 << (i % 64));
                        }
                        let (f, b) = (Taken::Flags(flags), Taken::Bits { words, len });
                        let found = f.find(cursor, len, n);
                        assert_eq!(found, b.find(cursor, len, n), "len {len} cursor {cursor} n {n} run at {start}");
                        // Found from the cursor on, or from the start, up to
                        // n - 1 past the cursor.
                        assert_eq!(found, Some(start));
                    }
                }
            }
        }
    }

    /// The same takes and gives on flags, on bits, and on a ring that turns
    /// from one into the other between them: the same slot comes back for
    /// every take, and the same slots are taken, free and refused, over
    /// rings of 1,000, 262,144 and 1,048,576 slots, wrapping round, full,
    /// and in pieces.
    #[test]
    fn bits_hand_out_what_the_flags_hand_out() {
        for (len, ops, seed) in [(1000u32, 6000, 1u64), (4097, 6000, 2), (262_144, 3000, 3), (1 << 20, 3000, 4)] {
            let rings = [Ring::new(len, false), Ring::new(len, true), Ring::new(len, false)];
            let mut rng = Rng(seed * 0x2545_f491_4f6c_dd1d);
            let mut held: Vec<(u32, u32)> = Vec::new();
            // Takes found behind the cursor, and refused.
            let (mut wrapped, mut refused) = (0u32, 0u32);
            for op in 0..ops {
                // The third ring is flags and bits by turns.
                let turn = (op / 50) % 2 == 1;
                let bits = [false, true, turn];
                // Takes outrun gives in some stretches: the ring fills, is
                // refused, and is in pieces.
                let r = rng.below(100);
                let takes = if (op / 400) % 2 == 0 { 55 } else { 75 };
                if r < takes || held.is_empty() {
                    // Mostly tables of a few slots, some long ones, some past
                    // what is left.
                    let n = match rng.below(20) {
                        0 => 1 + rng.below(u64::from(len) / 3) as u32,
                        1..=3 => 65 + rng.below(1000) as u32,
                        _ => 1 + rng.below(64) as u32,
                    }
                    .min(len);
                    let cursor = rings[0].next.lock().unwrap().0;
                    let got: Vec<Option<u32>> = rings.iter().zip(bits).map(|(ring, b)| ring.take(n, b)).collect();
                    assert!(got.iter().all(|g| *g == got[0]), "take {n} at op {op} of {len}: {got:?}");
                    match got[0] {
                        Some(first) => {
                            wrapped += u32::from(first < cursor);
                            held.push((first, n));
                        }
                        None => refused += 1,
                    }
                } else if r < 95 {
                    // A list gives back its tables, one range or several.
                    let k = 1 + rng.below(4.min(held.len() as u64)) as usize;
                    let mut ranges = Vec::new();
                    for _ in 0..k {
                        let i = rng.below(held.len() as u64) as usize;
                        ranges.push(held.swap_remove(i));
                    }
                    for (ring, b) in rings.iter().zip(bits) {
                        ring.give(&ranges, b);
                    }
                } else {
                    // Ranges given twice, partly outside the slots, or empty.
                    let at = rng.below(u64::from(len) + 2) as u32;
                    let ranges = [(at, rng.below(200) as u32)];
                    for (ring, b) in rings.iter().zip(bits) {
                        ring.give(&ranges, b);
                    }
                    held.retain(|&(first, n)| first + n <= at || at + ranges[0].1 <= first);
                }
                if op % 97 == 0 || op + 1 == ops {
                    let states: Vec<_> = rings.iter().map(Ring::state).collect();
                    assert!(states.iter().all(|s| *s == states[0]), "op {op} of {len}");
                }
            }
            assert!(wrapped > 5 && refused > 5, "{len}: {wrapped} found behind the cursor, {refused} refused");
            for ring in &rings {
                ring.give(&[(0, len)], false);
                assert_eq!(ring.free.load(Relaxed), len);
            }
        }
    }

    /// From several threads at once, the kind turning now and then: no slot
    /// is ever handed to two tables, and all are free once given back.
    #[test]
    fn no_slot_is_handed_out_twice_from_several_threads() {
        use std::sync::atomic::{AtomicBool, AtomicU8};
        const LEN: u32 = 1 << 16;
        let ring = Ring::new(LEN, true);
        let owner: Vec<AtomicU8> = (0..LEN).map(|_| AtomicU8::new(0)).collect();
        let bits = AtomicBool::new(true);
        std::thread::scope(|s| {
            for t in 1..=6u8 {
                let (ring, owner, bits) = (&ring, &owner, &bits);
                s.spawn(move || {
                    let mut rng = Rng(0x1234_5678 * u64::from(t));
                    let mut held: Vec<(u32, u32)> = Vec::new();
                    for op in 0..20_000 {
                        if t == 6 && op % 500 == 0 {
                            bits.fetch_xor(true, Relaxed);
                        }
                        if rng.below(100) < 52 || held.is_empty() {
                            let n = if rng.below(30) == 0 { 65 + rng.below(700) as u32 } else { 1 + rng.below(40) as u32 };
                            if let Some(first) = ring.take(n, bits.load(Relaxed)) {
                                for slot in first..first + n {
                                    let was = owner[slot as usize].swap(t, Relaxed);
                                    assert_eq!(was, 0, "slot {slot} handed to thread {t} while thread {was} held it");
                                }
                                held.push((first, n));
                            }
                        } else {
                            let k = 1 + rng.below(3.min(held.len() as u64)) as usize;
                            let ranges: Vec<(u32, u32)> =
                                (0..k).map(|_| held.swap_remove(rng.below(held.len() as u64) as usize)).collect();
                            for &(first, n) in &ranges {
                                for slot in first..first + n {
                                    assert_eq!(owner[slot as usize].swap(0, Relaxed), t);
                                }
                            }
                            ring.give(&ranges, bits.load(Relaxed));
                        }
                    }
                    for &(first, n) in &held {
                        for slot in first..first + n {
                            owner[slot as usize].store(0, Relaxed);
                        }
                    }
                    ring.give(&held, bits.load(Relaxed));
                });
            }
        });
        let (_, taken, free, _) = ring.state();
        assert_eq!(free, LEN);
        assert!(taken.iter().all(|t| !t));
    }
}
