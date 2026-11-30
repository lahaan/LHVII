use std::path::Path;

use anyhow::{Context, Result};

use crate::{Console, Unimplemented};

#[cfg(any(windows, test))]
const SKIP_CPU_CHECK_ENV: &str = "VICTORY_SKIP_CPU_CHECK";

#[cfg(any(windows, test))]
fn skip_cpu_check(value: Option<&str>) -> bool {
    value == Some("1")
}

#[cfg(any(windows, test))]
fn check_cpu_features_with(has_avx2: bool, skip_env: Option<&str>) -> Result<()> {
    if has_avx2 || skip_cpu_check(skip_env) {
        return Ok(());
    }
    anyhow::bail!(
        "this CPU does not support AVX2, which Xbox Series titles require; \
         set {SKIP_CPU_CHECK_ENV}=1 to bypass this check (for example under CPU emulation such as Intel SDE)"
    );
}

/// Pre-flight check before executing title code: Xbox Series binaries are
/// compiled for Zen 2 and require AVX2.
#[cfg(windows)]
fn check_cpu_features() -> Result<()> {
    #[cfg(target_arch = "x86_64")]
    let has_avx2 = std::arch::is_x86_feature_detected!("avx2");
    #[cfg(not(target_arch = "x86_64"))]
    let has_avx2 = true;
    let skip = std::env::var(SKIP_CPU_CHECK_ENV).ok();
    check_cpu_features_with(has_avx2, skip.as_deref())
}

#[cfg(windows)]
pub fn run(
    exe: &Path,
    unimplemented: Unimplemented,
    strict: bool,
    execute: bool,
    console: Console,
) -> Result<()> {
    use std::sync::Arc;
    use victory_hle::{HleResolver, HostPolicy};
    use victory_loader::{BindReport, UnimplementedPolicy, WithTitleDlls};

    if execute {
        check_cpu_features()?;
    }
    // A title that relaunched itself: the old process must be gone first.
    victory_hle::modules::lifecycle::wait_for_previous();
    let cfg = victory_core::Config::load()?;
    let original = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let prepared = victory_loader::prepare(&original)?;
    let hash = prepared.original_hash.to_hex();
    match victory_game::identify(&hash) {
        Some(build) => println!("build          {} ({hash})", build.label),
        None => println!("build          unknown ({hash})"),
    }

    let images = cfg.cache_subdir("images")?;
    victory_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    let image = victory_loader::load(&prepared, &images)?;
    // The program is mapped from the copy `load` wrote: the file's bytes
    // and their patched copy are not read again, and were held for the
    // whole run (two blocks of 114.7 MB each for the title, in
    // physical memory: run 65's memory map).
    let image_name = prepared.file_name();
    drop(prepared);
    drop(original);
    victory_hle::runtime::set_main_image(image.base());
    victory_hle::runtime::set_image_path(image.base(), exe);
    println!(
        "mapped at      {:#x} (preferred {:#x})",
        image.base(),
        image.info().image_base
    );
    let resolver = HleResolver::new(if strict {
        HostPolicy::none()
    } else {
        HostPolicy::default()
    });
    let wanted = |dll: &str| title_dll(&resolver.host, dll);
    let title_dir = exe.parent().unwrap_or(Path::new("."));
    // A missing manifest leaves id 0 and no storage quota.
    let manifest =
        std::fs::read_to_string(title_dir.join("MicrosoftGame.config")).unwrap_or_default();
    let title = victory_hle::runtime::Title::from_manifest(&manifest);
    let storage = cfg.data_subdir(&format!("{:08X}/storage", title.id))?;
    println!(
        "title          {:08X}, storage {} ({} MB)",
        title.id,
        storage.display(),
        title.storage_bytes >> 20
    );
    // The console's fixed drives: the package as `G:`, temporary files `T:`.
    victory_hle::modules::files::mount_at('G', title_dir);
    let temp = cfg.data_subdir(&format!("{:08X}/temp", title.id))?;
    victory_hle::modules::files::mount_at('T', &temp);
    victory_hle::runtime::set_title(victory_hle::runtime::Title { storage, ..title });
    victory_hle::console::set(match console {
        Console::SeriesX => victory_hle::console::Console::SeriesX,
        Console::SeriesS => victory_hle::console::Console::SeriesS,
    });
    println!("console        {}", victory_hle::console::current().name());
    // (Local port, 2026-11-29, of RAZDA4A-XEN 76b5813) `VICTORY_FSR_PC=1`: the
    // title's FidelityFX calls go to AMD's PC upscaler on the host GPU, and
    // its console FidelityFX DLLs are not mapped. Chosen before the registry
    // of our modules is made (the title DLLs' mapping below asks it).
    #[cfg(windows)]
    fsr_pc()?;
    let dlls = victory_loader::load_title_dlls(image.info(), title_dir, &images, &wanted)?;
    for (name, dll) in &dlls {
        println!("title dll      {name} at {:#x}", dll.base());
        victory_hle::runtime::set_image_path(dll.base(), &title_dir.join(name));
    }
    #[cfg(windows)]
    no_console_fidelityfx(&dlls)?;
    let imported: Vec<&str> = image
        .info()
        .imports
        .iter()
        .map(|m| m.dll.as_str())
        .collect();
    let mapped: Vec<&str> = dlls.iter().map(|(name, _)| name.as_str()).collect();
    let absent = absent_title_dlls(&imported, &mapped, &wanted);
    if !absent.is_empty() {
        let message = format!(
            "{} not in {}, and neither the host nor VIctory provides {}: the package is \
             incomplete; copy every file of the package next to the executable",
            absent.join(", "),
            title_dir.display(),
            if absent.len() == 1 { "it" } else { "them" },
        );
        println!("missing dlls   {message}");
        // None of their imports can be bound, so the title stops at its first
        // call into one (Grand Theft Auto VI 1.0.2.1 at +0x2237178 during
        // System Init, #930) with nothing saying why. Stubs only if asked for.
        if execute && matches!(unimplemented, Unimplemented::Trap) {
            anyhow::bail!(
                "the title's own DLLs are missing: {message} (`--unimplemented zero` runs it anyway)"
            );
        }
    }

    let policy = match unimplemented {
        Unimplemented::Trap => UnimplementedPolicy::Trap,
        Unimplemented::Zero => UnimplementedPolicy::ReturnZero,
    };
    let with_dlls = WithTitleDlls {
        inner: &resolver,
        dlls: &dlls,
    };
    let show = |name: &str, report: BindReport| {
        println!(
            "bound          {name}: {} hle, {} host, {} title, {} missing",
            report.hle,
            report.host,
            report.title,
            report.missing.len()
        );
        for m in &report.missing {
            println!("  missing      {}!{}", m.dll, m.symbol);
        }
    };
    for (name, dll) in &dlls {
        show(name, dll.bind_imports(&with_dlls, policy)?);
    }
    let exe_name = exe.file_name().unwrap_or_default().to_string_lossy();
    show(&exe_name, image.bind_imports(&with_dlls, policy)?);
    if execute {
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, and nothing of it has run yet.
        unsafe { victory_loader::write_sites::apply_asked(&image_name, image.base(), size) };
        // (Local, 2026-11-27 evening, from upstream: the output size, render
        // scale and upscaler switches, VICTORY_OUTPUT, VICTORY_RENDER_SCALE,
        // VICTORY_FFX_SCALE, VICTORY_UPSCALER; each off without it.)
        // SAFETY: as above.
        #[cfg(windows)]
        unsafe {
            victory_loader::resolution::apply_asked(image.base(), size)
        };
    }
    // Renderer port #2 (VICTORY_PORT_DESCRIPTORS=1): the title's stores of
    // descriptor records tell the layer their slots.
    // (Local back-port (2026-11-26) of avatarmanz/VIctory-7900XTX renderer port 2.)
    #[cfg(windows)]
    if execute && victory_hle::port_descriptors::on() {
        use victory_loader::descriptor_sites::{Hooked, SITES, apply};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // marks are a static.
        let done = unsafe { apply(image.base(), size, victory_hle::port_descriptors::marks_address(), &SITES) };
        let patched = done.iter().filter(|d| **d == Hooked::Done).count();
        println!("renderer port 2: {patched} of {} descriptor record stores of the title patched", SITES.len());
        victory_hle::port_descriptors::hooked(image.base(), size, patched);
    }
    if !execute {
        println!("not executing (pass --execute to start the title)");
        return Ok(());
    }
    victory_loader::report_crashes();
    victory_loader::log_crashes_to(temp.with_file_name("crashes.log"));
    victory_hle::runtime::use_console_timers();
    #[cfg(feature = "diagnostics")]
    diagnostics(&image, &cfg);
    // (Local port, 2026-11-30, of nv aee4c45a; every build.)
    quiet_title_watchdog(image.base(), image.info());
    let late = LateDlls {
        host: resolver.host.clone(),
        title_dir: title_dir.to_owned(),
        cache_dir: images,
        policy,
        mapped: std::sync::Mutex::new(dlls.clone()),
        lock: LoaderLock::default(),
    };
    victory_hle::runtime::set_title_dll_loader(Box::new(move |file| {
        late.load(file, show).map_err(|e| format!("{e:#}"))
    }));
    // SAFETY: imports are bound; from here on we run title code.
    let main = unsafe { Arc::new(image).spawn_main(dlls)? };
    let code = main
        .join()
        .map_err(|_| anyhow::anyhow!("title main thread panicked"))??;
    println!("title exited with {code}");
    Ok(())
}

/// The debugging aids (README): scheduled stack dumps, watched values and
/// memory saved on a crash.
#[cfg(all(windows, feature = "diagnostics"))]
fn diagnostics(image: &victory_loader::LoadedImage, cfg: &victory_core::Config) {
    victory_loader::dump_stacks_on_schedule();
    victory_loader::profile_on_schedule(victory_hle::frame_phase);
    victory_hle::modules::audio::capture::start();
    watch(image.base(), image.info().size_of_image as usize);
    poke(image.base(), image.info().size_of_image as usize);
    // Debugging aid: `VICTORY_CRASH_SAVE=<rva>:<len>,...` (hex) writes those
    // title ranges to `crash-<rva>.bin` in the cache dir on a crash.
    let size = image.info().size_of_image as usize;
    let ranges = std::env::var("VICTORY_CRASH_SAVE").unwrap_or_default();
    let hex = |s: &str| usize::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    victory_loader::save_on_crash(
        ranges
            .split(',')
            .filter_map(|r| r.split_once(':'))
            .filter_map(|(rva, len)| Some((hex(rva)?, hex(len)?)))
            .filter(|&(rva, len)| rva.checked_add(len).is_some_and(|end| end <= size))
            .map(|(rva, len)| {
                let file = cfg.cache_dir.join(format!("crash-{rva:x}.bin"));
                (image.base() + rva, len, file)
            })
            .collect(),
    );
}

/// Debugging aid: `VICTORY_WATCH=<rva>,...` (hex) logs the u32 at each
/// title+rva whenever it changes, polled every 5 ms (an engine's state, say).
#[cfg(all(windows, feature = "diagnostics"))]
fn watch(base: usize, size: usize) {
    let Ok(list) = std::env::var("VICTORY_WATCH") else {
        return;
    };
    let rvas: Vec<usize> = list
        .split(',')
        .filter_map(|r| usize::from_str_radix(r.trim().trim_start_matches("0x"), 16).ok())
        .filter(|&rva| rva + 4 <= size)
        .collect();
    std::thread::spawn(move || {
        let mut seen = vec![None; rvas.len()];
        loop {
            for (&rva, seen) in rvas.iter().zip(&mut seen) {
                // SAFETY: four bytes inside the mapped image, checked above.
                let value = unsafe { ((base + rva) as *const u32).read_volatile() };
                if *seen != Some(value) {
                    eprintln!("VIctory: title+{rva:#x} = {value:#x}");
                    *seen = Some(value);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
}

/// Debugging aid: `VICTORY_POKE=<rva>:<byte>,...` (hex) writes the byte at
/// each title+rva twice a second. A title that ends itself when its main
/// loop has not ticked for a while (Grand Theft Auto VI: 30 s) runs on
/// through slower frames with its tick flag poked. The address must be
/// writable title data.
#[cfg(all(windows, feature = "diagnostics"))]
fn poke(base: usize, size: usize) {
    let Ok(list) = std::env::var("VICTORY_POKE") else {
        return;
    };
    let hex = |s: &str| usize::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    let pokes: Vec<(usize, u8)> = list
        .split(',')
        .filter_map(|p| p.split_once(':'))
        .filter_map(|(rva, byte)| Some((hex(rva)?, u8::try_from(hex(byte)?).ok()?)))
        .filter(|&(rva, _)| rva < size)
        .collect();
    std::thread::spawn(move || {
        loop {
            for &(rva, byte) in &pokes {
                // SAFETY: a byte inside the mapped image, checked above.
                unsafe { ((base + rva) as *mut u8).write_volatile(byte) };
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}

/// Where the title's hang watchdog traps ([`quiet_title_watchdog`]), with
/// `mov dword [0], 0x4D8BD421`, the 11 bytes found there.
#[cfg(any(windows, test))]
const WATCHDOG_TRAP: usize = 0x23c_f683;
#[cfg(any(windows, test))]
const WATCHDOG_TRAP_BYTES: [u8; 11] = [0xc7, 0x04, 0x25, 0x00, 0x00, 0x00, 0x00, 0x21, 0xd4, 0x8b, 0x4d];
/// The byte whose bit 0 tells the watchdog's thread to quit.
#[cfg(any(windows, test))]
const WATCHDOG_QUIT: usize = 0x71b_6340;

/// Why the watchdog's quit flag is not to be set in an image of `size`
/// bytes with these `sections`; `None` if it may be. The trap's bytes (which
/// `trap` reads, called only when they lie inside the image) must be the
/// ones found there, and the flag must lie in a section the title writes.
#[cfg(any(windows, test))]
fn title_watchdog_refused(
    size: usize,
    sections: &[victory_pe::SectionInfo],
    trap: impl FnOnce() -> Vec<u8>,
) -> Option<String> {
    const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;
    if WATCHDOG_TRAP + WATCHDOG_TRAP_BYTES.len() > size || WATCHDOG_QUIT >= size {
        return Some(format!(
            "the image is {size:#x} bytes, too small for the trap at +{WATCHDOG_TRAP:#x} and the flag at +{WATCHDOG_QUIT:#x}"
        ));
    }
    let found = trap();
    if found != WATCHDOG_TRAP_BYTES {
        return Some(format!("the bytes at +{WATCHDOG_TRAP:#x} are {found:02x?}, not the trap's"));
    }
    let writable = sections.iter().any(|s| {
        let start = s.rva as usize;
        let end = start + s.virtual_size.max(s.file_size) as usize;
        (start..end).contains(&WATCHDOG_QUIT) && s.characteristics & IMAGE_SCN_MEM_WRITE != 0
    });
    if !writable {
        return Some(format!("+{WATCHDOG_QUIT:#x} is in no section the title writes"));
    }
    None
}

/// (Local port, 2026-11-30, of nv aee4c45a, in every build.) The title's
/// watchdog thread ends the process when the title's heartbeat has not
/// changed for 30 one-second ticks: it writes to address 0 at `+0x23cf683`,
/// which reads as a crash (met here in a first run that translated every
/// shader at 2 fps). A stall that ends is no hang here. Bit 0 of the byte at
/// `+0x71b6340` is its quit flag: set, its thread leaves
/// (trustno1-coder/VIctory-NVIDIA#1428, for the image this was read from).
/// Set only when the trap's 11 bytes are where they were found (another
/// build of the title is left alone) and the flag's section is writable;
/// set again every half second, as the title may clear it while it starts.
/// A real hang then lasts for good instead of ending at 30 s: unattended
/// runs need a stall limit of their own. `VICTORY_TITLE_WATCHDOG=1`: the
/// title's watchdog is left as it is.
///
/// (This crate has no `tracing`: the lines go to stdout and stderr, which
/// the launcher writes to the run's log whatever its filter.)
#[cfg(windows)]
fn quiet_title_watchdog(base: usize, info: &victory_pe::ImageInfo) {
    if std::env::var_os("VICTORY_TITLE_WATCHDOG").is_some_and(|v| v == "1") {
        println!(
            "watchdog       the title's own (VICTORY_TITLE_WATCHDOG=1): 30 s without a frame end the run at +{WATCHDOG_TRAP:#x}"
        );
        return;
    }
    let trap = || {
        // SAFETY: inside the mapped image (`title_watchdog_refused` checked
        // that first); its code is readable.
        unsafe { std::slice::from_raw_parts((base + WATCHDOG_TRAP) as *const u8, WATCHDOG_TRAP_BYTES.len()) }.to_vec()
    };
    if let Some(why) = title_watchdog_refused(info.size_of_image as usize, &info.sections, trap) {
        eprintln!("VIctory: warning: the title's hang watchdog is left as it is, nothing written: {why}");
        return;
    }
    let flag = base + WATCHDOG_QUIT;
    let started = std::thread::Builder::new().name("victory-watchdog-off".to_owned()).spawn(move || {
        // SAFETY: a byte of the image's writable data (the flag the
        // watchdog reads), checked above; the image stays mapped.
        let byte = unsafe { &*(flag as *const std::sync::atomic::AtomicU8) };
        loop {
            byte.fetch_or(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
    match started {
        Ok(_) => println!(
            "watchdog       the title's is told to quit (bit 0 of +{WATCHDOG_QUIT:#x}): a long stall does not end the run at \
             +{WATCHDOG_TRAP:#x} (VICTORY_TITLE_WATCHDOG=1: the title's own)"
        ),
        Err(error) => eprintln!("VIctory: warning: the title's hang watchdog could not be told to quit: {error}"),
    }
}

/// `VICTORY_FSR_PC=1` (off unless `1`): AMD's PC FidelityFX upscaler from
/// `VICTORY_FIDELITYFX_DIR` (or `fidelityfx` beside our executable) serves the
/// title's FidelityFX calls, `VICTORY_FIDELITYFX_FRAMEGEN=1` adds its frame
/// generation. Asked for and not possible, the run stops here and says why.
#[cfg(windows)]
fn fsr_pc() -> Result<()> {
    use victory_hle::modules::fidelityfx;
    let framegen = std::env::var("VICTORY_FIDELITYFX_FRAMEGEN").is_ok_and(|v| v.trim() == "1");
    if !fidelityfx::asked() {
        if framegen {
            println!("fidelityfx     VICTORY_FIDELITYFX_FRAMEGEN=1 needs VICTORY_FSR_PC=1 (its inputs are the PC upscaler's): off");
        }
        return Ok(());
    }
    let dir = fidelityfx::dir().context(
        "VICTORY_FSR_PC=1 needs AMD's amd_fidelityfx_upscaler_dx12.dll: set VICTORY_FIDELITYFX_DIR to its folder \
         (or put a fidelityfx folder beside victory.exe)",
    )?;
    let version = fidelityfx::use_host_dir(&dir)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("VICTORY_FSR_PC=1: loading the PC FidelityFX upscaler from {}", dir.display()))?;
    println!("fidelityfx     PC upscaler {version} from {} (VICTORY_FSR_PC=1)", dir.display());
    if victory_loader::resolution::asked_upscaler() == Some(6) {
        println!(
            "fidelityfx     VICTORY_UPSCALER=6 picks the title's TAA: the FidelityFX path, and so the PC upscaler, is not taken \
             (unset it or set 7)"
        );
    }
    Ok(())
}

/// With the PC upscaler serving the title, none of the title's console
/// FidelityFX DLLs may have been mapped (the registry answers for them).
#[cfg(windows)]
fn no_console_fidelityfx(dlls: &[(String, victory_loader::LoadedImage)]) -> Result<()> {
    if !victory_hle::modules::fidelityfx::serving() {
        return Ok(());
    }
    if let Some((name, _)) = dlls.iter().find(|(name, _)| name.to_ascii_lowercase().starts_with("amd_fidelityfx")) {
        anyhow::bail!("VICTORY_FSR_PC=1: the title's {name} was mapped although the PC upscaler serves it");
    }
    Ok(())
}

/// DLLs the host or our runtime provide are never taken from the title.
#[cfg(windows)]
fn title_dll(host: &victory_hle::HostPolicy, dll: &str) -> bool {
    !host.allows(dll) && !victory_hle::registry().iter().any(|m| m.serves(dll))
}

/// The DLLs among `imported` (the main image's static imports) that must
/// come from the title's folder (`wanted`) but were not mapped from it:
/// none of their imports can be bound. Each named once, case ignored.
#[cfg(any(windows, test))]
fn absent_title_dlls(
    imported: &[&str],
    mapped: &[&str],
    wanted: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut absent: Vec<String> = Vec::new();
    for &dll in imported {
        let known = |list: &[&str]| list.iter().any(|m| m.eq_ignore_ascii_case(dll));
        if wanted(dll) && !known(mapped) && !absent.iter().any(|a| a.eq_ignore_ascii_case(dll)) {
            absent.push(dll.to_owned());
        }
    }
    absent
}

/// Title DLLs the title loads itself (`LoadLibrary`) that nothing imports,
/// e.g. The title's upscaler behind its FidelityFX loader.
#[cfg(windows)]
struct LateDlls {
    host: victory_hle::HostPolicy,
    title_dir: std::path::PathBuf,
    cache_dir: std::path::PathBuf,
    policy: victory_loader::UnimplementedPolicy,
    /// Every title DLL mapped so far, to bind new ones against.
    mapped: std::sync::Mutex<Vec<(String, victory_loader::LoadedImage)>>,
    lock: LoaderLock,
}

#[cfg(windows)]
impl LateDlls {
    /// Every `LoadLibrary` of the title comes here first. Returns a title
    /// image called `file`, mapping it and the title DLLs it needs first,
    /// binding them and running their `DllMain` on the calling thread, as
    /// the Windows loader would; `None` if `file` is no title image.
    fn load(
        &self,
        file: &str,
        show: impl Fn(&str, victory_loader::BindReport),
    ) -> Result<Option<usize>> {
        use victory_hle::runtime::{forget_image, image_named, set_image_path};
        // Waits while another thread initialises a DLL; a `DllMain` that
        // loads another DLL re-enters.
        self.lock.hold(|| {
            if let Some(base) = image_named(file) {
                return Ok(Some(base));
            }
            let new = {
                let mut mapped = self.mapped.lock().unwrap_or_else(|e| e.into_inner());
                let wanted = |dll: &str| title_dll(&self.host, dll) && image_named(dll).is_none();
                let new = victory_loader::load_title_dll(
                    file,
                    &self.title_dir,
                    &self.cache_dir,
                    &wanted,
                )?;
                let hle = victory_hle::HleResolver::new(self.host.clone());
                let old = victory_loader::WithTitleDlls {
                    inner: &hle,
                    dlls: &mapped,
                };
                let resolver = victory_loader::WithTitleDlls {
                    inner: &old,
                    dlls: &new,
                };
                for (name, dll) in &new {
                    println!(
                        "title dll      {name} at {:#x} (loaded by the title)",
                        dll.base()
                    );
                    show(name, dll.bind_imports(&resolver, self.policy)?);
                    set_image_path(dll.base(), &self.title_dir.join(name));
                }
                // Visible before their `DllMain`s run, which may load more.
                mapped.extend(new.iter().cloned());
                new
            };
            let failed = new.iter().enumerate().find_map(|(i, (name, dll))| {
                // SAFETY: bound above, dependencies attached first.
                let attached = unsafe { dll.attach() };
                attached
                    .err()
                    .map(|e| (i, e.context(format!("attaching {name}"))))
            });
            let Some((i, error)) = failed else {
                return Ok(new.last().map(|(_, dll)| dll.base()));
            };
            // As `LoadLibrary` does when a `DllMain` fails: detach what this
            // load attached (the failed one too) and unmap all of it.
            let bases: Vec<_> = new.iter().map(|(_, d)| d.base()).collect();
            self.mapped
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(_, d)| !bases.contains(&d.base()));
            for (_, done) in new[..=i].iter().rev() {
                // SAFETY: attached (or failing to) on this thread just now.
                unsafe { done.detach() };
            }
            for (_, dll) in new {
                forget_image(dll.base());
                // SAFETY: detached, and no title code holds it yet.
                unsafe { dll.unload() };
            }
            Err(error)
        })
    }
}

/// The Windows loader lock's shape: one thread at a time, re-entered by
/// the thread that holds it.
#[cfg(windows)]
#[derive(Default)]
struct LoaderLock {
    owner: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    free: std::sync::Condvar,
}

#[cfg(windows)]
impl LoaderLock {
    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        let me = std::thread::current().id();
        let lock = || self.owner.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut owner = lock();
            while owner.0.is_some_and(|o| o != me) {
                owner = self.free.wait(owner).unwrap_or_else(|e| e.into_inner());
            }
            *owner = (Some(me), owner.1 + 1);
        }
        let result = f();
        let mut owner = lock();
        owner.1 -= 1;
        if owner.1 == 0 {
            owner.0 = None;
            self.free.notify_one();
        }
        result
    }
}

#[cfg(test)]
mod absent_tests {
    use super::absent_title_dlls;

    #[test]
    fn title_dlls_missing_from_the_folder_are_named_once() {
        // The host provides kernel32, our runtime d3d12_xs; the rest are the
        // title's own (#930: the four DLLs beside the executable missing).
        let wanted = |dll: &str| {
            !["KERNEL32.dll", "d3d12_xs.dll"]
                .iter()
                .any(|h| h.eq_ignore_ascii_case(dll))
        };
        let imported = [
            "KERNEL32.dll",
            "d3d12_xs.dll",
            "XboxBvhBuilder.dll",
            "MSVCP140.dll",
            "Bink2Scarlett.dll",
            "xboxbvhbuilder.dll",
        ];
        let mapped = ["msvcp140.dll"];
        assert_eq!(
            absent_title_dlls(&imported, &mapped, &wanted),
            ["XboxBvhBuilder.dll", "Bink2Scarlett.dll"]
        );
    }

    #[test]
    fn a_complete_package_has_nothing_absent() {
        let wanted = |dll: &str| dll.starts_with("Title");
        assert!(absent_title_dlls(&["Title.dll", "Host.dll"], &["TITLE.DLL"], &wanted).is_empty());
        assert!(absent_title_dlls(&[], &[], &wanted).is_empty());
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::sync::{Arc, Mutex};

    #[test]
    fn loader_lock_is_reentrant_and_exclusive() {
        let lock = Arc::new(super::LoaderLock::default());
        assert_eq!(lock.hold(|| lock.hold(|| 7)), 7);
        let order = Arc::new(Mutex::new(Vec::new()));
        let other = lock.hold(|| {
            let (theirs, their_order) = (lock.clone(), order.clone());
            let other = std::thread::spawn(move || {
                theirs.hold(|| their_order.lock().unwrap().push(2));
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            order.lock().unwrap().push(1);
            other
        });
        other.join().unwrap();
        assert_eq!(*order.lock().unwrap(), [1, 2]);
    }

    #[test]
    fn cpu_feature_check_matches_host() {
        let skip = std::env::var(super::SKIP_CPU_CHECK_ENV).ok();
        #[cfg(target_arch = "x86_64")]
        let expected_ok =
            std::arch::is_x86_feature_detected!("avx2") || skip.as_deref() == Some("1");
        #[cfg(not(target_arch = "x86_64"))]
        let expected_ok = true;
        assert_eq!(super::check_cpu_features().is_ok(), expected_ok);
    }
}

#[cfg(test)]
mod cpu_check_tests {
    use super::{SKIP_CPU_CHECK_ENV, check_cpu_features_with};

    #[test]
    fn avx2_present_passes() {
        assert!(check_cpu_features_with(true, None).is_ok());
        assert!(check_cpu_features_with(true, Some("0")).is_ok());
        assert!(check_cpu_features_with(true, Some("1")).is_ok());
    }

    #[test]
    fn avx2_missing_fails_with_clear_error() {
        for skip in [None, Some(""), Some("0"), Some("true")] {
            let err = check_cpu_features_with(false, skip).unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("AVX2"), "unexpected error: {msg}");
            assert!(msg.contains("Xbox Series"), "unexpected error: {msg}");
            assert!(msg.contains(SKIP_CPU_CHECK_ENV), "unexpected error: {msg}");
        }
    }

    #[test]
    fn skip_env_var_bypasses_missing_avx2() {
        assert!(check_cpu_features_with(false, Some("1")).is_ok());
    }
}

#[cfg(test)]
mod watchdog_tests {
    use super::{WATCHDOG_QUIT, WATCHDOG_TRAP_BYTES, title_watchdog_refused};

    fn section(rva: u32, size: u32, characteristics: u32) -> victory_pe::SectionInfo {
        victory_pe::SectionInfo {
            name: String::new(),
            rva,
            virtual_size: size,
            file_offset: 0,
            file_size: 0,
            characteristics,
        }
    }

    /// (nv aee4c45a) The flag is set only where the trap's bytes are those
    /// found and the flag's section is written; nothing is read past the
    /// image.
    #[test]
    fn the_watchdog_is_told_to_quit_only_where_it_was_found() {
        let size = WATCHDOG_QUIT + 0x1000;
        let code = section(0x1000, 0x500_0000, 0x6000_0020);
        let data = section(0x700_0000, 0x20_0000, 0xc000_0040);
        let trap = || WATCHDOG_TRAP_BYTES.to_vec();
        assert_eq!(title_watchdog_refused(size, &[code.clone(), data.clone()], trap), None);
        // Another build of the title: other bytes there.
        let other = title_watchdog_refused(size, &[code.clone(), data], || vec![0x90; 11]);
        assert!(other.is_some_and(|why| why.contains("not the trap's")));
        // The flag in a section the title only reads.
        let read_only = section(0x700_0000, 0x20_0000, 0x4000_0040);
        let other = title_watchdog_refused(size, &[code, read_only], trap);
        assert!(other.is_some_and(|why| why.contains("no section")));
        // An image too small for either: its bytes are not read.
        let read = std::cell::Cell::new(false);
        let small = title_watchdog_refused(0x1000, &[], || {
            read.set(true);
            Vec::new()
        });
        assert!(small.is_some() && !read.get());
    }
}

#[cfg(not(windows))]
pub fn run(_: &Path, _: Unimplemented, _: bool, _: bool, _: Console) -> Result<()> {
    anyhow::bail!("running titles requires Windows")
}
