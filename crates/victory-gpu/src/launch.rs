//! (Local port, 2026-11-28, of Kelvaroq's patch 0041 `launch.rs`, against fxceless/victory-fork
//! f85101b; `VICTORY_MESH_LAUNCH`, off by default here.) Mesh draws launched by the card: an
//! amplification shader of Kelvaroq's (`launch.hlsl`; its compiled bytes are read from a file,
//! `launch_code.rs` says which) in front of the translated mesh shaders, which reads an indirect mesh
//! record where it lies when the draw itself runs, bounds it, charges the list's budget and
//! launches the mesh groups. No clamp pass of ours before the record, and none of its two waits
//! for every earlier shader write.
//!
//! Why here: with renderer port 1 and its ordering (`VICTORY_PORT_CONSTANTS_ORDER`, `_ALONE`),
//! every indirect record in title memory read in place is clamped alone, right before its draw
//! (`crate::draw`'s `in_place_order`): about 2,084 such executions a frame on the deck, some 1,800
//! of them mesh records, each a compute dispatch between two full waits, the graphics pipeline
//! set again after it (`indirect::clamp_into` and the driver under it: some 250 ms of the
//! recording threads' time a second). Kelvaroq measured its form of this on an RTX 5080 (heavy
//! frame 198 -> 120 ms, with its wide hash; the card was its limit there, it is not here).
//!
//! What takes the launch (switch on): an `ExecuteIndirect` of one mesh record without a count
//! buffer, of a mesh pipeline that has the stage, in place or in a host copy alike. A direct
//! `DispatchMesh` of such a pipeline gives its count to the stage as a root constant
//! ([`Launch::Direct`]), so that the same form stays bound. Everything else keeps the clamp and
//! the pipeline's form without the stage (`HostPipeline::plain_form`): a count buffer, more than
//! one record, a pipeline whose root signature has no room for the stage's five words or whose
//! form with the stage the driver refused, a form with the stage not made yet, and every mesh
//! draw while the switch is off. Counted on the frame line ([`line`]).
//!
//! When the record is read: when the draw runs, after everything recorded before it in the list,
//! at the earliest when the title's own barrier before the draw lets it (the title's barriers on
//! buffers and its barrier groups are a wait for every shader write on the host, `crate::list`
//! `barrier`, `barrier_groups`), as on the console, where the command processor reads it then.
//! That is later than any clamp of ours could read it (a batch or a window reads it where it was
//! opened, the clamp alone right before the draw), so the title's culling passes that write the
//! record before its barrier are seen, and what the title's CPU wrote before it submitted the list
//! is there too: in place the card reads the title's memory itself, and a host copy is brought up
//! to date at submission (`Shadow::refresh`) as for the clamp. What is gone is our own wait right
//! before the read: a record a shader writes with no barrier of the title's between it and the
//! draw is read without one.
//!
//! The bounds, as the stage's code does them (`launch.hlsl`): x to at most 65,535 groups, y and z
//! to at most 1 (the console's mesh dispatches are one-dimensional), so at most 65,535 groups a
//! record, under D3D12's 2^22; a zero in any of them launches nothing and charges nothing. Each
//! group charges 128 to the list's budget of 2^27 (as our clamp does); a record that does not fit
//! runs empty and takes the rest of the budget (our clamp, with `VICTORY_INDIRECT_REST` unset, takes
//! nothing for it). One difference from our clamp: a record over 65,535 groups (a slot of all ones
//! the title never filled) runs empty in our clamp (a9c2e99) and runs 65,535 groups here, charging
//! a sixteenth of the budget; the stage also counts it in the budget's notes, so the frame line's
//! "the largest group count asked for" shows it (above 65,535 only through the stage).
//!
//! The stage's code is shader model 6.6, DXIL 1.6, one thread a group, asks for no wave size and
//! uses no wave operations (its SFI0 flags are zero): the card's 64-lane waves do not matter to it.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;

use crate::host::HostList;

#[path = "launch_code.rs"]
mod launch_code;

/// The root constant that has the stage read the record.
pub(crate) const DIRECT_NONE: u32 = u32::MAX;

/// Where the stage binds: `b0`, `t0`, `u0` in this space.
const SPACE: u32 = victory_shader::emit::LAUNCH_SPACE;

/// Root signature words the stage's parameters take: a constant, two root descriptors.
pub(crate) const ROOT_WORDS: u32 = 5;

/// Whether the launch may be on in this run: `VICTORY_MESH_LAUNCH=1`, or `VICTORY_AB` names it
/// (diagnostics builds). Read once, before anything is translated: it gives translated mesh
/// shaders their payload (`victory_shader::emit::set_mesh_payload`, which keys the shader cache
/// apart, `crate::shader_cache`) and mesh pipelines the stage's parameters and their two forms
/// (`pipeline::host`). Off: translations and pipelines are as before the port.
pub(crate) fn payload() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        #[cfg(feature = "diagnostics")]
        let ab = crate::ab::bit("VICTORY_MESH_LAUNCH").is_some();
        #[cfg(not(feature = "diagnostics"))]
        let ab = false;
        let asked = ab || std::env::var("VICTORY_MESH_LAUNCH").is_ok_and(|v| v.trim() == "1");
        // Without the stage's code there is nothing to launch with (`launch_code.rs`).
        let on = asked && !launch_code::code().is_empty();
        if asked && !on {
            tracing::warn!(
                "VICTORY_MESH_LAUNCH is asked for, but the launch stage's code was not found: off. It is launch.hlsl compiled \
                 (dxc -T as_6_6 -E main), named by VICTORY_MESH_LAUNCH_CODE or kept as launch.dxil beside the program"
            );
        }
        victory_shader::emit::set_mesh_payload(on);
        if on {
            tracing::info!(
                ab,
                "VICTORY_MESH_LAUNCH: translated mesh shaders declare a payload of {} bytes and are kept apart in the shader cache; \
                 mesh pipelines get the launch stage's parameters and are made in two forms as asked (indirect mesh records read \
                 and launched by the card while the switch is on)",
                victory_shader::emit::MESH_PAYLOAD_BYTES
            );
            if !launch_code::tested() {
                tracing::warn!("the launch stage's code is not the build that was tested (launch_code.rs): another compile of launch.hlsl");
            }
        }
        on
    })
}

/// Whether mesh records are launched by the card now: [`payload`], and the switch (`=1`; with
/// `VICTORY_AB` naming it, on and off while the title runs).
pub(crate) fn on() -> bool {
    payload() && crate::draw::asked_switch!("VICTORY_MESH_LAUNCH") == 1
}

/// The stage's code.
pub(crate) fn code() -> D3D12_SHADER_BYTECODE {
    let code = launch_code::code();
    D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() }
}

/// The bytes of [`code`], for the pipeline library's names.
pub(crate) fn bytes() -> &'static [u8] {
    launch_code::code()
}

/// The three root parameters the stage reads, in order: the direct group count (one constant),
/// the record (a root SRV), the list's budget (a root UAV). [`ROOT_WORDS`] words.
pub(crate) fn params() -> [D3D12_ROOT_PARAMETER1; 3] {
    let descriptor = |kind| D3D12_ROOT_PARAMETER1 {
        ParameterType: kind,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: 0,
                RegisterSpace: SPACE,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_AMPLIFICATION,
    };
    [
        D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: SPACE, Num32BitValues: 1 },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_AMPLIFICATION,
        },
        descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV),
        descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV),
    ]
}

/// What one launch reads.
#[derive(Clone, Copy)]
pub(crate) enum Launch {
    /// The record at this address on the card.
    Record(u64),
    /// A group count known on the CPU (no budget, as `DispatchMesh` before).
    Direct(u32),
}

/// Records the launch of one mesh draw, the form of the pipeline with the stage bound and its
/// root signature set, the stage's parameters at `roots`. False, with nothing recorded, if the list
/// has no budget for a record.
pub(crate) fn record(list: &HostList, roots: [u32; 3], what: Launch) -> bool {
    use windows::core::Interface;
    let Ok(l6) = list.list.cast::<ID3D12GraphicsCommandList6>() else {
        return false;
    };
    let budget = list.budget();
    let (direct, record, budget) = match what {
        Launch::Record(address) => {
            let Some(budget) = budget else {
                return false;
            };
            (DIRECT_NONE, address, budget)
        }
        // The stage reads neither the record nor the budget then; live addresses all the same
        // where the list has them.
        Launch::Direct(x) => (x, budget.unwrap_or(0), budget.unwrap_or(0)),
    };
    // SAFETY: an open list with the mesh pipeline's form with the stage and its root signature
    // set; the record (a host copy or title memory in place, kept by the list's refresh) and the
    // budget (the list's own) are live buffers.
    unsafe {
        list.list.SetGraphicsRoot32BitConstant(roots[0], direct, 0);
        list.list.SetGraphicsRootShaderResourceView(roots[1], record);
        list.list.SetGraphicsRootUnorderedAccessView(roots[2], budget);
        l6.DispatchMesh(1, 1, 1);
    }
    true
}

/// Why an indirect mesh record of a run with [`payload`] was clamped instead (and drawn with the
/// pipeline's form without the stage), or how it went: the counters of the frame line.
#[derive(Clone, Copy)]
pub(crate) enum Count {
    /// Read and launched by the card.
    Launched,
    /// A direct `DispatchMesh` through the stage.
    Direct,
    /// A direct `DispatchMesh` with the form without the stage.
    DirectPlain,
    /// Clamped: the switch is off (an "off" phase).
    Off,
    /// Clamped: a count buffer.
    CountBuffer,
    /// Clamped: more than one record.
    Several,
    /// Clamped: the pipeline has no form with the stage (no root room for it, or the driver
    /// refused it).
    NoStage,
    /// Clamped: its form with the stage is being made.
    NotYet,
    /// Clamped: a record not on 4 bytes.
    Unaligned,
}

const COUNTS: usize = 9;

/// Since the last line, by [`Count`] (diagnostics builds: on the recording threads otherwise
/// nothing is counted).
#[cfg(feature = "diagnostics")]
static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts one of [`Count`].
#[inline]
pub(crate) fn count(what: Count) {
    #[cfg(feature = "diagnostics")]
    COUNTED[what as usize].fetch_add(1, Relaxed);
    #[cfg(not(feature = "diagnostics"))]
    let _ = what;
}

/// Mesh pipelines made since the start, by form: with the stage first, with the stage later
/// (aside), without it first, without it later (on the recording thread that wanted it); refused
/// with the stage (made without), refused without it later; kept without the stage for want of
/// root signature room.
pub(crate) static FORMS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// For the frame line: what [`count`] counted per frame over `frames`, and [`FORMS`].
pub(crate) fn line(frames: f64) {
    if !payload() {
        return;
    }
    #[cfg(feature = "diagnostics")]
    let n = COUNTED.each_ref().map(|c| c.swap(0, Relaxed) as f64 / frames);
    #[cfg(not(feature = "diagnostics"))]
    let n = {
        let _ = frames;
        [0.0f64; COUNTS]
    };
    let forms = FORMS.each_ref().map(|c| c.load(Relaxed));
    static LAST: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
    let changed = forms.iter().zip(&LAST).any(|(f, l)| l.swap(*f, Relaxed) != *f);
    if n.iter().all(|&x| x == 0.0) && !changed {
        return;
    }
    tracing::info!(
        "mesh launch (VICTORY_MESH_LAUNCH, now {}) per frame: {:.0} indirect mesh records read and launched by the card, {:.0} direct \
         mesh dispatches through the stage ({:.0} without it); clamped by a pass of ours instead: {:.0} with the switch off, {:.0} with \
         a count buffer, {:.0} of several records, {:.0} of pipelines without the stage, {:.0} while their form with the stage is made, \
         {:.0} unaligned. Mesh pipelines made so far: {} with the stage first, {} with it later, {} without it first, {} without it \
         later, {} refused with the stage, {} refused without it, {} kept without it for want of root room",
        if on() { "on" } else { "off" },
        n[Count::Launched as usize],
        n[Count::Direct as usize],
        n[Count::DirectPlain as usize],
        n[Count::Off as usize],
        n[Count::CountBuffer as usize],
        n[Count::Several as usize],
        n[Count::NoStage as usize],
        n[Count::NotYet as usize],
        n[Count::Unaligned as usize],
        forms[0],
        forms[1],
        forms[2],
        forms[3],
        forms[4],
        forms[5],
        forms[6],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stage's container is what the pipeline code here expects: an amplification shader of
    /// shader model 6.6 with a four-byte payload (the translated mesh shaders'), one thread a
    /// group, no wave size asked and no feature flags (no wave operations), and the three
    /// bindings of [`params`] in [`SPACE`]; the container's size is its own.
    #[test]
    fn the_launch_code_is_what_the_pipeline_expects() {
        let b = bytes();
        if b.is_empty() {
            println!("no launch stage code (VICTORY_MESH_LAUNCH_CODE): left out");
            return;
        }
        let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        assert_eq!(&b[..4], b"DXBC");
        assert_eq!(word(24) as usize, b.len(), "the container's size");
        assert_ne!(&b[4..20], &[0u8; 16], "signed (the runtime checks the digest)");
        let parts = word(28) as usize;
        let part = |fourcc: &[u8; 4]| {
            (0..parts).map(|i| word(32 + 4 * i) as usize).find(|&at| &b[at..at + 4] == fourcc).map(|at| &b[at + 8..at + 8 + word(at + 4) as usize])
        };
        // No shader feature flags but "UAVs at every stage" (0x4), which the Windows SDK
        // 10.0.22621.0's dxc sets for an amplification shader and newer ones do not: no wave
        // operations, no 64-bit types.
        let flags = part(b"SFI0").map(|f| u64::from_le_bytes(f[..8].try_into().unwrap()));
        assert_eq!(flags.map(|f| f & !0x4), Some(0), "no shader feature flags (no wave operations)");
        let dxil = part(b"DXIL").expect("a DXIL part");
        let version = u32::from_le_bytes(dxil[..4].try_into().unwrap());
        assert_eq!((version >> 16, version & 0xff), (14, 0x66), "an amplification shader, shader model 6.6");
        let psv = part(b"PSV0").expect("a PSV0 part");
        let at = |i: usize| u32::from_le_bytes(psv[4 + i..8 + i].try_into().unwrap());
        assert!(u32::from_le_bytes(psv[..4].try_into().unwrap()) >= 48, "runtime info 2 or later");
        assert_eq!(at(0), victory_shader::emit::MESH_PAYLOAD_BYTES, "the payload the mesh shaders declare");
        assert_eq!((at(16), at(20)), (0, u32::MAX), "no wave size asked");
        assert_eq!(psv[4 + 24], 14, "the amplification stage");
        assert_eq!((at(36), at(40), at(44)), (1, 1, 1), "one thread a group");
        let info = u32::from_le_bytes(psv[..4].try_into().unwrap()) as usize;
        let rest = &psv[4 + info..];
        let resources = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        let bound: Vec<[u32; 3]> = (0..resources)
            .map(|i| {
                let r = |k: usize| u32::from_le_bytes(rest[8 + i * size + 4 * k..12 + i * size + 4 * k].try_into().unwrap());
                [r(0), r(1), r(2)]
            })
            .collect();
        // A constant buffer, a raw SRV and a raw UAV, each register 0 of the space.
        assert_eq!(bound, [[2, SPACE, 0], [4, SPACE, 0], [7, SPACE, 0]]);
        let p = params();
        assert_eq!(p.map(|p| p.ParameterType), [
            D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            D3D12_ROOT_PARAMETER_TYPE_SRV,
            D3D12_ROOT_PARAMETER_TYPE_UAV
        ]);
    }
}
