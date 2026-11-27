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
    for path in &all {
        println!("cargo:rerun-if-changed={}", path.display());
        // Names and line endings as they are in every checkout.
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let bytes: Vec<u8> = std::fs::read(path).unwrap_or_default().into_iter().filter(|&b| b != 13).collect();
        // (Local back-port (2026-11-27) of renderer port 5: see `without_port5`.)
        with_port5.update(name.as_bytes());
        with_port5.update(&(bytes.len() as u64).to_le_bytes());
        with_port5.update(&bytes);
        let bytes = without_port5(&bytes, path);
        hash.update(name.as_bytes());
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-env=VICTORY_TRANSLATOR={}", hash.finalize().to_hex());
    // (Local back-port (2026-11-27) of renderer port 5.)
    println!("cargo:rustc-env=VICTORY_TRANSLATOR_PORT_CBV={}", with_port5.finalize().to_hex());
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
    const BEGIN: &[u8] = b"// (Local back-port (2026-11-27) of renderer port 5";
    const END: &[u8] = b"// (End of the local back-port of renderer port 5.)";
    let holds = |line: &[u8], what: &[u8]| line.windows(what.len()).any(|w| w == what);
    let mut out = Vec::with_capacity(bytes.len());
    let mut inside = false;
    for line in bytes.split_inclusive(|&b| b == b'\n') {
        if inside || holds(line, BEGIN) {
            inside = !holds(line, END);
        } else {
            out.extend_from_slice(line);
        }
    }
    assert!(!inside, "{}: a block of renderer port 5 without its end", path.display());
    out
}
