//! The title's life cycle. A console title is never told it is closing:
//! quitting it or launching a new game first constrains it (its
//! constrained-change routines run), then suspends it (its suspend routines
//! run, and it has a second to save) and then ends the process. Closing the
//! title's window does the same here; a new launch then starts `victory`
//! again, which waits for this process to be gone.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
#![allow(clippy::too_many_arguments)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_F8;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, MOUSE_VIRTUAL_DESKTOP, RAWINPUT,
    RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{self as wm, HMENU};
use windows_sys::core::{PCSTR, PCWSTR, w};

use crate::modules::gameinput::{MouseMode, mouse_config};
use crate::{HleModule, hle_export};

/// A suspend routine (`quiesced`) or a constrained-change routine
/// (`constrained`): both take a flag and the title's context.
type Routine = extern "system" fn(flag: u8, context: *mut c_void);

/// Registration id, routine and context.
type Registration = (usize, Routine, usize);

/// Each suspend routine.
static ROUTINES: Mutex<Vec<Registration>> = Mutex::new(Vec::new());

/// Each constrained-change routine.
static CONSTRAINED: Mutex<Vec<Registration>> = Mutex::new(Vec::new());

fn routines() -> MutexGuard<'static, Vec<Registration>> {
    ROUTINES.lock().unwrap_or_else(|e| e.into_inner())
}

fn constrained() -> MutexGuard<'static, Vec<Registration>> {
    CONSTRAINED.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long the console lets suspend routines run before it ends the title.
const SUSPEND_DEADLINE: Duration = Duration::from_secs(1);

const ERROR_INVALID_PARAMETER: u32 = 87;

/// Adds `routine` to `list` and writes its registration id.
fn register(
    mut list: MutexGuard<'static, Vec<Registration>>,
    routine: Option<Routine>,
    context: *mut c_void,
    registration: *mut usize,
) -> u32 {
    let Some(routine) = routine else {
        return ERROR_INVALID_PARAMETER;
    };
    if registration.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    list.push((id, routine, context as usize));
    // SAFETY: checked non-null; the title passes room for its registration.
    unsafe { registration.write(id) };
    0
}

pub extern "system" fn RegisterAppStateChangeNotification(
    routine: Option<Routine>,
    context: *mut c_void,
    registration: *mut usize,
) -> u32 {
    register(routines(), routine, context, registration)
}

pub extern "system" fn UnregisterAppStateChangeNotification(registration: usize) {
    routines().retain(|&(id, ..)| id != registration);
}

/// The host's own version never calls the routine (a desktop app is never
/// constrained), so a title waiting for it would never suspend.
pub extern "system" fn RegisterAppConstrainedChangeNotification(
    routine: Option<Routine>,
    context: *mut c_void,
    registration: *mut usize,
) -> u32 {
    register(constrained(), routine, context, registration)
}

pub extern "system" fn UnregisterAppConstrainedChangeNotification(registration: usize) {
    constrained().retain(|&(id, ..)| id != registration);
}

/// The window procedure a title window had before ours.
const TITLE_PROC: PCWSTR = w!("victory.wndproc");

pub extern "system" fn CreateWindowExW(
    ex_style: u32,
    class: PCWSTR,
    name: PCWSTR,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    menu: HMENU,
    instance: HINSTANCE,
    param: *const c_void,
) -> HWND {
    let (x, y, width, height) = fit(parent, x, y, width, height);
    // SAFETY: the title's own arguments, forwarded (the size fitted).
    let hwnd = unsafe {
        wm::CreateWindowExW(
            ex_style, class, name, style, x, y, width, height, parent, menu, instance, param,
        )
    };
    hook(hwnd);
    hwnd
}

/// See [`CreateWindowExW`].
pub extern "system" fn CreateWindowExA(
    ex_style: u32,
    class: PCSTR,
    name: PCSTR,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    menu: HMENU,
    instance: HINSTANCE,
    param: *const c_void,
) -> HWND {
    let (x, y, width, height) = fit(parent, x, y, width, height);
    // SAFETY: the title's own arguments, forwarded (the size fitted).
    let hwnd = unsafe {
        wm::CreateWindowExA(
            ex_style, class, name, style, x, y, width, height, parent, menu, instance, param,
        )
    };
    hook(hwnd);
    hwnd
}

/// A console title sizes its window to its render target (
/// the title: 3840x2160 on a Series X), which can exceed the host's screen.
/// A top-level window larger than the work area is shrunk to fit, keeping
/// its proportions, and centred; what it shows is scaled to it (the swap
/// chain stretches). `VICTORY_WINDOW_MAX=WIDTHxHEIGHT` applies a smaller
/// limit without changing the title's render targets.
fn fit(parent: HWND, x: i32, y: i32, width: i32, height: i32) -> (i32, i32, i32, i32) {
    let mut area = RECT::default();
    // SAFETY: `area` receives the primary monitor's work area.
    let known =
        unsafe { wm::SystemParametersInfoW(wm::SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0) };
    let limit = window_limit();
    let fitted = fit_with_limit(&area, width, height, limit);
    if !parent.is_null() || known == 0 || fitted == (width, height) {
        return (x, y, width, height);
    }
    tracing::info!(width, height, to = ?fitted, ?limit, "title window fitted to the screen");
    let (w, h) = fitted;
    let left = area.left + (area.right - area.left - w) / 2;
    let top = area.top + (area.bottom - area.top - h) / 2;
    (left, top, w, h)
}

fn parse_window_limit(value: &str) -> Option<(i32, i32)> {
    let (width, height) = value.trim().split_once(['x', 'X'])?;
    let (width, height) = (width.trim().parse().ok()?, height.trim().parse().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

fn window_limit() -> Option<(i32, i32)> {
    static LIMIT: std::sync::OnceLock<Option<(i32, i32)>> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        let value = std::env::var_os("VICTORY_WINDOW_MAX")?;
        let parsed = value.to_str().and_then(parse_window_limit);
        if parsed.is_none() {
            tracing::warn!(
                ?value,
                "ignoring invalid VICTORY_WINDOW_MAX; expected positive WIDTHxHEIGHT"
            );
        }
        parsed
    })
}

fn fit_with_limit(
    area: &RECT,
    width: i32,
    height: i32,
    limit: Option<(i32, i32)>,
) -> (i32, i32) {
    let Some((max_width, max_height)) = limit else {
        return fit_into(area, width, height);
    };
    let bounded = RECT {
        left: 0,
        top: 0,
        right: (area.right - area.left).min(max_width),
        bottom: (area.bottom - area.top).min(max_height),
    };
    fit_into(&bounded, width, height)
}

/// `width` x `height` scaled down to fit `area`, or unchanged if it fits
/// (or is `CW_USEDEFAULT`).
fn fit_into(area: &RECT, width: i32, height: i32) -> (i32, i32) {
    let (aw, ah) = (area.right - area.left, area.bottom - area.top);
    if width <= 0 || height <= 0 || aw <= 0 || ah <= 0 || (width <= aw && height <= ah) {
        return (width, height);
    }
    let scale = f64::min(
        f64::from(aw) / f64::from(width),
        f64::from(ah) / f64::from(height),
    );
    (
        (f64::from(width) * scale) as i32,
        (f64::from(height) * scale) as i32,
    )
}

/// Puts our procedure in front of the title's.
fn hook(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    // SAFETY: a window this thread just created. The title's procedure is
    // stored before ours can run.
    unsafe {
        let title = wm::GetWindowLongPtrW(hwnd, wm::GWLP_WNDPROC);
        wm::SetPropW(hwnd, TITLE_PROC, title as *mut c_void);
        wm::SetWindowLongPtrW(hwnd, wm::GWLP_WNDPROC, window_proc as *const () as isize);
    }
    // A window shown and activated as it was made had its activation before
    // our procedure was in front of the title's.
    capture_mouse(hwnd, true);
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    mouse_message(hwnd, message, wparam, lparam);
    // A user close (close button, Alt+F4, window or taskbar menu); a
    // console title never sees one, nor a WM_CLOSE from it.
    if message == wm::WM_SYSCOMMAND && wparam & 0xFFF0 == wm::SC_CLOSE as usize {
        end_title("window closed", Box::new(|| {}));
        return 0;
    }
    // Alt or F10 puts a window into menu mode: the system runs a modal menu
    // loop on the thread that owns the window, which is the title's. The
    // title then stops (no frames, no input) until a key ends the loop, and
    // nothing shows it, since the window has no menu bar;
    // the title aborts itself about half a minute later. A console has no window
    // menu. The mouse still opens it from the title bar.
    if message == wm::WM_SYSCOMMAND && wparam & 0xFFF0 == wm::SC_KEYMENU as usize {
        return 0;
    }
    // SAFETY: the procedure `hook` stored, called the way the system would.
    unsafe {
        let title = wm::GetPropW(hwnd, TITLE_PROC);
        if message == wm::WM_NCDESTROY {
            wm::RemovePropW(hwnd, TITLE_PROC);
        }
        let title = std::mem::transmute::<*mut c_void, wm::WNDPROC>(title);
        wm::CallWindowProcW(title, hwnd, message, wparam, lparam)
    }
}

// The mouse: held in the title's window while the window is in front
// (`VICTORY_MOUSE_CAPTURE`, F8), its motion taken from raw input for the
// input poll (`gameinput`, which also reads the switches).

/// Mouse motion (counts) and wheel turn (120 a notch) from raw input since
/// the input poll last took them ([`take_mouse`]). Raw input, not the
/// cursor: it goes on at the screen's edges, and it has injected motion
/// (`SendInput`) too.
static RAW_X: AtomicI32 = AtomicI32::new(0);
static RAW_Y: AtomicI32 = AtomicI32::new(0);
static RAW_WHEEL: AtomicI32 = AtomicI32::new(0);
/// Raw mouse input has arrived; until it does, motion comes from the cursor.
static RAW_SEEN: AtomicBool = AtomicBool::new(false);
/// The window raw mouse input was asked for on (0: none yet).
static RAW_TARGET: AtomicUsize = AtomicUsize::new(0);

/// Whether the mouse is captured while the title's window is in front. It
/// begins with a click in the picture and ends when the window leaves the
/// front or with F8 ([`capture_by_click`]); with
/// `VICTORY_MOUSE_CAPTURE_AT=start` it is on from the start, as
/// `VICTORY_MOUSE_CAPTURE` says, and F8 turns it over.
static CAPTURE: LazyLock<AtomicBool> =
    LazyLock::new(|| AtomicBool::new(mouse_config().capture_at_start() && !capture_by_click()));

/// (Local, 2026-11-28.) The capture begins with a click in the picture, not
/// whenever the window comes to the front (`VICTORY_MOUSE_CAPTURE_AT=start`:
/// then, as it was for some hours). Captured at every activation, a click on
/// the title bar brought the window forward, the cursor was shut into the
/// client area at once, and the window could not be dragged or closed by its
/// frame without F8 first.
fn capture_by_click() -> bool {
    static BY_CLICK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *BY_CLICK.get_or_init(|| std::env::var_os("VICTORY_MOUSE_CAPTURE_AT").is_none_or(|v| v != "start"))
}

/// A capture: the window (0: none), its client area's centre, the cursor's
/// last place (for motion from the cursor), an absolute pointer's last place
/// (raw input) and how far the cursor's display count was lowered.
#[derive(Default)]
struct MouseCapture {
    window: usize,
    center: (i32, i32),
    reference: Option<(i32, i32)>,
    absolute: Option<(i32, i32)>,
    hidden: i32,
}

static MOUSE_CAPTURE: LazyLock<Mutex<MouseCapture>> = LazyLock::new(Mutex::default);

fn mouse_capture() -> MutexGuard<'static, MouseCapture> {
    MOUSE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the mouse needs of a title window's messages: focus, place and
/// size for the capture, `WM_INPUT` for motion, F8 to switch.
fn mouse_message(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) {
    // A key's first press, not its repeats (bit 30: it was down already).
    let pressed = |key: u16| wparam == usize::from(key) && lparam & (1 << 30) == 0;
    match message {
        wm::WM_INPUT => raw_mouse_input(lparam),
        wm::WM_KEYDOWN if pressed(VK_F8) => toggle_capture(hwnd),
        // A click in the picture (these come for the client area only; one on
        // the frame is a WM_NC... message) takes the mouse.
        wm::WM_LBUTTONDOWN | wm::WM_RBUTTONDOWN | wm::WM_MBUTTONDOWN => click_captures(hwnd),
        wm::WM_KILLFOCUS | wm::WM_NCDESTROY => let_go(hwnd),
        wm::WM_ACTIVATE if wparam & 0xFFFF == wm::WA_INACTIVE as usize => let_go(hwnd),
        wm::WM_ACTIVATE | wm::WM_SETFOCUS | wm::WM_MOVE | wm::WM_SIZE => capture_mouse(hwnd, true),
        _ => {}
    }
}

/// A click in the picture begins the capture where a click is what begins it
/// ([`capture_by_click`]) and the mouse is to be captured at all
/// (`VICTORY_MOUSE_CAPTURE`, `VICTORY_MOUSE`). The click itself is not the
/// title's: the input poll leaves out a button held as the capture begins.
fn click_captures(hwnd: HWND) {
    if !capture_by_click() || !mouse_config().capture_at_start() || CAPTURE.swap(true, Ordering::Relaxed) {
        return;
    }
    // SAFETY: a plain query.
    capture_mouse(unsafe { wm::GetAncestor(hwnd, wm::GA_ROOT) }, true);
}

/// The window leaves the front: the mouse is let go, and where a click
/// begins the capture it takes a new click to have it again (coming back by
/// a click on the frame must leave the cursor free).
fn let_go(hwnd: HWND) {
    capture_mouse(hwnd, false);
    if capture_by_click() && mouse_capture().window == 0 {
        CAPTURE.store(false, Ordering::Relaxed);
    }
}

/// Holds the cursor in `hwnd`'s client area and hides it while `active`,
/// the window is in front and not minimised and the capture is on; lets it
/// go otherwise. On the window's thread, whose the cursor's display count
/// is. Raw mouse input is asked for on the window that captures.
fn capture_mouse(hwnd: HWND, active: bool) {
    let mut state = mouse_capture();
    // SAFETY: plain queries.
    let active = active
        && CAPTURE.load(Ordering::Relaxed)
        && unsafe {
            wm::GetParent(hwnd).is_null()
                && wm::GetForegroundWindow() == hwnd
                && wm::IsIconic(hwnd) == 0
        };
    if !active {
        if state.window == hwnd as usize {
            release(&mut state);
        }
        return;
    }
    if state.window != 0 && state.window != hwnd as usize {
        return;
    }
    let Some(area) = client_area(hwnd) else {
        return;
    };
    // SAFETY: a rectangle of ours.
    if unsafe { wm::ClipCursor(&area) } == 0 {
        return;
    }
    if state.window == 0 {
        // SAFETY: plain calls; `release` raises the count again.
        unsafe {
            state.hidden = 1 + (wm::ShowCursor(0) + 1).max(0);
            for _ in 1..state.hidden {
                wm::ShowCursor(0);
            }
        }
        register_raw_mouse(hwnd);
        tracing::info!(
            left = area.left,
            top = area.top,
            right = area.right,
            bottom = area.bottom,
            "mouse captured (F8 frees it)"
        );
    }
    let center = ((area.left + area.right) / 2, (area.top + area.bottom) / 2);
    if state.center != center {
        state.reference = None;
    }
    state.window = hwnd as usize;
    state.center = center;
}

/// Frees the cursor and shows it again (on the capturing window's thread).
fn release(state: &mut MouseCapture) {
    // SAFETY: plain calls; the display count goes back to where it was.
    unsafe {
        wm::ClipCursor(std::ptr::null());
        for _ in 0..state.hidden {
            wm::ShowCursor(1);
        }
    }
    *state = MouseCapture::default();
    tracing::info!("mouse released");
}

/// F8 captures the mouse or frees it, so that the pointer can leave the
/// window without the window losing focus.
fn toggle_capture(hwnd: HWND) {
    if mouse_config().mode == MouseMode::Off {
        return;
    }
    let on = !CAPTURE.fetch_xor(true, Ordering::Relaxed);
    tracing::info!(on, "mouse capture switched (F8)");
    if on {
        // SAFETY: a plain query.
        capture_mouse(unsafe { wm::GetAncestor(hwnd, wm::GA_ROOT) }, true);
    } else {
        let mut state = mouse_capture();
        if state.window != 0 {
            release(&mut state);
        }
    }
}

/// `hwnd`'s client area on the screen, `None` while it has none.
fn client_area(hwnd: HWND) -> Option<RECT> {
    let mut info = wm::WINDOWINFO {
        cbSize: size_of::<wm::WINDOWINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is sized as the call wants.
    let known = unsafe { wm::GetWindowInfo(hwnd, &mut info) } != 0;
    let area = info.rcClient;
    (known && area.right > area.left && area.bottom > area.top).then_some(area)
}

/// Asks for the mouse's raw input on `hwnd`. Without `RIDEV_INPUTSINK` it
/// comes only while the window is in front.
fn register_raw_mouse(hwnd: HWND) {
    if RAW_TARGET.swap(hwnd as usize, Ordering::Relaxed) == hwnd as usize {
        return;
    }
    // Generic desktop page, mouse.
    let device = RAWINPUTDEVICE {
        usUsagePage: 0x01,
        usUsage: 0x02,
        dwFlags: 0,
        hwndTarget: hwnd,
    };
    // SAFETY: one device, sized as the call wants.
    let size = size_of::<RAWINPUTDEVICE>() as u32;
    if unsafe { RegisterRawInputDevices(&device, 1, size) } != 0 {
        tracing::info!(window = hwnd as usize, "raw mouse input asked for");
    } else {
        RAW_TARGET.store(0, Ordering::Relaxed);
        let error = std::io::Error::last_os_error();
        tracing::warn!(%error, "no raw mouse input; motion comes from the cursor");
    }
}

/// One `WM_INPUT`: the mouse's motion and wheel turn, for the next poll.
fn raw_mouse_input(lparam: LPARAM) {
    let mut input = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let header = size_of::<RAWINPUTHEADER>() as u32;
    // SAFETY: room for `size` bytes; the handle is the message's.
    let read = unsafe {
        GetRawInputData(lparam as HRAWINPUT, RID_INPUT, (&raw mut input).cast(), &mut size, header)
    };
    if read == u32::MAX || read == 0 || input.header.dwType != RIM_TYPEMOUSE {
        return;
    }
    // SAFETY: a mouse's input, as its header says.
    let (mouse, buttons) = unsafe { (input.data.mouse, input.data.mouse.Anonymous.Anonymous) };
    let (dx, dy) = if mouse.usFlags & MOUSE_MOVE_ABSOLUTE == 0 {
        (mouse.lLastX, mouse.lLastY)
    } else {
        let screen = screen_size(mouse.usFlags & MOUSE_VIRTUAL_DESKTOP != 0);
        let place = (mouse.lLastX, mouse.lLastY);
        absolute_motion(&mut mouse_capture().absolute, place, screen)
    };
    RAW_X.fetch_add(dx, Ordering::Relaxed);
    RAW_Y.fetch_add(dy, Ordering::Relaxed);
    if u32::from(buttons.usButtonFlags) & wm::RI_MOUSE_WHEEL != 0 {
        // The turn is signed.
        let turn = i32::from(buttons.usButtonData as i16);
        RAW_WHEEL.fetch_add(turn, Ordering::Relaxed);
    }
    if !RAW_SEEN.swap(true, Ordering::Relaxed) {
        tracing::info!(dx, dy, "raw mouse input arrives (WM_INPUT)");
    }
}

/// The screen an absolute pointer's place spans, in pixels.
fn screen_size(virtual_desktop: bool) -> (i32, i32) {
    let (width, height) = if virtual_desktop {
        (wm::SM_CXVIRTUALSCREEN, wm::SM_CYVIRTUALSCREEN)
    } else {
        (wm::SM_CXSCREEN, wm::SM_CYSCREEN)
    };
    // SAFETY: plain queries.
    unsafe { (wm::GetSystemMetrics(width), wm::GetSystemMetrics(height)) }
}

/// An absolute pointer's motion (a tablet, a remote desktop): it reports
/// its place, 0 to 65535 across `screen` (pixels); the motion is its change
/// of place in pixels since its last report, none at its first.
fn absolute_motion(
    last: &mut Option<(i32, i32)>,
    (x, y): (i32, i32),
    screen: (i32, i32),
) -> (i32, i32) {
    let pixel = |v: i32, size: i32| (i64::from(v) * i64::from(size) / 65536) as i32;
    let place = (pixel(x, screen.0), pixel(y, screen.1));
    let motion = last.map_or((0, 0), |(lx, ly)| (place.0 - lx, place.1 - ly));
    *last = Some(place);
    motion
}

/// One poll's mouse, for `gameinput`.
pub(crate) struct MouseMotion {
    /// Motion in counts, y downwards.
    pub(crate) dx: i64,
    pub(crate) dy: i64,
    /// Wheel turn, 120 a notch, up positive.
    pub(crate) wheel: i32,
}

/// The mouse since the input poll last asked, while a window of the title
/// has it captured and is in front; `None` otherwise (and what came
/// meanwhile is dropped).
pub(crate) fn take_mouse() -> Option<MouseMotion> {
    let (x, y) = (RAW_X.swap(0, Ordering::Relaxed), RAW_Y.swap(0, Ordering::Relaxed));
    let wheel = RAW_WHEEL.swap(0, Ordering::Relaxed);
    let mut state = mouse_capture();
    // SAFETY: a plain query.
    let front = unsafe { wm::GetForegroundWindow() } as usize;
    if !CAPTURE.load(Ordering::Relaxed) || state.window == 0 || front != state.window {
        return None;
    }
    let (dx, dy) = if RAW_SEEN.load(Ordering::Relaxed) {
        (i64::from(x), i64::from(y))
    } else {
        cursor_motion(&mut state)
    };
    Some(MouseMotion { dx, dy, wheel })
}

/// Motion from the cursor's place, until raw input arrives: it stops at the
/// client area's edges, unless `VICTORY_MOUSE_WARP=1` puts the cursor back
/// in the middle after each sample.
fn cursor_motion(state: &mut MouseCapture) -> (i64, i64) {
    static WARP: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("VICTORY_MOUSE_WARP").is_some_and(|v| v == "1"));
    let mut point = POINT::default();
    // SAFETY: plain queries and a cursor move.
    unsafe {
        if wm::GetCursorPos(&mut point) == 0 {
            state.reference = None;
            return (0, 0);
        }
        let (x, y) = state.center;
        let warped = (*WARP && wm::SetCursorPos(x, y) != 0).then_some(state.center);
        mouse_motion(&mut state.reference, (point.x, point.y), warped)
    }
}

/// The cursor's motion from `reference` to `point`; the next reference is
/// where the cursor was put back to (`warped`), or else `point`.
fn mouse_motion(
    reference: &mut Option<(i32, i32)>,
    point: (i32, i32),
    warped: Option<(i32, i32)>,
) -> (i64, i64) {
    let delta = reference.map_or((0, 0), |(x, y)| {
        (i64::from(point.0) - i64::from(x), i64::from(point.1) - i64::from(y))
    });
    *reference = Some(warped.unwrap_or(point));
    delta
}

/// Suspends the title as the console does when it ends it, runs `then`
/// (once), then ends the process. Returns at once; later calls do nothing.
pub(crate) fn end_title(why: &'static str, then: Box<dyn FnOnce() + Send>) {
    static ENDING: AtomicBool = AtomicBool::new(false);
    if ENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let constrain = constrained().clone();
    let suspend = routines().clone();
    tracing::info!(
        constrained = constrain.len(),
        routines = suspend.len(),
        "{why}: suspending the title"
    );
    // Whoever comes first (the routines or the deadline) runs `then`; the
    // other waits for it, so the process never ends halfway through.
    let then = std::sync::Arc::new(Mutex::new(Some(then)));
    let finish = move |how: &str| {
        let mut then = then.lock().unwrap_or_else(|e| e.into_inner());
        tracing::info!("{how}; ending the title");
        if let Some(then) = then.take() {
            then();
        }
        end();
    };
    let late = finish.clone();
    // Not on the calling thread: titles hand the suspend to their window
    // thread and wait for it inside the routine.
    std::thread::spawn(move || {
        constrain_then_suspend(&constrain, &suspend);
        finish("title suspended");
    });
    std::thread::spawn(move || {
        std::thread::sleep(SUSPEND_DEADLINE);
        late("title did not finish suspending in time");
    });
}

/// Runs the constrained-change routines (constrained), then the suspend
/// routines (quiesced), as the console does when it suspends a title.
/// Grand Theft Auto VI's suspend routine waits for a state that only its
/// constrained routine brings about; called alone it never returns.
fn constrain_then_suspend(constrain: &[Registration], suspend: &[Registration]) {
    for &(_, routine, context) in constrain.iter().chain(suspend) {
        routine(1, context as *mut c_void);
    }
}

/// Set in the environment of a relaunched `victory`: an inherited handle
/// of the process it replaces.
const RELAUNCHED_FROM: &str = "VICTORY_RELAUNCHED_FROM";

/// Starts `victory` again with `args` (after the title has suspended); the
/// new process waits until this one has ended.
pub(crate) fn relaunch(args: Vec<std::ffi::OsString>) {
    use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
    let mut me: HANDLE = std::ptr::null_mut();
    // SAFETY: an inheritable duplicate of our own process handle.
    let duplicated = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            GetCurrentProcess(),
            GetCurrentProcess(),
            &mut me,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        )
    } != 0;
    let spawned = std::env::current_exe().and_then(|exe| {
        let mut command = std::process::Command::new(exe);
        command.args(&args);
        if duplicated {
            command.env(RELAUNCHED_FROM, (me as usize).to_string());
        }
        command.spawn()
    });
    match spawned {
        Ok(child) => tracing::info!(pid = child.id(), ?args, "relaunched"),
        Err(e) => tracing::warn!(%e, "relaunch failed; the title just ends"),
    }
}

/// In a relaunched `victory`: waits (30 s at most) for the process it
/// replaces to be gone, so the two never share the title's files.
pub fn wait_for_previous() {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    let Some(handle) = std::env::var(RELAUNCHED_FROM)
        .ok()
        .and_then(|h| h.parse::<usize>().ok())
    else {
        return;
    };
    // SAFETY: removing our own variable before any other thread reads it.
    unsafe { std::env::remove_var(RELAUNCHED_FROM) };
    let handle = handle as HANDLE;
    // SAFETY: the inherited process handle the previous process gave us.
    unsafe {
        WaitForSingleObject(handle, 30_000);
        CloseHandle(handle);
    }
}

fn end() {
    // Compiled host pipelines kept for the next run.
    #[cfg(windows)]
    victory_gpu::pipeline::save_pipeline_cache();
    // SAFETY: ends this process, as the console ends a suspended title.
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "lifecycle",
        dlls: &[
            "api-ms-win-core-psm-appnotify-*",
            "ext-ms-win-rtcore-ntuser-window-*",
        ],
        exports: vec![
            hle_export!(RegisterAppStateChangeNotification),
            hle_export!(UnregisterAppStateChangeNotification),
            hle_export!(RegisterAppConstrainedChangeNotification),
            hle_export!(UnregisterAppConstrainedChangeNotification),
            hle_export!(CreateWindowExW),
            hle_export!(CreateWindowExA),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_reference_handles_focus_reset_and_warp() {
        // No window of ours has the mouse: nothing is read.
        assert!(take_mouse().is_none());
        let mut reference = None;
        assert_eq!(mouse_motion(&mut reference, (480, 390), None), (0, 0));
        assert_eq!(mouse_motion(&mut reference, (500, 400), None), (20, 10));
        // Refocus never reports motion from another application.
        reference = None;
        assert_eq!(mouse_motion(&mut reference, (500, 400), Some((960, 540))), (0, 0));
        assert_eq!(mouse_motion(&mut reference, (970, 535), Some((960, 540))), (10, -5));
        assert_eq!(mouse_motion(&mut reference, (960, 540), None), (0, 0));
        // A failed or unasked warp keeps the sample.
        assert_eq!(reference, Some((960, 540)));
    }

    #[test]
    fn absolute_pointers_move_by_their_change_of_place() {
        // 32 units a pixel across, 64 down.
        let screen = (2048, 1024);
        let mut last = None;
        assert_eq!(absolute_motion(&mut last, (32768, 32768), screen), (0, 0));
        assert_eq!(absolute_motion(&mut last, (33088, 32128), screen), (10, -10));
        // Moves smaller than a pixel add up.
        assert_eq!(absolute_motion(&mut last, (33104, 32128), screen), (0, 0));
        assert_eq!(absolute_motion(&mut last, (33120, 32128), screen), (1, 0));
    }

    #[test]
    fn f8_switches_the_mouse_capture() {
        if mouse_config().mode == MouseMode::Off {
            return;
        }
        let null = std::ptr::null_mut();
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("f8"),
            0,
            0,
            0,
            10,
            10,
            null,
            null,
            null,
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        let before = CAPTURE.load(Ordering::Relaxed);
        // SAFETY: our window, owned by this thread, so each message is
        // handled before SendMessageW returns.
        unsafe {
            let key = |lparam: LPARAM| {
                wm::SendMessageW(hwnd, wm::WM_KEYDOWN, usize::from(VK_F8), lparam);
                CAPTURE.load(Ordering::Relaxed)
            };
            assert_eq!(key(1), !before);
            // A repeat of the held key switches nothing.
            assert_eq!(key(1 | (1 << 30)), !before);
            assert_eq!(key(1), before);
            wm::DestroyWindow(hwnd);
        }
        // The window is not in front: it never had the mouse.
        assert!(take_mouse().is_none());
    }

    extern "system" fn noop(_: u8, _: *mut c_void) {}

    #[test]
    fn registrations_come_and_go() {
        let (mut a, mut b) = (0, 0);
        assert_eq!(
            RegisterAppStateChangeNotification(Some(noop), std::ptr::null_mut(), &mut a),
            0
        );
        assert_eq!(
            RegisterAppStateChangeNotification(Some(noop), std::ptr::null_mut(), &mut b),
            0
        );
        UnregisterAppStateChangeNotification(a);
        let left: Vec<_> = routines().iter().map(|r| r.0).collect();
        assert_eq!(left, [b]);
    }

    #[test]
    fn constrained_registrations_come_and_go() {
        let (mut a, mut b) = (0, 0);
        assert_eq!(
            RegisterAppConstrainedChangeNotification(Some(noop), std::ptr::null_mut(), &mut a),
            0
        );
        assert_eq!(
            RegisterAppConstrainedChangeNotification(Some(noop), std::ptr::null_mut(), &mut b),
            0
        );
        assert_eq!(
            RegisterAppConstrainedChangeNotification(None, std::ptr::null_mut(), &mut a),
            ERROR_INVALID_PARAMETER
        );
        UnregisterAppConstrainedChangeNotification(a);
        let left: Vec<_> = constrained().iter().map(|r| r.0).collect();
        assert_eq!(left, [b]);
    }

    /// What `recording_routine` saw: (context, flag) per call, in order.
    static CALLS: Mutex<Vec<(usize, u8)>> = Mutex::new(Vec::new());

    extern "system" fn recording_routine(flag: u8, context: *mut c_void) {
        CALLS.lock().unwrap().push((context as usize, flag));
    }

    #[test]
    fn constrained_routines_run_before_suspend_routines() {
        let r: Routine = recording_routine;
        constrain_then_suspend(&[(1, r, 10), (2, r, 11)], &[(3, r, 20), (4, r, 21)]);
        assert_eq!(*CALLS.lock().unwrap(), [(10, 1), (11, 1), (20, 1), (21, 1)]);
    }

    #[test]
    fn oversized_windows_shrink_to_the_screen() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        assert_eq!(fit_into(&area, 3840, 2160), (1848, 1040));
        assert_eq!(fit_into(&area, 1280, 720), (1280, 720));
        assert_eq!(
            fit_into(&area, wm::CW_USEDEFAULT, 0),
            (wm::CW_USEDEFAULT, 0)
        );
    }

    #[test]
    fn configured_window_limit_fits_4k_into_1080p() {
        let area = RECT {
            left: 100,
            top: 50,
            right: 2660,
            bottom: 1490,
        };
        assert_eq!(fit_with_limit(&area, 3840, 2160, Some((1920, 1080))), (1920, 1080));
        assert_eq!(fit_with_limit(&area, 640, 480, Some((1920, 1080))), (640, 480));
        assert_eq!(fit_with_limit(&area, 3840, 2160, None), (2560, 1440));
    }

    #[test]
    fn configured_window_limit_still_respects_the_work_area() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        assert_eq!(fit_with_limit(&area, 3840, 2160, Some((2560, 1440))), (1848, 1040));
        assert_eq!(
            fit_with_limit(&area, wm::CW_USEDEFAULT, 0, Some((1920, 1080))),
            (wm::CW_USEDEFAULT, 0)
        );
    }

    #[test]
    fn configured_window_limit_preserves_non_widescreen_proportions() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        assert_eq!(fit_with_limit(&area, 1600, 1200, Some((1920, 1080))), (1440, 1080));
    }

    #[test]
    fn window_limit_requires_two_positive_dimensions() {
        assert_eq!(parse_window_limit("1920x1080"), Some((1920, 1080)));
        assert_eq!(parse_window_limit(" 1920 X 1080 "), Some((1920, 1080)));
        for bad in [
            "",
            "1920",
            "0x1080",
            "1920x0",
            "-1x1080",
            "1920x-1",
            "1920x1080x2",
            "2147483648x1080",
        ] {
            assert_eq!(parse_window_limit(bad), None, "{bad}");
        }
    }

    #[test]
    fn hooked_windows_still_reach_the_title_procedure() {
        let null = std::ptr::null_mut();
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("before"),
            0,
            0,
            0,
            10,
            10,
            null,
            null,
            null,
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        let mut text = [0u16; 16];
        // SAFETY: our window; the buffer holds 16 characters.
        unsafe {
            wm::SetWindowTextW(hwnd, w!("after"));
            let n = wm::GetWindowTextW(hwnd, text.as_mut_ptr(), 16);
            assert_eq!(String::from_utf16_lossy(&text[..n as usize]), "after");
            assert!(!wm::GetPropW(hwnd, TITLE_PROC).is_null());
            wm::DestroyWindow(hwnd);
        }
    }

    thread_local! {
        /// The system commands `recording` received, low four bits cleared.
        static COMMANDS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Stands in for a title's procedure: notes system commands and acts
    /// on none of them (no menu loop, no minimising).
    extern "system" fn recording(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == wm::WM_SYSCOMMAND {
            COMMANDS.with(|c| c.borrow_mut().push(wparam & 0xFFF0));
            return 0;
        }
        // SAFETY: the system's default procedure, called as the system would.
        unsafe { wm::DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    #[test]
    fn the_keyboard_menu_never_reaches_the_title() {
        let null = std::ptr::null_mut();
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("menu"),
            0,
            0,
            0,
            10,
            10,
            null,
            null,
            null,
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        // SAFETY: our window, owned by this thread, so each message is
        // handled before SendMessageW returns. `recording` stands in for the
        // title's procedure and the original is put back before the window
        // is destroyed.
        unsafe {
            let title = wm::GetPropW(hwnd, TITLE_PROC);
            wm::SetPropW(hwnd, TITLE_PROC, recording as *const () as *mut c_void);
            let command = |c: u32, key: u8| {
                wm::SendMessageW(hwnd, wm::WM_SYSCOMMAND, c as usize, LPARAM::from(key))
            };
            command(wm::SC_KEYMENU, 0); // Alt or F10
            command(wm::SC_KEYMENU, b' '); // Alt+Space
            command(wm::SC_KEYMENU | 1, 0); // the low bits are the system's
            command(wm::SC_MINIMIZE, 0);
            wm::SetPropW(hwnd, TITLE_PROC, title);
            wm::DestroyWindow(hwnd);
        }
        let seen = COMMANDS.with(|c| c.borrow().clone());
        assert_eq!(seen, [wm::SC_MINIMIZE as usize]);
    }
}
