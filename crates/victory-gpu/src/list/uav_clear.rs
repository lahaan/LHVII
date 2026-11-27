//! (Local, 2026-11-27 evening) `ClearUnorderedAccessViewUint` and
//! `ClearUnorderedAccessViewFloat`, list slots 0x1a8 and 0x1b0 (53 and 54, as
//! on PC after the console's four extra slots): `(GPU handle in the bound
//! heap, CPU handle, resource, values[4], rect count, rects)`.
//!
//! Why: the console build of AMD's FidelityFX upscaler clears some of its
//! resources with them every frame (the depth it reconstructs by atomic
//! maximum) and others when its history is reset. Not run, those kept what
//! earlier frames left: while the camera turned the picture went dark, with a
//! fine grid and ghosts of where it was, and came back over some 40 frames
//! once it stood still.
//!
//! The clear is the host's own, of the view as the host makes it for draws:
//! the CPU handle is a slot of a one-slot heap of this thread's that the card
//! does not see (the host reads it when the call is recorded), the GPU handle a
//! dynamic slot of the view heap bound on the host list
//! (`crate::draw::State::uav_clear_slot`). What the layer notes of a texture or
//! buffer that shaders write through unordered access is noted as for a
//! dispatch (`crate::draw` `readable`): a texture's state and its copy back to
//! the title, a depth texture's colour twin, a buffer's refresh before the list
//! and what is copied back after it. `VICTORY_UAV_CLEAR=0`: the clears are not
//! run, as before.

use super::*;
use crate::descriptor::View;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// Whether the clears run (`VICTORY_UAV_CLEAR=0`: not, as before).
pub(super) fn on() -> bool {
    crate::toggled!("VICTORY_UAV_CLEAR")
}

/// Since the start: clears run of textures, of buffers; clears left out.
static COUNTS: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

thread_local! {
    /// This thread's heap of one view slot the card does not see, for the
    /// clear's CPU handle (made on first use; `None`: the host refused it).
    /// The host reads the slot when the clear is recorded, so one is enough.
    static UNSEEN: std::cell::OnceCell<Option<ID3D12DescriptorHeap>> = const { std::cell::OnceCell::new() };
}

/// A clear left out, for `why`: counted, and each reason said once.
fn left_out(why: &'static str, view: Option<&View>) {
    use std::sync::atomic::Ordering::Relaxed;
    COUNTS[2].fetch_add(1, Relaxed);
    static SAID: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&why) {
        said.push(why);
        tracing::warn!(why, ?view, "a clear of an unordered access view is left out");
    }
}

/// What a view's elements are, for the values of a float clear.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Elements {
    /// Floats, or normalised integers a float converts to.
    Float,
    Uint,
    Sint,
    /// Typeless, unknown, a raw or structured buffer: words.
    Words,
}

/// [`Elements`] of DXGI format `format`.
fn elements(format: u32) -> Elements {
    const UINT: [u32; 13] = [3, 7, 12, 17, 22, 25, 30, 36, 42, 47, 50, 57, 62];
    const SINT: [u32; 10] = [4, 8, 14, 18, 32, 38, 43, 52, 59, 64];
    let family = crate::resource::family(format);
    if UINT.contains(&format) {
        Elements::Uint
    } else if SINT.contains(&format) {
        Elements::Sint
    } else if format == 0 || (family == format && crate::resource::family(format + 1) == format) {
        Elements::Words
    } else {
        Elements::Float
    }
}

/// The format the host's view of `view` has, on host resource `resource`: the
/// title's view format as the host has it; of a texture, the texture's own
/// where the title's is none or typeless (the host's view takes that one).
fn host_format(view: &View, resource: &ID3D12Resource) -> u32 {
    let title = match view {
        View::Unordered(_, _, Some(desc)) => desc[0],
        View::Placed(true, _, desc) => desc[0],
        _ => 0,
    };
    let title = crate::resource::pc_format(title);
    // SAFETY: a live resource.
    let own = unsafe { resource.GetDesc() };
    if own.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER || elements(title) != Elements::Words {
        title
    } else {
        own.Format.0 as u32
    }
}

/// Records the clear on the host list of title list `this`; `values` are four
/// floats if `float`, else four words.
#[allow(clippy::too_many_arguments)] // the method's own arguments
pub(super) fn clear(
    this: This,
    gpu: u64,
    cpu: u64,
    resource: This,
    values: *const [u32; 4],
    float: bool,
    count: u32,
    rects: *const Rect,
) {
    if !on() || values.is_null() {
        return;
    }
    // SAFETY: the title passes four values.
    let values = unsafe { values.read_unaligned() };
    let rects: &[RECT] = if count > 0 && !rects.is_null() {
        // SAFETY: the title passes `count` rectangles, laid out as the host's.
        unsafe { std::slice::from_raw_parts(rects.cast(), count as usize) }
    } else {
        &[]
    };
    with_state(this, |list, state| record(list, state, gpu, cpu, resource, values, float, rects));
}

#[allow(clippy::too_many_arguments)]
fn record(
    list: &crate::host::HostList,
    state: &mut crate::draw::State,
    gpu: u64,
    cpu: u64,
    resource: This,
    values: [u32; 4],
    float: bool,
    rects: &[RECT],
) {
    use std::sync::atomic::Ordering::Relaxed;
    const UNORDERED_ACCESS: u32 = 0x8;
    // The view as the CPU handle holds it; the title's GPU slot is the same
    // view in its shader-visible heap, looked at where the other holds none.
    // (`resource` is the view's own, the title's: the host's clear takes the
    // host resource the host's view is of; it is logged only.)
    let Some(view) = crate::descriptor::view(cpu).or_else(|| crate::descriptor::view(gpu)) else {
        left_out("no view at either handle", None);
        return;
    };
    let texture = match &view {
        View::Unordered(r, _, _) => crate::resource::buffer_bytes(*r as This).is_none().then_some(*r as This),
        // Memory placed by the title: a buffer of it has a host copy
        // (`buffer_copy` below); a texture's unordered access is not mirrored
        // (`crate::descriptor::host` `make`).
        View::Placed(true, placed, _) if placed[0] != 1 => {
            left_out("a texture the title placed itself", Some(&view));
            return;
        }
        View::Placed(true, ..) => None,
        _ => {
            left_out("not an unordered access view", Some(&view));
            return;
        }
    };
    let Some(host) = crate::host::host() else { return };
    // What a dispatch that writes the view does first (`crate::draw`
    // `readable`).
    if let Some(r) = texture {
        let Some(copy) = crate::resource::host_resource(r) else {
            left_out("a texture without a host copy", Some(&view));
            return;
        };
        crate::texture::card_writes(list, r, copy, None);
        list.texture_written(r);
        // A depth texture's unordered access is its colour twin's.
        if !list.twin_use(r, true, true) {
            ensure_state(list, r, UNORDERED_ACCESS);
        }
    }
    let buffer = crate::descriptor::host::buffer_copy(&view);
    if let Some((shadow, address, len)) = &buffer {
        shadow.refresh(list, *address, *len);
    }
    let Some(slot) = state.uav_clear_slot(list, &view) else {
        left_out("no slot of a bound view heap", Some(&view));
        return;
    };
    let recorded = UNSEEN.with(|unseen| {
        let heap = unseen.get_or_init(|| {
            // SAFETY: a plain heap of one slot.
            unsafe {
                host.device
                    .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                        NumDescriptors: 1,
                        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                        NodeMask: 0,
                    })
                    .ok()
            }
        });
        let heap = heap.as_ref().ok_or("no heap for the CPU handle")?;
        // SAFETY: a live heap.
        let at = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
        let made = crate::descriptor::host::make_unseen(&view, at).ok_or("a view the host cannot make")?;
        let format = host_format(&view, &made);
        list.keep(&made);
        #[cfg(feature = "diagnostics")]
        list.note_op(|| format!("clear unordered access view {view:?} format {format} float {float} values {values:x?}"));
        // SAFETY: an open list; the GPU handle is a slot of the bound view
        // heap, the CPU handle one of a heap the card does not see, both of a
        // view of the live resource `made`.
        unsafe {
            // The host takes a float clear of float and normalised views
            // only: of others, the floats as integers, or as their words.
            let floats = values.map(f32::from_bits);
            match (float, elements(format)) {
                (true, Elements::Float) => list.list.ClearUnorderedAccessViewFloat(slot, at, &made, &floats, rects),
                (true, Elements::Uint) => {
                    list.list.ClearUnorderedAccessViewUint(slot, at, &made, &floats.map(|v| v as u32), rects)
                }
                (true, Elements::Sint) => {
                    list.list.ClearUnorderedAccessViewUint(slot, at, &made, &floats.map(|v| v as i32 as u32), rects)
                }
                _ => list.list.ClearUnorderedAccessViewUint(slot, at, &made, &values, rects),
            }
            // What reads or writes the view after the clear waits for it
            // (the title's own barrier may name another resource, or none
            // the host has).
            let barrier = Barrier {
                kind: 2,
                flags: 0,
                first: made.as_raw().cast_const().cast(),
                second: 0,
                last: 0,
            };
            // SAFETY: the same layout (asserted in `barrier`); a borrowed
            // resource pointer, never released through it.
            let barrier = std::mem::transmute::<Barrier, D3D12_RESOURCE_BARRIER>(barrier);
            list.list.ResourceBarrier(&[barrier]);
        }
        Ok::<_, &'static str>(format)
    });
    let format = match recorded {
        Ok(format) => format,
        Err(why) => {
            left_out(why, Some(&view));
            return;
        }
    };
    // What a dispatch that wrote the view notes after it.
    if let Some((shadow, address, len)) = &buffer {
        shadow.gpu_writes(list, *address, *len);
    }
    if texture.is_some() {
        list.twins_written();
    }
    COUNTS[usize::from(texture.is_none())].fetch_add(1, Relaxed);
    let all = COUNTS[0].load(Relaxed) + COUNTS[1].load(Relaxed);
    if all <= 8 {
        tracing::info!(
            ?view,
            format,
            float,
            values = format_args!("{values:x?}"),
            rects = rects.len(),
            buffer = ?buffer.as_ref().map(|(_, a, l)| format!("{a:#x}+{l:#x}")),
            ?resource,
            "an unordered access view cleared (VICTORY_UAV_CLEAR=0: not)"
        );
    }
    if all.is_power_of_two() && all >= 16 {
        tracing::info!(
            "unordered access views cleared since the start (VICTORY_UAV_CLEAR): {} of textures, {} of buffers; {} left out",
            COUNTS[0].load(Relaxed),
            COUNTS[1].load(Relaxed),
            COUNTS[2].load(Relaxed)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{Iid, S_OK, guid, slot};
    use std::sync::atomic::Ordering::Relaxed;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

    const RESOURCE: Iid = guid(0x696442be, 0xa72e, 0x4059, [0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad]);
    const HEAP: Iid = guid(0x8efb471d, 0x616c, 0x4f49, [0x90, 0xf7, 0x12, 0x7b, 0xb7, 0x63, 0xfa, 0x51]);
    const QUEUE: Iid = guid(0x0ec870a6, 0x5d7e, 0x4c22, [0x8c, 0xfc, 0x5b, 0xaa, 0xe0, 0x76, 0x16, 0xed]);
    const ALLOCATOR: Iid = guid(0x6102dee4, 0xaf59, 0x4b09, [0xb9, 0x99, 0xb4, 0x4d, 0x73, 0xf0, 0x9b, 0x24]);
    const LIST: Iid = guid(0x5b160d0f, 0xac1b, 0x4185, [0x8b, 0xa8, 0xb3, 0xae, 0x42, 0xa5, 0xa4, 0x55]);
    const UNORDERED: u32 = 0x8;
    const COPY_SOURCE: u32 = 0x800;

    /// A title resource of `desc` (the console's description has the host's
    /// layout) in a default heap.
    fn resource(desc: &D3D12_RESOURCE_DESC) -> This {
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let null = std::ptr::null();
        let mut out = null;
        let hr = crate::resource::create_committed(
            null,
            (&raw const heap).cast(),
            0,
            std::ptr::from_ref(desc).cast(),
            UNORDERED,
            null.cast(),
            &RESOURCE,
            &mut out,
        );
        assert_eq!(hr, S_OK);
        out
    }

    /// A title descriptor heap of `count` views (shader-visible or not); its
    /// first slot's handle.
    fn heap(count: u32, visible: bool) -> (This, u64) {
        // The description, then an empty placement (`crate::descriptor`).
        let desc = [0u32, count, u32::from(visible), 0, 0, 0, 0, 0];
        let mut out = std::ptr::null();
        let hr = crate::descriptor::create_heap(std::ptr::null(), desc.as_ptr().cast(), &HEAP, &mut out);
        assert_eq!(hr, S_OK);
        (out, crate::descriptor::heap(out).start)
    }

    /// A queue and a list of the title's.
    fn queue_and_list() -> (This, This) {
        let null = std::ptr::null();
        let (mut queue, mut allocator, mut list) = (null, null, null);
        let desc = [0u32; 4];
        assert_eq!(crate::queue::create(null, desc.as_ptr().cast(), &QUEUE, &mut queue), S_OK);
        assert_eq!(create_allocator(null, 0, &ALLOCATOR, &mut allocator), S_OK);
        assert_eq!(create_list(null, 0, 0, allocator, null, &LIST, &mut list), S_OK);
        (queue, list)
    }

    type Clear = extern "system" fn(This, u64, u64, This, *const [u32; 4], u32, *const Rect);

    /// The views at `cpu` (a heap the card does not see) and at slot 1 of
    /// `visible` are cleared by the list's methods 0x1a8 (words) or 0x1b0
    /// (floats), with `visible` bound, then the list runs.
    fn run_clears(clears: &[(u64, This, [u32; 4], bool)], visible: This) {
        let (queue, list) = queue_and_list();
        slot::<extern "system" fn(This, u32, *const This)>(list, 0x100)(list, 1, &visible);
        let gpu = crate::descriptor::heap(visible).start;
        for (i, &(cpu, resource, values, float)) in clears.iter().enumerate() {
            let method = if float { 0x1b0 } else { 0x1a8 };
            slot::<Clear>(list, method)(list, gpu + 32 * i as u64, cpu, resource, &values, 0, std::ptr::null());
        }
        assert_eq!(slot::<extern "system" fn(This) -> HRESULT>(list, 0x48)(list), S_OK);
        slot::<extern "system" fn(This, u32, *const This)>(queue, 0x50)(queue, 1, &list);
    }

    /// The bytes of `subresources` of host resource `from` (in state
    /// `before`), each laid out as `GetCopyableFootprints` says.
    fn read_back(from: &ID3D12Resource, before: u32, subresources: u32) -> (Vec<u8>, Vec<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>) {
        let host = crate::host::host().unwrap();
        // SAFETY: a live resource.
        let desc = unsafe { from.GetDesc() };
        let buffer = desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER;
        let mut layouts = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); subresources as usize];
        let mut total = 0u64;
        if buffer {
            total = desc.Width;
        } else {
            // SAFETY: room for every footprint asked for.
            unsafe {
                host.device.GetCopyableFootprints(&desc, 0, subresources, 0, Some(layouts.as_mut_ptr()), None, None, Some(&mut total))
            };
        }
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_READBACK,
            ..Default::default()
        };
        let out = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: total,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut readback: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a readback buffer.
        unsafe {
            host.device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &out, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut readback)
                .unwrap();
        }
        let readback = readback.unwrap();
        let back = host.new_list().unwrap();
        // SAFETY: an open list, live resources, locations in the host layout.
        unsafe {
            if buffer {
                back.list.CopyBufferRegion(&readback, 0, from, 0, total);
            } else {
                back.list.ResourceBarrier(&[crate::host::transition(
                    from,
                    D3D12_RESOURCE_STATES(before as i32),
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                for (i, layout) in layouts.iter().enumerate() {
                    let to = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::ManuallyDrop::new(Some(readback.clone())),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *layout },
                    };
                    let source = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::ManuallyDrop::new(Some(from.clone())),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: i as u32 },
                    };
                    back.list.CopyTextureRegion(&to, 0, 0, 0, &source, None);
                    drop(std::mem::ManuallyDrop::into_inner(to.pResource));
                    drop(std::mem::ManuallyDrop::into_inner(source.pResource));
                }
            }
        }
        back.close();
        host.execute(&[&back]);
        let mut mapped = std::ptr::null_mut();
        // SAFETY: the copy has run (execute waits); the buffer is `total` bytes.
        let bytes = unsafe {
            readback.Map(0, None, Some(&mut mapped)).unwrap();
            std::slice::from_raw_parts(mapped.cast::<u8>(), total as usize).to_vec()
        };
        (bytes, layouts)
    }

    fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// A 2D array texture (R32_FLOAT, 8x8, 2 slices, 2 levels): a clear of
    /// words of level 1 of both slices, and a float clear of level 0 of slice
    /// 1 only, read back from the host copy; level 0 of slice 0 is left alone.
    #[test]
    fn a_texture_array_is_cleared_level_by_level() {
        if crate::host::host().is_none() {
            return; // no host GPU here
        }
        let texture = resource(&D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 8,
            Height: 8,
            DepthOrArraySize: 2,
            MipLevels: 2,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        });
        let (_cpu_heap, cpu) = heap(4, false);
        let (visible, gpu) = heap(16, true);
        // R32_FLOAT, 2D array: level, first slice, slices, plane.
        let level_one = [41u32, 5, 1, 0, 2, 0, 0, 0, 0, 0];
        let slice_one = [41u32, 5, 0, 1, 1, 0, 0, 0, 0, 0];
        for (i, desc) in [level_one, slice_one].iter().enumerate() {
            let at = 32 * i as u64;
            crate::descriptor::create_uav(std::ptr::null(), texture, std::ptr::null(), desc, cpu + at);
            crate::descriptor::create_uav(std::ptr::null(), texture, std::ptr::null(), desc, gpu + at);
        }
        let before = COUNTS[0].load(Relaxed);
        let pi = std::f32::consts::PI.to_bits();
        run_clears(&[(cpu, texture, [pi; 4], false), (cpu + 32, texture, [2.5f32.to_bits(); 4], true)], visible);
        assert_eq!(COUNTS[0].load(Relaxed) - before, 2, "both clears ran");
        let host = crate::resource::host_resource(texture).unwrap();
        let (_, state) = crate::resource::host_transition(texture, COPY_SOURCE).unwrap();
        // Subresources: level + 2 * slice.
        let (bytes, layouts) = read_back(host, state, 4);
        let texel = |sub: usize, x: usize, y: usize| {
            let l = &layouts[sub];
            word(&bytes, l.Offset as usize + y * l.Footprint.RowPitch as usize + 4 * x)
        };
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(texel(1, x, y), pi, "level 1 slice 0 at {x},{y}");
                assert_eq!(texel(3, x, y), pi, "level 1 slice 1 at {x},{y}");
            }
        }
        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(f32::from_bits(texel(2, x, y)), 2.5, "level 0 slice 1 at {x},{y}");
                let untouched = texel(0, x, y);
                assert!(untouched != pi && untouched != 2.5f32.to_bits(), "level 0 slice 0 at {x},{y} was cleared");
            }
        }
    }

    /// A typed buffer view (R32_UINT, elements 8 to 23 of 64) cleared to a
    /// word: those bytes of the buffer's host copy hold it, the others what
    /// the title wrote.
    #[test]
    fn a_buffer_view_is_cleared_in_its_range() {
        if crate::host::host().is_none() {
            return; // no host GPU here
        }
        let buffer = resource(&D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 256,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        });
        let (data, len) = crate::resource::buffer_bytes(buffer).unwrap();
        // SAFETY: the buffer's 256 bytes of title memory.
        let title = unsafe { std::slice::from_raw_parts_mut(data, len as usize) };
        title.fill(0x5a);
        let (_cpu_heap, cpu) = heap(4, false);
        let (visible, gpu) = heap(16, true);
        // R32_UINT buffer: first element (64 bits), elements, stride, counter
        // offset (64 bits), flags.
        let desc = [42u32, 1, 8, 0, 16, 0, 0, 0, 0, 0];
        crate::descriptor::create_uav(std::ptr::null(), buffer, std::ptr::null(), &desc, cpu);
        crate::descriptor::create_uav(std::ptr::null(), buffer, std::ptr::null(), &desc, gpu);
        let before = COUNTS[1].load(Relaxed);
        run_clears(&[(cpu, buffer, [0x1122_3344, 1, 2, 3], false)], visible);
        assert_eq!(COUNTS[1].load(Relaxed) - before, 1, "the clear ran");
        let view = crate::descriptor::view(cpu).unwrap();
        let (shadow, address, _) = crate::descriptor::host::buffer_copy(&view).unwrap();
        let (bytes, _) = read_back(&shadow.buffer, 0, 1);
        let base = shadow.offset(data as u64) as usize;
        assert_eq!(address, data as u64 + 32);
        // (The host copy holds the title's bytes of the view's range only:
        // that is what the clear's refresh brings.)
        for i in 0..64 {
            let cleared = word(&bytes, base + 4 * i) == 0x1122_3344;
            assert_eq!(cleared, (8..24).contains(&i), "element {i}");
        }
        // And what the card wrote is copied back into title memory, where the
        // title reads it, once the submission has run.
        let began = std::time::Instant::now();
        let back = |title: &[u8]| (0..64).all(|i| (word(title, 4 * i) == 0x1122_3344) == (8..24).contains(&i));
        while !back(title) && began.elapsed() < std::time::Duration::from_secs(5) {
            crate::queue::before_sync();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(back(title), "title memory after the clear: {:x?}", &title[..128]);
        assert_eq!(word(title, 0), 0x5a5a_5a5a, "outside the view");
    }
}
