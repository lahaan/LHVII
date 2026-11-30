//! Host-memory admission for speculative texture work and reusable upload storage.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
static PRESSURED: AtomicBool = AtomicBool::new(false);
static HEADROOM: AtomicU64 = AtomicU64::new(u64::MAX);

fn memory_status() -> Option<MEMORYSTATUSEX> {
    // SAFETY: the API initializes the fields of a correctly sized structure.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status)
}

// The texture sweep may run for seconds inside a single submitted frame.
static NEXT_COMMIT_SAMPLE: AtomicU64 = AtomicU64::new(0);
static AVAILABLE_COMMIT: AtomicU64 = AtomicU64::new(u64::MAX);
static RETRY_UPLOAD_AT: AtomicU64 = AtomicU64::new(0);

pub(crate) fn allocation_error(error: &windows::core::Error) {
    if error.code() == windows::Win32::Foundation::E_OUTOFMEMORY {
        RETRY_UPLOAD_AT.fetch_max(crate::host::coarse_ms().saturating_add(500), Ordering::Relaxed);
    }
}

thread_local! {
    static STAGING_DEFERRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn note_staging_deferred() {
    STAGING_DEFERRED.set(true);
}

pub(crate) fn take_staging_deferred() -> bool {
    STAGING_DEFERRED.replace(false)
}

pub(crate) fn upload_refused() -> bool {
    crate::host::coarse_ms() < RETRY_UPLOAD_AT.load(Ordering::Relaxed)
}

fn sample_commit(now: u64) -> u64 {
    let next = NEXT_COMMIT_SAMPLE.load(Ordering::Relaxed);
    if now >= next
        && NEXT_COMMIT_SAMPLE
            .compare_exchange(next, now.saturating_add(32), Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        && let Some(status) = memory_status()
    {
        AVAILABLE_COMMIT.store(status.ullAvailPageFile, Ordering::Relaxed);
    }
    AVAILABLE_COMMIT.load(Ordering::Relaxed)
}

fn has_upload_reserve(commit: u64, bake: bool) -> bool {
    // Keep a protective floor against Rust/game OOM aborts without starving
    // bindless world textures or one-shot ped decoration bakes when steady-state
    // commit headroom sits in the 1-4 GiB range on 32 GiB hosts.
    commit >= if bake { 256 * MIB } else { 512 * MIB }
}

fn has_growth_reserve(commit: u64, bake: bool) -> bool {
    // Growing a fresh 64 MiB upload block for speculative bindless prefetch
    // requires more headroom than reusing slices already committed inside the
    // staging pool.
    commit >= if bake { 256 * MIB } else { 1024 * MIB }
}

/// Leave commit for game allocations and submissions already in flight while
/// still letting bindless textures and one-shot material bakes upload.
pub(crate) fn admit_texture_pass(bake: bool) -> bool {
    let now = crate::host::coarse_ms();
    if now < RETRY_UPLOAD_AT.load(Ordering::Relaxed) {
        return false;
    }
    has_upload_reserve(sample_commit(now), bake)
}

/// Whether the staging allocator may commit a brand-new OS upload buffer
/// (reusing existing free ranges in already-committed pool blocks stays open
/// whenever `admit_texture_pass` is true).
pub(crate) fn allow_staging_growth(bake: bool) -> bool {
    let now = crate::host::coarse_ms();
    if now < RETRY_UPLOAD_AT.load(Ordering::Relaxed) {
        return false;
    }
    has_growth_reserve(sample_commit(now), bake)
}

pub(crate) fn limited_host_ram() -> bool {
    static LIMITED: OnceLock<bool> = OnceLock::new();
    *LIMITED.get_or_init(|| memory_status().is_some_and(|s| s.ullTotalPhys <= 32 * GIB))
}

fn next_pressure(was: bool, physical: u64, commit: u64) -> bool {
    if was {
        physical < 5 * GIB || commit < 6 * GIB
    } else {
        physical <= 3 * GIB || commit <= 4 * GIB
    }
}

/// Called by the once-per-second submission sweep. A failed sample keeps the last good state.
pub(crate) fn refresh() {
    let Some(status) = memory_status() else { return };
    let (physical, commit) = (status.ullAvailPhys, status.ullAvailPageFile);
    HEADROOM.store(physical.min(commit), Ordering::Relaxed);
    let was = pressured();
    let pressure = next_pressure(was, physical, commit);
    if pressure != was {
        PRESSURED.store(pressure, Ordering::Relaxed);
        if pressure {
            tracing::warn!(
                pid = std::process::id(),
                frame = crate::frame::current(),
                physical_free_mib = physical >> 20,
                available_commit_mib = commit >> 20,
                buffer_mirror_span_mib = crate::shadow::live_span_bytes() >> 20,
                texture_staging_mib = crate::texture::live_staging_bytes() >> 20,
                spare_scratch_mib = crate::host::ALIVE[4].load(Ordering::Relaxed) >> 20,
                game_filled_gpu_texture_mib = crate::resource::KINDS[1].load(Ordering::Relaxed) >> 20,
                "host memory pressure: limiting texture prefetch and idle upload storage"
            );
        } else {
            tracing::info!(physical_free_mib = physical >> 20, available_commit_mib = commit >> 20, "host memory pressure cleared");
        }
    }
    // (Local, 2026-11-27 evening) Host textures a slot still held when we let
    // go of them, and the size line.
    crate::resource::orphans_tick();
    size_line(physical, commit);
}

/// (Local, 2026-11-27 evening) Seconds between two size lines
/// (`VICTORY_SIZE_LINE_S`, 30; 0: none).
fn size_line_ms() -> u64 {
    static MS: OnceLock<u64> = OnceLock::new();
    *MS.get_or_init(|| {
        std::env::var("VICTORY_SIZE_LINE_S").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(30) * 1000
    })
}

/// (Local, 2026-11-27 evening) Every 30 s, in every build, one line under
/// `victory_gpu::residency` of what holds the card's memory and the PC's,
/// for a long session to show what grows: the card as the system counts it
/// (its own memory: budget, use, the use `crate::resource::room` weighs and
/// its line; the PC's memory shared with it: use, which grows when the
/// system moves the card's memory out); the host copies of textures by kind;
/// the texture blocks against the bytes held in them; staging; host copies
/// of title memory (PC side) and their card sides; the tables of title
/// textures and (2026-11-28) of views; the queue of textures picked by index (waiting, held for room,
/// passes without room, uploads again of textures found changed); host
/// textures that only slots or lists hold after we let go of them
/// (`crate::resource::ORPHANS`); dynamic slots given back still holding a
/// resource; what the idle sweep let go since the line before and at which
/// tier; and what the eviction and the requeue sweep did. Counts "since"
/// are since the line before; "total" since the start.
///
/// The census walks every title texture under the table's lock once per
/// line (a few milliseconds for 80,000; the line says how long). Lean builds
/// had no line of sizes at all: the memory lines are diagnostics-only.
fn size_line(physical: u64, commit: u64) {
    use std::sync::atomic::Ordering::Relaxed;
    let every = size_line_ms();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    let next = NEXT.load(Relaxed);
    if every == 0 || now < next || NEXT.compare_exchange(next, now + every, Relaxed, Relaxed).is_err() {
        return;
    }
    // The first line comes after one period, not at the start.
    if next == 0 {
        return;
    }
    // The totals at the line before, for "since": let go by the idle sweep
    // (count, bytes), passes without room, uploads again of changed
    // textures, evicted (count, bytes), came back (count, bytes), slots made
    // due by the requeue sweep, dynamic slots made null; (2026-11-30) picks
    // given up as a slot picked by index shows them.
    static BEFORE: std::sync::Mutex<[u64; 11]> = std::sync::Mutex::new([0; 11]);
    let mb = |b: u64| b >> 20;
    let memory = crate::host::host().and_then(|h| h.video_memory());
    let [budget, used, _, shared] = memory.unwrap_or_default();
    let adjusted = crate::resource::adjusted_use(used);
    let line = crate::resource::room_line(memory).unwrap_or(0);
    let room = crate::resource::room(memory);
    let census = crate::resource::size_census();
    let hosts = [0, 1].map(|i| crate::resource::HOST_TEXTURES[i].load(Relaxed));
    let kinds = crate::resource::KINDS.each_ref().map(|k| k.load(Relaxed));
    let [blocks, held_in_blocks, empty_blocks] = crate::pool::texture_blocks();
    let [copies, copies_bytes, card_bytes, card_twins] = crate::shadow::size_counts();
    let [placed, placed_raw, titles] = crate::resource::table_sizes();
    // (Local, 2026-11-28) And the table of views (`crate::descriptor::views_sizes`).
    let views = crate::descriptor::views_sizes();
    let orphans = crate::resource::ORPHANED.each_ref().map(|o| o.load(Relaxed));
    let evicted = crate::resource::EVICTED.each_ref().map(|e| e.load(Relaxed));
    let (held, dynamic) =
        crate::descriptor::with_view_heap(|h| (h.texture_slots_held() as u64, h.dynamic_census())).unwrap_or((0, [0, 0]));
    let queue = crate::draw::HEAP_TEXTURES_QUEUE.each_ref().map(|q| q.load(Relaxed));
    let full = crate::draw::HEAP_TEXTURES_FULL.load(Relaxed);
    let changed = crate::draw::HEAP_TEXTURES_RECHECKED[1].load(Relaxed);
    let nulled = crate::descriptor::host::RELEASED_NULL.load(Relaxed);
    // (Local, 2026-11-28) The buffers made ahead (`crate::ahead`,
    // `VICTORY_BUFFERS_AHEAD`): in the card's use above already, as resident.
    let ahead = crate::ahead::census();
    let now_totals =
        [kinds[2], kinds[3], full, changed, evicted[4], evicted[5], evicted[2], evicted[3], evicted[8], nulled, evicted[9]];
    let since: [u64; 11] = {
        let mut before = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
        let since = std::array::from_fn(|i| now_totals[i].saturating_sub(before[i]));
        *before = now_totals;
        since
    };
    let tier = match crate::resource::SWEEP_TIER_MS.load(Relaxed) {
        0 => "none yet",
        600_000.. => "idle 10 min (under 88 %)",
        5_000.. => "idle 5 s (88-95 %)",
        _ => "idle 1.5 s (95 % and up)",
    };
    tracing::info!(
        target: "victory_gpu::residency",
        "sizes: card budget={budget_mb} used={used_mb} weighed={adjusted_mb} line={line_mb} room={room} full_for_eviction={full_now} \
         shared_used={shared_mb} | pc physical_free={phys_mb} commit_left={commit_mb} | host textures alive={hosts_n} {hosts_mb} MB: \
         placed filled={placed_n} {placed_mb} MB (levels alone {alone_n} {alone_mb} MB, sharing an address {dup_n} {dup_mb} MB), \
         objects filled={objects_n} {objects_mb} MB, targets/depth/uav={targets_n} {targets_mb} MB, copied into={into_n} {into_mb} MB, \
         held by slots alone 30 s idle={slots_n} {slots_mb} MB, title textures without copy={without} | after let go still held by slots \
         or lists={orph_n} {orph_mb} MB (of released title textures {orph_rel_n} {orph_rel_mb} MB), let go at last total={orph_gone_n} \
         {orph_gone_mb} MB | texture blocks={blocks_mb} MB held={held_mb} MB empty={empty_mb} MB | staging={staging_n} {staging_mb} MB \
         | title memory copies={copies} {copies_mb} MB, card sides={card_mb} MB (+{twins_mb} MB twins) | tables placed={placed} \
         raw={placed_raw} titles={titles} views={views_n} free={views_free} shapes={views_shapes} ownerless={views_ownerless} \
         freed by the cap total={views_capped} | picked by index: queue={q_slots} due={q_due} away={q_away} held for room={held} \
         refused last pass={refused} passes without room since={full_since} total={full}, uploaded again as changed since={changed_since} \
         total={changed} | idle sweep let go since={let_n} {let_mb} MB, tier {tier} | evict picked total={ev_picked_n} {ev_picked_mb} MB, \
         let go since={ev_n} {ev_mb} MB total={ev_total_n} {ev_total_mb} MB, came back since={back_n} {back_mb} MB total={back_total_n} \
         {back_total_mb} MB, slots nulled total={ev_slots}, given up total={ev_given_up} (shown by a slot picked by index \
         since={ev_indexed_since} total={ev_indexed}); requeue sweep addresses since={swept_since} \
         total={swept} | dynamic slots taken={dyn_taken}, given back holding={dyn_holding}, made null on release since={nulled_since} \
         | buffers made ahead in store pc={ahead_pc} card={ahead_card} ({ahead_mb} MB), taken total pc={ahead_pc_taken} \
         card={ahead_card_taken} | census {census_ms:.1} ms",
        budget_mb = mb(budget),
        used_mb = mb(used),
        adjusted_mb = mb(adjusted),
        line_mb = mb(line),
        full_now = crate::resource::card_full(),
        shared_mb = mb(shared),
        ahead_pc = ahead[0],
        ahead_card = ahead[1],
        ahead_mb = mb((ahead[0] + ahead[1]) * crate::ahead::SIZE),
        ahead_pc_taken = ahead[2],
        ahead_card_taken = ahead[3],
        phys_mb = mb(physical),
        commit_mb = mb(commit),
        hosts_n = hosts[0],
        hosts_mb = mb(hosts[1]),
        placed_n = census[0],
        placed_mb = mb(census[1]),
        alone_n = census[2],
        alone_mb = mb(census[3]),
        dup_n = census[12],
        dup_mb = mb(census[13]),
        objects_n = census[4],
        objects_mb = mb(census[5]),
        targets_n = census[6],
        targets_mb = mb(census[7]),
        into_n = census[8],
        into_mb = mb(census[9]),
        slots_n = census[10],
        slots_mb = mb(census[11]),
        without = census[14],
        orph_n = orphans[0],
        orph_mb = mb(orphans[1]),
        orph_rel_n = orphans[2],
        orph_rel_mb = mb(orphans[3]),
        orph_gone_n = orphans[4],
        orph_gone_mb = mb(orphans[5]),
        blocks_mb = blocks * 64,
        held_mb = mb(held_in_blocks),
        empty_mb = empty_blocks * 64,
        staging_n = crate::texture::live_staging_count(),
        staging_mb = mb(crate::texture::live_staging_bytes()),
        copies_mb = mb(copies_bytes),
        card_mb = mb(card_bytes),
        twins_mb = mb(card_twins),
        q_slots = queue[0],
        q_due = queue[1],
        q_away = queue[2],
        refused = crate::resource::REFUSED_LAST_PASS.load(Relaxed),
        full_since = since[2],
        changed_since = since[3],
        let_n = since[0],
        let_mb = mb(since[1]),
        ev_picked_n = evicted[0],
        ev_picked_mb = mb(evicted[1]),
        ev_n = since[4],
        ev_mb = mb(since[5]),
        ev_total_n = evicted[4],
        ev_total_mb = mb(evicted[5]),
        back_n = since[6],
        back_mb = mb(since[7]),
        back_total_n = evicted[2],
        back_total_mb = mb(evicted[3]),
        ev_slots = evicted[6],
        ev_given_up = evicted[7],
        ev_indexed_since = since[10],
        ev_indexed = evicted[9],
        swept_since = since[8],
        swept = evicted[8],
        dyn_taken = dynamic[1],
        dyn_holding = dynamic[0],
        nulled_since = since[9],
        census_ms = census[15] as f64 / 1e3,
        views_n = views[0],
        views_free = views[1],
        views_shapes = views[2],
        views_ownerless = views[3],
        views_capped = views[4],
    );
}

pub(crate) fn headroom() -> Option<u64> {
    let bytes = HEADROOM.load(Ordering::Relaxed);
    (bytes != u64::MAX).then_some(bytes)
}

pub(crate) fn pressured() -> bool {
    PRESSURED.load(Ordering::Relaxed)
}

/// True when OS commit headroom is critically low (< 1.5 GiB) or an allocation
/// just failed with `E_OUTOFMEMORY`, requiring emergency throttling.
pub(crate) fn critical_commit() -> bool {
    let now = crate::host::coarse_ms();
    now < RETRY_UPLOAD_AT.load(Ordering::Relaxed) || sample_commit(now) < 1536 * MIB
}

/// A soft per-frame admission limit. A single texture can cross it. The
/// queue retains unserved slots so they can be retried on later frames.
pub(crate) fn prefetch_limit(bytes: u64, pressure: bool, critical: bool, limited: bool, staging: u64) -> u64 {
    if critical {
        bytes.min(16 << 20)
    } else if pressure || (limited && staging >= GIB) {
        bytes.min(64 << 20)
    } else {
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bake_and_lookahead_leave_room_for_live_game_allocations() {
        for (commit, bake, lookahead, growth) in [
            (128 * MIB, false, false, false),
            (256 * MIB, true, false, false),
            (512 * MIB, true, true, false),
            (768 * MIB, true, true, false),
            (1024 * MIB, true, true, true),
        ] {
            assert_eq!(has_upload_reserve(commit, true), bake);
            assert_eq!(has_upload_reserve(commit, false), lookahead);
            assert_eq!(has_growth_reserve(commit, false), growth);
        }
    }

    #[test]
    fn either_constraint_enters_pressure_and_both_must_recover() {
        assert!(next_pressure(false, 12 * GIB, 4 * GIB));
        assert!(next_pressure(false, 3 * GIB, 16 * GIB));
        assert!(next_pressure(true, 4 * GIB, 7 * GIB));
        assert!(next_pressure(true, 6 * GIB, 5 * GIB));
        assert!(!next_pressure(true, 5 * GIB, 6 * GIB));
        assert!(!next_pressure(false, 4 * GIB, 5 * GIB));
    }

    #[test]
    fn prefetch_respects_existing_budgets_and_resumes_after_recovery() {
        assert_eq!(prefetch_limit(512 << 20, false, false, true, GIB), 64 << 20);
        assert_eq!(prefetch_limit(512 << 20, false, false, true, GIB - 1), 512 << 20);
        assert_eq!(prefetch_limit(512 << 20, false, false, false, 2 * GIB), 512 << 20);
        assert_eq!(prefetch_limit(0, true, true, false, 0), 0);
        assert_eq!(prefetch_limit(8 << 20, true, true, false, 0), 8 << 20);
        assert_eq!(prefetch_limit(512 << 20, true, false, false, 0), 64 << 20);
        assert_eq!(prefetch_limit(512 << 20, true, true, false, 0), 16 << 20);
        assert_eq!(prefetch_limit(192 << 20, false, false, false, 0), 192 << 20);
    }
}
