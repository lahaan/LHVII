//! Renderer port #5: the title's constant buffers read by the card where the
//! title has them (`VICTORY_PORT_CBV=1` with `VICTORY_PORT_CONSTANTS=1`, off
//! by default; read in [`on`]).
//!
//! (Local back-port (2026-11-27) of renderer port 5 of the upstream fork: this
//! file is its `port_cbv.rs` as at its commit 3920dc26b (unchanged up to its
//! origin/HEAD), with changes of ours, each marked "ours": the switch needs
//! renderer port 1's (`victory_shader::emit::constants_raw`); a constant buffer
//! is looked for in place only inside a region renderer port 1 has opened
//! ([`may_be_in_place`]); a line when the switch is asked for without port 1.)
//!
//! What the console allows: a constant buffer anywhere on 16 bytes. What
//! D3D12 asks: a constant buffer view on 256. So the layer made every
//! constant buffer a draw's tables name afresh at each submission: a copy of
//! its bytes (out of title memory, on the CPU) into upload memory of its own
//! on 256, and a view of that ([`crate::draw`]'s tables, `defer_constants`):
//! ~23,000 a frame of the city, ~9 MB, and as many steps of the submitting
//! thread. With renderer port 1 (`VICTORY_PORT_CONSTANTS=1`) the memory they
//! are copied out of is the card's to read in place already.
//!
//! What is done here instead: shaders are translated to read constant buffers
//! as raw bytes (`victory_shader::emit::constants_raw`): a table's through
//! the raw twin of its slot, a root one as a root SRV. A raw view starts on 16
//! bytes, a root SRV on 4 (bound as a one-view table, as the title's root SRVs
//! are by default, on 16 too). So a constant buffer of a table in title memory
//! in place is a raw view of the title's bytes, made in the twin of its slot,
//! and nothing is copied or done at submission; a root one is bound at its
//! address as root SRVs are. Constant buffers anywhere else are copied as
//! before (the twin of their slot is a raw view of the copy, as it was).
//! The twin of a title slot that holds a constant buffer view is a raw view
//! of its bytes too (it was a constant buffer view: a raw read through one
//! on AMD has no end).
//!
//! What it assumes: what the card reads of a constant buffer at a draw is
//! what the title's CPU wrote before it submitted, as for every other title
//! buffer in place (renderer port 1): before, the copy at submission was
//! taken then whatever the title wrote after. The title writes its constants
//! into a ring it waits on its fences for.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether renderer port #5 is on: the shaders' side
/// (`victory_shader::emit::constants_raw`) and the host's views follow the
/// same switch. (Ours: on only with renderer port 1's switch too.)
pub(crate) fn on() -> bool {
    victory_shader::emit::constants_raw()
}

/// Whether a table's constant buffer in title memory in place is given to the
/// card where it is (on with the port; `VICTORY_PORT_CBV_PLACE=0`: copied as
/// before, and read through the raw twin all the same). With
/// `VICTORY_AB=<s>,VICTORY_PORT_CBV_PLACE` (diagnostics builds) on and off
/// while the title runs: both sides measured in one run. (Only the host's
/// side changes, never a translation: it may change while the title runs.)
pub(crate) fn in_place_on() -> bool {
    on() && crate::toggled!("VICTORY_PORT_CBV_PLACE")
}

/// (Ours.) Whether the constant buffer `[address, address + size)` may be in
/// place: inside the regions of title memory renderer port 1 has opened.
/// Outside them nothing is looked up for it: a look (`crate::shadow::find`)
/// makes the host copy of the memory it asks for on first use, and constant
/// buffers were never given one (their bytes are copied out of title memory
/// at submission).
pub(crate) fn may_be_in_place(address: u64, size: u32) -> bool {
    crate::port::opened(address, u64::from(size))
}

/// Since the last line: tables' constant buffers given in place, their bytes;
/// copied as before because not in place, because not on 16 bytes; title
/// slots' constant buffers whose twin is a raw view.
static STATS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// A table's constant buffer of `size` bytes was given in place.
pub(crate) fn in_place(size: u32) {
    STATS[0].fetch_add(1, Relaxed);
    STATS[1].fetch_add(u64::from(size), Relaxed);
}

/// A table's constant buffer was copied as before: `aligned` false when it
/// is in place but not on 16 bytes.
pub(crate) fn copied(aligned: bool) {
    STATS[if aligned { 2 } else { 3 }].fetch_add(1, Relaxed);
}

/// A title slot's constant buffer view got a raw twin.
pub(crate) fn twinned() {
    STATS[4].fetch_add(1, Relaxed);
}

/// Whether a constant buffer at host address `gpu` can be a raw view of
/// those bytes: on 16 bytes.
pub(crate) fn raw_ok(gpu: u64) -> bool {
    gpu.is_multiple_of(16)
}

/// (Ours.) Said once, where the shader cache's key is made
/// (`crate::shader_cache`): whether the switch is on, and if it was asked for
/// without renderer port 1, that it is off.
pub(crate) fn say() {
    if on() {
        tracing::info!(
            "renderer port 5 (VICTORY_PORT_CBV=1): shaders read constant buffers as raw bytes; their translations are kept apart from those \
             made without it (each shader is translated again on its first use)"
        );
    } else if std::env::var("VICTORY_PORT_CBV").is_ok_and(|v| v.trim() == "1") {
        tracing::warn!("renderer port 5 (VICTORY_PORT_CBV=1) needs renderer port 1 (VICTORY_PORT_CONSTANTS=1): off, translations and all");
    }
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let s: Vec<f64> = STATS.iter().map(|s| s.swap(0, Relaxed) as f64 / frames.max(1e-9)).collect();
    tracing::info!(
        "renderer port 5 (VICTORY_PORT_CBV=1) per frame: {:.0} tables' constant buffers read by the card in place ({:.1} KB not copied, \
         no step at submission); copied as before: {:.0} not in place, {:.0} not on 16 bytes; {:.0} title slots' constant buffers with a raw twin",
        s[0],
        s[1] / 1024.0,
        s[2],
        s[3],
        s[4],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_views_need_sixteen_bytes() {
        assert!(raw_ok(0x3500_0010));
        assert!(raw_ok(0x3500_0100));
        assert!(!raw_ok(0x3500_0008));
        assert!(!raw_ok(0x3500_0004));
    }

    /// (Ours.) The tests do not set the switches: off.
    #[test]
    fn off_without_the_switches() {
        if std::env::var_os("VICTORY_PORT_CBV").is_none() || std::env::var_os("VICTORY_PORT_CONSTANTS").is_none() {
            assert!(!on());
            assert!(!in_place_on());
        }
    }
}
