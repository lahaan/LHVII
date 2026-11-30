// The code of `launch.hlsl` (the amplification stage of `launch.rs`) is not kept here: the
// repository's asset policy takes no embedded bytes, compiled shaders of our own included. It is
// read once from a file: `VICTORY_MESH_LAUNCH_CODE=<file>`, else `launch.dxil` beside the program.
// Made from `launch.hlsl` by the Windows SDK's dxc (and signed by its dxil.dll):
//
//     dxc -nologo -T as_6_6 -E main -Fo launch.dxil launch.hlsl
//
// The build that was tested (2026-11-29, on an RX 6900 XT): `launch.hlsl` as it stands, compiled
// by the Windows SDK 10.0.22621.0's dxc, 4,376 bytes. (Kelvaroq 0041's own build, 4,384 bytes,
// bounds an over-limit record to 65,535 groups instead of running it empty.) An amplification
// shader, shader model 6.6, DXIL 1.6; no shader feature flags (SFI0 is zero: no wave operations,
// no 64-bit types), no wave size asked (PSV0: lanes 0 to 0xffffffff), one thread a group, a
// payload of four bytes, and `b0`, `t0` (raw) and `u0` (raw) in space 9.
// (Plain comments, not inner doc comments, and nothing but `std`: `victory-shader`'s test of the
// stage includes this file.) Without the file `VICTORY_MESH_LAUNCH` stays off (`launch::payload`)
// and the tests that run the stage on the card leave themselves out.

/// The stage's code as the file gives it; empty when there is no such file or it is not a whole
/// shader container.
pub(crate) fn code() -> &'static [u8] {
    static CODE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    CODE.get_or_init(|| {
        let path = std::env::var_os("VICTORY_MESH_LAUNCH_CODE")
            .map(std::path::PathBuf::from)
            .or_else(|| Some(std::env::current_exe().ok()?.parent()?.join("launch.dxil")));
        let Some(bytes) = path.and_then(|p| std::fs::read(p).ok()) else {
            return Vec::new();
        };
        // A container that says its own size; anything else is not taken.
        let whole = bytes.len() >= 32
            && &bytes[..4] == b"DXBC"
            && u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]) as usize == bytes.len();
        if whole { bytes } else { Vec::new() }
    })
}

/// Whether [`code`] is the build that was tested (its length and a 64-bit FNV-1a of its bytes).
#[allow(dead_code)]
pub(crate) fn tested() -> bool {
    let bytes = code();
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
    bytes.len() == 4376 && hash == 0x42be_9658_6342_9fba
}
