//! (Local, 2026-11-28, not upstream; diagnostics builds only.) `VICTORY_TABLE_SHAPES=1`
//! (default off): what the tables [`super::State::tables`] makes afresh would be without
//! their constant buffers, and how often the same such table comes again: whether binding
//! a table's constant buffers as root views (`D:\LEONIDA\tools\root-cbv-design.md`) would
//! let the rest of a table be made once and kept, across draws, lists and frames.
//!
//! At each table found new (not in the list's `fresh_tables`), after it is made:
//!
//! - its constant-buffer slots: those whose record names a constant buffer view whole
//!   ([`crate::descriptor::record_is_constant`]) or that the program declares as one; of
//!   their records, those inside renderer port 1's regions (`port_cbv::may_be_in_place`),
//!   and of the slots made, those made in place (the raw twin of the title's bytes) and
//!   those copied (scratch at submission), as `build_slots` made them ([`constant_made`]);
//! - its *shape* ([`shape`]): the record words of its range `0..n` as [`RecordHash`]
//!   hashes them, a constant-buffer slot's words replaced by a mark of its place, a slot
//!   that names no view (made null either way) as zeros, with the host heap and `n`. Not
//!   the program: a table made with every slot of its range is the same table whichever
//!   program reads it (the list's `fresh_tables` keys on the table, `n` and the records
//!   alone too), so a cache by shape could serve any program; the program's own part is
//!   in the *named* shape: the same of the slots below `n` the program names
//!   ([`super::TablePlan::named`], known with `VICTORY_TABLE_NAMED_ONLY` set), each with
//!   its number;
//! - whether that shape was seen before (a) in the same list (since it began or its tables
//!   were given back), (b) in the same frame in any list, (c) in the frame before, (d) in
//!   this frame or the 60 before ([`Seen`]: sets by frame, in shards under mutexes, aged);
//! - whether a table was made afresh at the same address before, and with the same named
//!   shape the last time ([`at`]): what binding the title's own slots (mirrored in place,
//!   as tables without a constant buffer are) would find made from the same records;
//! - for a table not seen before in the frame (b): which slots differ from the last table
//!   of the same program, table (root parameter) and size this thread made, by kind, and
//!   of differing buffer views those of the same format, stride, flags and size (only the
//!   address differs: a per-draw buffer at a moving address).
//!
//! At each draw's bind: its host pipeline's root signature, once ([`pipeline_bound`]):
//! the dwords of 64 it takes and the table constant buffers its programs declare, for
//! whether those would fit as root views (2 dwords each).
//!
//! Nothing here changes what is made or bound: it reads the records the table's key was
//! hashed from, decodes views, and counts; its locks are held for set lookups alone, never
//! across a call of the host's. Off, a table costs one look at a switch read once.

#![cfg_attr(not(feature = "diagnostics"), allow(dead_code))]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasherDefault;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use victory_shader::ResourceType;

use super::{RecordHash, TablePlan};
use crate::descriptor::{VIEW_TAG, View};

type Fast = BuildHasherDefault<crate::host::AddressHash>;

/// `VICTORY_TABLE_SHAPES=1`: the counts of this module, a line under `victory_gpu::draw`
/// at info every 5 seconds and one every 30 about root signatures. Anything else: off.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_TABLE_SHAPES").is_ok_and(|v| v.trim() == "1"))
}

/// A constant buffer's place in a shape's words, and a named slot's number.
const CONSTANT_MARK: u32 = 0x2156_4243;
const NAMED_MARK: u32 = 0x454d_414e;
/// The seeds of whole shapes and of named ones.
pub(super) const WHOLE: u32 = 0x5348_5031;
pub(super) const NAMED: u32 = 0x5348_5032;

/// The shape of a table without its constant buffers: the record words of its slots
/// (`records`, the table's range `0..n` in order; with `named`, only those slots, each
/// with its number), as [`RecordHash`] hashes them, those of constant-buffer slots
/// (`constant`: slot number, words) replaced by a mark of their place and those that name
/// no view by zeros; `seed` (a kind of shape and the host heap) first, with `n`.
pub(super) fn shape(seed: [u32; 2], records: &[[u32; 3]], named: Option<&[u32]>, constant: impl Fn(u32, &[u32; 3]) -> bool) -> u64 {
    let mut h = RecordHash::default();
    h.add([seed[0], seed[1], records.len() as u32]);
    let one = |h: &mut RecordHash, k: u32| {
        let words = match records.get(k as usize) {
            None => [CONSTANT_MARK, NAMED_MARK, k],
            Some(w) if constant(k, w) => [CONSTANT_MARK, 0, 0],
            Some(w) if w[0] != VIEW_TAG => [0; 3],
            Some(w) => *w,
        };
        h.add(words);
    };
    match named {
        None => (0..records.len() as u32).for_each(|k| one(&mut h, k)),
        Some(ks) => {
            for &k in ks {
                h.add([NAMED_MARK, k, 0]);
                one(&mut h, k);
            }
        }
    }
    h.0
}

/// Shapes seen, by frame: in [`SHARDS`] shards by the shape's top bits, each under a mutex
/// of its own, and each going on to a new frame when a look of a later one comes.
pub(super) struct Seen {
    shards: [Mutex<Option<Shard>>; SHARDS],
}

const SHARDS: usize = 16;
/// Frames a shape is remembered for ((d)).
const AGE: u64 = 60;
/// Shapes a shard keeps at most (then it forgets all, counted).
const MOST: usize = 1 << 20;

#[derive(Default)]
struct Shard {
    /// The frame `this` is of.
    frame: u64,
    this: HashSet<u64, Fast>,
    /// Of the frame before `frame` (empty if the shard saw none of it).
    before: HashSet<u64, Fast>,
    /// Every shape of the last [`AGE`] frames, with the last frame it was seen in.
    last: HashMap<u64, u64, Fast>,
    /// When `last` was last aged.
    aged: u64,
}

impl Seen {
    pub(super) const fn new() -> Self {
        Seen { shards: [const { Mutex::new(None) }; SHARDS] }
    }

    /// `shape` seen at `frame` (a later frame than one seen already, or the same):
    /// whether it was seen before in the same frame, in the frame before, and in this
    /// frame or the [`AGE`] before; and whether the shard had to forget everything.
    pub(super) fn look(&self, shape: u64, frame: u64) -> ([bool; 3], bool) {
        let mut shard = self.shards[(shape >> 60) as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
        let s = shard.get_or_insert_with(Shard::default);
        // (A thread that read the frame before another went on: its frame.)
        let frame = frame.max(s.frame);
        if frame != s.frame {
            if frame == s.frame + 1 {
                std::mem::swap(&mut s.this, &mut s.before);
            } else {
                s.before.clear();
            }
            s.this.clear();
            s.frame = frame;
            if frame >= s.aged + 16 {
                s.last.retain(|_, &mut seen| seen + AGE >= frame);
                s.aged = frame;
            }
        }
        let forgot = s.last.len() >= MOST;
        if forgot {
            s.last.clear();
        }
        let in_frame = !s.this.insert(shape);
        let before = s.before.contains(&shape);
        let lately = s.last.insert(shape, frame).is_some_and(|seen| seen + AGE >= frame);
        ([in_frame, before, lately || in_frame], forgot)
    }
}

static SEEN: Seen = Seen::new();

/// By table address (title memory): the named shape last made afresh there, in shards by
/// address. For whether binding the title's own slots (`plan.direct`, mirrored in place)
/// would find them made from the same records already.
static AT: [Mutex<Option<HashMap<u64, u64, Fast>>>; SHARDS] = [const { Mutex::new(None) }; SHARDS];

/// Whether a table at `table` was made afresh before, and whether with `shape` then;
/// `shape` is what it was made with now. (A shard past [`MOST`] forgets all.)
fn at(table: u64, shape: u64) -> [bool; 2] {
    let mut shard = AT[(table >> 5) as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
    let map = shard.get_or_insert_with(HashMap::default);
    if map.len() >= MOST {
        map.clear();
    }
    match map.insert(table, shape) {
        Some(was) => [true, was == shape],
        None => [false, false],
    }
}

/// The shapes of the tables a list made afresh ((a)), whole and named apart.
#[derive(Default)]
pub(super) struct ListShapes {
    whole: HashSet<u64, Fast>,
    named: HashSet<u64, Fast>,
}

impl ListShapes {
    /// The list's tables were given back (`State::tables_done`).
    pub(super) fn clear(&mut self) {
        self.whole.clear();
        self.named.clear();
    }
}

/// Whether `shape` is in `set`, which it is put in.
fn again(set: &mut HashSet<u64, Fast>, shape: u64) -> bool {
    if set.len() >= 1 << 17 {
        set.clear();
    }
    !set.insert(shape)
}

thread_local! {
    /// The constant-buffer slots `build_slots` made in place and copied since [`begin`].
    static MADE: Cell<[u32; 2]> = const { Cell::new([0; 2]) };
    /// The records of the last table this thread made afresh, by program (its plan),
    /// table (group) and size.
    static LAST: RefCell<HashMap<(usize, usize, u32), Vec<[u32; 3]>, Fast>> = RefCell::new(HashMap::default());
}

/// Before the slots of a new table are made.
pub(super) fn begin() {
    MADE.set([0; 2]);
}

/// A constant-buffer slot of a table was made (`build_slots`): in place (its raw twin a
/// view of the title's bytes), or a copy (scratch filled at submission).
pub(super) fn constant_made(in_place: bool) {
    if on() {
        let mut made = MADE.get();
        made[usize::from(!in_place)] += 1;
        MADE.set(made);
    }
}

// The counters of the 5-second line.
const NEW: usize = 0;
const SLOTS: usize = 1;
const WITH_CBV: usize = 2;
/// Tables by their constant-buffer slots: 0, 1, 2, 3, 4 or more.
const CBV_HIST: usize = 3;
const CBV_SLOTS: usize = 8;
const CBV_DECLARED: usize = 9;
const CBV_RECORDS: usize = 10;
const CBV_REGION: usize = 11;
const CBV_IN_PLACE: usize = 12;
const CBV_COPIED: usize = 13;
/// Whole shapes seen before: in the list, the frame, the frame before, the last 60.
const REPEAT: usize = 14;
const NAMED_KNOWN: usize = 18;
/// Named shapes likewise.
const NAMED_REPEAT: usize = 19;
const COMPARED: usize = 23;
const NONE_EARLIER: usize = 24;
/// Compared tables by their differing slots: none, 1, 2, 3 or more.
const DIFFER: usize = 25;
const ADDRESS_ONLY_TABLES: usize = 29;
/// Differing slots by kind ([`kind_of`]).
const KIND: usize = 30;
const KINDS: usize = 9;
const BUFFER_ADDRESS_ONLY: usize = 39;
const BUFFER_OTHER: usize = 40;
const FORGOT: usize = 41;
/// Binds of pipelines with no table constant buffer, whose fit as root views, that do not.
const BINDS: usize = 42;
/// New tables at an address a table was made afresh at before; with the same named shape.
const AT_BEFORE: usize = 45;
const AT_SAME: usize = 46;
const N: usize = 47;

const KIND_NAMES: [&str; KINDS] = [
    "texture",
    "typed buffer",
    "structured buffer",
    "raw buffer",
    "texture UAV",
    "buffer UAV",
    "constant buffer (a table entry, or in place of another kind)",
    "no view",
    "other",
];
const TEXTURE: usize = 0;
const TYPED: usize = 1;
const STRUCTURED: usize = 2;
const RAW: usize = 3;
const UAV_TEXTURE: usize = 4;
const UAV_BUFFER: usize = 5;
const CONSTANT: usize = 6;
const NO_VIEW: usize = 7;
const OTHER: usize = 8;

static COUNTS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

thread_local! {
    /// This thread's counts not yet added to [`COUNTS`], and how many calls since.
    static HERE: RefCell<([u64; N], u32)> = const { RefCell::new(([0; N], 0)) };
}

/// Adds the counts `add`; each thread adds its counts up 512 calls at a time, and one says
/// the lines when their time has come ([`line`]).
fn counts(add: &[(usize, u64)]) {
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

/// A table made afresh (`State::tables`, after its slots were made): `heap` the title heap
/// (its address), `plan` and `g` the program's plan and the table's group, `table` its
/// first descriptor in title memory, `n` its range, `made` the slots made, `named` the
/// slots below `n` the program names (`None`: any, or not known).
#[allow(clippy::too_many_arguments)]
pub(super) fn new_table(
    list: &mut ListShapes,
    heap: usize,
    plan: &TablePlan,
    g: usize,
    table: u64,
    n: u32,
    made: u32,
    named: Option<&[u32]>,
) {
    let Some(group) = plan.groups.get(g) else { return };
    // SAFETY: descriptor slots of the table's range in title memory, which the caller
    // found inside the heap and hashed the same words of.
    let records: Vec<[u32; 3]> =
        (0..n).map(|k| unsafe { ((table + u64::from(k) * 32) as *const [u32; 3]).read_unaligned() }).collect();
    let declared = |k: u32| group.entry(k).is_some_and(|u| u.kind == ResourceType::Cbv);
    let constant = |k: u32, w: &[u32; 3]| crate::descriptor::record_is_constant(*w) || declared(k);
    let mut add: Vec<(usize, u64)> = Vec::with_capacity(24);
    add.extend([(NEW, 1), (SLOTS, u64::from(made))]);
    // The constant buffers.
    let (mut slots, mut declared_n, mut records_n, mut region) = (0u64, 0u64, 0u64, 0u64);
    for (k, w) in (0..n).zip(&records) {
        if !constant(k, w) {
            continue;
        }
        slots += 1;
        declared_n += u64::from(declared(k));
        if crate::descriptor::record_is_constant(*w) {
            records_n += 1;
            if let Some(View::Constant(address, size)) = crate::descriptor::view_of_record(*w) {
                region += u64::from(crate::port_cbv::may_be_in_place(address, size));
            }
        }
    }
    let [in_place, copied] = MADE.get();
    add.extend([
        (WITH_CBV, u64::from(slots > 0)),
        (CBV_HIST + slots.min(4) as usize, 1),
        (CBV_SLOTS, slots),
        (CBV_DECLARED, declared_n),
        (CBV_RECORDS, records_n),
        (CBV_REGION, region),
        (CBV_IN_PLACE, u64::from(in_place)),
        (CBV_COPIED, u64::from(copied)),
    ]);
    // The shapes, and where they were seen before.
    let frame = crate::frame::current();
    let heap_seed = (heap >> 4) as u32 ^ (heap >> 36) as u32;
    let whole = shape([WHOLE, heap_seed], &records, None, constant);
    let ([in_frame, before, lately], forgot) = SEEN.look(whole, frame);
    let in_list = again(&mut list.whole, whole);
    add.extend([
        (REPEAT, u64::from(in_list)),
        (REPEAT + 1, u64::from(in_frame)),
        (REPEAT + 2, u64::from(before)),
        (REPEAT + 3, u64::from(lately)),
        (FORGOT, u64::from(forgot)),
    ]);
    // (Named not known: the whole shape's.)
    let (named_shape, named_seen) = match named {
        Some(ks) => {
            let named_shape = shape([NAMED, heap_seed], &records, Some(ks), constant);
            let ([f, b, l], forgot) = SEEN.look(named_shape, frame);
            add.extend([(NAMED_KNOWN, 1), (FORGOT, u64::from(forgot))]);
            (named_shape, [again(&mut list.named, named_shape), f, b, l])
        }
        None => (whole, [in_list, in_frame, before, lately]),
    };
    for (i, seen) in named_seen.into_iter().enumerate() {
        add.push((NAMED_REPEAT + i, u64::from(seen)));
    }
    // The same address as a table made before, and the same named shape there.
    let [there, same] = at(table, named_shape);
    add.extend([(AT_BEFORE, u64::from(there)), (AT_SAME, u64::from(same))]);
    // What differs from the last such table of this thread's, for one not seen in the
    // frame.
    let key = (std::ptr::from_ref(plan) as usize, g, n);
    let _ = LAST.try_with(|last| {
        let Ok(mut last) = last.try_borrow_mut() else { return };
        if !in_frame {
            match last.get(&key) {
                Some(earlier) => differ(earlier, &records, &constant, &mut add),
                None => add.push((NONE_EARLIER, 1)),
            }
        }
        if last.len() >= 1 << 14 && !last.contains_key(&key) {
            last.clear();
        }
        last.insert(key, records);
    });
    counts(&add);
}

/// The slots of `now` (constant-buffer slots of both left out) that differ from `earlier`,
/// counted by kind into `add`; of buffer views, whether only the address differs.
fn differ(earlier: &[[u32; 3]], now: &[[u32; 3]], constant: &impl Fn(u32, &[u32; 3]) -> bool, add: &mut Vec<(usize, u64)>) {
    let shown = |k: u32, w: &[u32; 3]| {
        if constant(k, w) {
            [CONSTANT_MARK, 0, 0]
        } else if w[0] != VIEW_TAG {
            [0; 3]
        } else {
            *w
        }
    };
    let (mut slots, mut address_only) = (0u64, 0u64);
    for (k, (was, is)) in (0u32..).zip(earlier.iter().zip(now)) {
        let (a, b) = (shown(k, was), shown(k, is));
        if a == b {
            continue;
        }
        slots += 1;
        let view = if b[0] == CONSTANT_MARK { Some(View::Constant(0, 0)) } else { crate::descriptor::view_of_record(*is) };
        let kind = kind_of(view.as_ref());
        add.push((KIND + kind, 1));
        if matches!(kind, TYPED | STRUCTURED | RAW) {
            let before = crate::descriptor::view_of_record(*was);
            match (before.as_ref().and_then(buffer_layout), view.as_ref().and_then(buffer_layout)) {
                (Some(x), Some(y)) if x == y => {
                    address_only += 1;
                    add.push((BUFFER_ADDRESS_ONLY, 1));
                }
                _ => add.push((BUFFER_OTHER, 1)),
            }
        }
    }
    add.extend([(COMPARED, 1), (DIFFER + slots.min(3) as usize, 1), (ADDRESS_ONLY_TABLES, u64::from(slots > 0 && address_only == slots))]);
}

/// The kind of a slot's view, for [`differ`] (one of [`KIND_NAMES`]).
fn kind_of(view: Option<&View>) -> usize {
    let Some(view) = view else { return NO_VIEW };
    match view {
        View::Constant(..) => CONSTANT,
        v if crate::descriptor::host::is_texture_view(v) => TEXTURE,
        View::Shader(..) | View::Placed(false, ..) => match buffer_layout(view) {
            Some((_, 1, _, _, flags)) if flags & 1 != 0 => RAW,
            Some((_, 1, _, stride, _)) if stride != 0 => STRUCTURED,
            Some((_, 1, _, _, _)) => TYPED,
            _ => OTHER,
        },
        View::Unordered(..) | View::Placed(true, ..) => {
            if crate::descriptor::host::buffer_range(view).is_some() {
                UAV_BUFFER
            } else {
                UAV_TEXTURE
            }
        }
        _ => OTHER,
    }
}

/// A buffer shader resource view's layout without where it is: format, dimension,
/// elements, stride, flags (`D3D12_SHADER_RESOURCE_VIEW_DESC` words 0, 1, 6, 7, 8).
fn buffer_layout(view: &View) -> Option<(u32, u32, u32, u32, u32)> {
    let d: &[u32] = match view {
        View::Shader(_, Some(d)) if !crate::descriptor::host::is_texture_view(view) => &d[..],
        View::Placed(false, resource, d) if resource[0] == 1 => &d[..],
        _ => return None,
    };
    Some((d[0], d[1], d[6], d[7], d[8]))
}

/// The root signature room of a host pipeline: dwords of the 64 its parameters take, and
/// the table constant buffers its programs declare (each stage's, summed).
#[derive(Clone, Copy)]
struct Room {
    used: u32,
    cbvs: u32,
    /// Whether every stage's table constant buffers fit as root views in its share of the
    /// 64 dwords beside what the stage has (a stage alone: all 64; one of two: 32): a rule
    /// a translation can keep by itself, knowing nothing of the other stage.
    halves: bool,
}

impl Room {
    fn of(p: &crate::pipeline::host::HostPipeline) -> Room {
        use victory_shader::emit::{SLOT_FAULTS, SLOT_MEMORY, SLOT_STRIDES, SLOT_TABLE_STRIDES};
        // (As `HostPipeline::new` makes them: user data a dword each, root CBVs root
        // descriptors (2), the title's root SRVs and UAVs one-view tables (1) unless
        // `VICTORY_ROOT_SRV_DIRECT=1`, ours root descriptors.)
        let bounded = crate::pipeline::host::bounded_root_srvs();
        let share = if p.stages.len() > 1 { 32 } else { 64 };
        let (mut used, mut cbvs, mut halves) = (0, 0, true);
        for stage in &p.stages {
            let mut here = stage.user_data.map_or(0, |(_, dwords)| dwords);
            here += 2 * stage.root_cbvs.len() as u32;
            for &(slot, _) in &stage.root_srvs {
                let ours = slot == SLOT_STRIDES || slot == SLOT_TABLE_STRIDES || slot == SLOT_MEMORY;
                here += if ours || !bounded { 2 } else { 1 };
            }
            for &(slot, _) in &stage.root_uavs {
                here += if slot == SLOT_FAULTS || !bounded { 2 } else { 1 };
            }
            let tabled = table_cbvs(&stage.translated().tables);
            halves &= here + 2 * tabled <= share;
            used += here;
            cbvs += tabled;
        }
        Room { used, cbvs, halves }
    }

    /// Root descriptors that would fit beside what it has.
    fn more(self) -> u32 {
        64u32.saturating_sub(self.used) / 2
    }

    /// 0: no table constant buffer; 1: they fit as root views; 2: they do not.
    fn class(self) -> usize {
        match self.cbvs {
            0 => 0,
            n if n <= self.more() => 1,
            _ => 2,
        }
    }
}

/// The table constant buffers a program's plan declares (distinct descriptors).
fn table_cbvs(plan: &TablePlan) -> u32 {
    plan.groups
        .iter()
        .map(|g| g.by_descriptor.iter().filter(|d| g.entries.get(d.1).is_some_and(|u| u.kind == ResourceType::Cbv)).count() as u32)
        .sum()
}

/// Every host pipeline bound since the start (by address) and its room.
static ROOMS: Mutex<Option<HashMap<usize, Room, Fast>>> = Mutex::new(None);

/// A draw's or dispatch's host pipeline is bound (`State::bind`): its room noted the first
/// time this thread binds it, and the bind counted by it.
pub(super) fn pipeline_bound(p: &crate::pipeline::host::HostPipeline) {
    thread_local! {
        static KNOWN: RefCell<HashMap<usize, usize, Fast>> = RefCell::new(HashMap::default());
    }
    let key = std::ptr::from_ref(p) as usize;
    let class = KNOWN
        .try_with(|known| {
            let mut known = known.try_borrow_mut().ok()?;
            if let Some(&class) = known.get(&key) {
                return Some(class);
            }
            let room = Room::of(p);
            ROOMS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::default).insert(key, room);
            if known.len() >= 1 << 14 {
                known.clear();
            }
            known.insert(key, room.class());
            Some(room.class())
        })
        .ok()
        .flatten();
    if let Some(class) = class {
        counts(&[(BINDS + class, 1)]);
    }
}

/// The lines, under `victory_gpu::draw` at info: the tables' at most once every 5 seconds
/// (per frame since the last), the root signatures' at most once every 30.
fn line() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    static FRAME: AtomicU64 = AtomicU64::new(0);
    static ROOM_LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::coarse_ms().max(1);
    let last = LAST.load(Relaxed);
    if last == 0 {
        if LAST.compare_exchange(0, now, Relaxed, Relaxed).is_ok() {
            FRAME.store(crate::frame::current(), Relaxed);
            ROOM_LAST.store(now, Relaxed);
        }
        return;
    }
    if now < last + 5000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let frame = crate::frame::current();
    let frames = frame.saturating_sub(FRAME.swap(frame, Relaxed)).max(1) as f64;
    let v: [u64; N] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    let per = |x: u64| x as f64 / frames;
    let share = |x: u64| 100.0 * x as f64 / v[NEW].max(1) as f64;
    let kinds: Vec<String> = KIND_NAMES.iter().enumerate().map(|(i, name)| format!("{name} {:.1}", per(v[KIND + i]))).collect();
    tracing::info!(
        target: "victory_gpu::draw",
        "table shapes (VICTORY_TABLE_SHAPES=1) per frame over the last {frames:.0} frames: new tables {:.0}, their slots made {:.0}; \
         with a constant buffer {:.0} ({:.1} %); by constant-buffer slots 0: {:.0}, 1: {:.0}, 2: {:.0}, 3: {:.0}, 4+: {:.0}; \
         constant-buffer slots {:.0} (the program declares {:.0}), records naming one whole {:.0}, of them in renderer port 1's regions {:.0}; \
         made in place {:.0}, copied {:.0}; shapes without constant buffers: distinct {:.0}, seen before in the same list {:.0} ({:.1} %), \
         in the same frame {:.0} ({:.1} %), in the frame before {:.0} ({:.1} %), in this frame or the 60 before {:.0} ({:.1} %); \
         of the named slots alone (known for {:.0} tables, the rest as the whole): in the same list {:.0} ({:.1} %), in the same frame {:.0} \
         ({:.1} %), in the frame before {:.0} ({:.1} %), in this frame or the 60 before {:.0} ({:.1} %); at a table address made afresh \
         before {:.0} ({:.1} %), with the same named shape as the last time there {:.0} ({:.1} %); tables not seen before in the frame, \
         against the last of the same program, table and size on the thread: compared {:.0} (none such {:.0}), no slot differs {:.0}, \
         1 slot {:.0}, 2 {:.0}, 3+ {:.0}, only buffer views at other addresses {:.0}; differing slots by kind: {}; of differing buffer views, \
         only the address differs (format, stride, flags and size the same) {:.1}, other {:.1}; binds of pipelines with no table constant \
         buffer {:.0}, whose table constant buffers fit as root views {:.0}, do not fit {:.0}; shape sets forgotten for their size {} (should be 0)",
        per(v[NEW]),
        per(v[SLOTS]),
        per(v[WITH_CBV]),
        share(v[WITH_CBV]),
        per(v[CBV_HIST]),
        per(v[CBV_HIST + 1]),
        per(v[CBV_HIST + 2]),
        per(v[CBV_HIST + 3]),
        per(v[CBV_HIST + 4]),
        per(v[CBV_SLOTS]),
        per(v[CBV_DECLARED]),
        per(v[CBV_RECORDS]),
        per(v[CBV_REGION]),
        per(v[CBV_IN_PLACE]),
        per(v[CBV_COPIED]),
        per(v[NEW].saturating_sub(v[REPEAT + 1])),
        per(v[REPEAT]),
        share(v[REPEAT]),
        per(v[REPEAT + 1]),
        share(v[REPEAT + 1]),
        per(v[REPEAT + 2]),
        share(v[REPEAT + 2]),
        per(v[REPEAT + 3]),
        share(v[REPEAT + 3]),
        per(v[NAMED_KNOWN]),
        per(v[NAMED_REPEAT]),
        share(v[NAMED_REPEAT]),
        per(v[NAMED_REPEAT + 1]),
        share(v[NAMED_REPEAT + 1]),
        per(v[NAMED_REPEAT + 2]),
        share(v[NAMED_REPEAT + 2]),
        per(v[NAMED_REPEAT + 3]),
        share(v[NAMED_REPEAT + 3]),
        per(v[AT_BEFORE]),
        share(v[AT_BEFORE]),
        per(v[AT_SAME]),
        share(v[AT_SAME]),
        per(v[COMPARED]),
        per(v[NONE_EARLIER]),
        per(v[DIFFER]),
        per(v[DIFFER + 1]),
        per(v[DIFFER + 2]),
        per(v[DIFFER + 3]),
        per(v[ADDRESS_ONLY_TABLES]),
        kinds.join(", "),
        per(v[BUFFER_ADDRESS_ONLY]),
        per(v[BUFFER_OTHER]),
        per(v[BINDS]),
        per(v[BINDS + 1]),
        per(v[BINDS + 2]),
        v[FORGOT],
    );
    let room_last = ROOM_LAST.load(Relaxed);
    if now >= room_last + 30_000 && ROOM_LAST.compare_exchange(room_last, now, Relaxed, Relaxed).is_ok() {
        room_line();
    }
}

/// The root signatures' line ([`line`]).
fn room_line() {
    // (Summed under the lock: a few thousand pipelines, no call of the host's.)
    let (mut all, mut with, mut fit, mut halves) = (0u64, 0u64, 0u64, 0u64);
    let mut needed = [0u64; 6];
    let mut free = [0u64; 5];
    let mut short = [0u64; 3];
    let (mut most, mut fewest) = (0u32, 64u32);
    {
        let rooms = ROOMS.lock().unwrap_or_else(|e| e.into_inner());
        for room in rooms.iter().flat_map(|r| r.values()) {
            all += 1;
            let left = 64u32.saturating_sub(room.used);
            free[match left {
                0..=3 => 0,
                4..=7 => 1,
                8..=15 => 2,
                16..=31 => 3,
                _ => 4,
            }] += 1;
            fewest = fewest.min(left);
            if room.cbvs == 0 {
                continue;
            }
            with += 1;
            most = most.max(room.cbvs);
            needed[match room.cbvs {
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                5..=8 => 4,
                _ => 5,
            }] += 1;
            halves += u64::from(room.halves);
            if room.class() == 1 {
                fit += 1;
            } else {
                short[(room.cbvs - room.more()).clamp(1, 3) as usize - 1] += 1;
            }
        }
    }
    tracing::info!(
        target: "victory_gpu::draw",
        "table constant buffers as root views (VICTORY_TABLE_SHAPES=1): host root signatures of the {all} pipelines bound since the start: \
         with table constant buffers {with}, of them fit as root views (2 dwords each in what is left of 64) {fit}, do not fit {}, \
         fit with each stage kept to its share (a stage alone 64 dwords, one of two 32) {halves}; \
         table constant buffers per pipeline (its stages' declared, summed) 1: {}, 2: {}, 3: {}, 4: {}, 5-8: {}, 9+: {} (most {most}); \
         root dwords left (of 64), all pipelines: 0-3: {}, 4-7: {}, 8-15: {}, 16-31: {}, 32+: {} (fewest {fewest}); of those that do not fit, \
         root views short: 1: {}, 2: {}, 3+: {}",
        with - fit,
        needed[0],
        needed[1],
        needed[2],
        needed[3],
        needed[4],
        needed[5],
        free[0],
        free[1],
        free[2],
        free[3],
        free[4],
        short[0],
        short[1],
        short[2],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::descriptor::{constant_record, record_is_constant};

    /// A view that is an entry of the table of views (kind 0).
    fn entry(i: u32) -> [u32; 3] {
        [VIEW_TAG, i, 7]
    }

    fn cbv(address: u64) -> [u32; 3] {
        constant_record(address, 256).expect("a constant buffer view named whole")
    }

    fn records_only(_: u32, w: &[u32; 3]) -> bool {
        record_is_constant(*w)
    }

    const SEED: [u32; 2] = [WHOLE, 1];

    #[test]
    fn a_shape_leaves_its_constant_buffers_out() {
        let one = [entry(1), cbv(0x3500_0100), entry(2)];
        assert!(record_is_constant(one[1]) && !record_is_constant(one[0]));
        // The same other records, another constant buffer: the same shape.
        let two = [entry(1), cbv(0x3500_0a00), entry(2)];
        assert_ne!(one, two);
        assert_eq!(shape(SEED, &one, None, records_only), shape(SEED, &two, None, records_only));
        // Another texture: another shape.
        let three = [entry(1), cbv(0x3500_0100), entry(3)];
        assert_ne!(shape(SEED, &one, None, records_only), shape(SEED, &three, None, records_only));
        // The constant buffer in another place: another shape.
        let four = [cbv(0x3500_0100), entry(1), entry(2)];
        assert_ne!(shape(SEED, &one, None, records_only), shape(SEED, &four, None, records_only));
        // A slot the program declares as a constant buffer is left out whatever it holds.
        let declared = |k: u32, w: &[u32; 3]| k == 1 || record_is_constant(*w);
        let five = [entry(1), entry(9), entry(2)];
        assert_eq!(shape(SEED, &five, None, declared), shape(SEED, &one, None, records_only));
        // Slots that name no view are made null either way: their words do not count.
        let six = [entry(1), cbv(0x3500_0100), [0xdead_beef, 1, 2]];
        let seven = [entry(1), cbv(0x3500_0200), [0; 3]];
        assert_eq!(shape(SEED, &six, None, records_only), shape(SEED, &seven, None, records_only));
        // Another range, another heap or another kind of shape: another shape.
        assert_ne!(shape(SEED, &one, None, records_only), shape(SEED, &one[..2], None, records_only));
        assert_ne!(shape(SEED, &one, None, records_only), shape([WHOLE, 2], &one, None, records_only));
        assert_ne!(shape(SEED, &one, None, records_only), shape([NAMED, 1], &one, None, records_only));
    }

    #[test]
    fn a_named_shape_is_of_the_named_slots_alone() {
        let one = [entry(1), cbv(0x3500_0100), entry(2), entry(4)];
        // Slot 3 differs, but it is not named: the same named shape.
        let two = [entry(1), cbv(0x3500_0300), entry(2), entry(5)];
        let named: &[u32] = &[0, 1, 2];
        let s = |r: &[[u32; 3]], ks: &[u32]| shape([NAMED, 1], r, Some(ks), records_only);
        assert_eq!(s(&one, named), s(&two, named));
        assert_ne!(s(&one, &[0, 1, 2, 3]), s(&two, &[0, 1, 2, 3]));
        // The same records under other slot numbers: another shape.
        let three = [entry(2), cbv(0x3500_0100), entry(1), entry(4)];
        assert_ne!(s(&three, &[0]), s(&one, &[2]));
        assert_ne!(s(&one, &[0]), s(&one, &[0, 1]));
    }

    #[test]
    fn shapes_are_remembered_by_frame_for_sixty_frames() {
        let seen = Seen::new();
        // In the frame, the frame before, this frame or the 60 before.
        assert_eq!(seen.look(5, 10).0, [false, false, false]);
        assert_eq!(seen.look(5, 10).0, [true, false, true]);
        assert_eq!(seen.look(5, 11).0, [false, true, true]);
        // (A look of an earlier frame is one of the shard's.)
        assert_eq!(seen.look(5, 3).0, [true, true, true]);
        assert_eq!(seen.look(5, 40).0, [false, false, true]);
        assert_eq!(seen.look(5, 101).0, [false, false, false]);
        // Other shapes, other shards.
        assert_eq!(seen.look(5 | 1 << 62, 101).0, [false, false, false]);
        assert_eq!(seen.look(6, 101).0, [false, false, false]);
    }
}
