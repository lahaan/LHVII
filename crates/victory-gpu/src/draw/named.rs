//! (Local port, 2026-11-28, of the oplite fork's "Fox T" `VICTORY_TABLE_NAMED_ONLY`,
//! victory-scarlett bc264a4; not upstream.) A table made afresh in dynamic slots
//! ([`State::tables`]) gets only the slots its program can read; the others are left as
//! they are, and made when a later program of the list that reuses the table reads them.
//!
//! A table is made afresh, on its first use in each list, when it holds a constant buffer
//! or needs a snapshot: every slot of its range was made, though a shader reads only the
//! ones it names. The range runs to the last descriptor the used-resource list names (or a
//! root constant picks), and the title's tables lie over many more views than the program
//! reads (the world's: hundreds).
//!
//! What a program can read of a table ([`table_reads`]) is found from its console code as
//! resource tracking traces it (`victory_shader::resource::track`), the same tracking the
//! lowering turns into heap indices (`emit::lower` `heap_index`: the table's start, which
//! [`State::tables`] passes, plus the load's offset over 32). A slot is read when a scalar
//! or global access traced to the table touches its bytes; a table read at a place the
//! code computes (a dynamic term, a root constant, a lane's own address), a buffer
//! descriptor built around the table's address, a spilled user-data table, a program the
//! tracking refuses or a root-picked descriptor ([`TablePlan`]) make every slot named
//! (`None`). The fork computes the set in the translator and keeps it in the shader
//! cache's entries; here it is computed from the console program after the translation,
//! on a thread of its own ([`later`]), only when the switch may be on
//! (`pipeline::translate`), so the translator, its fingerprint and its cache (and the
//! pipeline book keyed on it) are as they were, and the making of pipelines waits for
//! nothing more.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

use victory_shader::resource::{Resources, RootIndexedView, Source};
use victory_shader::{NativeProgram, RootType, UsedResource};

/// `VICTORY_TABLE_NAMED_ONLY`: 0 off (default); 1 a new table's slots made only where the
/// program can read them ([`super::TablePlan::named`]), the others left as they are, and
/// made when a later program of the list that reuses the table reads them; 2 (`verify`)
/// every slot made as before, what named-only would have made kept beside and checked.
/// With `VICTORY_AB` naming it (diagnostics builds), on (1) and off while the title runs:
/// a table made with slots left keeps saying which, whatever the switch says after.
pub(crate) fn mode() -> u8 {
    crate::draw::asked_switch!("VICTORY_TABLE_NAMED_ONLY")
}

/// Whether [`mode`] may be other than 0 in this run (set, or turned on and off by
/// `VICTORY_AB`): the programs' read slots are found then ([`table_reads`]).
pub(crate) fn wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| {
        #[cfg(feature = "diagnostics")]
        if crate::ab::bit("VICTORY_TABLE_NAMED_ONLY").is_some() {
            return true;
        }
        matches!(std::env::var("VICTORY_TABLE_NAMED_ONLY").as_deref(), Ok("1" | "verify"))
    })
}

/// Every descriptor of a table `native`'s code can read, as (root parameter, descriptor
/// in the table), sorted; `u32::MAX` for a table read at a place the code computes (any
/// of its descriptors). `None`: not known (every descriptor of every table): a spilled
/// user-data table, or code the translator's own stages refuse (then it does not
/// translate either). The program is taken through the stages `emit::translate` takes it
/// through before lowering (`spill::build`, then [`tracked`]); the forms lowering may try
/// after (without early-outs, without skips) only leave out or move control flow, so they
/// read no other place.
pub(crate) fn table_reads(native: &NativeProgram) -> Option<Vec<(u8, u32)>> {
    if victory_shader::spill::is_spilled(native) {
        return None;
    }
    let p = victory_shader::spill::build(native).ok()?;
    let res = tracked(native, &p)?;
    reads_of(native, &p, &res)
}

/// A program whose read slots are to be found ([`later`]), the plan made from its
/// used-resource list and root-picked descriptors, and where its tables' named slots go.
struct Job {
    native: NativeProgram,
    used: Vec<UsedResource>,
    indexed: Vec<RootIndexedView>,
    into: Arc<OnceLock<Vec<Option<Vec<u32>>>>>,
}

/// Programs whose read slots were found ([`later`]), since the start.
static FOUND: AtomicU64 = AtomicU64::new(0);

/// Finds `native`'s read slots ([`table_reads`]) on a thread of its own, below normal
/// priority, and puts each table's named slots into `into` ([`super::TablePlan::named`]):
/// measured over an eighth of the title's programs, 7.2 ms a program (the slowest 0.55 s),
/// which the making of pipelines does not wait for. Until then the plan names every slot
/// (as with the switch off); a table made so has all its slots, and one made named-only
/// later is made up when such a plan's program reuses it ([`super::State::tables`]). A
/// program the finding fails on (a panic) names every slot for good.
pub(crate) fn later(
    native: NativeProgram,
    used: Vec<UsedResource>,
    indexed: Vec<RootIndexedView>,
    into: Arc<OnceLock<Vec<Option<Vec<u32>>>>>,
) {
    static SEND: OnceLock<Option<std::sync::mpsc::Sender<Job>>> = OnceLock::new();
    let send = SEND.get_or_init(|| {
        let (send, jobs) = std::sync::mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new().name("victory-named".into()).spawn(move || {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
            // SAFETY: this thread's own priority.
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
            for job in jobs {
                let plan = super::TablePlan::new(&job.used, &job.indexed);
                let reads = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table_reads(&job.native)))
                    .ok()
                    .flatten();
                let _ = job.into.set(plan.named_of(reads.as_deref()));
                FOUND.fetch_add(1, Relaxed);
            }
        });
        spawned.ok().map(|_| send)
    });
    if let Some(send) = send {
        let _ = send.send(Job { native, used, indexed, into });
    }
}

/// The program's resources as `emit::translate` tracks them, for [`table_reads`]: first
/// without the lanes' paths (`structure`, two thirds of the time this takes, measured over
/// the title's programs), which tracking uses only to follow per-lane descriptors and the
/// high half of an address through joins only some lanes reach; without them it refuses
/// such a program (it is tracked again with them, as the translation tracks it), and the
/// rest comes out the same: the low half of every address (where the descriptor index
/// comes from) is traced without them either way, and a descriptor's sources have the same
/// or more choices (every lane taken to take every path, `runs`), never fewer. (Over 2,346
/// of the title's programs with tables, an eighth of the pipeline book, both gave the same
/// reads for every one: `tests::named_book`.)
fn tracked(native: &NativeProgram, p: &victory_shader::ir::Program) -> Option<Resources> {
    victory_shader::resource::track(p, &native.layout, native.stage, None).ok().or_else(|| {
        let st = victory_shader::structure::structure(p).ok()?;
        victory_shader::resource::track(p, &native.layout, native.stage, Some(&st)).ok()
    })
}

/// [`table_reads`] of a program already tracked.
pub(super) fn reads_of(native: &NativeProgram, p: &victory_shader::ir::Program, res: &Resources) -> Option<Vec<(u8, u32)>> {
    let mut out = std::collections::BTreeSet::new();
    // Every scalar and global access (loads and stores alike) whose address traces to a
    // table: the descriptors its dwords touch (`heap_index`: offset over 32).
    for &(site, a) in &res.scalar {
        let Some(rp) = native.layout.get(a.param) else { continue };
        if rp.root != RootType::Table {
            continue;
        }
        // (An offset that wrapped below the table's start, too.)
        if a.dynamic.is_some() || a.offset >= 1 << 24 {
            out.insert((rp.slot, u32::MAX));
            continue;
        }
        let inst = p.blocks.get(site.0)?.insts.get(site.1)?;
        let dwords = access_dwords(inst.name());
        for k in a.offset / 32..=(a.offset + 4 * dwords - 1) / 32 {
            out.insert((rp.slot, k));
        }
    }
    // A buffer descriptor built around a table's address reads the table as memory:
    // any descriptor.
    for d in &res.descriptors {
        for leaf in d.source.leaves() {
            if let Source::Built { address, .. } = leaf
                && let Some(rp) = native.layout.get(address.param)
                && rp.root == RootType::Table
            {
                out.insert((rp.slot, u32::MAX));
            }
        }
    }
    Some(out.into_iter().collect())
}

/// The dwords a memory instruction moves, at most (16 for a name not known).
fn access_dwords(name: &str) -> u32 {
    for (suffix, n) in [("x16", 16), ("x8", 8), ("x4", 4), ("x3", 3), ("x2", 2)] {
        if name.contains(suffix) {
            return n;
        }
    }
    if name.contains("dword") || name.contains("byte") || name.contains("short") { 1 } else { 16 }
}

/// The slots of a table made (or, verify, that named-only would have made), one bit each.
/// The first 64 in place: most tables have fewer.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct SlotBits {
    low: u64,
    rest: Vec<u64>,
}

impl SlotBits {
    pub(super) fn of(ks: &[u32]) -> Self {
        let mut bits = SlotBits::default();
        for &k in ks {
            bits.set(k);
        }
        bits
    }

    pub(super) fn has(&self, k: u32) -> bool {
        match k.checked_sub(64) {
            None => self.low >> k & 1 != 0,
            Some(at) => self.rest.get((at / 64) as usize).is_some_and(|w| w >> (at % 64) & 1 != 0),
        }
    }

    pub(super) fn set(&mut self, k: u32) {
        match k.checked_sub(64) {
            None => self.low |= 1 << k,
            Some(at) => {
                let i = (at / 64) as usize;
                if self.rest.len() <= i {
                    self.rest.resize(i + 1, 0);
                }
                self.rest[i] |= 1 << (at % 64);
            }
        }
    }

    /// Sets the bits of `need` not set yet; returns them (none: nothing allocated).
    pub(super) fn add<I: IntoIterator<Item = u32>>(&mut self, need: I) -> Vec<u32> {
        let mut added = Vec::new();
        for k in need {
            if !self.has(k) {
                self.set(k);
                added.push(k);
            }
        }
        added
    }
}

/// The counters of the frame line ([`count`]).
pub(super) const NEW: usize = 0;
/// Of the new tables, those whose program's read slots are known.
pub(super) const KNOWN: usize = 1;
/// Their slots.
pub(super) const SLOTS: usize = 2;
/// Of those, left as they were (verify: would be).
pub(super) const LEFT: usize = 3;
/// Tables reused by a program that reads slots the table was made without (verify:
/// would be).
pub(super) const FILLED: usize = 4;
/// The slots then made (verify: would be).
pub(super) const FILLED_SLOTS: usize = 5;
/// Slots a draw makes readable (a used-resource entry, a slot a root constant picks) that
/// the table was not made with (verify: would not be). Must be 0.
pub(super) const READ_UNMADE: usize = 6;
/// Slots the code reads past the table's range: made by neither path, as before.
pub(super) const PAST: usize = 7;
/// Slots the code reads that its used-resource list does not name.
pub(super) const OUTSIDE: usize = 8;
/// (Not of this switch: for the next cut, `descriptor::host` `ListViews`) Recordings a
/// thread comes back to after another: it keeps one recording's views at a time, and
/// makes those of the one it comes back to again.
pub(crate) const VIEWS_AGAIN: usize = 9;
/// (Likewise) Records past the room of a thread's views of one recording (4,096), whose
/// slots are then made one by one (`HostHeap::make_at`) instead of copied.
pub(crate) const VIEWS_PAST_ROOM: usize = 10;
const N: usize = 11;

static COUNTS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

thread_local! {
    /// This thread's counts not yet added to [`COUNTS`], and how many calls since.
    static HERE: RefCell<([u64; N], u32)> = const { RefCell::new(([0; N], 0)) };
}

/// Adds `by` to counter `what`; each thread adds its counts up 512 calls at a time, and
/// one says the line when 5 seconds have gone since the last ([`line`]).
pub(crate) fn count(what: usize, by: u64) {
    counts(&[(what, by)]);
}

/// [`count`] of several at once.
pub(super) fn counts(add: &[(usize, u64)]) {
    let full = HERE
        .try_with(|here| {
            let Ok(mut here) = here.try_borrow_mut() else { return false };
            for &(what, by) in add {
                here.0[what] += by;
            }
            here.1 += 1;
            if here.1 < 512 {
                return false;
            }
            here.1 = 0;
            for (total, mine) in COUNTS.iter().zip(&mut here.0) {
                total.fetch_add(std::mem::take(mine), Relaxed);
            }
            true
        })
        .unwrap_or(false);
    if full {
        line();
    }
}

/// Of the programs' tables since the start ([`super::TablePlan::new`] while [`wanted`]):
/// those whose read slots are known, those read anywhere (or not known), and the
/// used-resource list's descriptors of the first that the code never loads.
static PLANS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// (`TablePlan::new`) A program's table, its read slots known (`known`), and of its
/// used-resource list's descriptors `unseen` the code never loads.
pub(super) fn plan_noted(known: bool, unseen: u64) {
    PLANS[usize::from(!known)].fetch_add(1, Relaxed);
    PLANS[2].fetch_add(unseen, Relaxed);
}

/// The frame line, under `victory_gpu::draw` at info (builds without diagnostics too), at
/// most once every 5 seconds: per frame since the last.
fn line() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    static FRAME: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::coarse_ms().max(1);
    let last = LAST.load(Relaxed);
    if last == 0 {
        if LAST.compare_exchange(0, now, Relaxed, Relaxed).is_ok() {
            FRAME.store(crate::frame::current(), Relaxed);
        }
        return;
    }
    if now < last + 5000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let frame = crate::frame::current();
    let frames = frame.saturating_sub(FRAME.swap(frame, Relaxed)).max(1) as f64;
    let v: [u64; N] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    let plans: [u64; 3] = std::array::from_fn(|i| PLANS[i].load(Relaxed));
    // (The two that must be, and should be, 0: since the start as well.)
    static SINCE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let unmade = SINCE[0].fetch_add(v[READ_UNMADE], Relaxed) + v[READ_UNMADE];
    let past = SINCE[1].fetch_add(v[PAST], Relaxed) + v[PAST];
    let per = |x: u64| x as f64 / frames;
    tracing::info!(
        target: "victory_gpu::draw",
        "named-only tables (VICTORY_TABLE_NAMED_ONLY={}) per frame over the last {frames:.0} frames: new tables {:.0}, of them with the read slots known {:.0}; their slots {:.0}, left as they were (verify: would be) {:.0} ({:.1} %); tables reused with slots made then (verify: would be) {:.1} ({:.1} slots); slots read that were not made: {} in these frames, {unmade} since the start (must be 0); slots the code reads past the table's range: {} in these frames, {past} since the start (made by neither path, as before; should be 0); slots the code reads outside its used list {:.1}; a thread's views of a list (`ListViews`, for the next cut): lists a thread came back to after another (their views made again) {:.1}, records past the room of one list's views {:.1}; since the start, programs whose read slots were found {}, their tables with the read slots known {}, read anywhere {}, used-list descriptors the code never loads {} (made all the same)",
        match mode() {
            2 => "verify",
            1 => "1",
            _ => "0 now",
        },
        per(v[NEW]),
        per(v[KNOWN]),
        per(v[SLOTS]),
        per(v[LEFT]),
        100.0 * v[LEFT] as f64 / v[SLOTS].max(1) as f64,
        per(v[FILLED]),
        per(v[FILLED_SLOTS]),
        v[READ_UNMADE],
        v[PAST],
        per(v[OUTSIDE]),
        per(v[VIEWS_AGAIN]),
        per(v[VIEWS_PAST_ROOM]),
        FOUND.load(Relaxed),
        plans[0],
        plans[1],
        plans[2],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use victory_shader::{HwStage, ResourceType, RootParam};

    /// The table at s4 (root parameter 1): its descriptors 0 and 1 by four-dword loads at
    /// fixed places, as `emit::tests::scalar_buffer_loads_read_the_same_dwords_one_call_or_four`
    /// has them (its scalar buffer loads read the first: not the table).
    fn program(dynamic: bool) -> NativeProgram {
        let mut words: Vec<u32> = vec![
            0xBE85_0380, // s_mov_b32 s5, 0
            0xF408_0202,
            0xFA00_0000, // s_load_dwordx4 s[8:11], s[4:5], 0x0 (the SRV)
            0xF408_0302,
            0xFA00_0020, // s_load_dwordx4 s[12:15], s[4:5], 0x20 (the UAV)
            0xF42C_0404,
            0x0000_0000, // s_buffer_load_dwordx8 s[16:23], s[8:11], s0
        ];
        if dynamic {
            // v_readfirstlane_b32 s6, v0; s_load_dwordx4 s[24:27], s[4:5], s6: a place
            // the code computes.
            words.extend([0x7E0C_0500, 0xF408_0602, 0x0C00_0000]);
        }
        words.push(0x7E02_0210); // v_mov_b32 v1, s16
        // buffer_store_dword v1, s[12:15], offset 0
        words.extend([0x38 << 26 | 0x1C << 18, 0x80 << 24 | (12 >> 2) << 16 | 1 << 8]);
        words.push(0xBF81_0000); // s_endpgm
        let table = |kind, at| UsedResource {
            kind,
            root: RootType::Table,
            table_offset_dwords: at,
            lower_bound: 0,
            stride: 4,
            dwords: 4,
            user_data: 4,
            slot: 1,
        };
        NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 4,
            layout: vec![
                RootParam { root: RootType::Constants, table_offset_dwords: 0, sgprs: 4, base_register: 0, user_data: 0, slot: 0 },
                RootParam { root: RootType::Table, table_offset_dwords: 0, sgprs: 1, base_register: 0, user_data: 4, slot: 1 },
            ],
            used: vec![table(ResourceType::Srv, 0), table(ResourceType::Uav, 8)],
            io: victory_shader::native::StageIo::Cs(victory_shader::native::ComputeIo { rsrc2: 5 << 1, threads: [1, 1, 1] }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        }
    }

    #[test]
    fn a_table_read_at_fixed_places_names_those_descriptors() {
        assert_eq!(table_reads(&program(false)), Some(vec![(1, 0), (1, 1)]));
    }

    #[test]
    fn a_table_read_at_a_computed_place_names_any() {
        assert_eq!(table_reads(&program(true)), Some(vec![(1, 0), (1, 1), (1, u32::MAX)]));
        // And so the table's slots are all named.
        let plan = super::super::TablePlan::with_reads(&program(true).used, &[], Some(&[(1, 0), (1, 1), (1, u32::MAX)]));
        assert_eq!(plan.named(0), None);
    }

    /// A table's named slots: what the code reads and what the used-resource list names;
    /// any when read at a computed place, when a root constant picks one, or not known.
    #[test]
    fn named_slots_join_code_reads_and_the_used_list() {
        use super::super::TablePlan;
        let used = |slot, at| UsedResource {
            kind: ResourceType::Srv,
            root: RootType::Table,
            table_offset_dwords: at,
            lower_bound: 0,
            stride: 0,
            dwords: 8,
            user_data: 0,
            slot,
        };
        let plan = TablePlan::with_reads(&[used(1, 0), used(1, 24), used(2, 0)], &[], Some(&[(1, 3), (1, 5), (2, u32::MAX)]));
        assert_eq!(plan.named(0), Some([0, 3, 5].as_slice()));
        assert_eq!(plan.named_below(0, 4), Some([0, 3].as_slice()));
        assert_eq!(plan.named_below(0, 1), Some([0].as_slice()));
        assert_eq!(plan.named(1), None);
        assert_eq!(plan.named_below(1, 4), None);
        // Not known yet: any.
        let later = TablePlan::new(&[used(1, 0)], &[]);
        assert_eq!(later.named(0), None);
        let _ = later.named_later().set(later.named_of(Some(&[(1, 2)])));
        assert_eq!(later.named(0), Some([0, 2].as_slice()));
        // Nothing of the code known: any.
        assert_eq!(TablePlan::with_reads(&[used(1, 0)], &[], None).named(0), None);
        // The code reads no slot of the table: the used list's alone.
        assert_eq!(TablePlan::with_reads(&[used(1, 8)], &[], Some(&[])).named(0), Some([1].as_slice()));
        // A descriptor a root constant picks: any.
        let picked = victory_shader::resource::RootIndexedView {
            table_slot: 1,
            constant_slot: 0,
            constant_dword: 0,
            byte_offset: 0,
            shift: 5,
        };
        assert_eq!(TablePlan::with_reads(&[used(1, 0)], &[picked], Some(&[(1, 0)])).named(0), None);
    }

    #[test]
    fn dwords_by_name() {
        assert_eq!(access_dwords("s_load_dwordx16"), 16);
        assert_eq!(access_dwords("s_load_dwordx8"), 8);
        assert_eq!(access_dwords("global_load_dwordx4"), 4);
        assert_eq!(access_dwords("s_load_dword"), 1);
        assert_eq!(access_dwords("global_load_ubyte"), 1);
        assert_eq!(access_dwords("s_something"), 16);
    }

    /// Offline, over the title's own programs as the pipeline book keeps them
    /// (`VICTORY_NAMED_BOOK=<cache folder>\pipelines\known-shaders.bin`; stage, hash,
    /// length, container; `VICTORY_NAMED_BOOK_EVERY=<k>`: every k-th only,
    /// `VICTORY_NAMED_BOOK_FROM=<j>`: from the j-th): how long
    /// finding the read slots takes (and its parts), how many tables have them known, what
    /// share of their slots (to the last the used list names) a new table leaves, and the
    /// used-list descriptors the code is not seen to read (each named). Says counts only;
    /// reads nothing else and writes nothing. Without the variable: nothing.
    #[test]
    fn named_book() {
        use std::time::{Duration, Instant};
        use victory_shader::{Container, FourCC};
        let Some(path) = std::env::var_os("VICTORY_NAMED_BOOK") else {
            return;
        };
        let bytes = std::fs::read(&path).expect("the book");
        let every: usize = std::env::var("VICTORY_NAMED_BOOK_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
        // (`VICTORY_NAMED_BOOK_FROM=<j>`: the j-th of each k.)
        let from: usize = std::env::var("VICTORY_NAMED_BOOK_FROM").ok().and_then(|v| v.parse().ok()).unwrap_or(0) % every;
        let mut nth = 0usize;
        let (mut at, mut programs, mut tabled, mut refused, mut spilled) = (0usize, 0u64, 0u64, 0u64, 0u64);
        let (mut groups, mut known, mut slots, mut left, mut unseen, mut past, mut used_all) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
        let (mut any_place, mut without_lanes_same, mut without_lanes_other) = (0u64, 0u64, 0u64);
        let mut took = [Duration::ZERO; 4];
        let mut slowest = Duration::ZERO;
        let mut said = 0;
        while at + 37 <= bytes.len() {
            let len = u32::from_le_bytes(bytes[at + 33..at + 37].try_into().unwrap()) as usize;
            let Some(container) = bytes.get(at + 37..at + 37 + len) else { break };
            let hash = &bytes[at + 1..at + 9];
            at += 37 + len;
            nth += 1;
            if nth % every != from {
                continue;
            }
            let Ok(c) = Container::parse(container) else { continue };
            let Some(part) = c.part(FourCC::DXIL).or(c.part(FourCC::ACCC)) else { continue };
            let Ok(natives) = victory_shader::native_programs(part.data) else { continue };
            let Some(native) =
                natives.into_iter().find(|p| matches!(p.stage, HwStage::Vs | HwStage::Ps | HwStage::Cs | HwStage::Ms))
            else {
                continue;
            };
            programs += 1;
            if !native.used.iter().any(|u| u.root == RootType::Table) {
                continue;
            }
            tabled += 1;
            if victory_shader::spill::is_spilled(&native) {
                spilled += 1;
                continue;
            }
            // `table_reads` as a run takes it, timed; then as the translation tracks
            // (with the lanes' paths), which must give the same.
            let t0 = Instant::now();
            let reads = table_reads(&native);
            let t1 = Instant::now();
            let Ok(p) = victory_shader::spill::build(&native) else {
                refused += 1;
                continue;
            };
            let t2 = Instant::now();
            let st = victory_shader::structure::structure(&p);
            let t3 = Instant::now();
            let res = victory_shader::resource::track(&p, &native.layout, native.stage, st.as_ref().ok());
            let t4 = Instant::now();
            for (sum, d) in took.iter_mut().zip([t1 - t0, t2 - t1, t3 - t2, t4 - t3]) {
                *sum += d;
            }
            slowest = slowest.max(t1 - t0);
            let Ok(res) = res else {
                refused += 1;
                continue;
            };
            if reads_of(&native, &p, &res) == reads {
                without_lanes_same += 1;
            } else {
                without_lanes_other += 1;
            }
            let plan = super::super::TablePlan::with_reads(&native.used, &res.root_indexed_views, reads.as_deref());
            let reads = reads.unwrap_or_default();
            for (gi, g) in plan.groups.iter().enumerate().filter(|(_, g)| !g.entries.iter().all(|u| u.kind == ResourceType::Sampler)) {
                groups += 1;
                used_all += g.by_descriptor.len() as u64;
                if reads.contains(&(g.slot, u32::MAX)) {
                    any_place += 1;
                }
                let n = g.max_dword / 8 + 1;
                if let (Some(named), Some(need)) = (plan.named(gi), plan.named_below(gi, n)) {
                    known += 1;
                    slots += u64::from(n);
                    left += u64::from(n) - need.len() as u64;
                    past += (named.len() - need.len()) as u64;
                    for d in g.by_descriptor.iter().filter(|d| !reads.contains(&(g.slot, d.0))) {
                        unseen += 1;
                        if said < 12 {
                            said += 1;
                            let accesses: Vec<String> = res
                                .scalar
                                .iter()
                                .filter(|(_, a)| native.layout.get(a.param).is_some_and(|rp| rp.slot == g.slot && rp.root == RootType::Table))
                                .map(|(site, a)| format!("{} @{:#x}{}", p.blocks[site.0].insts[site.1].name(), a.offset, if a.dynamic.is_some() { "+dyn" } else { "" }))
                                .collect();
                            let u = &g.entries[d.1];
                            eprintln!(
                                "  unseen: {:?} {:02x?} root parameter {} descriptor {} ({:?}, {} dwords at dword {}); the code's accesses to the table: {accesses:?}",
                                native.stage, hash, g.slot, d.0, u.kind, u.dwords, u.table_offset_dwords
                            );
                        }
                    }
                }
            }
        }
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        eprintln!(
            "named-only over the book: programs {programs}, with tables {tabled} (spilled {spilled}, refused {refused}); table_reads {:.0} ms in all ({:.2} ms a program, slowest {:.1}); as the translation: ir {:.0}, structure {:.0}, tracking {:.0}; the same reads as the translation's tracking {without_lanes_same}, other {without_lanes_other} (must be 0); tables {groups} (read at a computed place {any_place}), read slots known {known}; their slots {slots}, left {left} ({:.1} %); read past the range {past}; used-list descriptors {used_all}, not seen read {unseen}",
            ms(took[0]),
            ms(took[0]) / tabled.max(1) as f64,
            ms(slowest),
            ms(took[1]),
            ms(took[2]),
            ms(took[3]),
            100.0 * left as f64 / slots.max(1) as f64,
        );
    }

    #[test]
    fn slot_bits_past_the_first_word() {
        let mut bits = SlotBits::of(&[0, 63, 64, 200]);
        assert!(bits.has(0) && bits.has(63) && bits.has(64) && bits.has(200));
        assert!(!bits.has(1) && !bits.has(65) && !bits.has(199) && !bits.has(100_000));
        assert_eq!(bits.add([0, 1, 200, 300]), vec![1, 300]);
        assert!(bits.has(300));
        assert!(bits.add([1, 300]).is_empty());
    }
}
