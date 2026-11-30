//! The title's FidelityFX upscaling (`VICTORY_FSR_PC=1`) run through the
//! retail title's descriptions and our console objects on the host GPU, with
//! AMD's PC upscaler, then the upscaled colour read back. With frame
//! generation asked for as well, the upscale's inputs must be waiting for the
//! next present once its list was submitted. Needs a host GPU and
//! `VICTORY_FIDELITYFX_DIR` (AMD's signed DLLs); skipped (passes) without it.
//!
//! (Local port, 2026-11-29, of crossducking/RAZDA4A-XEN 76b5813
//! `crates/victory-hle/tests/fidelityfx.rs`, GPL-3.0-or-later, at the
//! Series S profile's sizes: 1280x720 upscaled to 1920x1080.)
#![cfg(windows)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use victory_gpu::object::{Iid, Object};
use victory_loader::{ImportResolver, Provenance, Resolution};
use victory_pe::ImportSymbol;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{GUID, Interface};

type This = *const Object;

/// A method of one of our console objects, by table offset.
fn slot<F: Copy>(object: This, offset: usize) -> F {
    // SAFETY: our objects start with a pointer to their table, which has
    // the slot.
    unsafe {
        let table = *object.cast::<*const *const ()>();
        std::mem::transmute_copy(&*table.byte_add(offset))
    }
}

fn iid(guid: &GUID) -> Iid {
    // SAFETY: the same 16 bytes.
    unsafe { std::mem::transmute_copy(guid) }
}

/// The console's resource description: the host's.
fn texture(width: u64, height: u32, format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: width,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    }
}

/// The title's descriptions (its layouts, from its code).
#[repr(C)]
struct Header {
    kind: u64,
    next: *mut Header,
}

#[repr(C)]
struct CreateUpscale {
    header: Header,
    flags: u32,
    max_render: [u32; 2],
    max_output: [u32; 2],
    message: usize,
}

#[repr(C)]
struct Device {
    header: Header,
    device: This,
}

#[repr(C)]
struct Version {
    header: Header,
    version: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Resource {
    resource: This,
    description: [u32; 8],
    state: u32,
}

#[repr(C)]
struct DispatchUpscale {
    header: Header,
    list: This,
    resources: [Resource; 7],
    jitter: [f32; 2],
    motion_scale: [f32; 2],
    render: [u32; 2],
    output: [u32; 2],
    sharpen: u32,
    sharpness: f32,
    frame_ms: f32,
    pre_exposure: f32,
    reset: u32,
    near: f32,
    far: f32,
    fov: f32,
    meters: f32,
    flags: u32,
}

#[repr(C)]
struct PhaseCount {
    header: Header,
    render_width: u32,
    output_width: u32,
    count: *mut i32,
}

#[repr(C)]
struct JitterOffset {
    header: Header,
    index: i32,
    phases: i32,
    x: *mut f32,
    y: *mut f32,
}

#[repr(C)]
struct MemoryUsage {
    header: Header,
    usage: *mut [u64; 2],
}

/// The versions query, with the console device as the title passes it.
#[repr(C)]
struct Versions {
    header: Header,
    effect: u64,
    device: This,
    count: *mut u64,
    ids: *mut u64,
    names: *mut *const std::ffi::c_char,
}

fn header(kind: u64) -> Header {
    Header { kind, next: null_mut() }
}

fn half(bits: u16) -> f32 {
    let (sign, exp, frac) = ((bits >> 15) as u32, ((bits >> 10) & 0x1f) as i32, (bits & 0x3ff) as f32);
    let value = match exp {
        0 => frac * 2f32.powi(-24),
        31 => f32::NAN,
        e => (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
    };
    if sign == 1 { -value } else { value }
}

#[test]
fn the_titles_upscaler_runs_on_the_host() {
    let Some(dir) = std::env::var_os("VICTORY_FIDELITYFX_DIR") else {
        eprintln!("VICTORY_FIDELITYFX_DIR not set; skipped");
        return;
    };
    // As a run with both switches asks; the only test of this binary, so
    // nothing reads the environment meanwhile.
    // SAFETY: no other thread of this test binary runs yet.
    unsafe {
        std::env::set_var("VICTORY_FSR_PC", "1");
        std::env::set_var("VICTORY_FIDELITYFX_FRAMEGEN", "1");
    }
    // The debug layer, before anything makes the host device: it checks
    // the states FidelityFX is told against the ones the list tracks.
    // SAFETY: plain calls; the layer may be missing.
    unsafe {
        let mut debug: Option<ID3D12Debug> = None;
        if D3D12GetDebugInterface(&mut debug).is_ok() {
            debug.iter().for_each(|d| d.EnableDebugLayer());
        }
    }
    let chosen = victory_hle::modules::fidelityfx::use_host_dir(std::path::Path::new(&dir)).unwrap();
    eprintln!("the SDK's provider for this adapter: {chosen}");
    assert!(victory_hle::modules::fidelityfx::serving());
    assert!(victory_gpu::external::frame_generation_asked());
    let Some(device_raw) = victory_gpu::external::host_device() else {
        panic!("a FidelityFX directory was supplied but no host GPU is available");
    };
    // SAFETY: the host's device, which it keeps; borrowed here.
    let host = unsafe { ID3D12Device::from_raw_borrowed(&device_raw) }.unwrap().clone();

    // The title's import binding: the four imports, and the console
    // upscaler's name too, are ours.
    let resolver = victory_hle::HleResolver::new(victory_hle::HostPolicy::none());
    let export = |dll: &str, name: &str| {
        let symbol = ImportSymbol::Name { hint: 0, name: name.into() };
        match resolver.resolve(dll, &symbol) {
            Resolution::Found { address, provenance } => {
                assert_eq!(provenance, Provenance::Hle, "{dll}!{name}");
                address
            }
            Resolution::Missing => panic!("{dll}!{name} is not served"),
        }
    };
    for name in ["ffxCreateContext", "ffxDestroyContext", "ffxDispatch", "ffxQuery", "ffxConfigure"] {
        assert_eq!(
            export("amd_fidelityfx_loader_xbox.dll", name),
            export("amd_fidelityfx_upscaler_xbox.dll", name)
        );
    }
    assert!(victory_hle::registry().iter().any(|m| m.serves("amd_fidelityfx_loader_xbox.dll")));
    let loader = "amd_fidelityfx_loader_xbox.dll";
    type Create = extern "C" fn(*mut *mut c_void, *mut Header, *const c_void) -> u32;
    type Destroy = extern "C" fn(*mut *mut c_void, *const c_void) -> u32;
    type Call = extern "C" fn(*mut *mut c_void, *mut Header) -> u32;
    // SAFETY: our exports, with the API's signatures.
    let (create, destroy, query, dispatch) = unsafe {
        (
            std::mem::transmute::<usize, Create>(export(loader, "ffxCreateContext")),
            std::mem::transmute::<usize, Destroy>(export(loader, "ffxDestroyContext")),
            std::mem::transmute::<usize, Call>(export(loader, "ffxQuery")),
            std::mem::transmute::<usize, Call>(export(loader, "ffxDispatch")),
        )
    };

    // The console device and objects, through its table.
    let parameters = [victory_gpu::device::CHECKED_VERSION, 0, 0, 0];
    let mut device = null();
    assert_eq!(victory_gpu::device::create(null(), parameters.as_ptr(), &victory_gpu::device::IID, &mut device), 0);
    type MakeQueue = extern "system" fn(This, *const u32, *const Iid, *mut This) -> i32;
    type MakeAllocator = extern "system" fn(This, u32, *const Iid, *mut This) -> i32;
    type MakeList = extern "system" fn(This, u32, u32, This, This, *const Iid, *mut This) -> i32;
    type MakeTexture = extern "system" fn(
        This,
        *const D3D12_HEAP_PROPERTIES,
        u32,
        *const D3D12_RESOURCE_DESC,
        u32,
        *const c_void,
        *const Iid,
        *mut This,
    ) -> i32;
    let (mut queue, mut allocator, mut list) = (null(), null(), null());
    let queue_desc = [0u32; 4];
    assert_eq!(slot::<MakeQueue>(device, 0x40)(device, queue_desc.as_ptr(), &iid(&ID3D12CommandQueue::IID), &mut queue), 0);
    assert_eq!(slot::<MakeAllocator>(device, 0x48)(device, 0, &iid(&ID3D12CommandAllocator::IID), &mut allocator), 0);
    assert_eq!(
        slot::<MakeList>(device, 0x60)(device, 0, 0, allocator, null(), &iid(&ID3D12GraphicsCommandList::IID), &mut list),
        0
    );
    let make = |desc: D3D12_RESOURCE_DESC| {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut out = null();
        const READ: u32 = 0xc0;
        assert_eq!(
            slot::<MakeTexture>(device, 0xd8)(device, &heap, 0, &desc, READ, null(), &iid(&ID3D12Resource::IID), &mut out),
            0
        );
        out
    };
    // The Series S profile: FidelityFX Quality to 1080p.
    let render = [1280u32, 720];
    let output = [1920u32, 1080];
    let at = |size: [u32; 2], format, flags| make(texture(size[0].into(), size[1], format, flags));
    let target = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    let color = at(render, DXGI_FORMAT_R16G16B16A16_FLOAT, target);
    let depth = at(render, DXGI_FORMAT_D32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
    let motion = at(render, DXGI_FORMAT_R16G16_FLOAT, target);
    let upscaled = at(output, DXGI_FORMAT_R16G16B16A16_FLOAT, target | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);

    // A flat colour in, another colour where the output should be written.
    // SAFETY: plain host objects.
    let targets: ID3D12DescriptorHeap = unsafe {
        host.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: 2,
            ..Default::default()
        })
    }
    .unwrap();
    // SAFETY: as above.
    let (first, step) = unsafe {
        (
            targets.GetCPUDescriptorHandleForHeapStart(),
            host.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize,
        )
    };
    const RENDER_TARGET: u32 = 0x4;
    const COPY_SOURCE: u32 = 0x800;
    let flat = [0.25f32, 0.5, 0.75, 1.0];
    for (i, (resource, value)) in [(color, flat), (upscaled, [0.0, 1.0, 0.0, 1.0])].into_iter().enumerate() {
        let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: first.ptr + i * step };
        victory_gpu::external::record(list.cast(), |l| {
            let bound = l.texture(resource.cast(), RENDER_TARGET).unwrap();
            assert_eq!(bound.state, RENDER_TARGET);
            // SAFETY: our heap, a live texture the list keeps, and an open list.
            unsafe {
                let texture = ID3D12Resource::from_raw_borrowed(&bound.resource).unwrap();
                let raw = l.commands();
                let commands = ID3D12GraphicsCommandList::from_raw_borrowed(&raw).unwrap();
                host.CreateRenderTargetView(texture, None, at);
                commands.ClearRenderTargetView(at, &value, None);
            }
        })
        .unwrap();
    }

    // The title's version query names the console device.
    let mut count = 0u64;
    let mut versions = Versions {
        header: header(4),
        effect: 0x1_0000,
        device,
        count: &mut count,
        ids: null_mut(),
        names: null_mut(),
    };
    assert_eq!(query(null_mut(), &mut versions.header), 0);
    assert!(count > 0, "no upscaler versions offered");
    let mut ids = vec![0u64; count as usize];
    let mut names = vec![null(); count as usize];
    versions.ids = ids.as_mut_ptr();
    versions.names = names.as_mut_ptr();
    assert_eq!(query(null_mut(), &mut versions.header), 0);
    let offered: Vec<String> = names
        .iter()
        .filter(|n| !n.is_null())
        // SAFETY: names the DLL keeps.
        .map(|&n| unsafe { std::ffi::CStr::from_ptr(n) }.to_string_lossy().into_owned())
        .collect();
    eprintln!("upscaler versions the SDK offers this adapter: {offered:?} (ids {ids:x?})");

    // The title's context: HDR, inverted depth, auto exposure; its device;
    // the API version it was built against (4.1.1).
    let mut version = Version { header: header(0x1_000b), version: 0x0100_1001 };
    let mut console = Device { header: Header { kind: 0x100_0002, next: &raw mut version.header }, device };
    let mut upscale = CreateUpscale {
        header: Header { kind: 0x1_0000, next: &raw mut console.header },
        flags: 0x29,
        max_render: render,
        max_output: output,
        message: 0,
    };
    let mut context = null_mut();
    assert_eq!(create(&mut context, &mut upscale.header, null()), 0);
    assert!(!context.is_null());

    #[repr(C)]
    struct RatioQuery {
        header: Header,
        quality: u32,
        ratio: *mut f32,
    }
    let mut ratio = 0.0;
    let mut ratio_query = RatioQuery { header: header(0x1_0002), quality: 0, ratio: &mut ratio };
    assert_eq!(query(&mut context, &mut ratio_query.header), 0);
    assert_eq!(ratio, 1.0);
    ratio_query.quality = 1;
    assert_eq!(query(&mut context, &mut ratio_query.header), 0);
    assert_eq!(ratio, 1.5);

    #[repr(C)]
    struct RenderResolution {
        header: Header,
        display: [u32; 2],
        quality: u32,
        width: *mut u32,
        height: *mut u32,
    }
    let (mut render_width, mut render_height) = (0, 0);
    let mut resolution = RenderResolution {
        header: header(0x1_0003),
        display: output,
        quality: 1,
        width: &mut render_width,
        height: &mut render_height,
    };
    for (mode, expected) in [(1, [1280, 720]), (2, [1129, 635]), (3, [960, 540])] {
        resolution.quality = mode;
        assert_eq!(query(&mut context, &mut resolution.header), 0);
        assert_eq!([render_width, render_height], expected, "quality mode {mode}");
    }

    // Its queries: phase count, the first jitter offset, memory.
    let mut phases = 0;
    let mut count = PhaseCount { header: header(0x1_0004), render_width: render[0], output_width: output[0], count: &mut phases };
    assert_eq!(query(&mut context, &mut count.header), 0);
    assert!(phases > 0, "{phases} phases");
    let (mut x, mut y) = (f32::NAN, f32::NAN);
    let mut offset = JitterOffset { header: header(0x1_0005), index: 0, phases, x: &mut x, y: &mut y };
    assert_eq!(query(&mut context, &mut offset.header), 0);
    assert!(x.abs() <= 0.5 && y.abs() <= 0.5, "jitter {x} {y}");
    let mut usage = [0u64; 2];
    let mut memory = MemoryUsage { header: header(0x1_0008), usage: &mut usage };
    assert_eq!(query(&mut context, &mut memory.header), 0);
    assert!(usage[0] > 0);

    // Its dispatch: its resource descriptions (type, format, size, depth,
    // mips, flags, usage) in the states it gives (read 0xc, written 0x2).
    let described = |resource, format, size: [u32; 2], usage, state| Resource {
        resource,
        description: [2, format, size[0], size[1], 1, 1, 0, usage],
        state,
    };
    let none = Resource { resource: null(), description: [0; 8], state: 0 };
    let mut upscaling = DispatchUpscale {
        header: header(0x1_0001),
        list,
        resources: [
            described(color, 4, render, 0, 0xc),
            described(depth, 28, render, 4, 0xc),
            described(motion, 18, render, 0, 0xc),
            none,
            none,
            none,
            described(upscaled, 4, output, 2, 0x2),
        ],
        jitter: [-x, -y],
        motion_scale: [1.0, 1.0],
        render,
        output,
        sharpen: 0,
        sharpness: 0.0,
        frame_ms: 33.3,
        pre_exposure: 1.0,
        reset: 1,
        // Swapped for inverted depth, as the title passes them.
        near: 1000.0,
        far: 0.1,
        fov: 1.0,
        meters: 0.0,
        flags: 0,
    };
    #[repr(C)]
    struct Provider {
        header: Header,
        id: u64,
        name: *const std::ffi::c_char,
    }
    let mut provider = Provider { header: header(6), id: 0, name: null() };
    assert_eq!(query(&mut context, &mut provider.header), 0);
    // SAFETY: a name the DLL keeps.
    let name = unsafe { std::ffi::CStr::from_ptr(provider.name) }.to_string_lossy().into_owned();
    eprintln!("provider of the title's context: {:#x} {name}", provider.id);
    // FSR 4.1.2 where the SDK offers it for this card, FSR 3.1 otherwise.
    assert!(name.starts_with("4.1.2") || name.starts_with("3.1."), "{name}");
    assert_eq!(name, chosen, "the context's provider is the one chosen");
    // Two frames: the first resets the history.
    assert!(!victory_gpu::external::frame_generation_pending());
    for reset in [1, 0] {
        upscaling.reset = reset;
        assert_eq!(dispatch(&mut context, &mut upscaling.header), 0);
    }

    // Read the output back in the same list, run it as the title would.
    let (pitch, rows) = (u64::from(output[0]).next_multiple_of(32) * 8, u64::from(output[1]));
    // SAFETY: plain creation of a read-back buffer.
    let readback: ID3D12Resource = unsafe {
        let mut buffer = None;
        host.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
            D3D12_HEAP_FLAG_NONE,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: pitch * rows,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            },
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
            &mut buffer,
        )
        .unwrap();
        buffer.unwrap()
    };
    victory_gpu::external::record(list.cast(), |l| {
        let bound = l.texture(upscaled.cast(), COPY_SOURCE).unwrap();
        assert_eq!(bound.state, COPY_SOURCE);
        assert_eq!((bound.width, bound.height), (u64::from(output[0]), output[1]));
        // SAFETY: a texture the list keeps, borrowed.
        let texture = unsafe { ID3D12Resource::from_raw_borrowed(&bound.resource) }.unwrap();
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: borrowed; the location never releases it.
            pResource: unsafe { std::mem::transmute_copy(&readback) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                        Width: output[0],
                        Height: output[1],
                        Depth: 1,
                        RowPitch: pitch as u32,
                    },
                },
            },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        // SAFETY: an open list and live resources.
        unsafe {
            ID3D12GraphicsCommandList::from_raw_borrowed(&l.commands()).unwrap().CopyTextureRegion(&to, 0, 0, 0, &from, None)
        };
    })
    .unwrap();
    slot::<extern "system" fn(This) -> i32>(list, 0x48)(list);
    slot::<extern "system" fn(This, u32, *const This)>(queue, 0x50)(queue, 1, &list);

    let mut fence = null();
    let make_fence = slot::<extern "system" fn(This, u64, u32, *const Iid, *mut This) -> i32>(device, 0x120);
    assert_eq!(make_fence(device, 0, 0, &iid(&ID3D12Fence::IID), &mut fence), 0);
    assert_eq!(slot::<extern "system" fn(This, This, u64) -> i32>(queue, 0x70)(queue, fence, 1), 0);
    let completed = slot::<extern "system" fn(This) -> u64>(fence, 0x40);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while completed(fence) < 1 {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for GPU readback");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    // Frame generation's inputs of the second upscale wait for the next present.
    assert!(
        victory_gpu::external::frame_generation_pending(),
        "the submitted upscale left no inputs for frame generation"
    );

    // SAFETY: the list ran (submissions are waited for).
    let pixels = unsafe {
        let mut mapped = null_mut();
        readback.Map(0, None, Some(&mut mapped)).unwrap();
        std::slice::from_raw_parts(mapped.cast::<u16>(), (pitch * rows / 2) as usize).to_vec()
    };
    // No state the debug layer found wrong (if it is installed).
    if let Ok(messages) = host.cast::<ID3D12InfoQueue>() {
        // SAFETY: plain queries of the stored messages.
        let errors: Vec<String> = unsafe {
            (0..messages.GetNumStoredMessages())
                .filter_map(|i| {
                    let mut size = 0;
                    messages.GetMessage(i, None, &mut size).ok()?;
                    let mut bytes = vec![0u64; size.div_ceil(8)];
                    let message = bytes.as_mut_ptr().cast::<D3D12_MESSAGE>();
                    messages.GetMessage(i, Some(message), &mut size).ok()?;
                    let m = &*message;
                    let text = std::ffi::CStr::from_ptr(m.pDescription.cast()).to_string_lossy();
                    eprintln!("debug layer {}: {text}", m.Severity.0);
                    (m.Severity.0 <= D3D12_MESSAGE_SEVERITY_ERROR.0).then(|| text.into_owned())
                })
                .collect()
        };
        assert!(errors.is_empty(), "debug layer: {errors:#?}");
    }
    // SAFETY: plain query.
    assert!(unsafe { host.GetDeviceRemovedReason() }.is_ok());
    eprintln!("first pixels: {:?}", pixels[..16].iter().map(|&h| half(h)).collect::<Vec<_>>());
    let row = (pitch / 2) as usize;
    for y in 0..output[1] as usize {
        for x in 0..output[0] as usize {
            let pixel = &pixels[y * row + x * 4..][..4];
            for (c, (&channel, &want)) in pixel[..3].iter().zip(&flat).enumerate() {
                let got = half(channel);
                assert!((got - want).abs() < 0.05, "pixel {x},{y} channel {c}: {got}, not {want}");
            }
        }
    }
    eprintln!("all {} upscaled pixels hold the flat colour", output[0] * output[1]);
    assert_eq!(destroy(&mut context, null()), 0);
}
