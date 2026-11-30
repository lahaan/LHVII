//! AMD FidelityFX frame generation for the frames the title upscales with
//! the PC upscaler (`VICTORY_FIDELITYFX_FRAMEGEN=1`, with `VICTORY_FSR_PC=1`
//! and `VICTORY_FIDELITYFX_DIR`; off unless both are `1`). The title asks
//! for no frame generation; the inputs are its upscale's: at each host
//! upscale (`external::record`, through `victory_hle::modules::fidelityfx`)
//! the depth and motion vectors and the frame's constants are kept, and those
//! of the last submitted list feed the next present. The presenter's swap
//! chain is then AMD's frame generation proxy
//! (`amd_fidelityfx_framegeneration_dx12.dll`), which inserts the generated
//! frames between ours.
//!
//! The colour without the interface (`VICTORY_FRAMEGEN_HUDLESS`, on unless
//! `0`): on Series S the title presents two planes, the scene and the
//! interface over it (`crate::compose`). The scene plane is copied, before it
//! is composed, into a small ring of RGBA8 textures and handed to the
//! generator, which then tells the interface (and our panel) apart from the
//! scene and does not move it with the scene.
//!
//! (Local port, 2026-11-29, of crossducking/RAZDA4A-XEN `dev` 76b5813,
//! `crates/victory-gpu/src/framegen.rs`, GPL-3.0-or-later: the legacy FSR 3.1
//! providers only. Its mode "4" (the ML generator with the title's camera,
//! `framegen/camera.rs`, RDNA 4) is left out. Failures are counted and each
//! kind said once, and counters go on the frame-rate line.)
//!
//! Presents sent ahead (`VICTORY_FRAMEGEN_AHEAD=1`, [`ahead`]; local,
//! 2026-11-30): the present's list goes to the queue unwaited, as a plain
//! present's does, and the proxy's Present follows it at once. Configure and
//! prepare are made on the presenting thread before the list is sent, the
//! list (with the prepare dispatch) goes to the queue before the proxy's
//! Present, whose generation dispatch then runs behind it on the same queue
//! (`allow_async` is off): the order the SDK's own sample has, where the
//! list also runs later than it is recorded. What the proxy or its callback
//! touches, and who lets it go (all on the presenting thread, under the
//! presenter's lock, unless said):
//!
//! | object | alive until | freed by |
//! |---|---|---|
//! | proxy swap chain and its context | the presenter goes (not in a run) | `Presentation`'s drop |
//! | its back buffers | a resize, after every flight is settled and [`Presentation::resizing`] waited for the proxy | the proxy |
//! | the generator (callback's user data) | [`Presentation::retire`]: configured off without a callback, then the proxy's presents and the queue up to the last Present waited for | `retire` |
//! | depth and motion of a frame | its list is reset (after its flight finished) and [`Held`]: a submission begun after its Present returned has finished | the list's reset; `prepare` |
//! | that frame's colour without the interface | as the inputs: its slot ([`HudlessSlot`]) is taken again only then, else another is made (up to [`HUDLESS_MOST`]) | `retire_resource` at another size (dropped on whichever thread lands the submission it waits for) |
//! | descriptions given to configure, prepare and the callback | the call | the stack / the SDK |

use std::collections::VecDeque;
use std::ffi::{CStr, c_void};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COMMON,
    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATES, D3D12_TEXTURE_LAYOUT_UNKNOWN, ID3D12CommandQueue, ID3D12Device, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_FEATURE_PRESENT_ALLOW_TEARING, DXGI_MWA_NO_ALT_ENTER, DXGI_SWAP_CHAIN_DESC1, IDXGIFactory2, IDXGIFactory5,
    IDXGISwapChain3, IDXGISwapChain4,
};
use windows::core::Interface;

use crate::host::HostList;
use crate::resource::HostTexture;

const DLL: &str = "amd_fidelityfx_framegeneration_dx12.dll";
const OK: u32 = 0;

// FidelityFX SDK v2.4.0: ffx_api.h, ffx_framegeneration.h, ffx_api_dx12.h
// and dx12/ffx_api_framegeneration_dx12.h (as RAZDA4A-XEN has them).
const BACKEND_DX12: u64 = 2;
const GET_VERSIONS: u64 = 4;
const OVERRIDE_VERSION: u64 = 5;
const PROVIDER_VERSION: u64 = 6;
const CREATE: u64 = 0x20001;
const CONFIGURE: u64 = 0x20002;
const PREPARE: u64 = 0x2000c;
const VERSION: u64 = 0x2000e;
const SWAPCHAIN_CREATE: u64 = 0x30006;
const SWAPCHAIN_WAIT: u64 = 0x30007;
const SWAPCHAIN_VERSION: u64 = 0x3000b;
const RGBA8_UNORM: u32 = 10;
/// Display-resolution motion vectors, motion-vector jitter cancellation,
/// inverted depth and infinite depth: the same bits in the upscaler's
/// creation flags and the generator's. The upscaler's HDR bit (bit 0) is
/// the generator's asynchronous-work bit, and the presented frame is SDR.
const MOTION_DEPTH_FLAGS: u32 = 0b11110;
/// The FidelityFX resource state of compute reads, and the host's.
const FFX_COMPUTE_READ: u32 = 1 << 2;
const HOST_NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;

#[repr(C)]
struct Header {
    kind: u64,
    next: *mut Header,
}

fn header(kind: u64) -> Header {
    Header { kind, next: null_mut() }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Resource {
    resource: *mut c_void,
    description: [u32; 8],
    state: u32,
}

const NO_RESOURCE: Resource = Resource { resource: null_mut(), description: [0; 8], state: 0 };

#[repr(C)]
struct BackendDx12 {
    header: Header,
    device: *mut c_void,
}

#[repr(C)]
struct Version {
    header: Header,
    version: u32,
}

#[repr(C)]
struct Versions {
    header: Header,
    effect: u64,
    device: *mut c_void,
    count: *mut u64,
    ids: *mut u64,
    names: *mut *const std::ffi::c_char,
}

#[repr(C)]
struct ProviderOverride {
    header: Header,
    id: u64,
}

#[repr(C)]
struct SwapchainDesc {
    header: Header,
    output: *mut *mut c_void,
    hwnd: HWND,
    desc: *const DXGI_SWAP_CHAIN_DESC1,
    fullscreen_desc: *const c_void,
    factory: *mut c_void,
    queue: *mut c_void,
}

#[repr(C)]
struct Create {
    header: Header,
    flags: u32,
    display: [u32; 2],
    max_render: [u32; 2],
    format: u32,
}

type Callback = unsafe extern "C" fn(*mut Generate, *mut c_void) -> u32;

#[repr(C)]
struct Configure {
    header: Header,
    swapchain: *mut c_void,
    present_callback: *const c_void,
    present_user: *mut c_void,
    generate_callback: Option<Callback>,
    generate_user: *mut c_void,
    enabled: bool,
    allow_async: bool,
    hudless: Resource,
    flags: u32,
    only_generated: bool,
    rect: [i32; 4],
    id: u64,
}

#[repr(C)]
struct Prepare {
    header: Header,
    id: u64,
    flags: u32,
    list: *mut c_void,
    render: [u32; 2],
    jitter: [f32; 2],
    scale: [f32; 2],
    time_ms: f32,
    reset: bool,
    camera: [f32; 4],
    depth: Resource,
    motion: Resource,
    // The camera's pose (the V2 description has it; the analytical 3.1
    // generator does not use it).
    camera_position: [f32; 3],
    camera_up: [f32; 3],
    camera_right: [f32; 3],
    camera_forward: [f32; 3],
}

#[repr(C)]
struct Generate {
    header: Header,
    list: *mut c_void,
    color: Resource,
    output: [Resource; 4],
    count: u32,
}

#[repr(C)]
struct ProviderVersion {
    header: Header,
    id: u64,
    name: *const std::ffi::c_char,
}

const _: () = {
    use std::mem::offset_of;

    // These x64 offsets catch reordered fields even when the size is unchanged.
    assert!(size_of::<Resource>() == 48);
    assert!(offset_of!(Resource, description) == 8);
    assert!(offset_of!(Resource, state) == 40);
    assert!(size_of::<Versions>() == 56);
    assert!(offset_of!(Versions, count) == 32);
    assert!(offset_of!(Versions, ids) == 40);
    assert!(offset_of!(Versions, names) == 48);
    assert!(size_of::<ProviderOverride>() == 24);
    assert!(offset_of!(ProviderOverride, id) == 16);
    assert!(size_of::<SwapchainDesc>() == 64);
    assert!(offset_of!(SwapchainDesc, output) == 16);
    assert!(offset_of!(SwapchainDesc, desc) == 32);
    assert!(offset_of!(SwapchainDesc, queue) == 56);
    assert!(size_of::<Create>() == 40);
    assert!(offset_of!(Create, display) == 20);
    assert!(offset_of!(Create, max_render) == 28);
    assert!(size_of::<Configure>() == 144);
    assert!(offset_of!(Configure, generate_callback) == 40);
    assert!(offset_of!(Configure, generate_user) == 48);
    assert!(offset_of!(Configure, enabled) == 56);
    assert!(offset_of!(Configure, id) == 136);
    assert!(size_of::<Prepare>() == 232);
    assert!(offset_of!(Prepare, render) == 40);
    assert!(offset_of!(Prepare, jitter) == 48);
    assert!(offset_of!(Prepare, scale) == 56);
    assert!(offset_of!(Prepare, depth) == 88);
    assert!(offset_of!(Prepare, motion) == 136);
    assert!(offset_of!(Generate, color) == 24);
    assert!(offset_of!(Generate, output) == 72);
    assert!(offset_of!(Generate, count) == 264);
};

type CreateFn = unsafe extern "C" fn(*mut *mut c_void, *mut Header, *const c_void) -> u32;
type DestroyFn = unsafe extern "C" fn(*mut *mut c_void, *const c_void) -> u32;
type CallFn = unsafe extern "C" fn(*mut *mut c_void, *mut Header) -> u32;

struct Api {
    _library: crate::external::Library,
    create: CreateFn,
    destroy: DestroyFn,
    configure: CallFn,
    query: CallFn,
    dispatch: CallFn,
    providers: Providers,
}

#[derive(Clone, Copy)]
struct Providers {
    generator: u64,
    swapchain: u64,
}

static API: OnceLock<Api> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Whether frame generation was asked for: `VICTORY_FIDELITYFX_FRAMEGEN=1`
/// with `VICTORY_FSR_PC=1` (its inputs come from the PC upscaler), read once.
pub(crate) fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let one = |name: &str| std::env::var(name).is_ok_and(|v| v.trim() == "1");
        one("VICTORY_FIDELITYFX_FRAMEGEN") && one("VICTORY_FSR_PC")
    })
}

/// Whether frame generation is doubling frames on the presenter right now.
pub(crate) fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// (Local, 2026-11-30) Whether a present with frame generation is sent ahead
/// as a plain present is (`Host::present_planes`, with the relay's
/// `late_free_present`), not waited for with everything before it
/// (`VICTORY_FRAMEGEN_AHEAD=1`; off unless `1`, read once).
pub(crate) fn ahead() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_FRAMEGEN_AHEAD").is_ok_and(|v| v.trim() == "1"))
}

/// (Local, 2026-11-30) The sync interval of a present with a generated frame
/// before it that does not tear (`VICTORY_FRAMEGEN_INTERVAL=0`: 0; 1 unless
/// `0`, read once). The proxy's own thread presents both frames with it: at
/// 1 each waits for a refresh; at 0 they go at once, with
/// `DXGI_PRESENT_ALLOW_TEARING` where the system offers it (logged with the
/// proxy), else plainly, and a window the compositor shows then keeps the
/// newer of two frames that come within one refresh.
pub(crate) fn interval() -> u32 {
    static INTERVAL: OnceLock<u32> = OnceLock::new();
    *INTERVAL.get_or_init(|| u32::from(std::env::var("VICTORY_FRAMEGEN_INTERVAL").map_or(true, |v| v.trim() != "0")))
}

/// Presents through the proxy since the start: sent ahead, waited for with
/// everything before them (read now).
static PATHS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Since the frame-rate line before: microseconds waiting for presents' lists
/// (read now) and how many; microseconds in the proxy's Present, how many,
/// and the longest.
static TIMES: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// The colour without the interface: slots made since the start, in flight
/// at the last frame, the most in flight seen, settles of every flight for a
/// free slot, frames without a slot.
static HUDLESS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// Frames whose inputs are held ([`Held`]) now and the most seen.
static HELD: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Times generation stuck at one frame a present was switched off and on.
static REARMS: AtomicU64 = AtomicU64::new(0);

/// A present through the proxy goes ahead (`true`) or is waited for.
pub(crate) fn sent(ahead: bool) {
    PATHS[usize::from(!ahead)].fetch_add(1, Ordering::Relaxed);
}

/// A present's list (read now) was waited for that long.
pub(crate) fn waited(took: std::time::Duration) {
    TIMES[0].fetch_add(took.as_micros() as u64, Ordering::Relaxed);
    TIMES[1].fetch_add(1, Ordering::Relaxed);
}

/// The proxy's Present took that long.
pub(crate) fn present_took(took: std::time::Duration) {
    let us = took.as_micros() as u64;
    TIMES[2].fetch_add(us, Ordering::Relaxed);
    TIMES[3].fetch_add(1, Ordering::Relaxed);
    TIMES[4].fetch_max(us, Ordering::Relaxed);
}

/// Whether the system lets presents tear (`DXGI_FEATURE_PRESENT_ALLOW_TEARING`):
/// the proxy then presents with interval 0 and that flag.
fn system_tears(factory: &IDXGIFactory2) -> bool {
    let Ok(factory) = factory.cast::<IDXGIFactory5>() else { return false };
    let mut allowed = windows::core::BOOL(0);
    // SAFETY: a BOOL-sized answer for this feature.
    let answered = unsafe {
        factory.CheckFeatureSupport(DXGI_FEATURE_PRESENT_ALLOW_TEARING, (&raw mut allowed).cast(), size_of_val(&allowed) as u32)
    };
    answered.is_ok() && allowed.as_bool()
}

/// Since the start: presents through the proxy, those with an upscale's
/// inputs prepared, frames the generator was asked to make (its callback's
/// count), presents the proxy made (`GetLastPresentCount`, generated ones
/// with ours), presents without inputs.
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
const PRESENTED: usize = 0;
const PREPARED: usize = 1;
const GENERATED: usize = 2;
const SHOWN: usize = 3;
const NO_INPUTS: usize = 4;
/// Failures since the start, by kind ([`FAILURES`]).
static FAILED: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
const FAILURES: [&str; 6] = ["configure", "prepare", "generate", "present", "generator", "hudless"];
/// The proxy's own frame statistics, read now and then: `PresentCount`
/// and `PresentRefreshCount` (0, 0: not read or refused), and the code of
/// the last refusal.
static STATISTICS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A failure of `kind` (an index of [`FAILURES`]): counted, the first of
/// each kind said at WARN.
fn failed(kind: usize, code: u32, what: &str) {
    if FAILED[kind].fetch_add(1, Ordering::Relaxed) == 0 {
        tracing::warn!(code, kind = FAILURES[kind], "FidelityFX frame generation: {what} (said once; counted on the frame-rate line)");
    }
}

/// A provider for an effect. A null device enumerates the SDK's built-in
/// providers. The actual DX12 device also exposes its driver providers.
fn find_provider(query: CallFn, effect: u64, device: *mut c_void, version: &[u8]) -> Option<u64> {
    let mut count = 0;
    let mut versions = Versions {
        header: header(GET_VERSIONS),
        effect,
        device,
        count: &mut count,
        ids: null_mut(),
        names: null_mut(),
    };
    // SAFETY: a null context requests version enumeration. The descriptor
    // and its count remain live for both calls.
    if unsafe { query(null_mut(), &mut versions.header) } != OK || !(1..=64).contains(&count) {
        return None;
    }
    let mut ids = vec![0; count as usize];
    let mut names = vec![null(); count as usize];
    versions.ids = ids.as_mut_ptr();
    versions.names = names.as_mut_ptr();
    // SAFETY: both arrays have the capacity in the count slot.
    if unsafe { query(null_mut(), &mut versions.header) } != OK {
        return None;
    }
    ids.into_iter().zip(names).take(count as usize).find_map(|(id, name)| {
        if id == 0 || name.is_null() {
            return None;
        }
        // SAFETY: the API returns static NUL-terminated version names.
        let name = unsafe { CStr::from_ptr(name) }.to_bytes();
        let matches = if version.ends_with(b".") { name.starts_with(version) } else { name == version };
        matches.then_some(id)
    })
}

/// Loads AMD's frame generation from `dir` (the FidelityFX SDK's
/// `signedbin`, as for the upscaler; only with a valid AMD signature); its
/// presence turns frame generation on. The DLL's path, or why it did not
/// load.
pub(crate) fn load(dir: &Path) -> Result<String, String> {
    if API.get().is_some() {
        return Ok(String::from("(loaded before)"));
    }
    let library = crate::external::load_signed(dir, DLL)?;
    let find = |name: &CStr| library.proc(name).ok_or_else(|| format!("{DLL} has no {}", name.to_string_lossy()));
    // SAFETY: the API's query export, with its signature.
    let query = unsafe { std::mem::transmute::<*const c_void, CallFn>(find(c"ffxQuery")?) };
    let providers = Providers {
        generator: find_provider(query, CREATE, null_mut(), b"3.").ok_or("no built-in Frame Generation 3 provider")?,
        swapchain: find_provider(query, SWAPCHAIN_CREATE, null_mut(), b"3.")
            .ok_or("no built-in Frame Generation 3 swap chain provider")?,
    };
    // SAFETY: the API's exports, with their signatures.
    let (create, destroy, configure, dispatch) = unsafe {
        (
            std::mem::transmute::<*const c_void, CreateFn>(find(c"ffxCreateContext")?),
            std::mem::transmute::<*const c_void, DestroyFn>(find(c"ffxDestroyContext")?),
            std::mem::transmute::<*const c_void, CallFn>(find(c"ffxConfigure")?),
            std::mem::transmute::<*const c_void, CallFn>(find(c"ffxDispatch")?),
        )
    };
    let path = library.path().display().to_string();
    let _ = API.set(Api { _library: library, create, destroy, configure, query, dispatch, providers });
    Ok(path)
}

fn api() -> Option<&'static Api> {
    API.get()
}

/// Whether frame generation is on (its DLL loaded).
pub(crate) fn enabled() -> bool {
    API.get().is_some()
}

/// What frame generation needs of an upscaled frame (see
/// `external::FrameInputs`), with the host copies of its depth and motion
/// vectors, which it holds.
#[derive(Clone)]
pub(crate) struct Inputs {
    pub(crate) depth: Arc<HostTexture>,
    pub(crate) motion: Arc<HostTexture>,
    pub(crate) frame: crate::external::FrameInputs,
}

// SAFETY: D3D12 resources are free-threaded; the rest is plain data.
unsafe impl Send for Inputs {}
// SAFETY: as above.
unsafe impl Sync for Inputs {}

static SUBMITTED: Mutex<Option<Inputs>> = Mutex::new(None);

/// At an upscale recorded into `list`: its inputs feed the next present
/// once the list is submitted (the present runs after it on the queue).
pub(crate) fn record(list: &HostList, inputs: Inputs) {
    list.defer_host(move || {
        *SUBMITTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(inputs.clone());
    });
}

/// Whether an upscale's inputs wait for the next present.
pub(crate) fn pending() -> bool {
    SUBMITTED.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

fn take_inputs() -> Option<Inputs> {
    SUBMITTED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

struct Context {
    api: &'static Api,
    handle: *mut c_void,
}

// SAFETY: the presenter's mutex serializes every use, including the
// callbacks the proxy makes during Present.
unsafe impl Send for Context {}

impl Context {
    fn create(api: &'static Api, desc: &mut Header) -> Result<Self, u32> {
        let mut ctx = Self { api, handle: null_mut() };
        // SAFETY: the typed chain and the handle slot live through the call.
        let code = unsafe { (api.create)(&mut ctx.handle, desc, null()) };
        if code == OK && !ctx.handle.is_null() { Ok(ctx) } else { Err(code) }
    }

    fn configure(&self, desc: &mut Configure) -> u32 {
        // SAFETY: our context and the matching description.
        unsafe { (self.api.configure)(&mut { self.handle }, &mut desc.header) }
    }

    fn dispatch(&self, desc: &mut Header) -> u32 {
        // SAFETY: our context and the matching description.
        unsafe { (self.api.dispatch)(&mut { self.handle }, desc) }
    }

    fn provider(&self) -> String {
        let mut q = ProviderVersion { header: header(PROVIDER_VERSION), id: 0, name: null() };
        // SAFETY: a provider query on our context.
        let code = unsafe { (self.api.query)(&mut { self.handle }, &mut q.header) };
        if code != OK || q.name.is_null() {
            return String::new();
        }
        // SAFETY: a NUL-terminated name the DLL keeps.
        unsafe { CStr::from_ptr(q.name) }.to_string_lossy().into_owned()
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: owned, and no present is in flight when it is released.
        unsafe { (self.api.destroy)(&mut self.handle, null()) };
    }
}

struct Generator {
    context: Context,
    generated: AtomicU64,
    error: AtomicU32,
}

/// The proxy's call during Present: generate the frames.
unsafe extern "C" fn generate(desc: *mut Generate, user: *mut c_void) -> u32 {
    // SAFETY: the configured callback gets our boxed generator and a live
    // dispatch description the SDK owns.
    let g = unsafe { &*user.cast::<Generator>() };
    // SAFETY: as above.
    let code = unsafe { (g.context.api.dispatch)(&mut { g.context.handle }, desc.cast()) };
    if code == OK {
        // SAFETY: the description is live for this call; the SDK may update
        // the generated-frame count in it.
        let count = unsafe { std::ptr::addr_of!((*desc).count).read() };
        g.generated.fetch_add(u64::from(count), Ordering::Relaxed);
        COUNTS[GENERATED].fetch_add(u64::from(count), Ordering::Relaxed);
    } else {
        g.error.store(code, Ordering::Relaxed);
    }
    code
}

/// Whether the colour without the interface is handed to the generator
/// (`VICTORY_FRAMEGEN_HUDLESS=0`: not, for comparisons).
fn hudless_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_FRAMEGEN_HUDLESS").is_none_or(|v| v != "0"))
}

/// The colour without the interface: textures made at first (one per present
/// that may be in flight when they are waited for), and the most
/// ([`HudlessSlot`]; 8 MB each at 1920x1080).
const HUDLESS_FIRST: usize = 3;
const HUDLESS_MOST: usize = 8;

/// Not yet known: the frame's Present has not returned.
const PENDING: u64 = u64::MAX;

/// A texture of the pool for the colour without the interface. Our present
/// list writes it; the proxy's generation dispatch, which its Present sends
/// behind that list, reads it. It is written again only once a submission
/// begun after that Present returned has finished ([`free_slot`]), so a slot
/// is never shared by two frames in flight, however late the lists run.
struct HudlessSlot {
    texture: ID3D12Resource,
    state: D3D12_RESOURCE_STATES,
    /// `None`: free. `Some(n)`: in flight until a submission numbered above
    /// `n` has finished ([`PENDING`] until its Present returns).
    busy: Option<u64>,
}

/// The slot to take with every submission up to `finished` done: a free one,
/// the one given back longest ago (so the newest is left alone longest);
/// `None` if every slot is in flight.
fn free_slot(busy: impl Iterator<Item = Option<u64>>, finished: u64) -> Option<usize> {
    busy.enumerate().filter(|(_, b)| b.is_none_or(|n| n < finished)).min_by_key(|(_, b)| b.unwrap_or(0)).map(|(i, _)| i)
}

/// How many of the slots are in flight with every submission up to `finished` done.
fn in_flight(busy: impl Iterator<Item = Option<u64>>, finished: u64) -> usize {
    busy.filter(|b| b.is_some_and(|n| n >= finished)).count()
}

/// A frame's inputs, held as its slot is ([`HudlessSlot::busy`]) beside the
/// list's own hold (until its reset).
struct Held {
    until: u64,
    _inputs: Inputs,
}

/// The watch on generation stuck at one frame a present (from
/// trustno1-coder/VIctory-NVIDIA 2f4cafce, for DLSS-G there; ours counts the
/// proxy's presents, `GetLastPresentCount`): our presents with generation
/// asked and the window in front, the proxy's presents over them, and the
/// switches in a row that did not bring generated frames back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stuck {
    ours: u32,
    shown: u32,
    tries: u32,
}

/// Switches in a row that do not bring generated frames back before the
/// watch waits for generated frames to come back by themselves (a window
/// without focus shows one frame a present however often it is switched).
const REARM_TRIES: u32 = 3;

/// `VICTORY_FRAMEGEN_REARM=<presents>`: our presents in a row, with
/// generation asked and the window in front, over which the proxy showing
/// about one frame each switches generation off and on (90 unless set; 0:
/// never).
fn rearm_after() -> u32 {
    static AFTER: OnceLock<u32> = OnceLock::new();
    *AFTER.get_or_init(|| std::env::var("VICTORY_FRAMEGEN_REARM").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(90))
}

/// One present for the watch: `watched` (generation asked, the window in
/// front), `shown` the proxy's presents since our last one, `limit` the
/// window. The watch after it, and whether to switch generation off and on.
/// A window of presents is stuck when the proxy showed no more than about
/// one frame for each of ours (a tenth more for its thread's lag); one that
/// is not starts the switches again.
fn stuck_step(was: Stuck, watched: bool, shown: u32, limit: u32) -> (Stuck, bool) {
    if limit == 0 || !watched {
        return (Stuck { ours: 0, shown: 0, ..was }, false);
    }
    let (ours, shown) = (was.ours + 1, was.shown.saturating_add(shown));
    if ours < limit {
        return (Stuck { ours, shown, ..was }, false);
    }
    if u64::from(shown) * 10 > u64::from(ours) * 11 {
        return (Stuck::default(), false);
    }
    if was.tries >= REARM_TRIES {
        return (Stuck { tries: was.tries, ..Stuck::default() }, false);
    }
    (Stuck { tries: was.tries + 1, ..Stuck::default() }, true)
}

/// Frame generation for one presenter: the proxy swap chain's context and
/// the generator for the current sizes.
pub(crate) struct Presentation {
    api: &'static Api,
    generator_provider: u64,
    // (Dropped in this order: the generator, our reference to the proxy
    // swap chain, then the proxy's context.)
    generator: Option<Box<Generator>>,
    /// The proxy swap chain as the SDK gave it, which its configuration
    /// names.
    proxy_chain: IDXGISwapChain4,
    proxy: Context,
    key: Option<([u32; 2], [u32; 2], u32)>,
    armed: bool,
    next_id: u64,
    continuous: u64,
    last_frame: u64,
    base_presents: u32,
    /// The proxy's present count at the last present, for [`COUNTS`].
    last_presents: u32,
    logged: bool,
    hudless_ring: Vec<HudlessSlot>,
    hudless_size: [u32; 2],
    /// The slot this frame's colour went into, until its Present returns.
    hudless_slot: Option<usize>,
    hudless_disabled: bool,
    /// Inputs of frames in flight, oldest first.
    held: VecDeque<Held>,
    /// The window presented to (the watch only counts while it is in front).
    hwnd: HWND,
    stuck: Stuck,
}

impl Drop for Presentation {
    fn drop(&mut self) {
        for slot in self.hudless_ring.drain(..) {
            crate::host::retire_resource(slot.texture);
        }
    }
}

impl Presentation {
    /// The proxy swap chain for `hwnd` and its frame generation, in place
    /// of the plain one; `None` when off, for another format, or if the
    /// proxy is refused (the presenter makes a plain one).
    pub(crate) fn create(
        factory: &IDXGIFactory2,
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        hwnd: HWND,
        desc: &DXGI_SWAP_CHAIN_DESC1,
    ) -> Option<(IDXGISwapChain3, Self)> {
        let api = api()?;
        let _ = device;
        if desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM {
            tracing::warn!(
                format = desc.Format.0,
                "FidelityFX frame generation: only an RGBA8 swap chain; presenting without it"
            );
            return None;
        }
        let providers = api.providers;
        let mut version = Version { header: header(SWAPCHAIN_VERSION), version: 4 << 22 };
        let mut provider = ProviderOverride {
            header: Header { kind: OVERRIDE_VERSION, next: &mut version.header },
            id: providers.swapchain,
        };
        let mut output = null_mut();
        let mut args = SwapchainDesc {
            header: Header { kind: SWAPCHAIN_CREATE, next: &mut provider.header },
            output: &mut output,
            hwnd,
            desc,
            fullscreen_desc: null(),
            factory: factory.as_raw(),
            queue: queue.as_raw(),
        };
        let proxy = match Context::create(api, &mut args.header) {
            Ok(proxy) => proxy,
            Err(code) => {
                tracing::warn!(code, flags = desc.Flags, "FidelityFX frame generation: no proxy swap chain");
                return None;
            }
        };
        if output.is_null() {
            tracing::warn!("FidelityFX frame generation: the proxy gave no swap chain");
            return None;
        }
        // SAFETY: the SDK returned an owned IDXGISwapChain4 reference.
        let proxy_chain = unsafe { IDXGISwapChain4::from_raw(output) };
        let swap_chain: IDXGISwapChain3 = proxy_chain.cast().ok()?;
        let proxy_provider = proxy.provider();
        // (Local, 2026-11-30, from trustno1-coder/VIctory-NVIDIA a30a8eca) No
        // Alt+Enter: DXGI's exclusive fullscreen freezes the proxy (Streamline
        // asks the same).
        // SAFETY: the factory the proxy made its swap chain with, and its window.
        if let Err(e) = unsafe { factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER) } {
            tracing::warn!(error = %e, "FidelityFX frame generation: Alt+Enter not turned off for the proxy's window");
        }
        tracing::info!(
            target: "victory_gpu::host",
            provider = proxy_provider,
            width = desc.Width,
            height = desc.Height,
            buffers = desc.BufferCount,
            flags = desc.Flags,
            ahead = ahead(),
            interval = interval(),
            system_tearing = system_tears(factory),
            "FidelityFX frame generation: proxy swap chain (presents sent ahead: VICTORY_FRAMEGEN_AHEAD; the sync interval \
             with a generated frame: VICTORY_FRAMEGEN_INTERVAL; at 0 the proxy tears where the system offers it)"
        );
        Some((
            swap_chain,
            Self {
                api,
                generator_provider: providers.generator,
                proxy,
                generator: None,
                key: None,
                armed: false,
                next_id: 0,
                continuous: 0,
                last_frame: 0,
                base_presents: 0,
                last_presents: 0,
                proxy_chain,
                logged: false,
                hudless_ring: Vec::new(),
                hudless_size: [0, 0],
                hudless_slot: None,
                hudless_disabled: false,
                held: VecDeque::new(),
                hwnd,
                stuck: Stuck::default(),
            },
        ))
    }

    /// The frame whose colour and inputs were taken last has been presented
    /// (or a later one is being recorded): they stay in flight until a
    /// submission begun from now on has finished.
    fn returned(&mut self) {
        let begun = crate::host::submissions().0;
        if let Some(i) = self.hudless_slot.take()
            && let Some(slot) = self.hudless_ring.get_mut(i)
        {
            slot.busy = Some(begun);
        }
        for held in self.held.iter_mut().filter(|h| h.until == PENDING) {
            held.until = begun;
        }
    }

    /// A texture for the pool at `display` size, in the common state.
    fn make_hudless(device: &ID3D12Device, display: [u32; 2]) -> Option<HudlessSlot> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let tex_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(display[0]),
            Height: display[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_NONE,
            ..Default::default()
        };
        let mut res: Option<ID3D12Resource> = None;
        // SAFETY: a plain committed RGBA8 texture on the default heap.
        let made = unsafe {
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &tex_desc, D3D12_RESOURCE_STATE_COMMON, None, &mut res)
        };
        let texture = made.ok().and(res)?;
        HUDLESS[0].fetch_add(1, Ordering::Relaxed);
        Some(HudlessSlot { texture, state: D3D12_RESOURCE_STATE_COMMON, busy: None })
    }

    /// A slot of the pool for this frame's colour: a free one, else a new one
    /// (up to [`HUDLESS_MOST`]), else everything sent is waited for and the
    /// pool looked at again; `None` if still none is free.
    fn take_hudless(&mut self, device: &ID3D12Device, display: [u32; 2]) -> Option<usize> {
        let finished = crate::host::submissions().1;
        // (With the frame that takes one.)
        let flying = in_flight(self.hudless_ring.iter().map(|s| s.busy), finished) as u64 + 1;
        HUDLESS[1].store(flying, Ordering::Relaxed);
        HUDLESS[2].fetch_max(flying, Ordering::Relaxed);
        if let Some(i) = free_slot(self.hudless_ring.iter().map(|s| s.busy), finished) {
            return Some(i);
        }
        if self.hudless_ring.len() < HUDLESS_MOST
            && let Some(slot) = Self::make_hudless(device, display)
        {
            self.hudless_ring.push(slot);
            return Some(self.hudless_ring.len() - 1);
        }
        HUDLESS[3].fetch_add(1, Ordering::Relaxed);
        crate::host::settle_for_present();
        let finished = crate::host::submissions().1;
        let found = free_slot(self.hudless_ring.iter().map(|s| s.busy), finished);
        if found.is_none() {
            HUDLESS[4].fetch_add(1, Ordering::Relaxed);
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                tracing::warn!(
                    slots = HUDLESS_MOST,
                    "FidelityFX frame generation: every texture for the colour without the interface is in flight; a frame \
                     without it (said once; counted on the frame-rate line)"
                )
            });
        }
        found
    }

    /// Copies the scene plane `source` (the colour without the interface
    /// plane and our panel, in `source_state`, which it is left in) into a
    /// ring texture of its own in `NON_PIXEL_SHADER_RESOURCE`, recorded into
    /// `copy`, for the generator. `None` when off, or for a plane that is
    /// not RGBA8 of the display's size (said once).
    pub(crate) fn capture_hudless(
        &mut self,
        device: &ID3D12Device,
        copy: &HostList,
        source: &ID3D12Resource,
        source_state: D3D12_RESOURCE_STATES,
        display: [u32; 2],
    ) -> Option<ID3D12Resource> {
        if self.hudless_disabled || !hudless_enabled() || display[0] == 0 || display[1] == 0 {
            return None;
        }
        // SAFETY: a live source texture.
        let src_desc = unsafe { source.GetDesc() };
        // RGBA8's family (27..=32) at the display's size: one CopyResource.
        if !matches!(src_desc.Format.0, 27..=32) || src_desc.Width as u32 != display[0] || src_desc.Height != display[1] {
            static ONCE: std::sync::Once = std::sync::Once::new();
            // (Not `display` in the macro: tracing's own function of that name.)
            let screen = display;
            ONCE.call_once(|| {
                tracing::warn!(
                    format = src_desc.Format.0,
                    width = src_desc.Width,
                    height = src_desc.Height,
                    ?screen,
                    "FidelityFX frame generation: the scene plane is no RGBA8 texture of the display's size; generating without the colour without the interface"
                )
            });
            return None;
        }
        // (A frame before this one whose present did not come back here.)
        self.returned();
        if self.hudless_ring.is_empty() || self.hudless_size != display {
            for old in self.hudless_ring.drain(..) {
                crate::host::retire_resource(old.texture);
            }
            let mut ring = Vec::with_capacity(HUDLESS_MOST);
            for _ in 0..HUDLESS_FIRST {
                match Self::make_hudless(device, display) {
                    Some(slot) => ring.push(slot),
                    None => {
                        for old in ring {
                            crate::host::retire_resource(old.texture);
                        }
                        failed(5, 0, "the ring for the colour without the interface could not be made; generating without it");
                        self.hudless_disabled = true;
                        return None;
                    }
                }
            }
            self.hudless_ring = ring;
            self.hudless_size = display;
        }
        let slot = self.take_hudless(device, display)?;
        let HudlessSlot { texture: dst, state: dst_state, busy } = &mut self.hudless_ring[slot];
        *busy = Some(PENDING);
        self.hudless_slot = Some(slot);
        let mut pre = Vec::with_capacity(2);
        if source_state != D3D12_RESOURCE_STATE_COPY_SOURCE {
            pre.push(crate::host::transition(source, source_state, D3D12_RESOURCE_STATE_COPY_SOURCE));
        }
        if *dst_state != D3D12_RESOURCE_STATE_COPY_DEST {
            pre.push(crate::host::transition(dst, *dst_state, D3D12_RESOURCE_STATE_COPY_DEST));
        }
        // SAFETY: an open command list and live resources.
        unsafe {
            if !pre.is_empty() {
                copy.list.ResourceBarrier(&pre);
            }
            copy.list.CopyResource(&*dst, source);
            let mut post = Vec::with_capacity(2);
            if source_state != D3D12_RESOURCE_STATE_COPY_SOURCE {
                post.push(crate::host::transition(source, D3D12_RESOURCE_STATE_COPY_SOURCE, source_state));
            }
            post.push(crate::host::transition(dst, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE));
            copy.list.ResourceBarrier(&post);
        }
        *dst_state = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        copy.keep(dst);
        Some(dst.clone())
    }

    /// Frame generation off for the coming presents (another size, or no
    /// upscaled frame): waits for the proxy's queued frames.
    pub(crate) fn disable(&mut self) {
        if !self.armed {
            return;
        }
        if let Some(g) = &self.generator {
            let code = g.context.configure(&mut self.config(false, [0; 2], NO_RESOURCE));
            if code != OK {
                failed(0, code, "not switched off");
            }
        }
        let _ = self.proxy.dispatch(&mut header(SWAPCHAIN_WAIT));
        self.armed = false;
        ACTIVE.store(false, Ordering::Relaxed);
    }

    /// The swap chain's buffers are about to be made again (everything sent
    /// has run): generation is switched off, the proxy's frames waited for,
    /// and the generator goes; the next present with an upscale makes one
    /// for the new size. (As trustno1-coder/VIctory-NVIDIA's `fsr::resizing`.)
    pub(crate) fn resizing(&mut self) {
        if self.retire() {
            tracing::info!(target: "victory_gpu::host", "FidelityFX frame generation: the generator goes with the swap chain's buffers");
        }
        // Every flight was settled first and the proxy's frames waited for:
        // nothing of ours is in flight.
        for slot in &mut self.hudless_ring {
            slot.busy = None;
        }
        self.hudless_slot = None;
        self.held.clear();
        HELD[0].store(0, Ordering::Relaxed);
    }

    /// Generation off, the proxy's presents waited for (and with them the
    /// queue up to our last Present: every list with a prepare of this
    /// generator has run), and the generator goes; the next present with an
    /// upscale makes one again. Whether there was one.
    fn retire(&mut self) -> bool {
        self.disable();
        let _ = self.proxy.dispatch(&mut header(SWAPCHAIN_WAIT));
        self.key = None;
        self.generator.take().is_some()
    }

    fn config(&self, armed: bool, display: [u32; 2], hudless: Resource) -> Configure {
        let generator = self.generator.as_deref().filter(|_| armed);
        Configure {
            header: header(CONFIGURE),
            swapchain: self.proxy_chain.as_raw(),
            present_callback: null(),
            present_user: null_mut(),
            generate_callback: generator.map(|_| generate as Callback),
            generate_user: generator.map_or(null_mut(), |g| std::ptr::from_ref(g).cast_mut().cast()),
            enabled: armed,
            allow_async: false,
            hudless,
            flags: 0,
            only_generated: false,
            rect: [0, 0, display[0] as i32, display[1] as i32],
            id: self.next_id,
        }
    }

    /// Before presenting frame `frame` at `display` size: the generator
    /// configured and given the last submitted upscale's depth and motion
    /// (recorded into `list`, which runs before the present). True if
    /// frames will be generated for this present.
    pub(crate) fn prepare(
        &mut self,
        chain: &IDXGISwapChain3,
        device: &ID3D12Device,
        list: &HostList,
        display: [u32; 2],
        frame: u64,
        hudless: Option<&ID3D12Resource>,
    ) -> bool {
        COUNTS[PRESENTED].fetch_add(1, Ordering::Relaxed);
        // The inputs of frames a submission begun after their Present has
        // finished behind go (any of an earlier frame not yet marked: from now).
        let (begun, finished) = crate::host::submissions();
        for held in self.held.iter_mut().filter(|h| h.until == PENDING) {
            held.until = begun;
        }
        while self.held.front().is_some_and(|h| h.until < finished) {
            self.held.pop_front();
        }
        HELD[0].store(self.held.len() as u64, Ordering::Relaxed);
        let Some(input) = take_inputs().filter(|i| i.frame.render.into_iter().zip(display).all(|(r, d)| r > 0 && r <= d))
        else {
            COUNTS[NO_INPUTS].fetch_add(1, Ordering::Relaxed);
            self.disable();
            return false;
        };
        let flags = input.frame.flags & MOTION_DEPTH_FLAGS;
        // Made for the upscaler's largest render size (within the display):
        // the frame's own may change from frame to frame.
        let largest = [0, 1].map(|i| input.frame.max_render[i].max(input.frame.render[i]).min(display[i]));
        let key = (display, largest, flags);
        if self.key != Some(key) {
            self.renew(chain, device, key);
        }
        let Some(g) = &self.generator else { return false };
        let mut hudless_active = false;
        let hudless_res = match hudless.filter(|_| !self.hudless_disabled) {
            Some(tex) => {
                hudless_active = true;
                Resource {
                    resource: tex.as_raw(),
                    // Texture 2D (2), RGBA8_UNORM (10), width, height, depth 1, 1 level, no flags, read only (0).
                    description: [2, RGBA8_UNORM, display[0], display[1], 1, 1, 0, 0],
                    state: FFX_COMPUTE_READ,
                }
            }
            None => NO_RESOURCE,
        };
        let mut code = g.context.configure(&mut self.config(true, display, hudless_res));
        if code != OK && hudless_active {
            failed(5, code, "configure with the colour without the interface failed; without it from here on");
            self.hudless_disabled = true;
            hudless_active = false;
            code = g.context.configure(&mut self.config(true, display, NO_RESOURCE));
        }
        if code != OK {
            failed(0, code, "configure failed");
            self.disable();
            return false;
        }
        let reset = input.frame.reset || !self.armed || self.last_frame + 1 != frame;
        // Read by compute in this list, which runs before the present.
        list.settle(&input.depth, HOST_NON_PIXEL_SHADER_RESOURCE);
        list.settle(&input.motion, HOST_NON_PIXEL_SHADER_RESOURCE);
        list.keep(&input.depth.texture);
        list.keep(&input.motion.texture);
        // (Bounded: the list's own hold is the one that must last.)
        if self.held.len() >= 4 * HUDLESS_MOST {
            self.held.pop_front();
        }
        self.held.push_back(Held { until: PENDING, _inputs: input.clone() });
        HELD[0].store(self.held.len() as u64, Ordering::Relaxed);
        HELD[1].fetch_max(self.held.len() as u64, Ordering::Relaxed);
        let mut prepare = Prepare {
            header: header(PREPARE),
            id: self.next_id,
            flags: 0,
            list: list.list.as_raw(),
            render: input.frame.render,
            jitter: input.frame.jitter,
            scale: input.frame.motion_scale,
            time_ms: input.frame.frame_time_ms,
            reset,
            camera: input.frame.camera,
            depth: Resource { resource: input.depth.texture.as_raw(), description: input.frame.depth_desc, state: FFX_COMPUTE_READ },
            motion: Resource {
                resource: input.motion.texture.as_raw(),
                description: input.frame.motion_desc,
                state: FFX_COMPUTE_READ,
            },
            camera_position: [0.0; 3],
            camera_up: [0.0, 1.0, 0.0],
            camera_right: [1.0, 0.0, 0.0],
            camera_forward: [0.0, 0.0, 1.0],
        };
        self.armed = true;
        let code = g.context.dispatch(&mut prepare.header);
        if code != OK {
            failed(1, code, "prepare failed");
            self.disable();
            return false;
        }
        self.last_frame = frame;
        self.next_id += 1;
        self.continuous += u64::from(!reset);
        COUNTS[PREPARED].fetch_add(1, Ordering::Relaxed);
        ACTIVE.store(true, Ordering::Relaxed);
        if self.next_id == 1 || self.next_id == 50 {
            let screen = display;
            tracing::info!(
                target: "victory_gpu::host",
                frame,
                next_id = self.next_id,
                render = ?input.frame.render,
                ?screen,
                hudless = hudless_active,
                jitter = ?input.frame.jitter,
                motion_scale = ?input.frame.motion_scale,
                frame_time_ms = input.frame.frame_time_ms,
                flags = format_args!("{flags:#x}"),
                "FidelityFX frame generation: inputs dispatched"
            );
        }
        true
    }

    /// A new generator for (display, render, flags).
    fn renew(&mut self, chain: &IDXGISwapChain3, device: &ID3D12Device, key: ([u32; 2], [u32; 2], u32)) {
        self.disable();
        self.generator = None;
        self.key = Some(key);
        self.next_id = 0;
        self.continuous = 0;
        self.logged = false;
        let _ = self.proxy.dispatch(&mut header(SWAPCHAIN_WAIT));
        // SAFETY: the proxy swap chain is live; the presenter serializes us.
        self.base_presents = unsafe { chain.GetLastPresentCount() }.unwrap_or(0);
        let (screen, render, flags) = key;
        let mut backend = BackendDx12 { header: header(BACKEND_DX12), device: device.as_raw() };
        let mut version = Version { header: Header { kind: VERSION, next: &mut backend.header }, version: (4 << 22) | 2 };
        let mut provider =
            ProviderOverride { header: Header { kind: OVERRIDE_VERSION, next: &mut version.header }, id: self.generator_provider };
        let mut args = Create {
            header: Header { kind: CREATE, next: &mut provider.header },
            flags,
            display: screen,
            max_render: render,
            format: RGBA8_UNORM,
        };
        match Context::create(self.api, &mut args.header) {
            Ok(context) => {
                let provider = context.provider();
                if provider.starts_with("3.") {
                    tracing::info!(target: "victory_gpu::host", provider, ?screen, ?render, flags, "FidelityFX frame generation: generator for the upscaled frames");
                    self.generator =
                        Some(Box::new(Generator { context, generated: AtomicU64::new(0), error: AtomicU32::new(0) }));
                } else {
                    failed(4, 0, "an unexpected generator provider; off for this size");
                    tracing::warn!(provider, "FidelityFX frame generation: not a 3.x generator");
                }
            }
            Err(code) => failed(4, code, "no generator for this size"),
        }
    }

    /// After presenting frame `frame` (`status`: what the proxy's Present
    /// said): a failed generation or present switches it off; the first
    /// steady stretch is logged with the presents it made.
    pub(crate) fn presented(&mut self, chain: &IDXGISwapChain3, frame: u64, status: windows::core::HRESULT) {
        // Its Present returned: the generation dispatch it sent is on the
        // queue in front of every submission begun from now on.
        self.returned();
        // SAFETY: a live proxy swap chain.
        let presents = unsafe { chain.GetLastPresentCount() }.unwrap_or(self.last_presents);
        let shown = presents.wrapping_sub(self.last_presents);
        COUNTS[SHOWN].fetch_add(u64::from(shown), Ordering::Relaxed);
        self.last_presents = presents;
        // (A present that returns before the watch below breaks its row.)
        let watch = self.stuck;
        self.stuck = Stuck { ours: 0, shown: 0, ..watch };
        if frame % 64 == 0 {
            let mut stats = windows::Win32::Graphics::Dxgi::DXGI_FRAME_STATISTICS::default();
            // SAFETY: a live swap chain and a structure for its answer.
            match unsafe { chain.GetFrameStatistics(&mut stats) } {
                Ok(()) => {
                    STATISTICS[0].store(u64::from(stats.PresentCount), Ordering::Relaxed);
                    STATISTICS[1].store(u64::from(stats.PresentRefreshCount), Ordering::Relaxed);
                }
                Err(e) => STATISTICS[2].store(u64::from(e.code().0 as u32), Ordering::Relaxed),
            }
        }
        if status.is_err() {
            failed(3, status.0 as u32, "a present through the proxy failed; off for that frame");
            self.disable();
            return;
        }
        let Some(g) = &self.generator else { return };
        let error = g.error.swap(OK, Ordering::Relaxed);
        if error != OK {
            failed(2, error, "generating failed; off for that frame");
            self.disable();
            return;
        }
        let generated = g.generated.load(Ordering::Relaxed);
        // (Local, 2026-11-30, after trustno1-coder/VIctory-NVIDIA 2f4cafce)
        // Stuck at one frame a present with generation asked: off and on.
        // SAFETY: a plain query.
        let front = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } == self.hwnd;
        let (after, rearm) = stuck_step(watch, self.armed && front, shown, rearm_after());
        self.stuck = after;
        if after.tries == REARM_TRIES && watch.tries < REARM_TRIES {
            tracing::warn!(
                tries = REARM_TRIES,
                "FidelityFX frame generation: still one frame a present after being switched off and on that many times in a \
                 row; left as it is until generated frames come back"
            );
        }
        if rearm {
            let rearms = REARMS.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::warn!(
                frame,
                presents = rearm_after(),
                rearms,
                generated,
                "FidelityFX frame generation: the proxy showed about one frame a present that long with generation asked \
                 (VICTORY_FRAMEGEN_REARM); switched off, its generator made again at the next present with an upscale"
            );
            self.retire();
            return;
        }
        if !self.logged && self.continuous >= 2 && generated >= 3 {
            let waited = self.proxy.dispatch(&mut header(SWAPCHAIN_WAIT));
            // SAFETY: a live proxy swap chain with completed presents.
            let presents = unsafe { chain.GetLastPresentCount() }.unwrap_or(0).saturating_sub(self.base_presents);
            tracing::info!(
                target: "victory_gpu::host",
                frame,
                rendered = self.next_id,
                continuous = self.continuous,
                generated,
                presents,
                waited,
                "FidelityFX frame generation: generated frames"
            );
            self.logged = true;
        }
    }
}

/// For the frame-rate line (every 5 s, `crate::external::line`): since the
/// start, and per second since the line before.
pub(crate) fn line() {
    if !enabled() {
        if asked() {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::warn!("FidelityFX frame generation was asked for and is not loaded (see above): off"));
        }
        return;
    }
    static LAST: Mutex<Option<(std::time::Instant, [u64; 5])>> = Mutex::new(None);
    let now = std::time::Instant::now();
    let counts = [0, 1, 2, 3, 4].map(|i| COUNTS[i].load(Ordering::Relaxed));
    let rates = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let rates = last.map(|(at, before)| {
            let s = now.duration_since(at).as_secs_f64().max(1e-3);
            [0, 1, 2, 3].map(|i| counts[i].saturating_sub(before[i]) as f64 / s)
        });
        *last = Some((now, counts));
        rates.unwrap_or([0.0; 4])
    };
    let failures: Vec<String> = FAILURES
        .iter()
        .zip(&FAILED)
        .filter_map(|(what, n)| {
            let n = n.load(Ordering::Relaxed);
            (n > 0).then(|| format!("{what} {n}"))
        })
        .collect();
    // (Local, 2026-11-30) The present's path and what it waited for, per
    // present since the line before.
    let [wait_us, waits, present_us, presents, longest] = [0, 1, 2, 3, 4].map(|i| TIMES[i].swap(0, Ordering::Relaxed));
    let per = |us: u64, n: u64| us as f64 / 1e3 / n.max(1) as f64;
    let [slots, flying, most, settles, without] = [0, 1, 2, 3, 4].map(|i| HUDLESS[i].load(Ordering::Relaxed));
    tracing::info!(
        target: "victory_gpu::host",
        "FidelityFX frame generation (VICTORY_FIDELITYFX_FRAMEGEN): since the start {} presents of ours through the proxy, \
         {} with an upscale's inputs, {} without, {} frames generated, {} presents shown by the proxy; per second now: \
         {:.1} ours, {:.1} prepared, {:.1} generated, {:.1} shown; the proxy's frame statistics: present count {}, refresh \
         count {} (last refusal {:#x}); {} now; failures: {}; the present's path: since the start {} sent ahead, {} waited \
         for with everything before them (VICTORY_FRAMEGEN_AHEAD={}), sync interval with a generated frame {} \
         (VICTORY_FRAMEGEN_INTERVAL); per present since the line before {:.1} ms waiting for its list ({} waited), {:.1} ms \
         in the proxy's Present (the longest {:.1}); colour without the interface: {} textures made, {} in flight at the \
         last frame, at most {}, {} settles for a free one, {} frames without one; inputs of {} frames held, at most {}; \
         {} re-arms (VICTORY_FRAMEGEN_REARM={})",
        counts[PRESENTED],
        counts[PREPARED],
        counts[NO_INPUTS],
        counts[GENERATED],
        counts[SHOWN],
        rates[PRESENTED],
        rates[PREPARED],
        rates[GENERATED],
        rates[SHOWN],
        STATISTICS[0].load(Ordering::Relaxed),
        STATISTICS[1].load(Ordering::Relaxed),
        STATISTICS[2].load(Ordering::Relaxed),
        if active() { "generating" } else { "not generating" },
        if failures.is_empty() { String::from("none") } else { failures.join(", ") },
        PATHS[0].load(Ordering::Relaxed),
        PATHS[1].load(Ordering::Relaxed),
        u8::from(ahead()),
        interval(),
        per(wait_us, waits),
        waits,
        per(present_us, presents),
        longest as f64 / 1e3,
        slots,
        flying,
        most,
        settles,
        without,
        HELD[0].load(Ordering::Relaxed),
        HELD[1].load(Ordering::Relaxed),
        REARMS.load(Ordering::Relaxed),
        rearm_after()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_dll_frame_generation_stays_off() {
        let dir = tempfile::tempdir().unwrap();
        match load(dir.path()) {
            Err(why) => {
                assert!(why.contains(DLL), "{why}");
                assert!(!enabled());
            }
            // Another test of this process loaded it from AMD's folder first.
            Ok(_) => assert!(API.get().is_some()),
        }
    }

    #[test]
    fn selects_the_builtin_three_provider_for_each_effect() {
        unsafe extern "C" fn query(ctx: *mut *mut c_void, desc: *mut Header) -> u32 {
            // SAFETY: find_provider passes its live Versions descriptor.
            let versions = unsafe { &mut *desc.cast::<Versions>() };
            if !ctx.is_null() || versions.header.kind != GET_VERSIONS || !versions.device.is_null() {
                return 1;
            }
            let provider_id = match versions.effect {
                CREATE => 31,
                SWAPCHAIN_CREATE => 32,
                _ => return 1,
            };
            // SAFETY: count is live. On the second call both arrays have two entries.
            unsafe {
                if versions.ids.is_null() && versions.names.is_null() {
                    *versions.count = 2;
                } else if *versions.count == 2 && !versions.ids.is_null() && !versions.names.is_null() {
                    *versions.ids = 40;
                    *versions.ids.add(1) = provider_id;
                    *versions.names = c"4.0.2".as_ptr();
                    *versions.names.add(1) = c"3.1.6".as_ptr();
                } else {
                    return 1;
                }
            }
            OK
        }

        assert_eq!(find_provider(query, CREATE, null_mut(), b"3."), Some(31));
        assert_eq!(find_provider(query, SWAPCHAIN_CREATE, null_mut(), b"3."), Some(32));
    }

    /// A window of ours that is never shown, with its message thread.
    fn hidden_window(width: u32, height: u32) -> HWND {
        use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::*;
        use windows::core::w;
        extern "system" fn proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            // SAFETY: the default handling for our window.
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        let (to, from) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: registers a class of ours and makes a window of it,
            // without WS_VISIBLE; then this thread's message loop.
            unsafe {
                let instance = GetModuleHandleW(None).unwrap();
                let class = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(proc),
                    hInstance: instance.into(),
                    lpszClassName: w!("VIctoryFramegenTest"),
                    ..Default::default()
                };
                RegisterClassExW(&class);
                let hwnd = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("VIctoryFramegenTest"),
                    w!("VIctory frame generation test"),
                    WS_OVERLAPPEDWINDOW,
                    0,
                    0,
                    width as i32,
                    height as i32,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                )
                .unwrap();
                to.send(hwnd.0 as usize).unwrap();
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        });
        HWND(from.recv().unwrap() as *mut c_void)
    }

    /// AMD's proxy swap chain on a hidden window of ours, fed as the
    /// presenter feeds it: each frame an "upscale" list hands its depth and
    /// motion vectors over at its submission ([`record`]), then the present
    /// list copies the frame and the colour without the interface and
    /// prepares the generator, and the proxy presents. Frames must have been
    /// generated. Needs a host GPU and `VICTORY_FIDELITYFX_DIR`; skipped
    /// (passes) without it.
    #[test]
    fn the_proxy_generates_frames_on_a_hidden_window() {
        proxy_generates_frames(false);
    }

    /// As above, with presents sent ahead (`VICTORY_FRAMEGEN_AHEAD=1`): each
    /// present's list goes to the queue unwaited, right before the proxy's
    /// Present, and the next frame is recorded while it may still run, as
    /// `Host::execute_own` sends it (the host's own path needs the relay,
    /// which a unit test does not start). The card is waited for only every
    /// fifth frame, so frames are taken faster than they are given back: the
    /// pool of the colour without the interface must grow, a slot be taken
    /// again only once a submission begun after the Present of the frame that
    /// had it has finished, and every frame have one.
    #[test]
    fn the_proxy_generates_frames_with_presents_sent_ahead() {
        proxy_generates_frames(true);
    }

    fn proxy_generates_frames(ahead: bool) {
        // One at a time: both tests hand their inputs over through the one
        // slot the presenter reads (run together in the whole suite, one took
        // the other's: "frame generation was not prepared").
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        use windows::Win32::Graphics::Dxgi::*;
        let Some(dir) = std::env::var_os("VICTORY_FIDELITYFX_DIR") else {
            eprintln!("VICTORY_FIDELITYFX_DIR not set; skipped");
            return;
        };
        let dll = load(Path::new(&dir)).unwrap();
        eprintln!("frame generation from {dll}");
        assert!(enabled());
        let host = crate::host::host().expect("a FidelityFX directory was supplied but no host GPU is available");
        let (width, height, render) = (1280u32, 720u32, [640u32, 360]);
        let hwnd = hidden_window(width, height);
        // SAFETY: plain DXGI and D3D12 object creation and use of objects of
        // this test; every list ran before what it names is dropped.
        unsafe {
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: crate::host::FRAMEGEN_BUFFERS,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                ..Default::default()
            };
            let (chain, mut fg) =
                Presentation::create(&factory, &host.device, host.queue_for_test(), hwnd, &desc).expect("no proxy swap chain");
            let texture = |w: u32, h: u32, format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES| {
                let mut made: Option<ID3D12Resource> = None;
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                            Width: u64::from(w),
                            Height: h,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            Format: format,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Flags: flags,
                            ..Default::default()
                        },
                        state,
                        None,
                        &mut made,
                    )
                    .unwrap();
                made.unwrap()
            };
            let colour = texture(width, height, DXGI_FORMAT_R8G8B8A8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET);
            // Sent ahead, the present lists bypass the host's submission and its
            // prelude: the inputs are made in the state the generator reads.
            let (input_state, input_host_state) = if ahead {
                (D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, HOST_NON_PIXEL_SHADER_RESOURCE)
            } else {
                (D3D12_RESOURCE_STATE_COMMON, 0)
            };
            let depth = HostTexture::for_test(
                texture(render[0], render[1], DXGI_FORMAT_D32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, input_state),
                input_host_state,
            );
            let motion = HostTexture::for_test(
                texture(render[0], render[1], DXGI_FORMAT_R16G16_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, input_state),
                input_host_state,
            );
            let mut lists = Vec::new();
            const FRAMES: u64 = 16;
            let mut generated = 0;
            let prepared_before = COUNTS[PREPARED].load(Ordering::Relaxed);
            // Per slot of the colour: the submission after which it was given back.
            let mut given_back: Vec<Option<u64>> = Vec::new();
            let mut most_flying = 0;
            for frame in 1..=FRAMES {
                let inputs = Inputs {
                    depth: depth.clone(),
                    motion: motion.clone(),
                    frame: crate::external::FrameInputs {
                        render,
                        max_render: render,
                        jitter: [0.0, 0.0],
                        motion_scale: [render[0] as f32, render[1] as f32],
                        frame_time_ms: 33.3,
                        reset: frame == 1,
                        camera: [1000.0, 0.1, 1.0, 1.0],
                        flags: 0x29,
                        depth_desc: [2, 28, render[0], render[1], 1, 1, 0, 4],
                        motion_desc: [2, 18, render[0], render[1], 1, 1, 0, 0],
                    },
                };
                let shade = frame as f32 / FRAMES as f32;
                let list = host.new_list().unwrap();
                if ahead {
                    // The frame's colour, and its inputs handed over as the
                    // upscale's submission does.
                    list.list.ClearRenderTargetView(host.rtv(Some(&colour), None), &[shade, 0.25, 1.0 - shade, 1.0], None);
                    *SUBMITTED.lock().unwrap() = Some(inputs);
                } else {
                    // The upscale: the frame's colour, and its inputs handed over.
                    let up = host.new_list().unwrap();
                    up.list.ClearRenderTargetView(host.rtv(Some(&colour), None), &[shade, 0.25, 1.0 - shade, 1.0], None);
                    record(&up, inputs);
                    up.close();
                    host.execute(&[&up]);
                    lists.push(up);
                }
                assert!(pending(), "frame {frame}: the upscale's inputs were not handed over at its submission");
                // The present, as `Host::present_planes` records it.
                let back: ID3D12Resource = chain.GetBuffer(chain.GetCurrentBackBufferIndex()).unwrap();
                list.list.ResourceBarrier(&[
                    crate::host::transition(&colour, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE),
                    crate::host::transition(&back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST),
                ]);
                list.list.CopyResource(&back, &colour);
                list.list.ResourceBarrier(&[crate::host::transition(&back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT)]);
                let finished = crate::host::submissions().1;
                let hudless = fg.capture_hudless(&host.device, &list, &colour, D3D12_RESOURCE_STATE_COPY_SOURCE, [width, height]);
                assert!(hudless.is_some(), "frame {frame}: no colour without the interface");
                let slot = fg.hudless_slot.expect("the slot of this frame's colour");
                if let Some(Some(back_at)) = given_back.get(slot) {
                    assert!(
                        *back_at < finished,
                        "frame {frame}: slot {slot} taken again before a submission after its frame's Present (above {back_at}) \
                         finished ({finished})"
                    );
                }
                most_flying = most_flying.max(in_flight(fg.hudless_ring.iter().map(|s| s.busy), finished));
                list.list.ResourceBarrier(&[crate::host::transition(&colour, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
                let armed = fg.prepare(&chain, &host.device, &list, [width, height], frame, hudless.as_ref());
                assert!(armed, "frame {frame}: frame generation was not prepared");
                list.close();
                if ahead {
                    host.queue_for_test().ExecuteCommandLists(&[Some(list.list.cast::<ID3D12CommandList>().unwrap())]);
                } else {
                    host.execute(&[&list]);
                }
                drop(back);
                let status = chain.Present(interval(), DXGI_PRESENT(0));
                fg.presented(&chain, frame, status);
                given_back.resize(fg.hudless_ring.len(), None);
                given_back[slot] = fg.hudless_ring[slot].busy;
                assert!(given_back[slot].is_some_and(|n| n != PENDING), "frame {frame}: slot {slot} not given back after its Present");
                eprintln!(
                    "frame {frame}: present {status:?}, generated so far {}, the proxy's present count {}, colour slot {slot} of {} \
                     (back after submission {:?}, finished {finished})",
                    fg.generator.as_ref().map_or(0, |g| g.generated.load(Ordering::Relaxed)),
                    chain.GetLastPresentCount().unwrap_or(0),
                    fg.hudless_ring.len(),
                    given_back[slot]
                );
                lists.push(list);
                if ahead && frame % 5 == 0 {
                    // Now and then the card is waited for (a waited submission
                    // of the host's, behind everything sent).
                    let tick = host.new_list().unwrap();
                    tick.close();
                    host.execute(&[&tick]);
                    lists.push(tick);
                }
            }
            let waited = fg.proxy.dispatch(&mut header(SWAPCHAIN_WAIT));
            if let Some(g) = &fg.generator {
                generated = g.generated.load(Ordering::Relaxed);
            }
            let presents = chain.GetLastPresentCount().unwrap_or(0);
            let mut stats = DXGI_FRAME_STATISTICS::default();
            let statistics = chain.GetFrameStatistics(&mut stats);
            eprintln!(
                "{FRAMES} frames of ours: {generated} generated, the proxy's present count {presents} (waited {waited}); \
                 its frame statistics {statistics:?}: present count {}, refresh count {}; failures {:?}",
                stats.PresentCount,
                stats.PresentRefreshCount,
                FAILED.iter().map(|f| f.load(Ordering::Relaxed)).collect::<Vec<_>>()
            );
            fg.disable();
            crate::host::settle_for_fence();
            // Everything on the queue has run (the lists sent unwaited too).
            let last = host.new_list().unwrap();
            last.close();
            host.execute(&[&last]);
            let slots = fg.hudless_ring.len();
            eprintln!("colour without the interface: {slots} slots, at most {most_flying} in flight at a frame");
            drop(last);
            drop(lists);
            drop(chain);
            drop(fg);
            assert!(generated > 0, "the proxy generated no frames");
            assert_eq!(COUNTS[PREPARED].load(Ordering::Relaxed) - prepared_before, FRAMES);
            if ahead {
                // Five frames between waits: the pool grew past its first three.
                assert!(slots > HUDLESS_FIRST && most_flying >= HUDLESS_FIRST, "{slots} slots, {most_flying} in flight");
            }
        }
    }

    /// Frames taken faster than their flights finish never share a slot:
    /// each frame takes one, its Present returns, and the submissions finish
    /// only every fifth frame, then (after frame 20) not at all, when the
    /// pool stops at its most and a frame goes without.
    #[test]
    fn colour_slots_in_flight_are_never_shared() {
        // A frame whose Present has not returned is never free.
        assert_eq!(free_slot([Some(PENDING)].into_iter(), u64::MAX), None);
        // The one given back longest ago (never used first); a slot is in
        // flight until a submission above its number has finished.
        assert_eq!(free_slot([Some(7), Some(1), Some(3)].into_iter(), 5), Some(1));
        assert_eq!(free_slot([Some(7), None, Some(3)].into_iter(), 5), Some(1));
        assert_eq!(free_slot([Some(7), Some(4), Some(3)].into_iter(), 4), Some(2));
        assert_eq!(free_slot([Some(7), Some(4), Some(3)].into_iter(), 3), None);
        let mut busy: Vec<Option<u64>> = vec![None; HUDLESS_FIRST];
        let (mut begun, mut finished, mut without) = (0u64, 0u64, 0);
        // (frame, slot, given back after) of frames in flight.
        let mut flying: Vec<(u64, usize, u64)> = Vec::new();
        for frame in 1..=40u64 {
            flying.retain(|&(_, _, back)| back >= finished);
            assert_eq!(in_flight(busy.iter().copied(), finished), flying.len());
            let slot = match free_slot(busy.iter().copied(), finished) {
                Some(i) => i,
                None if busy.len() < HUDLESS_MOST => {
                    busy.push(None);
                    busy.len() - 1
                }
                None => {
                    without += 1;
                    continue;
                }
            };
            assert!(
                flying.iter().all(|&(_, s, _)| s != slot),
                "frame {frame} took slot {slot} of a frame in flight: {flying:?}"
            );
            busy[slot] = Some(PENDING);
            assert_ne!(free_slot(busy.iter().copied(), u64::MAX), Some(slot), "a slot whose Present has not returned was free");
            // Its list is sent, its Present returns.
            begun += 1;
            busy[slot] = Some(begun);
            flying.push((frame, slot, begun));
            if frame % 5 == 0 && frame <= 20 {
                begun += 1;
                finished = begun;
            }
            if frame == 20 {
                assert_eq!(busy.len(), 5, "five frames between finishes take five slots");
            }
        }
        // After frame 20: the five given back, three more made, the rest without.
        assert_eq!(busy.len(), HUDLESS_MOST);
        assert_eq!(without, 20 - HUDLESS_MOST);
    }

    /// Generation asked and the window in front, with the proxy showing about
    /// one frame a present for the window of presents: switched off and on
    /// once; about two a present (however unevenly the proxy's thread counts
    /// them) is not stuck and starts the switches again.
    #[test]
    fn generation_showing_one_frame_a_present_too_long_is_switched_again() {
        let mut was = Stuck::default();
        for _ in 0..89 {
            let (next, rearm) = stuck_step(was, true, 1, 90);
            assert!(!rearm);
            was = next;
        }
        assert_eq!(stuck_step(was, true, 1, 90), (Stuck { ours: 0, shown: 0, tries: 1 }, true));
        let mut was = Stuck { tries: 2, ..Stuck::default() };
        for i in 0..90 {
            let (next, rearm) = stuck_step(was, true, [0, 3, 1, 4][i % 4], 90);
            assert!(!rearm);
            was = next;
        }
        assert_eq!(was, Stuck::default());
        // Not asked or not in front, or the watch off: never counted.
        assert_eq!(stuck_step(Stuck { ours: 89, shown: 89, tries: 1 }, false, 1, 90), (Stuck { tries: 1, ..Stuck::default() }, false));
        assert!(!stuck_step(Stuck { ours: 89, shown: 89, tries: 0 }, true, 1, 0).1);
    }

    /// Switches that do not bring generated frames back stop after
    /// [`REARM_TRIES`] in a row, until a window of presents shows them again.
    #[test]
    fn switching_that_does_not_help_stops_until_frames_come_back() {
        let mut was = Stuck::default();
        let mut switches = 0;
        for _ in 0..90 * 10 {
            let (next, rearm) = stuck_step(was, true, 1, 90);
            switches += u32::from(rearm);
            was = next;
        }
        assert_eq!(switches, REARM_TRIES);
        assert_eq!(was.tries, REARM_TRIES);
        for _ in 0..90 {
            was = stuck_step(was, true, 2, 90).0;
        }
        assert_eq!(was.tries, 0);
        let switched = (0..90).any(|_| {
            let (next, rearm) = stuck_step(was, true, 1, 90);
            was = next;
            rearm
        });
        assert!(switched);
    }
}
