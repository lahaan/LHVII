//! (Local, 2026-11-28, from nv 64d4931, its `ahead.rs`.) Buffers of 64 KiB
//! made ahead of the title's need for them.
//!
//! Every title buffer gets a copy of the host's, rounded up to 64 KiB, and with
//! `VICTORY_CARD_BUFFERS` a second one in the card's memory. Making one pair takes about
//! 0.8 ms (two committed resources, each waited for until its memory is there), and the title
//! asks for thousands in the frame a scene starts in: there (nv, run full1, 2026-11-27, RTX 4070
//! SUPER + Ryzen 7 7800X3D) the first frame with a 3D scene of a new game made 3,450 of them
//! and stood for 2.8 s of its 4 s over them alone, and while a scene streams in about a
//! thousand a second are made by the threads a frame waits for. (Here many title buffers are
//! copies in place, `crate::port` and `crate::inplace`, and make no buffer: `MADE[2]` and
//! `MADE[4]` of `crate::host` count the ones made.)
//!
//! A thread of low priority makes them while the title shows its logos and keeps some in
//! store afterwards (`VICTORY_BUFFERS_AHEAD=<n>`, read once: that many at first, at most 1024
//! kept afterwards; unset or `0`, the default here: none, every buffer is made when it is asked
//! for, as before). A buffer taken from here is what [`crate::host::Host::shared_buffer`] or
//! [`crate::host::Host::uav_buffer`] would have made then: new, zeroed, its memory there.
//!
//! The card's memory: the buffers in store are resident, so the card's use as the system
//! counts it (`Host::video_memory`), which `crate::resource::room` and the eviction weigh,
//! holds them. They are made on the card only while 64 KiB title buffers get card copies
//! (`VICTORY_CARD_BUFFERS_MIN_KB=64`, as the launcher sets) and while the card's use is under
//! seven tenths of its budget (the texture line is at nine), and let go whenever the card has no
//! room for textures (`crate::resource::card_full`): at most 1024 (64 MB) once the first lot is
//! taken. The size line (`crate::residency`) says what is in store. None are made while the PC
//! is short of memory (`crate::residency::pressured`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

/// The size of the buffers made ahead: what a title buffer of up to 64 KiB is rounded to.
pub(crate) const SIZE: u64 = 1 << 16;

/// Kept in store once the first lot is made.
const KEPT: usize = 1024;

/// A buffer the CPU maps, and where.
struct Shared(ID3D12Resource, usize);

// SAFETY: D3D12 objects are free-threaded; the address is of the buffer's own mapping, which
// lives as long as it does.
unsafe impl Send for Shared {}

struct Card(ID3D12Resource);

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Card {}

static SHARED: Mutex<Vec<Shared>> = Mutex::new(Vec::new());
static CARD: Mutex<Vec<Card>> = Mutex::new(Vec::new());
/// Whether title buffers of [`SIZE`] get a side in the card's memory (seen by `crate::shadow`).
static CARD_WANTED: AtomicBool = AtomicBool::new(false);
/// Taken from the store: buffers the CPU maps, buffers on the card.
static TAKEN: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

/// `VICTORY_BUFFERS_AHEAD` (0, the default: off).
fn first() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("VICTORY_BUFFERS_AHEAD").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0).min(16384)
    })
}

/// Starts the thread that makes the buffers, once. Called when the first title buffer of any
/// size may get a copy in the card's memory ([`want_card`]), which is in a run's first second:
/// the store is full long before the first frame with a scene (started at the first buffer of
/// [`SIZE`] there, it was 46 s into the run and 2 s before that frame: 1,806 of its 3,674
/// buffers were still made when asked for).
///
/// Not at the first buffer of ours of any kind: the tools make such buffers too, and `victory
/// warm` starts a process for every 40 pipelines. With 4,096 buffers made in each of them it
/// compiled 18 pipelines a second in place of 350 (nv, 2026-11-27, 88,604 pipelines).
fn start() {
    if first() == 0 {
        return;
    }
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        if std::thread::Builder::new().name("victory-ahead".into()).spawn(fill).is_err() {
            tracing::warn!("no thread for the buffers made ahead: each is made when it is asked for");
        }
    });
}

/// A title buffer may get a copy in the card's memory: the buffers are made ahead from now on,
/// those on the card too if `card` (title buffers of [`SIZE`] get such copies).
pub(crate) fn want_card(card: bool) {
    if first() == 0 {
        return;
    }
    if card {
        CARD_WANTED.store(true, Ordering::Relaxed);
    }
    start();
}

/// A buffer of [`SIZE`] the CPU maps, if one is in store.
pub(crate) fn shared() -> Option<(ID3D12Resource, *mut u8)> {
    if first() == 0 {
        return None;
    }
    let made = SHARED.lock().unwrap_or_else(|e| e.into_inner()).pop()?;
    TAKEN[0].fetch_add(1, Ordering::Relaxed);
    Some((made.0, made.1 as *mut u8))
}

/// A buffer of [`SIZE`] in the card's memory, if one is in store. Asking says that the
/// title's buffers of that size get such a side, so they are made ahead from now on.
pub(crate) fn card() -> Option<ID3D12Resource> {
    if first() == 0 {
        return None;
    }
    CARD_WANTED.store(true, Ordering::Relaxed);
    let made = CARD.lock().unwrap_or_else(|e| e.into_inner()).pop()?;
    TAKEN[1].fetch_add(1, Ordering::Relaxed);
    Some(made.0)
}

/// For the size line: buffers in store the CPU maps, on the card; taken so far of each.
pub(crate) fn census() -> [u64; 4] {
    let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner()).len() as u64;
    let card = CARD.lock().unwrap_or_else(|e| e.into_inner()).len() as u64;
    [shared, card, TAKEN[0].load(Ordering::Relaxed) as u64, TAKEN[1].load(Ordering::Relaxed) as u64]
}

fn fill() {
    {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        // SAFETY: this thread's own priority.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    }
    // (The first buffer may be asked for while the host is still being set up.)
    let mut waited = 0;
    let host = loop {
        if let Some(host) = crate::host::host() {
            break host;
        }
        waited += 1;
        if waited > 1200 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let began = std::time::Instant::now();
    let mut want = first();
    let mut said = false;
    loop {
        // (Local) Not while the card has no room for textures: what is in store
        // there is let go.
        let full = crate::resource::card_full();
        if full {
            let gone = std::mem::take(&mut *CARD.lock().unwrap_or_else(|e| e.into_inner()));
            drop(gone);
        }
        let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner()).len();
        let card = CARD.lock().unwrap_or_else(|e| e.into_inner()).len();
        let card_wanted = CARD_WANTED.load(Ordering::Relaxed);
        // On the card only while it has room to spare: a store there must not take what
        // textures need (seven tenths of the budget; the texture line is at nine).
        let card_room = card_wanted
            && !full
            && host.video_memory().is_none_or(|[budget, used, ..]| used + SIZE <= budget / 100 * 70);
        let pressured = crate::residency::pressured();
        let (more_shared, more_card) = (shared < want && !pressured, card < want && card_room && !pressured);
        if !more_shared && !more_card {
            // (Local: also when no card side is wanted, so that the store then
            // shrinks to what is kept as well.)
            if !said && shared >= want && (card >= want || !card_room) {
                said = true;
                tracing::info!(
                    "buffers of 64 KiB made ahead (VICTORY_BUFFERS_AHEAD={}): {} the CPU maps, {} on the card, in store {:.1} s after \
                     the first title buffer got its copy on the card; taken meanwhile {} and {}; from now on {} are kept",
                    first(),
                    shared,
                    card,
                    began.elapsed().as_secs_f64(),
                    TAKEN[0].load(Ordering::Relaxed),
                    TAKEN[1].load(Ordering::Relaxed),
                    first().min(KEPT)
                );
                want = first().min(KEPT);
            }
            std::thread::sleep(std::time::Duration::from_millis(if said { 20 } else { 50 }));
            continue;
        }
        let mut failed = false;
        if more_shared {
            match host.shared_buffer_now(SIZE) {
                Some((buffer, data)) => SHARED.lock().unwrap_or_else(|e| e.into_inner()).push(Shared(buffer, data as usize)),
                None => failed = true,
            }
        }
        if more_card {
            match host.uav_buffer(SIZE) {
                Some(buffer) => CARD.lock().unwrap_or_else(|e| e.into_inner()).push(Card(buffer)),
                None => failed = true,
            }
        }
        // (Local) A buffer the host would not make (each such is logged): not
        // asked again at once.
        if failed {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
}
