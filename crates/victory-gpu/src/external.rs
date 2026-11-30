//! Host work that a host library records into a title's command list in
//! place of a console one (AMD's PC FidelityFX upscaler, `VICTORY_FSR_PC=1`,
//! served by `victory_hle::modules::fidelityfx`): the host device, a title
//! texture's host copy in the state the library is told, and the host list
//! itself. Also the loading of such a library (only with a valid AMD
//! signature) and the counters of what it did, logged on the frame-rate line.
//!
//! (Local port, 2026-11-29, of crossducking/RAZDA4A-XEN `dev` 76b5813,
//! `crates/victory-gpu/src/external.rs`, GPL-3.0-or-later; the signature
//! check is trustno1-coder/VIctory-NVIDIA's `streamline.rs` `verify_signature`,
//! with the signer's name checked as well. Nothing here runs unless the HLE
//! module asks.)

use std::ffi::{CStr, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::core::Interface;

use crate::object::This;

/// The host D3D12 device (an `ID3D12Device` pointer the host keeps for the
/// run), created on first use; `None` without a host GPU.
pub fn host_device() -> Option<*mut c_void> {
    crate::host::host().map(|h| h.device.as_raw())
}

/// A title texture's host copy, as a host library is given it: the host
/// resource (an `ID3D12Resource` the list keeps until it is reset), the
/// host state it is in, and its size and format.
#[derive(Clone, Copy, Debug)]
pub struct Bound {
    pub resource: *mut c_void,
    pub state: u32,
    pub width: u64,
    pub height: u32,
    pub format: u32,
}

/// The active host list for one synchronous external recording call.
pub struct Recording<'a>(&'a crate::host::HostList);

impl Recording<'_> {
    /// Moves a title texture (`resource`, one of our console resources) to
    /// `state` (a host state) for the library. The list holds the host copy
    /// through its submission. The state it is in afterwards may have lost
    /// bits the host texture's flags forbid (`crate::host::legal_state`).
    pub fn texture(&self, resource: *const c_void, state: u32) -> Option<Bound> {
        let resource: This = resource.cast();
        let texture = crate::resource::host_resource(resource)?.clone();
        crate::list::ensure_state(self.0, resource, state);
        self.0.keep(&texture);
        let state = crate::host::legal_state(&texture, state);
        // SAFETY: a live texture.
        let desc = unsafe { texture.GetDesc() };
        Some(Bound {
            resource: texture.as_raw(),
            state,
            width: desc.Width,
            height: desc.Height,
            format: desc.Format.0 as u32,
        })
    }

    /// Brings a title texture the library reads up to date, as a compute
    /// shader's view of it would be (`crate::draw::readable`): an alias's
    /// texels, a texture the title fills uploaded, a depth texture's twin's
    /// writes copied back first.
    pub fn prepare_input(&self, resource: *const c_void) -> Option<()> {
        let resource: This = resource.cast();
        let texture = crate::resource::host_resource(resource)?;
        let aliased = crate::resource::alias_of(resource)
            .is_some_and(|source| crate::texture::alias(self.0, resource, source.get()));
        if !aliased && crate::texture::title_written(texture) {
            crate::texture::upload_from(self.0, resource, 0);
        }
        self.0.twin_use(resource, false, false);
        Some(())
    }

    /// The host list (an `ID3D12GraphicsCommandList` pointer), open, at the
    /// title's place in its list.
    pub fn commands(&self) -> *mut c_void {
        self.0.list.as_raw()
    }

    /// At a host upscale recorded here: its depth and motion textures
    /// (title resources) and constants feed frame generation for the next
    /// present, once this list has been submitted. Nothing when frame
    /// generation is off.
    pub fn frame_generation_inputs(&self, depth: *const c_void, motion: *const c_void, frame: FrameInputs) {
        if !crate::framegen::enabled() {
            return;
        }
        let (Some(depth), Some(motion)) =
            (crate::resource::host_copy(depth.cast()), crate::resource::host_copy(motion.cast()))
        else {
            return;
        };
        crate::framegen::record(self.0, crate::framegen::Inputs { depth, motion, frame });
    }
}

/// What frame generation needs of an upscaled frame besides its depth and
/// motion vectors: the upscale's constants (as its description has them)
/// and the motion and depth bits of its creation flags.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameInputs {
    pub render: [u32; 2],
    /// The upscaler context's largest render size (its creation's): the
    /// generator is made for it, so a render size that changes from frame
    /// to frame does not make another.
    pub max_render: [u32; 2],
    pub jitter: [f32; 2],
    pub motion_scale: [f32; 2],
    pub frame_time_ms: f32,
    pub reset: bool,
    /// Near, far, vertical field of view, metres per view-space unit.
    pub camera: [f32; 4],
    pub flags: u32,
    /// The FidelityFX descriptions of the depth and motion textures.
    pub depth_desc: [u32; 8],
    pub motion_desc: [u32; 8],
}

/// Whether frame generation was asked for (`VICTORY_FIDELITYFX_FRAMEGEN=1`
/// with `VICTORY_FSR_PC=1`), whether or not it loaded.
pub fn frame_generation_asked() -> bool {
    crate::framegen::asked()
}

/// Turns on AMD frame generation for upscaled frames with
/// `amd_fidelityfx_framegeneration_dx12.dll` from `dir`: the presenter's
/// swap chain becomes its proxy. The DLL's path, or why not.
pub fn use_frame_generation(dir: &Path) -> Result<String, String> {
    crate::framegen::load(dir)
}

/// Whether the inputs of an upscale wait for the next present (an upscale
/// was recorded with frame generation on and its list was submitted).
pub fn frame_generation_pending() -> bool {
    crate::framegen::pending()
}

/// The producer recorded its output on the host's command list.
pub fn output_written(resource: *const c_void) {
    crate::texture::host_written(resource.cast());
}

/// Settles submitted title work before a provider's private GPU resources
/// are released.
pub fn finish_submitted() {
    crate::queue::before_sync();
    crate::host::settle_for_fence();
}

/// Runs `f` with the host list behind the title list `list` (open for
/// recording); `None` without one. What `f` binds (descriptor heaps, root
/// signatures, pipeline) is bound again before the list's next draw or
/// dispatch.
pub fn record<R>(list: *const c_void, f: impl FnOnce(&Recording<'_>) -> R) -> Option<R> {
    let list = crate::list::thin::for_external(list.cast())?;
    let mut out = None;
    crate::list::with_state(list, |host, state| {
        out = Some(f(&Recording(host)));
        state.external_compute();
    });
    out
}

/// A DLL of AMD's, loaded from its own folder (and System32 for what it
/// needs) once its signature was found valid and AMD's. Freed when dropped.
pub struct Library {
    module: windows_sys::Win32::Foundation::HMODULE,
    path: PathBuf,
}

// SAFETY: a module handle; the code it names is the DLL's.
unsafe impl Send for Library {}
// SAFETY: as above.
unsafe impl Sync for Library {}

impl Library {
    /// An export of it.
    pub fn proc(&self, name: &CStr) -> Option<*const c_void> {
        // SAFETY: a loaded module and a NUL-terminated name.
        unsafe { windows_sys::Win32::System::LibraryLoader::GetProcAddress(self.module, name.as_ptr().cast()) }
            .map(|f| f as *const c_void)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: this owns the reference LoadLibraryExW took.
        unsafe { windows_sys::Win32::Foundation::FreeLibrary(self.module) };
    }
}

/// The part of the signer's name a DLL of AMD's has (its certificate's
/// common name is "Advanced Micro Devices").
const AMD_SIGNER: &str = "Advanced Micro Devices";

/// Loads `dll` from `dir`, only if its Authenticode signature is valid and
/// AMD's (checked without going online).
pub fn load_signed(dir: &Path, dll: &str) -> Result<Library, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    // The search flags below want a full path.
    let path = std::path::absolute(dir.join(dll)).map_err(|e| e.to_string())?;
    if !path.is_file() {
        return Err(format!("no {dll} in {}", dir.display()));
    }
    let signer = signer(&path)?;
    if !signer.starts_with(AMD_SIGNER) {
        return Err(format!("{} is signed by {signer:?}, not by AMD; not loaded", path.display()));
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // Its own folder and System32 only, never the current folder.
    let search = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
    // SAFETY: a NUL-terminated full path to a DLL whose signature was checked.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), search) };
    if module.is_null() {
        return Err(format!("{} did not load ({})", path.display(), std::io::Error::last_os_error()));
    }
    tracing::info!(target: "victory_gpu::host", dll = %path.display(), signer, "AMD FidelityFX: a DLL with a valid AMD signature loaded");
    Ok(Library { module, path })
}

/// The name of whoever signed `path`, if its Authenticode signature is valid
/// (no revocation checks, nothing fetched).
fn signer(path: &Path) -> Result<String, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
    use windows_sys::Win32::Security::WinTrust::*;
    let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: file.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: filled structures that live through the calls below.
    let code = unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) };
    let name = (code == 0)
        .then(|| {
            // SAFETY: the state the verification left open: its signer's chain.
            unsafe {
                let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
                if provider.is_null() {
                    return None;
                }
                let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
                if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
                    return None;
                }
                let cert = (*(*signer).pasCertChain).pCert;
                if cert.is_null() {
                    return None;
                }
                let mut name = [0u16; 256];
                let n = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, std::ptr::null(), name.as_mut_ptr(), name.len() as u32);
                // (n counts the NUL.)
                Some(String::from_utf16_lossy(&name[..(n as usize).saturating_sub(1).min(name.len())]))
            }
        })
        .flatten();
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above; closes the state the first call opened.
    unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) };
    if code != 0 {
        return Err(format!("{} is not validly signed ({:#x})", path.display(), code as u32));
    }
    name.ok_or_else(|| format!("{}: no signer's name in its signature", path.display()))
}

/// Upscales the PC upscaler ran for the title, and ones it refused or that
/// could not be recorded.
static UPSCALES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The PC upscaler's provider version, once chosen.
static PROVIDER: OnceLock<String> = OnceLock::new();

/// The PC upscaler serves the title's FidelityFX calls with the provider
/// `version` (as the SDK names it).
pub fn upscaler_chosen(version: &str) {
    let _ = PROVIDER.set(version.to_owned());
}

/// One title upscale served by the PC upscaler (`ok`), or refused.
pub fn upscaled(ok: bool) {
    UPSCALES[usize::from(!ok)].fetch_add(1, Relaxed);
}

/// The frame-rate line's part (every 5 s): what the PC upscaler and frame
/// generation did. Nothing while both are off.
pub(crate) fn line() {
    let Some(provider) = PROVIDER.get() else {
        return;
    };
    let [served, refused] = [0, 1].map(|i| UPSCALES[i].load(Relaxed));
    // (With the frame-rate line's target, which the launcher's log keeps.)
    tracing::info!(
        target: "victory_gpu::host",
        "FidelityFX (VICTORY_FSR_PC): {served} upscales served by the PC upscaler since the start, {refused} refused \
         or not recorded; provider {provider}"
    );
    crate::framegen::line();
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_amd_signed_dlls_load() {
        let dir = tempfile::tempdir().unwrap();
        // Missing.
        let missing = super::load_signed(dir.path(), "amd_fidelityfx_upscaler_dx12.dll").err().unwrap();
        assert!(missing.contains("no amd_fidelityfx_upscaler_dx12.dll"), "{missing}");
        // Not signed at all.
        std::fs::write(dir.path().join("unsigned.dll"), b"MZ not a real image").unwrap();
        let unsigned = super::load_signed(dir.path(), "unsigned.dll").err().unwrap();
        assert!(unsigned.contains("not validly signed"), "{unsigned}");
        // Signed, but by Microsoft.
        let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        if system.join("dxgi.dll").is_file() {
            match super::signer(&system.join("dxgi.dll")) {
                Ok(name) => {
                    assert!(!name.starts_with(super::AMD_SIGNER), "{name}");
                    let refused = super::load_signed(&system, "dxgi.dll").err().unwrap();
                    assert!(refused.contains("not by AMD"), "{refused}");
                }
                // System files are catalog-signed: no embedded signature to read.
                Err(why) => assert!(why.contains("not validly signed"), "{why}"),
            }
        }
        // AMD's own, where they are.
        if let Some(amd) = std::env::var_os("VICTORY_FIDELITYFX_DIR") {
            let amd = std::path::PathBuf::from(amd);
            let name = super::signer(&amd.join("amd_fidelityfx_upscaler_dx12.dll")).unwrap();
            assert!(name.starts_with(super::AMD_SIGNER), "{name}");
            eprintln!("signer of the PC upscaler: {name}");
        }
    }
}
