//! `amd_fidelityfx_loader_xbox.dll`: AMD FidelityFX's API, served by the
//! host's PC build of the upscaler on the host GPU (`VICTORY_FSR_PC=1`, off
//! unless `1`; the DLLs from `VICTORY_FIDELITYFX_DIR` or a `fidelityfx`
//! folder beside our executable, only with a valid AMD signature). The
//! title's console DLLs (the loader and the upscaler it loads) are then not
//! mapped at all: this module answers for both names, and the title's four
//! imports (`ffxCreateContext`, `ffxDestroyContext`, `ffxDispatch`,
//! `ffxQuery`) are bound here. Without the switch the module is not in the
//! registry and the title's own DLLs run as before.
//!
//! Both builds have the same API (the FidelityFX SDK's, MIT): five functions
//! over chains of descriptions, each starting with a type id and the next
//! one's address; contexts are opaque pointers. The console-specific parts
//! are translated: the backend description names the console device (type
//! 0x0100_0002; on PC type 2 with the host device), the version queries name
//! the console device too, and a dispatch names the title's command list and
//! resources (their host list and host copies, in the states the title
//! gives, see `victory_gpu::external`). The rest passes through unchanged:
//! sizes, flags, jitter, motion-vector scale, camera values, the resource
//! descriptions, the context. Only the upscaler: other effects are refused.
//! With frame generation on (`VICTORY_FIDELITYFX_FRAMEGEN=1`), each upscale
//! hands its depth, motion vectors and constants to it. Its few lines of
//! information have the frame-rate line's target (`victory_gpu::host`), which
//! the launcher's log keeps; its warnings are said once each.
//!
//! (Local port, 2026-11-29, of crossducking/RAZDA4A-XEN `dev` 76b5813,
//! `crates/victory-hle/src/modules/fidelityfx.rs`, GPL-3.0-or-later: its
//! provider choice kept, FSR 4.1.2 where the SDK offers it for the adapter,
//! else the newest FSR 3.1.x; the DLL loaded through
//! `victory_gpu::external::load_signed`; raw host pointers instead of the
//! `windows` crate's types; served dispatches and refusals counted.)
#![allow(non_snake_case)]
// Title code calls these through its import table.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::{HleModule, hle_export};

/// The PC build's upscaler, which has the five functions itself.
const DLL: &str = "amd_fidelityfx_upscaler_dx12.dll";

// Return codes.
const OK: u32 = 0;
const UNKNOWN_TYPE: u32 = 2;
const NO_PROVIDER: u32 = 4;
const PARAMETER: u32 = 6;

// Description types.
const CREATE_UPSCALE: u64 = 0x1_0000;
const DISPATCH_UPSCALE: u64 = 0x1_0001;
const CONSOLE_BACKEND: u64 = 0x100_0002;
const HOST_BACKEND: u64 = 2;
const GET_VERSIONS: u64 = 4;
const OVERRIDE_VERSION: u64 = 5;
const GET_PROVIDER_VERSION: u64 = 6;
const MEMORY_USAGE_WITH_DEVICE: u64 = 0x1_0009;
const GET_RENDER_RESOLUTION: u64 = 0x1_0003;
const DISPLAY_RESOLUTION_MOTION_VECTORS: u32 = 1 << 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct Header {
    kind: u64,
    next: *mut Header,
}

/// An upscaler context: flags, largest render and output sizes, a message
/// callback.
#[repr(C)]
#[derive(Clone, Copy)]
struct CreateUpscale {
    header: Header,
    flags: u32,
    max_render: [u32; 2],
    max_output: [u32; 2],
    message: usize,
}

/// The backend description: a device.
#[repr(C)]
struct Backend {
    header: Header,
    device: *mut c_void,
}

/// A resource, its description (type, format, sizes, mips, flags, usage)
/// and the state it is in.
#[repr(C)]
#[derive(Clone, Copy)]
struct Resource {
    resource: *mut c_void,
    description: [u32; 8],
    state: u32,
}

/// One upscaling: the command list, then colour, depth, motion vectors,
/// exposure, reactive mask, transparency mask and output; then jitter,
/// motion-vector scale, sizes, sharpening, frame time, pre-exposure, reset,
/// camera and flags, which pass through.
#[repr(C)]
#[derive(Clone, Copy)]
struct DispatchUpscale {
    header: Header,
    list: *mut c_void,
    resources: [Resource; 7],
    jitter: [f32; 2],
    motion_scale: [f32; 2],
    render_size: [u32; 2],
    upscale_size: [u32; 2],
    settings: [u32; 10],
}

const _: () = assert!(size_of::<CreateUpscale>() == 0x30);
const _: () = assert!(size_of::<Resource>() == 0x30);
const _: () = assert!(size_of::<DispatchUpscale>() == 0x1b0);

/// The versions a backend offers: count in and out, ids, names.
#[repr(C)]
#[derive(Clone, Copy)]
struct GetVersions {
    header: Header,
    create_kind: u64,
    device: *mut c_void,
    count: *mut u64,
    ids: *mut u64,
    names: *mut *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MemoryUsageWithDevice {
    header: Header,
    device: *mut c_void,
    max_render: [u32; 2],
    max_output: [u32; 2],
    flags: u32,
    usage: *mut c_void,
}

#[repr(C)]
struct ProviderVersion {
    header: Header,
    id: u64,
    name: *const c_char,
}

#[repr(C)]
struct OverrideVersion {
    header: Header,
    id: u64,
}

type Create = unsafe extern "C" fn(*mut *mut c_void, *mut Header, *const c_void) -> u32;
type Destroy = unsafe extern "C" fn(*mut *mut c_void, *const c_void) -> u32;
/// Configure, query and dispatch.
type Call = unsafe extern "C" fn(*mut *mut c_void, *mut Header) -> u32;

struct Host {
    _library: victory_gpu::external::Library,
    create: Create,
    destroy: Destroy,
    configure: Call,
    query: Call,
    dispatch: Call,
    /// The host D3D12 device (the host keeps it for the run).
    device: *mut c_void,
    provider_id: u64,
    /// The provider's version as the SDK names it (`4.1.2`, `3.1.5`).
    provider_name: String,
}

// SAFETY: D3D12 devices are free-threaded; the rest is code.
unsafe impl Send for Host {}
// SAFETY: as above.
unsafe impl Sync for Host {}

static HOST: OnceLock<Host> = OnceLock::new();

/// Set once the registry of our modules was made (`modules::all`): the
/// module must be chosen before.
pub(crate) static REGISTRY_MADE: AtomicBool = AtomicBool::new(false);

struct Context {
    // Serializes recording and destruction for this particular temporal history.
    live: Mutex<bool>,
    first_dispatch: std::sync::Once,
    // The FFX API requires pointers in the creation descriptor to remain
    // live through destroy, including our replacement backend.
    creation: CreateChain,
}

struct CreateChain {
    description: Box<CreateUpscale>,
    _backend: Box<Backend>,
    _version: Box<OverrideVersion>,
}

// SAFETY: after Create, the boxed descriptors are retained immutably.
// The device is held by the host; the remaining extension pointers belong
// to the title under the FFX context lifetime contract.
unsafe impl Send for CreateChain {}
// SAFETY: as above, no thread mutates the retained descriptors.
unsafe impl Sync for CreateChain {}

static CONTEXTS: Mutex<BTreeMap<usize, Arc<Context>>> = Mutex::new(BTreeMap::new());

fn fits(extent: [u32; 2], maximum: [u32; 2]) -> bool {
    extent[0] != 0 && extent[1] != 0 && extent[0] <= maximum[0] && extent[1] <= maximum[1]
}

fn dispatch_output(render: [u32; 2], output: [u32; 2], max_render: [u32; 2], max_output: [u32; 2]) -> Option<[u32; 2]> {
    let output = if output == [0, 0] { max_output } else { output };
    (fits(render, max_render) && fits(output, max_output) && fits(render, output)).then_some(output)
}

fn minimum_extent(index: usize, flags: u32, render: [u32; 2], output: [u32; 2]) -> [u32; 2] {
    match index {
        6 => output,
        2 if flags & DISPLAY_RESOLUTION_MOTION_VECTORS != 0 => output,
        3 => [1, 1], // Optional exposure texture.
        _ => render,
    }
}

macro_rules! once {
    ($level:ident, $($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::$level!($($arg)*));
    }};
}

/// Whether the PC upscaler is asked for (`VICTORY_FSR_PC=1`).
pub fn asked() -> bool {
    std::env::var("VICTORY_FSR_PC").is_ok_and(|v| v.trim() == "1")
}

/// The folder of AMD's PC DLLs: `VICTORY_FIDELITYFX_DIR`, else `fidelityfx`
/// beside our executable.
pub fn dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("VICTORY_FIDELITYFX_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let beside = std::env::current_exe().ok()?.parent()?.join("fidelityfx");
    beside.is_dir().then_some(beside)
}

/// Selects the PC provider; before the registry of our modules is made (the
/// title's imports are bound against it). The provider's version, or why
/// not. With `VICTORY_FIDELITYFX_FRAMEGEN=1`, frame generation is loaded from
/// the same folder too (its failure is said and leaves it off).
pub fn use_host_dir(dir: &Path) -> Result<String, String> {
    if REGISTRY_MADE.load(Ordering::Acquire) {
        return Err(String::from("too late: the title's imports were bound already"));
    }
    if let Some(host) = HOST.get() {
        return Ok(host.provider_name.clone());
    }
    let (host, version) = load(dir)?;
    HOST.set(host).map_err(|_| String::from("FidelityFX provider already initialized"))?;
    if !is_fsr_4_1_2(&version) {
        tracing::warn!(
            version,
            "FidelityFX: FSR 3.1 in place of FSR 4.1.2, which the SDK does not offer this adapter or VICTORY_FSR_PC_VERSION left out (its picture differs from 4's)"
        );
    }
    tracing::info!(
        target: "victory_gpu::host",
        folder = %dir.display(),
        version,
        "FidelityFX: selected PC upscaler (VICTORY_FSR_PC=1); the title's amd_fidelityfx_loader_xbox.dll and \
         amd_fidelityfx_upscaler_xbox.dll are not loaded, their calls are served by it"
    );
    victory_gpu::external::upscaler_chosen(&version);
    if std::env::var("VICTORY_FIDELITYFX_FRAMEGEN").is_ok_and(|v| v.trim() == "1") {
        match victory_gpu::external::use_frame_generation(dir) {
            Ok(dll) => tracing::info!(target: "victory_gpu::host", dll, "FidelityFX: frame generation on the title's upscaled frames (VICTORY_FIDELITYFX_FRAMEGEN=1)"),
            Err(why) => tracing::warn!("FidelityFX frame generation: {why}; off"),
        }
    }
    Ok(version)
}

/// Whether the host's FidelityFX serves the title's.
pub fn serving() -> bool {
    HOST.get().is_some()
}

fn load(dir: &Path) -> Result<(Host, String), String> {
    let library = victory_gpu::external::load_signed(dir, DLL)?;
    let find = |name: &CStr| library.proc(name).ok_or_else(|| format!("{DLL} has no {}", name.to_string_lossy()));
    let device = victory_gpu::external::host_device().ok_or("there is no host GPU")?;
    // SAFETY: the SDK's ffxQuery export, with its declared signature.
    let query = unsafe { std::mem::transmute::<*const c_void, Call>(find(c"ffxQuery")?) };
    let (provider_id, version) = select_version(query, device)?;
    // SAFETY: the API's exports, with its signatures.
    let (create, destroy, configure, dispatch) = unsafe {
        (
            std::mem::transmute::<*const c_void, Create>(find(c"ffxCreateContext")?),
            std::mem::transmute::<*const c_void, Destroy>(find(c"ffxDestroyContext")?),
            std::mem::transmute::<*const c_void, Call>(find(c"ffxConfigure")?),
            std::mem::transmute::<*const c_void, Call>(find(c"ffxDispatch")?),
        )
    };
    let host = Host {
        _library: library,
        create,
        destroy,
        configure,
        query,
        dispatch,
        device,
        provider_id,
        provider_name: version.clone(),
    };
    Ok((host, version))
}

fn is_fsr_4_1_2(name: &str) -> bool {
    name.strip_prefix("4.1.2").is_some_and(|suffix| !suffix.starts_with(|c: char| c.is_ascii_digit()))
}

/// The SDK supplies the version id to put in the context creation chain.
fn select_version(query_fn: Call, device: *mut c_void) -> Result<(u64, String), String> {
    let mut count = 0u64;
    let mut query = GetVersions {
        header: Header { kind: GET_VERSIONS, next: null_mut() },
        create_kind: CREATE_UPSCALE,
        device,
        count: &mut count,
        ids: null_mut(),
        names: null_mut(),
    };
    // SAFETY: a version query naming the host device.
    let code = unsafe { query_fn(null_mut(), &mut query.header) };
    if code != OK || count == 0 {
        return Err(format!("it offers no upscaler for the host GPU (code {code})"));
    }
    let mut names = vec![null::<c_char>(); count as usize];
    let mut ids = vec![0u64; names.len()];
    query.names = names.as_mut_ptr();
    query.ids = ids.as_mut_ptr();
    // SAFETY: as above, with room for `count` names.
    let code = unsafe { query_fn(null_mut(), &mut query.header) };
    if code != OK {
        return Err(format!("upscaler version names could not be queried (code {code})"));
    }
    let mut offered = Vec::new();
    for (id, name) in ids.into_iter().zip(names).take(count as usize) {
        if !name.is_null() {
            // SAFETY: NUL-terminated name owned by the SDK.
            let name = unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned();
            offered.push((id, name));
        }
    }
    let names: Vec<&str> = offered.iter().map(|(_, n)| n.as_str()).collect();
    tracing::info!(target: "victory_gpu::host", offered = ?names, "FidelityFX: upscaler providers the SDK offers this adapter");
    choose(only_asked(offered, std::env::var("VICTORY_FSR_PC_VERSION").ok().as_deref()))
}

/// (Local) `VICTORY_FSR_PC_VERSION=<prefix>` (unset: all): only the offered
/// providers whose version starts so (`3.1` takes the newest FSR 3.1 where
/// the SDK offers 4.1.2 as well, for comparisons).
fn only_asked(offered: Vec<(u64, String)>, prefix: Option<&str>) -> Vec<(u64, String)> {
    match prefix.map(str::trim).filter(|p| !p.is_empty()) {
        Some(prefix) => offered.into_iter().filter(|(_, name)| name.starts_with(prefix)).collect(),
        None => offered,
    }
}

/// The patch number of an FSR 3.1 provider's name (`3.1.5` → 5); `None` for
/// any other version (`3.10.0`, `2.3.4`, `4.1.2`).
fn fsr_3_1_patch(name: &str) -> Option<u32> {
    let patch = name.strip_prefix("3.1.")?;
    let digits = patch.len() - patch.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    patch[..digits].parse().ok()
}

/// The provider to ask for, of those the SDK offers for the adapter: FSR
/// 4.1.2 where there is one, otherwise the newest FSR 3.1 (which runs on any
/// D3D12 card; AMD offers 4 on few). With neither, what was offered is said.
fn choose(offered: Vec<(u64, String)>) -> Result<(u64, String), String> {
    if let Some(at) = offered.iter().position(|(_, name)| is_fsr_4_1_2(name)) {
        return Ok(offered.into_iter().nth(at).unwrap());
    }
    let newest = offered
        .iter()
        .enumerate()
        .filter_map(|(at, (_, name))| fsr_3_1_patch(name).map(|patch| (patch, at)))
        .max_by_key(|&(patch, _)| patch);
    match newest {
        Some((_, at)) => Ok(offered.into_iter().nth(at).unwrap()),
        None => {
            let names: Vec<&str> = offered.iter().map(|(_, name)| name.as_str()).collect();
            Err(format!(
                "the SDK offers this adapter neither FSR 4.1.2 nor FSR 3.1 (offered: {}); run without VICTORY_FSR_PC",
                if names.is_empty() { "nothing".into() } else { names.join(", ") }
            ))
        }
    }
}

/// Puts the host backend after the title's upscaler description, in place
/// of the console's backend that follows it (where the title puts it);
/// anywhere else the console's is left for the host DLL to ignore, ours
/// coming first.
fn link(upscale: &mut CreateUpscale, backend: &mut Backend) {
    let after = upscale.header.next;
    // SAFETY: the title's chain.
    backend.header.next = match unsafe { after.as_ref() } {
        Some(h) if h.kind == CONSOLE_BACKEND => h.next,
        _ => after,
    };
    backend.header.kind = HOST_BACKEND;
    upscale.header.next = &raw mut backend.header;
}

/// A FidelityFX resource state as the host resource state it means (as the
/// PC backend reads it); `None` for generic read and indirect arguments,
/// which a host texture cannot be in.
fn host_state(state: u32) -> Option<u32> {
    Some(match state {
        0x1 | 0x80 => 0,  // common, present
        0x2 => 0x8,       // unordered access
        0x4 => 0x40,      // compute read
        0x8 => 0x80,      // pixel read
        0xc => 0xc0,      // both
        0x10 => 0x800,    // copy source
        0x20 => 0x400,    // copy destination
        0x100 => 0x4,     // render target
        0x200 => 0x10,    // depth write
        _ => return None, // generic read, indirect arguments
    })
}

extern "C" fn ffxCreateContext(context: *mut *mut c_void, desc: *mut Header, memory: *const c_void) -> u32 {
    let Some(host) = HOST.get() else {
        return NO_PROVIDER;
    };
    if context.is_null() || desc.is_null() {
        return PARAMETER;
    }
    // SAFETY: the title passes a chain of descriptions.
    let kind = unsafe { (*desc).kind };
    if kind != CREATE_UPSCALE {
        once!(
            warn,
            kind = format_args!("{kind:#x}"),
            "FidelityFX: only the upscaler runs on the host; another effect was refused"
        );
        return NO_PROVIDER;
    }
    // SAFETY: an upscaler description, by its type.
    let mut upscale = Box::new(unsafe { desc.cast::<CreateUpscale>().read() });
    let mut backend = Box::new(Backend { header: Header { kind: HOST_BACKEND, next: null_mut() }, device: host.device });
    link(&mut upscale, &mut backend);
    let mut requested =
        Box::new(OverrideVersion { header: Header { kind: OVERRIDE_VERSION, next: backend.header.next }, id: host.provider_id });
    backend.header.next = &raw mut requested.header;
    // SAFETY: a PC chain; the title's later descriptions live for the call.
    let code = unsafe { (host.create)(context, &mut upscale.header, memory) };
    if code != OK {
        tracing::error!(code, render = ?upscale.max_render, output = ?upscale.max_output, flags = format_args!("{:#x}", upscale.flags), "FidelityFX: the host refused the title's upscaler");
        return code;
    }
    let mut version = ProviderVersion { header: Header { kind: GET_PROVIDER_VERSION, next: null_mut() }, id: 0, name: null() };
    // SAFETY: a provider query on the context just made.
    let query_code = unsafe { (host.query)(context, &mut version.header) };
    // SAFETY: a NUL-terminated name the DLL keeps, if any.
    let name = (!version.name.is_null()).then(|| unsafe { CStr::from_ptr(version.name) }.to_string_lossy());
    if query_code != OK || version.id != host.provider_id || name.as_deref() != Some(host.provider_name.as_str()) {
        tracing::warn!(
            query_code,
            provider = name.as_deref().unwrap_or("?"),
            requested = host.provider_name,
            "FidelityFX created a different provider than the one requested"
        );
        // SAFETY: the PC provider just created the context with this allocator.
        unsafe { (host.destroy)(context, memory) };
        return NO_PROVIDER;
    }
    tracing::info!(
        target: "victory_gpu::host",
        provider = name.as_deref().unwrap_or("?"),
        id = format_args!("{:#x}", version.id),
        render = ?upscale.max_render,
        output = ?upscale.max_output,
        flags = format_args!("{:#x}", upscale.flags),
        "FidelityFX: upscaler context on the host"
    );
    CONTEXTS.lock().unwrap_or_else(|e| e.into_inner()).insert(
        // SAFETY: a successful SDK creation wrote an opaque context into this slot.
        unsafe { *context } as usize,
        Arc::new(Context {
            live: Mutex::new(true),
            first_dispatch: std::sync::Once::new(),
            creation: CreateChain { description: upscale, _backend: backend, _version: requested },
        }),
    );
    OK
}

extern "C" fn ffxDestroyContext(context: *mut *mut c_void, memory: *const c_void) -> u32 {
    let Some(host) = HOST.get() else {
        return NO_PROVIDER;
    };
    if context.is_null() {
        return PARAMETER;
    }
    // SAFETY: the title passes its context. Its value is taken before destroy clears it.
    let handle = unsafe { *context } as usize;
    let ctx = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner()).get(&handle).cloned();
    let Some(ctx) = ctx else { return PARAMETER };
    let mut live = ctx.live.lock().unwrap_or_else(|e| e.into_inner());
    if !*live {
        return PARAMETER;
    }
    // The title releases a context after submitting its frames. The host
    // may still be running their lists, even after the title's Execute
    // returned.
    victory_gpu::external::finish_submitted();
    // SAFETY: a context the PC provider made, with the title's allocator.
    let code = unsafe { (host.destroy)(context, memory) };
    tracing::info!(target: "victory_gpu::host", code, "FidelityFX: the title's upscaler context went");
    if code == OK {
        *live = false;
        let mut contexts = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner());
        // A concurrent Create may already have reused the released SDK address.
        if contexts.get(&handle).is_some_and(|current| Arc::ptr_eq(current, &ctx)) {
            contexts.remove(&handle);
        }
    }
    code
}

/// Settings (key-value pairs, debug messages) name nothing console-specific.
extern "C" fn ffxConfigure(context: *mut *mut c_void, desc: *mut Header) -> u32 {
    // SAFETY: the title passes its context and descriptions.
    HOST.get().map_or(NO_PROVIDER, |h| unsafe { (h.configure)(context, desc) })
}

extern "C" fn ffxQuery(context: *mut *mut c_void, desc: *mut Header) -> u32 {
    let Some(host) = HOST.get() else {
        return NO_PROVIDER;
    };
    if desc.is_null() {
        return PARAMETER;
    }
    // SAFETY: the title passes a description.
    let kind = unsafe { (*desc).kind };
    // The host device in place of the console's; the SDK returns values
    // through the title's own output pointers in both requests.
    if kind == GET_VERSIONS {
        // SAFETY: a version query, by its type.
        let mut query = unsafe { *desc.cast::<GetVersions>() };
        query.device = host.device;
        // SAFETY: a PC query on the host device.
        return unsafe { (host.query)(context, &mut query.header) };
    }
    if kind == MEMORY_USAGE_WITH_DEVICE {
        // SAFETY: a memory query, by its type.
        let mut query = unsafe { *desc.cast::<MemoryUsageWithDevice>() };
        query.device = host.device;
        // SAFETY: as above.
        return unsafe { (host.query)(context, &mut query.header) };
    }
    // SAFETY: as above.
    let code = unsafe { (host.query)(context, desc) };
    if kind == GET_RENDER_RESOLUTION && code != OK {
        once!(warn, code, "FidelityFX provider refused the render-resolution query");
    }
    code
}

extern "C" fn ffxDispatch(context: *mut *mut c_void, desc: *mut Header) -> u32 {
    let code = dispatch(context, desc);
    victory_gpu::external::upscaled(code == OK);
    code
}

fn dispatch(context: *mut *mut c_void, desc: *mut Header) -> u32 {
    let Some(host) = HOST.get() else {
        return NO_PROVIDER;
    };
    if desc.is_null() {
        return PARAMETER;
    }
    // SAFETY: the title passes a description.
    let kind = unsafe { (*desc).kind };
    if kind != DISPATCH_UPSCALE {
        once!(
            warn,
            kind = format_args!("{kind:#x}"),
            "FidelityFX: only upscaling runs on the host; a dispatch was refused"
        );
        return UNKNOWN_TYPE;
    }
    // SAFETY: an upscaling, by its type.
    let mut dispatch = unsafe { desc.cast::<DispatchUpscale>().read() };
    if context.is_null() {
        once!(warn, "FidelityFX dispatch arrived without a context");
        return PARAMETER;
    }
    if let Some(index) = [0, 1, 2, 6].into_iter().find(|&i| dispatch.resources[i].resource.is_null()) {
        once!(warn, index, "FidelityFX dispatch is missing a required texture");
        return PARAMETER;
    }
    // SAFETY: the title passes the same opaque context slot as for creation.
    let handle = unsafe { *context } as usize;
    let ctx = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner()).get(&handle).cloned();
    let Some(ctx) = ctx else {
        once!(warn, "FidelityFX dispatch referenced an unregistered context");
        return PARAMETER;
    };
    let live = ctx.live.lock().unwrap_or_else(|e| e.into_inner());
    if !*live {
        return PARAMETER;
    }
    let create = &ctx.creation.description;
    let Some(output_size) = dispatch_output(dispatch.render_size, dispatch.upscale_size, create.max_render, create.max_output)
    else {
        once!(warn, render = ?dispatch.render_size, output = ?dispatch.upscale_size,
            max_render = ?create.max_render, max_output = ?create.max_output,
            "FidelityFX rejected dispatch dimensions outside the context's allocations");
        return PARAMETER;
    };
    let list = dispatch.list.cast_const();
    victory_gpu::external::record(list, |list| record_dispatch(list, host, context, &ctx, &mut dispatch, output_size))
        .unwrap_or_else(|| {
            once!(warn, "FidelityFX could not record to the title command list");
            PARAMETER
        })
}

fn record_dispatch(
    list: &victory_gpu::external::Recording<'_>,
    host: &Host,
    context: *mut *mut c_void,
    ctx: &Context,
    dispatch: &mut DispatchUpscale,
    output_size: [u32; 2],
) -> u32 {
    let output = dispatch.resources[6].resource.cast_const();
    // Depth and motion as the title names them, for frame generation.
    let title = *dispatch;
    let mut formats = [0u32; 7];
    let mut backing_extents = [None; 7];
    for (index, r) in dispatch.resources.iter_mut().enumerate() {
        if r.resource.is_null() {
            continue;
        }
        if index < 6 && list.prepare_input(r.resource.cast_const()).is_none() {
            once!(warn, index, "FidelityFX input could not be prepared on the title command list");
            return PARAMETER;
        }
        let wanted = host_state(r.state);
        let bound = wanted.and_then(|w| list.texture(r.resource.cast_const(), w).filter(|b| b.state == w));
        let Some(bound) = bound else {
            once!(
                warn,
                index,
                state = r.state,
                "FidelityFX: a resource has no host texture in its state; the upscaling did not run"
            );
            return PARAMETER;
        };
        backing_extents[index] = Some((bound.width, bound.height));
        formats[index] = bound.format;
        let needed = minimum_extent(index, ctx.creation.description.flags, dispatch.render_size, output_size);
        if bound.width < u64::from(needed[0]) || bound.height < needed[1] {
            once!(
                warn,
                index,
                ?needed,
                width = bound.width,
                height = bound.height,
                "FidelityFX resource cannot cover the active dispatch rectangle"
            );
            return PARAMETER;
        }
        r.resource = bound.resource;
    }
    once!(info, target: "victory_gpu::host", ?formats, "FidelityFX: first upscaling, host formats of its textures");
    dispatch.list = list.commands();
    // SAFETY: the PC dispatch on host objects. The context is live and locked;
    // the list keeps the textures.
    let code = unsafe { (host.dispatch)(context, &raw mut dispatch.header) };
    if code == OK {
        victory_gpu::external::output_written(output);
        list.frame_generation_inputs(
            title.resources[1].resource.cast_const(),
            title.resources[2].resource.cast_const(),
            frame_inputs(&title, &ctx.creation.description),
        );
        ctx.first_dispatch.call_once(|| {
            tracing::info!(target: "victory_gpu::host", render = ?dispatch.render_size, output = ?output_size, ?backing_extents,
                jitter = ?dispatch.jitter, motion_vector_scale = ?dispatch.motion_scale,
                provider = host.provider_name,
                "FidelityFX: the PC upscaler recorded the title's temporal dispatch");
        });
    } else {
        once!(warn, code, "FidelityFX: the PC provider rejected the title's dispatch");
    }
    code
}

/// What frame generation needs of an upscaling: `settings` in the order of
/// `ffxDispatchDescUpscale` after the sizes (sharpening, sharpness, frame
/// time, pre-exposure, reset, camera near/far/fov/scale, flags), and of its
/// context's creation the flags and the largest render size.
fn frame_inputs(d: &DispatchUpscale, create: &CreateUpscale) -> victory_gpu::external::FrameInputs {
    let f = |i: usize| f32::from_bits(d.settings[i]);
    let flags = create.flags;
    victory_gpu::external::FrameInputs {
        render: d.render_size,
        max_render: create.max_render,
        jitter: d.jitter,
        motion_scale: d.motion_scale,
        frame_time_ms: f(2),
        reset: d.settings[4] & 0xff != 0,
        camera: [f(5), f(6), f(7), f(8)],
        flags,
        depth_desc: d.resources[1].description,
        motion_desc: d.resources[2].description,
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "fidelityfx",
        // The loader the title imports, and the upscaler the console loader
        // would load: neither is mapped while this serves them.
        dlls: &["amd_fidelityfx_loader_xbox.dll", "amd_fidelityfx_upscaler_xbox.dll"],
        exports: vec![
            hle_export!(ffxConfigure),
            hle_export!(ffxCreateContext),
            hle_export!(ffxDestroyContext),
            hle_export!(ffxDispatch),
            hle_export!(ffxQuery),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_logical_rectangles_against_the_current_context() {
        for display in [[1920, 1080], [2560, 1440], [3840, 2160]] {
            for divisor in [1.0_f32, 1.5, 1.7, 2.0, 3.0] {
                let render = display.map(|v| (v as f32 / divisor) as u32);
                assert_eq!(dispatch_output(render, display, render, display), Some(display));
                assert_eq!(dispatch_output(render, [0, 0], render, display), Some(display));
                assert_eq!(minimum_extent(2, 0x29, render, display), render);
                assert_eq!(minimum_extent(2, 0x2b, render, display), display);
                assert_eq!(minimum_extent(6, 0x29, render, display), display);
                assert_eq!(minimum_extent(3, 0x29, render, display), [1, 1]);
            }
        }
        assert_eq!(dispatch_output([0, 720], [0, 0], [1280, 720], [2560, 1440]), None);
        assert_eq!(dispatch_output([1281, 720], [0, 0], [1280, 720], [2560, 1440]), None);
        assert_eq!(dispatch_output([1280, 720], [0, 1440], [1280, 720], [2560, 1440]), None);
        assert_eq!(dispatch_output([1280, 720], [3000, 1440], [1280, 720], [2560, 1440]), None);
        assert_eq!(dispatch_output([1280, 720], [960, 540], [1280, 720], [2560, 1440]), None);
    }

    fn header(kind: u64, next: *mut Header) -> Header {
        Header { kind, next }
    }

    /// The title's chain: upscaler, console backend, version.
    #[test]
    fn the_console_backend_becomes_the_hosts() {
        let mut version = header(0x1_000b, null_mut());
        let mut console = Backend { header: header(CONSOLE_BACKEND, &raw mut version), device: 0x1234 as *mut c_void };
        let mut upscale = CreateUpscale {
            header: header(CREATE_UPSCALE, &raw mut console.header),
            flags: 0x29,
            max_render: [1280, 720],
            max_output: [1920, 1080],
            message: 0,
        };
        let mut backend = Backend { header: header(0, null_mut()), device: 0x5678 as *mut c_void };
        link(&mut upscale, &mut backend);
        assert_eq!(upscale.header.next, &raw mut backend.header);
        assert_eq!(backend.header.kind, HOST_BACKEND);
        assert_eq!(backend.header.next, &raw mut version);
        assert_eq!(backend.device, 0x5678 as *mut c_void);
        // Without a console backend right after it, ours goes in front.
        let mut upscale = CreateUpscale { header: header(CREATE_UPSCALE, &raw mut version), ..upscale };
        link(&mut upscale, &mut backend);
        assert_eq!(backend.header.next, &raw mut version);
    }

    /// Without the PC build the title's own DLL serves its imports.
    #[test]
    fn without_the_dll_the_titles_own_runs() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).err().unwrap().contains(DLL));
        assert!(!serving());
        let symbol = victory_pe::ImportSymbol::Name { hint: 0, name: "ffxCreateContext".into() };
        let resolver = crate::HleResolver::new(crate::HostPolicy::none());
        assert_eq!(resolver.classify("amd_fidelityfx_loader_xbox.dll", &symbol), None);
        assert_eq!(resolver.classify("amd_fidelityfx_upscaler_xbox.dll", &symbol), None);
        // Once the registry is made it is too late to choose the PC one.
        assert!(use_host_dir(dir.path()).unwrap_err().contains("too late"));
    }

    fn offered(names: &[&str]) -> Vec<(u64, String)> {
        names.iter().zip(1..).map(|(name, id)| (id, name.to_string())).collect()
    }

    /// FSR 4.1.2 where the SDK offers it; otherwise the newest 3.1, which
    /// is what a card without FSR 4 is offered; with neither, said so.
    #[test]
    fn the_provider_is_4_1_2_or_else_the_newest_3_1() {
        assert_eq!(choose(offered(&["3.1.5", "4.1.2", "2.3.4"])), Ok((2, "4.1.2".into())));
        assert_eq!(choose(offered(&["4.1.2 (ML)", "3.1.5"])), Ok((1, "4.1.2 (ML)".into())));
        assert_eq!(choose(offered(&["2.3.4", "3.1.4", "3.1.5"])), Ok((3, "3.1.5".into())));
        assert_eq!(choose(offered(&["3.1.10", "3.1.9"])), Ok((1, "3.1.10".into())));
        // Other versions are not taken for either.
        assert_eq!(choose(offered(&["4.1.20", "3.1.5", "3.10.0"])), Ok((2, "3.1.5".into())));
        let none = choose(offered(&["2.3.4", "4.0.3"])).unwrap_err();
        assert!(none.contains("2.3.4, 4.0.3") && none.contains("VICTORY_FSR_PC"), "{none}");
        assert!(choose(Vec::new()).unwrap_err().contains("nothing"));
        assert_eq!(fsr_3_1_patch("3.1.5"), Some(5));
        assert_eq!(fsr_3_1_patch("3.1.5-beta"), Some(5));
        assert_eq!(fsr_3_1_patch("3.1."), None);
        assert_eq!(fsr_3_1_patch("3.10.0"), None);
        assert_eq!(fsr_3_1_patch("4.1.2"), None);
        // What this RX 6900 XT is offered (SDK v2.4.0, 2026-11-29), and the
        // switch that leaves 4.1.2 out.
        let here = || offered(&["4.1.2", "3.1.6", "2.3.4"]);
        assert_eq!(choose(only_asked(here(), None)), Ok((1, "4.1.2".into())));
        assert_eq!(choose(only_asked(here(), Some(""))), Ok((1, "4.1.2".into())));
        assert_eq!(choose(only_asked(here(), Some("3.1"))), Ok((2, "3.1.6".into())));
        assert!(choose(only_asked(here(), Some("5"))).unwrap_err().contains("nothing"));
    }

    #[test]
    fn resource_states_read_as_the_pc_backend_reads_them() {
        assert_eq!(host_state(0xc), Some(0xc0));
        assert_eq!(host_state(0x2), Some(0x8));
        assert_eq!(host_state(0x200), Some(0x10));
        assert_eq!(host_state(0x14), None);
    }
}
