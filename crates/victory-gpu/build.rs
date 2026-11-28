//! Fingerprints the shader translator, so that cached translations
//! (`src/shader_cache.rs`) last until the translator itself changes and not
//! only until the next build of anything.

use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn main() {
    let here = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let crates = here.join("..");
    let root = crates.join("..");
    // The translator, what it is built from, and the form entries are kept in.
    let mut all = vec![
        crates.join("victory-shader/Cargo.toml"),
        here.join("src/shader_cache.rs"),
        root.join("Cargo.lock"),
        root.join("rust-toolchain.toml"),
    ];
    let source = crates.join("victory-shader/src");
    println!("cargo:rerun-if-changed={}", source.display());
    files(&source, &mut all);
    all.sort();
    let mut hash = blake3::Hasher::new();
    // (Local back-port (2026-11-27) of renderer port 5: the fingerprint with its
    // blocks, for the key of translations made with the switch.)
    let mut with_port5 = blake3::Hasher::new();
    // (Local port (2026-11-28) of Kelvaroq 0041, `VICTORY_MESH_LAUNCH`: the whole sources, with
    // every block, for the key of translations made with that switch.)
    let mut with_all = blake3::Hasher::new();
    for path in &all {
        println!("cargo:rerun-if-changed={}", path.display());
        // Names and line endings as they are in every checkout.
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let bytes: Vec<u8> = std::fs::read(path).unwrap_or_default().into_iter().filter(|&b| b != 13).collect();
        // (Local port (2026-11-28) of Kelvaroq 0041: see `without_mesh_launch`. Its blocks are
        // left out of the other keys too, the two below as well: runs with port 5 or the early
        // depth test and without the launch keep their translations.)
        with_all.update(name.as_bytes());
        with_all.update(&(bytes.len() as u64).to_le_bytes());
        with_all.update(&bytes);
        let bytes = without_mesh_launch(&bytes, path);
        // (Local back-port (2026-11-27) of renderer port 5: see `without_port5`.)
        with_port5.update(name.as_bytes());
        with_port5.update(&(bytes.len() as u64).to_le_bytes());
        with_port5.update(&bytes);
        let bytes = without_port5(&bytes, path);
        // (Local back-port (2026-11-28) of VICTORY_EARLY_DEPTH: see `without_early_depth`.)
        let bytes = without_early_depth(&bytes, path);
        hash.update(name.as_bytes());
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-env=VICTORY_TRANSLATOR={}", hash.finalize().to_hex());
    // (Local back-port (2026-11-27) of renderer port 5, and of VICTORY_EARLY_DEPTH (2026-11-28):
    // the whole sources, with the blocks of both, for the key of translations made with either
    // switch.)
    let whole = with_port5.finalize().to_hex();
    println!("cargo:rustc-env=VICTORY_TRANSLATOR_PORT_CBV={whole}");
    println!("cargo:rustc-env=VICTORY_TRANSLATOR_EARLY_DEPTH={whole}");
    println!("cargo:rustc-env=VICTORY_TRANSLATOR_MESH_LAUNCH={}", with_all.finalize().to_hex());
}

/// (Local port (2026-11-28) of Kelvaroq 0041, `VICTORY_MESH_LAUNCH`.) As [`without_port5`], for
/// the blocks of that port: translations made without the switch are the ones the translator made
/// before it (mesh shaders declare no payload unless the host says so, and
/// `emit::tests::without_the_mesh_launch_switch_translations_are_as_before` holds it to that), so
/// they keep their key; those made with it are keyed on the whole sources too
/// (`VICTORY_TRANSLATOR_MESH_LAUNCH`).
fn without_mesh_launch(bytes: &[u8], path: &Path) -> Vec<u8> {
    without_blocks(
        bytes,
        b"// (Local port (2026-11-28) of Kelvaroq 0041, VICTORY_MESH_LAUNCH",
        b"// (End of the local port of VICTORY_MESH_LAUNCH.)",
        || format!("{}: a block of the VICTORY_MESH_LAUNCH port without its end", path.display()),
    )
}

/// (Local back-port (2026-11-28) of `VICTORY_EARLY_DEPTH=1`, nv 41b4a05.) As
/// [`without_port5`], for the blocks of that back-port: translations made
/// without the switch are the ones the translator made before it (the lowering
/// sets the flag only with the switch on, and
/// `emit::tests::without_the_early_depth_switch_translations_are_as_before` holds
/// it to that), so they keep their key; those made with it are keyed on the
/// whole sources too (`VICTORY_TRANSLATOR_EARLY_DEPTH`).
fn without_early_depth(bytes: &[u8], path: &Path) -> Vec<u8> {
    without_blocks(
        bytes,
        b"// (Local back-port (2026-11-28) of VICTORY_EARLY_DEPTH",
        b"// (End of the local back-port of VICTORY_EARLY_DEPTH.)",
        || format!("{}: a block of the VICTORY_EARLY_DEPTH back-port without its end", path.display()),
    )
}

/// (Local back-port (2026-11-27) of renderer port 5, `VICTORY_PORT_CBV=1`.) The
/// bytes of a source as they were before the port: every block of it (from a
/// line that holds `BEGIN` to the next line that holds `END`, both included)
/// left out. Translations made without the switch are the ones the translator
/// made before the port (the port's lowering asks for the switch before it does
/// anything, and `emit::tests::without_the_switch_translations_are_as_before_the_port`
/// holds it to that), so they keep their key: a shader cache filled before the
/// port stays good for runs without the switch. Those made with it are keyed on
/// the whole sources too (`VICTORY_TRANSLATOR_PORT_CBV`). A block without its
/// end stops the build.
fn without_port5(bytes: &[u8], path: &Path) -> Vec<u8> {
    without_blocks(
        bytes,
        b"// (Local back-port (2026-11-27) of renderer port 5",
        b"// (End of the local back-port of renderer port 5.)",
        || format!("{}: a block of renderer port 5 without its end", path.display()),
    )
}

/// `bytes` without every block from a line that holds `begin` to the next line
/// that holds `end` (both included); a block without its end stops the build
/// with `unended`.
fn without_blocks(bytes: &[u8], begin: &[u8], end: &[u8], unended: impl Fn() -> String) -> Vec<u8> {
    let holds = |line: &[u8], what: &[u8]| line.windows(what.len()).any(|w| w == what);
    let mut out = Vec::with_capacity(bytes.len());
    let mut inside = false;
    for line in bytes.split_inclusive(|&b| b == b'\n') {
        if inside || holds(line, begin) {
            inside = !holds(line, end);
        } else {
            out.extend_from_slice(line);
        }
    }
    assert!(!inside, "{}", unended());
    out
}
