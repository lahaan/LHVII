//! `gameinput.dll`: input devices from the host. Gamepads come from XInput
//! (host slots 0-3); while none is connected, the keyboard drives one
//! stand-in gamepad (`FALLBACK_BUTTONS`). The keyboard is a device of its own
//! too. The mouse, while our window has it captured, is the pad's right
//! stick and a mouse device (`VICTORY_MOUSE`, [`mouse_config`]). A poll
//! thread turns host state into readings (a new one per change) and runs
//! device callbacks on connect and disconnect.
#![allow(non_snake_case)]
// Title code calls these through the objects, passing pointers the real API
// would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ops::Deref;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::xasync::{E_INVALIDARG, E_NOTIMPL};
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleExport, HleModule};

/// The documented errors.
pub const DEVICE_DISCONNECTED: HRESULT = 0x838A_0001_u32 as i32;
pub const DEVICE_NOT_FOUND: HRESULT = 0x838A_0002_u32 as i32;
pub const READING_NOT_FOUND: HRESULT = 0x838A_0003_u32 as i32;
pub const REFERENCE_TOO_OLD: HRESULT = 0x838A_0004_u32 as i32;
const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;

/// Input kinds (bits) our devices have.
const KEYBOARD_KIND: u32 = 0x10;
const MOUSE_KIND: u32 = 0x20;
const GAMEPAD_KIND: u32 = 0x4_0000;
/// Device status of a connected device: connected, input enabled.
const STATUS_CONNECTED: u32 = 0x3;
const ASYNC_ENUMERATION: u32 = 1;

/// Gamepad buttons; the title maps each bit to one of its pad buttons.
const MENU: u32 = 0x1;
const VIEW: u32 = 0x2;
const A: u32 = 0x4;
const B: u32 = 0x8;
const X: u32 = 0x10;
const Y: u32 = 0x20;
const UP: u32 = 0x40;
const DOWN: u32 = 0x80;
const LEFT: u32 = 0x100;
const RIGHT: u32 = 0x200;
const LEFT_SHOULDER: u32 = 0x400;
const RIGHT_SHOULDER: u32 = 0x800;
const LEFT_STICK: u32 = 0x1000;
const RIGHT_STICK: u32 = 0x2000;
/// No pad buttons: what the stand-in pad's key table presses the triggers
/// with. They never reach a reading's buttons.
const LEFT_TRIGGER: u32 = 1 << 30;
const RIGHT_TRIGGER: u32 = 1 << 31;

/// Mouse buttons (GameInput's bits): left, right, middle; the two side
/// buttons are 0x8 and 0x10.
const MOUSE_LEFT: u32 = 0x1;
const MOUSE_RIGHT: u32 = 0x2;
const MOUSE_MIDDLE: u32 = 0x4;

/// Devices: host pad slots, the keyboard's stand-in pad, keyboard and mouse.
const PADS: usize = 4;
const FALLBACK: usize = PADS;
const KEYBOARD: usize = PADS + 1;
const MOUSE: usize = PADS + 2;
const DEVICES: usize = PADS + 3;

/// Readings kept per device for next/previous lookups.
const HISTORY: usize = 256;
const POLL: Duration = Duration::from_millis(8);

/// The keyboard's stand-in gamepad (virtual key, button or trigger); README
/// lists it, `VICTORY_PAD_KEYS` changes it ([`pad_keys`]). Sticks: W/A/S/D
/// left, I/J/K/L right. The letters are where a US keyboard has them
/// ([`pad_key`]): the same keys under the fingers on every layout (Z/Q/S/D
/// on AZERTY).
const FALLBACK_BUTTONS: [(u8, u32); 21] = [
    (0x1B, MENU), // Esc
    (0x09, VIEW), // Tab
    (0x0D, A),    // Enter
    (0x08, B),    // Backspace
    (b'X', X),
    (b'Y', Y),
    (0x26, UP), // arrows
    (0x28, DOWN),
    (0x25, LEFT),
    (0x27, RIGHT),
    (b'Q', LEFT_SHOULDER),
    (b'E', RIGHT_SHOULDER),
    (b'F', LEFT_STICK),
    (b'H', RIGHT_STICK),
    (b'Z', LEFT_TRIGGER),
    (b'C', RIGHT_TRIGGER),
    // Where the left hand is while the mouse turns the camera.
    (0x20, X),          // Space
    (0xA0, A),          // left Shift
    (0xA2, LEFT_STICK), // left Ctrl
    (b'R', B),
    (b'G', Y),
];

/// Where the letters are on the keyboard: scan code (set 1) and the letter a
/// US layout prints there.
const LETTER_POSITIONS: [(u32, u8); 26] = [
    (0x10, b'Q'),
    (0x11, b'W'),
    (0x12, b'E'),
    (0x13, b'R'),
    (0x14, b'T'),
    (0x15, b'Y'),
    (0x16, b'U'),
    (0x17, b'I'),
    (0x18, b'O'),
    (0x19, b'P'),
    (0x1E, b'A'),
    (0x1F, b'S'),
    (0x20, b'D'),
    (0x21, b'F'),
    (0x22, b'G'),
    (0x23, b'H'),
    (0x24, b'J'),
    (0x25, b'K'),
    (0x26, b'L'),
    (0x2C, b'Z'),
    (0x2D, b'X'),
    (0x2E, b'C'),
    (0x2F, b'V'),
    (0x30, b'B'),
    (0x31, b'N'),
    (0x32, b'M'),
];

/// The scan code of letter `vk` on a US layout.
fn letter_position(vk: u8) -> Option<u32> {
    LETTER_POSITIONS
        .iter()
        .find(|(_, letter)| *letter == vk)
        .map(|&(scan, _)| scan)
}

/// Which of the stand-in pad's keys `key` is. A letter key counts by where
/// it is, not by what the layout prints on it: with the virtual key, an
/// AZERTY keyboard had forward on the key marked W, in the bottom row. Other
/// keys (Esc, Enter, the arrows, Space) are the same key on every layout. 0:
/// a letter key in none of the letters' places.
fn pad_key(key: &KeyState) -> u8 {
    match LETTER_POSITIONS.iter().find(|(scan, _)| *scan == key.scan_code) {
        Some(&(_, letter)) => letter,
        None if key.virtual_key.is_ascii_uppercase() => 0,
        None => key.virtual_key,
    }
}

/// A key by its name in `VICTORY_KEYS`, `VICTORY_KEYS_FILE` and
/// `VICTORY_PAD_KEYS`: a letter, a digit, or `Enter`, `Esc`, `Tab`, `Back`,
/// `Up`, `Down`, `Left`, `Right`, `Space`, `Shift`, `Ctrl`, `Alt` (the left
/// ones; `RShift`, `RCtrl`, `RAlt` the right ones), in any case. Its virtual
/// key.
fn key_code(name: &str) -> Option<u8> {
    const NAMES: [(&str, u8); 15] = [
        ("Enter", 0x0D),
        ("Esc", 0x1B),
        ("Tab", 0x09),
        ("Back", 0x08),
        ("Up", 0x26),
        ("Down", 0x28),
        ("Left", 0x25),
        ("Right", 0x27),
        ("Space", 0x20),
        ("Shift", 0xA0),
        ("Ctrl", 0xA2),
        ("Alt", 0xA4),
        ("RShift", 0xA1),
        ("RCtrl", 0xA3),
        ("RAlt", 0xA5),
    ];
    let name = name.trim();
    if let Some(&(_, vk)) = NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        return Some(vk);
    }
    match name.as_bytes() {
        [c] if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase()),
        _ => None,
    }
}

/// A stand-in pad button or trigger by its name in `VICTORY_PAD_KEYS`, in
/// any case; `none` is 0.
fn button_code(name: &str) -> Option<u32> {
    const NAMES: [(&str, u32); 17] = [
        ("A", A),
        ("B", B),
        ("X", X),
        ("Y", Y),
        ("LB", LEFT_SHOULDER),
        ("RB", RIGHT_SHOULDER),
        ("LS", LEFT_STICK),
        ("RS", RIGHT_STICK),
        ("Menu", MENU),
        ("View", VIEW),
        ("Up", UP),
        ("Down", DOWN),
        ("Left", LEFT),
        ("Right", RIGHT),
        ("LT", LEFT_TRIGGER),
        ("RT", RIGHT_TRIGGER),
        ("none", 0),
    ];
    let name = name.trim();
    NAMES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|&(_, button)| button)
}

/// `defaults` with the keys `spec` names bound anew: `<key>=<button>,...`
/// (`Space=X,Shift=A,R=B`), keys as [`key_code`] and buttons as
/// [`button_code`] name them. A key named loses what it pressed before; one
/// named twice presses both; `<key>=none` presses nothing. The sticks stay
/// on W/A/S/D and I/J/K/L. Also the entries not understood (left out).
fn pad_keys<'a>(spec: &'a str, defaults: &[(u8, u32)]) -> (Vec<(u8, u32)>, Vec<&'a str>) {
    let mut bad = Vec::new();
    let mut named = Vec::new();
    for entry in spec.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let binding = entry
            .split_once('=')
            .and_then(|(key, button)| Some((key_code(key)?, button_code(button)?)));
        match binding {
            Some(binding) => named.push(binding),
            None => bad.push(entry),
        }
    }
    let mut table: Vec<(u8, u32)> = defaults
        .iter()
        .copied()
        .filter(|(vk, _)| !named.iter().any(|(key, _)| key == vk))
        .collect();
    table.extend(named.into_iter().filter(|&(_, button)| button != 0));
    (table, bad)
}

/// The stand-in pad's key table: [`FALLBACK_BUTTONS`], changed by
/// `VICTORY_PAD_KEYS` ([`pad_keys`]) when set.
static PAD_KEYS: LazyLock<Vec<(u8, u32)>> = LazyLock::new(|| {
    let Ok(spec) = std::env::var("VICTORY_PAD_KEYS") else {
        return FALLBACK_BUTTONS.to_vec();
    };
    let (table, bad) = pad_keys(&spec, &FALLBACK_BUTTONS);
    if !bad.is_empty() {
        tracing::warn!(?bad, "VICTORY_PAD_KEYS: entries not understood, left out");
    }
    tracing::info!(%spec, keys = table.len(), "stand-in pad keys changed (VICTORY_PAD_KEYS)");
    table
});

/// A gamepad reading: triggers 0 to 1, sticks -1 to 1 (up positive).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PadState {
    buttons: u32,
    left_trigger: f32,
    right_trigger: f32,
    left_x: f32,
    left_y: f32,
    right_x: f32,
    right_y: f32,
}

/// One key held down: scan code (0xE0xx when extended), character, key.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct KeyState {
    scan_code: u32,
    code_point: u32,
    virtual_key: u8,
    dead_key: bool,
}

const _: () = assert!(size_of::<KeyState>() == 12 && size_of::<PadState>() == 28);

/// A mouse reading (GameInput v0): buttons, and motion and wheel turns
/// added up since the device came.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MouseState {
    buttons: u32,
    position_x: i64,
    position_y: i64,
    wheel_x: i64,
    wheel_y: i64,
}
const _: () = assert!(size_of::<MouseState>() == 40);

/// The mouse in one poll, while captured: motion in counts (y grows
/// downwards), the wheel's turn (120 a notch, up positive) and the buttons
/// held (GameInput's bits).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MouseSample {
    dx: i64,
    dy: i64,
    wheel: i32,
    buttons: u32,
}

/// Adds one poll's sample to the mouse device's reading.
fn apply_mouse_sample(mouse: &mut MouseState, sample: &MouseSample) -> MouseState {
    mouse.position_x += sample.dx;
    mouse.position_y += sample.dy;
    mouse.wheel_y += i64::from(sample.wheel);
    mouse.buttons = sample.buttons;
    *mouse
}

/// The mouse as one poll saw it: the mouse device's reading (`None` while
/// the device is not there) and what it presses on the pads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MouseInput {
    device: Option<MouseState>,
    pad: PadState,
}

/// Host input, or a fake in tests.
trait Source: Send {
    /// The pad in host slot `slot`, `None` when the slot is empty.
    fn pad(&mut self, slot: usize) -> Option<PadState>;
    /// Keys held down; none while the title's window lacks focus.
    fn keys(&mut self) -> Vec<KeyState>;
    /// The mouse since the last poll; nothing while it is not captured.
    fn mouse(&mut self) -> MouseInput {
        MouseInput::default()
    }
    /// Motor speeds: low frequency (left), high frequency (right).
    fn rumble(&mut self, slot: usize, low: u16, high: u16);
}

fn fallback(keys: &[KeyState]) -> PadState {
    fallback_with(&PAD_KEYS, keys)
}

/// The stand-in pad with key table `table` ([`FALLBACK_BUTTONS`]).
fn fallback_with(table: &[(u8, u32)], keys: &[KeyState]) -> PadState {
    let held: Vec<u8> = keys.iter().map(pad_key).collect();
    let on = |vk: u8| if held.contains(&vk) { 1.0 } else { 0.0 };
    let pressed = table
        .iter()
        .filter(|(vk, _)| held.contains(vk))
        .fold(0, |all, (_, bit)| all | bit);
    let trigger = |bit: u32| if pressed & bit != 0 { 1.0 } else { 0.0 };
    PadState {
        buttons: pressed & !(LEFT_TRIGGER | RIGHT_TRIGGER),
        left_trigger: trigger(LEFT_TRIGGER),
        right_trigger: trigger(RIGHT_TRIGGER),
        left_x: on(b'D') - on(b'A'),
        left_y: on(b'W') - on(b'S'),
        right_x: on(b'L') - on(b'J'),
        right_y: on(b'I') - on(b'K'),
    }
}

/// Two pads as one: buttons of both, and of each axis and trigger the one
/// pushed further.
fn merged(a: PadState, b: PadState) -> PadState {
    let further = |x: f32, y: f32| if y.abs() > x.abs() { y } else { x };
    PadState {
        buttons: a.buttons | b.buttons,
        left_trigger: further(a.left_trigger, b.left_trigger),
        right_trigger: further(a.right_trigger, b.right_trigger),
        left_x: further(a.left_x, b.left_x),
        left_y: further(a.left_y, b.left_y),
        right_x: further(a.right_x, b.right_x),
        right_y: further(a.right_y, b.right_y),
    }
}

/// Whether the title sees one pad that is always there, fed by the keyboard
/// and by every host pad (on by default; `VICTORY_ONE_PAD=0` shows each host
/// pad as a device of its own, and the stand-in only while there is none).
/// The title keeps to the pad it started with: with the stand-in taken away
/// when a pad was switched on, it showed its controller-disconnected screen
/// until the pad was off again. It also keeps a pad the host lists twice (its
/// own slot and a remapper's) from being two players.
fn one_pad() -> bool {
    std::env::var_os("VICTORY_ONE_PAD").is_none_or(|v| v != "0")
}

/// What the mouse is to the title (`VICTORY_MOUSE`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MouseMode {
    /// The pad's right stick, buttons and d-pad ([`MousePad`]).
    Stick,
    /// A GameInput mouse device of its own, the pads left alone.
    Device,
    Both,
    /// Not read, not captured.
    Off,
}

impl MouseMode {
    fn parse(value: &str) -> Option<MouseMode> {
        let value = value.trim();
        [
            ("stick", MouseMode::Stick),
            ("device", MouseMode::Device),
            ("both", MouseMode::Both),
            ("off", MouseMode::Off),
        ]
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(value))
        .map(|(_, mode)| mode)
    }

    fn device(self) -> bool {
        matches!(self, MouseMode::Device | MouseMode::Both)
    }

    fn stick(self) -> bool {
        matches!(self, MouseMode::Stick | MouseMode::Both)
    }
}

/// How mouse motion becomes the right stick ([`Look`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct LookSettings {
    sensitivity: f32,
    invert_y: bool,
    /// The title's dead zone, which the least motion jumps over.
    dead_zone: f32,
}

/// The mouse switches, read once (by the first window or the first poll):
///
/// - `VICTORY_MOUSE`: `stick` (the default) makes the mouse the pad's right
///   stick, its left and right buttons the right and left trigger, the
///   middle one the right stick's click and the wheel the d-pad (up right,
///   down left), on the stand-in pad and on the first host pad: a console
///   title may turn its camera from the pad only. `device` gives the title a
///   GameInput mouse device instead (as the fork it comes from did),
///   `both` does both (a title that reads both turns twice as fast), `off`
///   neither, and the mouse is never captured.
/// - `VICTORY_MOUSE_SENS` (default 1): the stick per mouse speed; at 1 a
///   mouse moving [`FULL_SPEED`] counts a second pushes it all the way.
/// - `VICTORY_MOUSE_INVERT_Y=1`: the mouse pushed away looks down.
/// - `VICTORY_MOUSE_DEADZONE` (default 0.24, 0 to below 1): the title's
///   dead zone, which the least motion jumps over, so that slow motion
///   still turns the camera.
/// - `VICTORY_MOUSE_CAPTURE` (default 1): the cursor is held in the title's
///   window and hidden while the window is in front, and the mouse is read
///   only then. `0` starts with it free and the mouse unread; F8 captures
///   and frees it either way (`lifecycle::toggle_capture`).
///
/// A value not understood keeps the default, with a warning.
pub(crate) struct MouseConfig {
    pub(crate) mode: MouseMode,
    look: LookSettings,
    capture: bool,
}

impl MouseConfig {
    /// The switches as `var` gives them (`None`: not set).
    fn parse(var: impl Fn(&str) -> Option<String>) -> MouseConfig {
        fn flag(v: &str) -> Option<bool> {
            match v {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            }
        }
        fn sensitivity(v: &str) -> Option<f32> {
            v.parse::<f32>().ok().filter(|s| s.is_finite() && *s > 0.0)
        }
        fn dead_zone(v: &str) -> Option<f32> {
            v.parse::<f32>().ok().filter(|d| (0.0..1.0).contains(d))
        }
        let var: &dyn Fn(&str) -> Option<String> = &var;
        MouseConfig {
            mode: switch(var, "VICTORY_MOUSE", MouseMode::Stick, MouseMode::parse),
            look: LookSettings {
                sensitivity: switch(var, "VICTORY_MOUSE_SENS", 1.0, sensitivity),
                invert_y: switch(var, "VICTORY_MOUSE_INVERT_Y", false, flag),
                dead_zone: switch(var, "VICTORY_MOUSE_DEADZONE", 0.24, dead_zone),
            },
            capture: switch(var, "VICTORY_MOUSE_CAPTURE", true, flag),
        }
    }

    /// Whether the mouse is captured from the start.
    pub(crate) fn capture_at_start(&self) -> bool {
        self.capture && self.mode != MouseMode::Off
    }

    fn log(&self) {
        let what = match self.mode {
            MouseMode::Stick => {
                "the mouse is the pad's right stick (buttons on the triggers, wheel on the d-pad)"
            }
            MouseMode::Device => "the mouse is a mouse device of its own; the pads are left alone",
            MouseMode::Both => "the mouse is the pad's right stick and a mouse device of its own",
            MouseMode::Off => "the mouse is not read",
        };
        let f8 = if self.mode == MouseMode::Off { "" } else { "; a click in the picture captures it, F8 frees it" };
        tracing::info!(
            mode = ?self.mode,
            sensitivity = self.look.sensitivity,
            dead_zone = self.look.dead_zone,
            invert_y = self.look.invert_y,
            captured_at_start = self.capture_at_start(),
            "{what}{f8} (VICTORY_MOUSE)"
        );
    }
}

/// A switch: what `parse` makes of the value `var` gives for `name` (trimmed);
/// `default` when it is not set or not understood (with a warning).
fn switch<T>(
    var: &dyn Fn(&str) -> Option<String>,
    name: &str,
    default: T,
    parse: fn(&str) -> Option<T>,
) -> T {
    let Some(value) = var(name) else {
        return default;
    };
    parse(value.trim()).unwrap_or_else(|| {
        tracing::warn!(name, %value, "not understood, the default is kept");
        default
    })
}

/// The mouse switches ([`MouseConfig`]); the first call logs them.
pub(crate) fn mouse_config() -> &'static MouseConfig {
    static CONFIG: LazyLock<MouseConfig> = LazyLock::new(|| {
        let config = MouseConfig::parse(|name| std::env::var(name).ok());
        config.log();
        config
    });
    &CONFIG
}

/// Mouse speed, in counts a second, that pushes the right stick all the way
/// at `VICTORY_MOUSE_SENS=1`: three inches a second at 800 counts an inch.
const FULL_SPEED: f32 = 2400.0;

/// How long a mouse count stays on the stick, in µs. A stick is a rate and a
/// mouse a displacement: each poll's counts are spread over this window, so
/// motion slower than the polls (one count now and then) still turns the
/// camera, and the stick is at rest this long after the mouse stops. The
/// title reads the pad once a frame (17 to 24 frames a second here): a count
/// on the stick for less than a frame could go unseen.
const LOOK_WINDOW: u64 = 60_000;

/// Recent mouse motion (when, counts), released onto the right stick.
#[derive(Default)]
struct Look {
    recent: VecDeque<(u64, i64, i64)>,
}

impl Look {
    /// The right stick (x, y; up positive) at `at` (µs), after `(dx, dy)`
    /// more counts: the mouse's speed over the last [`LOOK_WINDOW`], past the
    /// dead zone ([`deflect`]).
    fn stick(&mut self, settings: &LookSettings, (dx, dy): (i64, i64), at: u64) -> (f32, f32) {
        if (dx, dy) != (0, 0) {
            self.recent.push_back((at, dx, dy));
        }
        while self
            .recent
            .front()
            .is_some_and(|&(when, ..)| at.saturating_sub(when) >= LOOK_WINDOW)
        {
            self.recent.pop_front();
        }
        let (x, y) = self
            .recent
            .iter()
            .fold((0, 0), |(x, y), &(_, dx, dy)| (x + dx, y + dy));
        // The counts a full push takes in the window.
        let full = FULL_SPEED * (LOOK_WINDOW as f32 / 1e6) / settings.sensitivity;
        // The mouse's y grows downwards, the stick's upwards.
        let up = if settings.invert_y { 1.0 } else { -1.0 };
        deflect(x as f32 / full, up * y as f32 / full, settings.dead_zone)
    }
}

/// A stick push `(x, y)` of any length past a dead zone: the length `l`
/// becomes `dead_zone + (1 - dead_zone) * min(l, 1)`, the direction stays.
/// The least motion is just past the title's dead zone, a fast one a full
/// push, and none is none.
fn deflect(x: f32, y: f32, dead_zone: f32) -> (f32, f32) {
    let length = x.hypot(y);
    if !length.is_finite() || length <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = (dead_zone + (1.0 - dead_zone) * length.min(1.0)) / length;
    (x * scale, y * scale)
}

/// How long a wheel notch holds the d-pad, and the pause after it, in µs:
/// the title reads the pad once a frame and has to see each press and gap.
const WHEEL_PRESS: u64 = 100_000;
const WHEEL_GAP: u64 = 100_000;
/// Notches waiting at most, so a fast spin does not press on long after.
const WHEEL_QUEUE: i32 = 3;

/// Wheel notches as d-pad presses, one a notch: up right, down left.
#[derive(Default)]
struct Wheel {
    /// Turn (120 a notch) not yet a whole notch.
    rest: i32,
    /// Notches still to press: right positive.
    waiting: i32,
    /// The button pressed now, until `press_end`; then none until `gap_end`.
    press: u32,
    press_end: u64,
    gap_end: u64,
}

impl Wheel {
    /// The d-pad at `at` (µs), after `turn` more.
    fn buttons(&mut self, turn: i32, at: u64) -> u32 {
        self.rest += turn;
        let notches = self.rest / 120;
        self.rest -= notches * 120;
        self.waiting = (self.waiting + notches).clamp(-WHEEL_QUEUE, WHEEL_QUEUE);
        if at < self.press_end {
            return self.press;
        }
        if at < self.gap_end || self.waiting == 0 {
            return 0;
        }
        self.press = if self.waiting > 0 { RIGHT } else { LEFT };
        self.waiting -= self.waiting.signum();
        self.press_end = at + WHEEL_PRESS;
        self.gap_end = self.press_end + WHEEL_GAP;
        self.press
    }
}

/// The mouse on a pad (`VICTORY_MOUSE=stick`): motion the right stick
/// ([`Look`]), the left button the right trigger and the right button the
/// left one (fire and aim), the middle button the right stick's click, the
/// wheel the d-pad ([`Wheel`]). The side buttons press nothing.
#[derive(Default)]
struct MousePad {
    look: Look,
    wheel: Wheel,
}

impl MousePad {
    fn pad(&mut self, settings: &LookSettings, sample: &MouseSample, at: u64) -> PadState {
        let (right_x, right_y) = self.look.stick(settings, (sample.dx, sample.dy), at);
        let held = |bit: u32| sample.buttons & bit != 0;
        let level = |bit: u32| if held(bit) { 1.0 } else { 0.0 };
        let click = if held(MOUSE_MIDDLE) { RIGHT_STICK } else { 0 };
        PadState {
            buttons: self.wheel.buttons(sample.wheel, at) | click,
            left_trigger: level(MOUSE_RIGHT),
            right_trigger: level(MOUSE_LEFT),
            right_x,
            right_y,
            ..Default::default()
        }
    }
}

/// The buttons `held` that count: one already held when the capture began
/// (the click that brought the window to the front) is left out until it is
/// let go. `stale` is what is left out.
fn fresh_buttons(held: u32, stale: &mut u32) -> u32 {
    *stale &= held;
    held & !*stale
}

#[repr(C)]
struct Table<const N: usize>([*const (); N]);
// SAFETY: function addresses only.
unsafe impl<const N: usize> Sync for Table<N> {}

/// The input object; one per hub.
#[repr(C)]
pub struct Object {
    vtable: &'static Table<22>,
    hub: *const Hub,
}

#[repr(C)]
pub struct Device {
    vtable: &'static Table<21>,
    hub: *const Hub,
    index: usize,
    info: DeviceInfo,
}

/// What a device says about itself. The title reads `id` (+0x20); the rest
/// follows the public layout and is zero where we have nothing to say.
#[repr(C)]
#[derive(Default)]
#[allow(dead_code)] // read by title code
struct DeviceInfo {
    size: u32,
    vendor: u16,
    product: u16,
    revision: u16,
    interface: u8,
    collection: u8,
    usage: [u16; 2],
    versions: [u16; 8],
    id: [u8; 32],
    root_id: [u8; 32],
    family: i32,
    capabilities: u32,
    supported_input: u32,
    rumble_motors: u32,
    /// Counts and optional detail pointers.
    rest: [u64; 26],
}

const _: () = assert!(std::mem::offset_of!(DeviceInfo, id) == 0x20);

fn kind(index: usize) -> u32 {
    match index {
        KEYBOARD => KEYBOARD_KIND,
        MOUSE => MOUSE_KIND,
        _ => GAMEPAD_KIND,
    }
}

impl Device {
    fn new(index: usize) -> Device {
        let mut id = [0; 32];
        id[..7].copy_from_slice(b"victory");
        id[31] = index as u8 + 1;
        let info = DeviceInfo {
            size: size_of::<DeviceInfo>() as u32,
            id,
            root_id: id,
            supported_input: kind(index),
            // Low and high frequency.
            rumble_motors: if index <= FALLBACK { 0x3 } else { 0 },
            ..Default::default()
        };
        Device {
            vtable: &DEVICE,
            hub: std::ptr::null(),
            index,
            info,
        }
    }

    fn hub(&self) -> &'static Hub {
        // SAFETY: set by `Hub::new`; hubs are never freed.
        unsafe { &*self.hub }
    }
}

#[derive(PartialEq)]
enum Value {
    Pad(PadState),
    Keys(Vec<KeyState>),
    Mouse(MouseState),
}

#[repr(C)]
pub struct Reading {
    vtable: &'static Table<25>,
    refs: AtomicU32,
    device: *const Device,
    sequence: u64,
    timestamp: u64,
    value: Value,
}

impl Reading {
    fn kind(&self) -> u32 {
        match self.value {
            Value::Pad(_) => GAMEPAD_KIND,
            Value::Keys(_) => KEYBOARD_KIND,
            Value::Mouse(_) => MOUSE_KIND,
        }
    }
}

/// A counted reference to a reading.
struct Ref(NonNull<Reading>);

impl Ref {
    fn new(reading: Reading) -> Ref {
        Ref(NonNull::from(Box::leak(Box::new(reading))))
    }

    /// Another reference, for the title.
    fn share(&self) -> *const Reading {
        reading_add_ref(self.0.as_ptr());
        self.0.as_ptr()
    }
}

impl Deref for Ref {
    type Target = Reading;
    fn deref(&self) -> &Reading {
        // SAFETY: we hold a reference, so it is alive.
        unsafe { self.0.as_ref() }
    }
}

impl Drop for Ref {
    fn drop(&mut self) {
        reading_release(self.0.as_ptr());
    }
}

type DeviceCallback = extern "system" fn(u64, *mut c_void, *const Device, u64, u32, u32);

#[derive(Clone, Copy)]
struct Registration {
    token: u64,
    /// One device's address, or 0 for any.
    device: usize,
    kind: u32,
    status: u32,
    context: usize,
    callback: DeviceCallback,
}

impl Registration {
    fn matches(&self, devices: &[Device; DEVICES], index: usize) -> bool {
        kind(index) & self.kind != 0
            && (self.device == 0 || self.device == &devices[index] as *const Device as usize)
    }

    fn event(&self, device: usize, timestamp: u64, current: u32, previous: u32) -> Event {
        Event {
            registration: *self,
            device,
            timestamp,
            current,
            previous,
        }
    }
}

struct Event {
    registration: Registration,
    device: usize,
    timestamp: u64,
    current: u32,
    previous: u32,
}

#[derive(Default)]
struct Slot {
    connected: bool,
    sequence: u64,
    history: VecDeque<Ref>,
}

struct State {
    slots: [Slot; DEVICES],
    callbacks: Vec<Registration>,
    /// Asynchronous enumerations, delivered by the next poll.
    pending: Vec<Event>,
    /// Device callbacks running now: token and thread.
    running: Vec<(u64, ThreadId)>,
}

pub struct Hub {
    object: Object,
    devices: [Device; DEVICES],
    /// Apart from the state: XInput can be slow, and the title reads
    /// readings every frame.
    source: Mutex<Box<dyn Source>>,
    /// The title sees one pad ([`one_pad`]).
    one_pad: bool,
    state: Mutex<State>,
    /// A device callback returned.
    returned: Condvar,
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// SAFETY: the back pointers are set before the hub is shared and never
// change; what changes sits behind the mutex or is atomic.
unsafe impl Send for Hub {}
// SAFETY: as above.
unsafe impl Sync for Hub {}

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Microseconds, the clock of every timestamp we hand out.
fn now() -> u64 {
    START.elapsed().as_micros() as u64
}

impl Hub {
    fn new(source: Box<dyn Source>, one_pad: bool) -> &'static Hub {
        let hub = Box::into_raw(Box::new(Hub {
            object: Object {
                vtable: &INPUT,
                hub: std::ptr::null(),
            },
            devices: std::array::from_fn(Device::new),
            source: Mutex::new(source),
            one_pad,
            state: Mutex::new(State {
                slots: Default::default(),
                callbacks: Vec::new(),
                pending: Vec::new(),
                running: Vec::new(),
            }),
            returned: Condvar::new(),
        }));
        // SAFETY: just allocated and never freed; nothing else sees it yet.
        unsafe {
            (*hub).object.hub = hub;
            for device in &mut (*hub).devices {
                device.hub = hub;
            }
            &*hub
        }
    }

    /// A hub over the host's input, polled from now on.
    fn start(source: Box<dyn Source>) -> &'static Hub {
        let hub = Hub::new(source, one_pad());
        hub.poll();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(POLL);
                hub.poll();
            }
        });
        hub
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Reads the host once; device callbacks run on the calling thread.
    fn poll(&self) {
        let (pads, keys, mouse) = {
            let mut source = lock(&self.source);
            let pads: [_; PADS] = std::array::from_fn(|slot| source.pad(slot));
            (pads, source.keys(), source.mouse())
        };
        let events = self
            .state()
            .poll(&self.devices, self.one_pad, pads, keys, mouse);
        self.deliver(events);
    }

    /// Runs callbacks, never under our lock: they call back into us. One
    /// unregistered since the event was taken does not run, and
    /// `UnregisterCallback` waits for one that runs.
    fn deliver(&self, events: Vec<Event>) {
        let me = std::thread::current().id();
        for e in events {
            let r = e.registration;
            {
                let mut state = self.state();
                if !state.callbacks.iter().any(|c| c.token == r.token) {
                    continue;
                }
                state.running.push((r.token, me));
            }
            (r.callback)(
                r.token,
                r.context as *mut c_void,
                &self.devices[e.device],
                e.timestamp,
                e.current,
                e.previous,
            );
            let mut state = self.state();
            if let Some(i) = state.running.iter().position(|&x| x == (r.token, me)) {
                state.running.swap_remove(i);
            }
            self.returned.notify_all();
        }
    }

    fn index(&self, device: *const Device) -> Option<usize> {
        self.devices.iter().position(|d| std::ptr::eq(d, device))
    }
}

impl State {
    fn poll(
        &mut self,
        devices: &[Device; DEVICES],
        one_pad: bool,
        mut pads: [Option<PadState>; PADS],
        keys: Vec<KeyState>,
        mouse: MouseInput,
    ) -> Vec<Event> {
        let now = now();
        let mut events = std::mem::take(&mut self.pending);
        self.update(devices, MOUSE, mouse.device.map(Value::Mouse), now, &mut events);
        // The mouse's part of a pad goes to the stand-in and, as the scripted
        // keys do, to the first host pad: with a pad connected the stand-in
        // is not there (unless there is one pad), and the mouse still turns
        // the camera. Of each axis the one pushed further counts.
        let stand_in = merged(fallback(&keys), mouse.pad);
        if one_pad {
            let pad = pads.into_iter().flatten().fold(stand_in, merged);
            self.update(devices, FALLBACK, Some(Value::Pad(pad)), now, &mut events);
            self.update(devices, KEYBOARD, Some(Value::Keys(keys)), now, &mut events);
            return events;
        }
        if let Some(first) = pads.iter_mut().flatten().next() {
            *first = merged(*first, mouse.pad);
        }
        let any_pad = pads.iter().any(Option::is_some);
        for (slot, pad) in pads.into_iter().enumerate() {
            self.update(devices, slot, pad.map(Value::Pad), now, &mut events);
        }
        let fallback = (!any_pad).then_some(Value::Pad(stand_in));
        self.update(devices, FALLBACK, fallback, now, &mut events);
        self.update(devices, KEYBOARD, Some(Value::Keys(keys)), now, &mut events);
        events
    }

    /// Records a device's state: a reading when it changed, callbacks when
    /// the device came or went.
    fn update(
        &mut self,
        devices: &[Device; DEVICES],
        index: usize,
        value: Option<Value>,
        now: u64,
        events: &mut Vec<Event>,
    ) {
        let slot = &mut self.slots[index];
        let was = slot.connected;
        slot.connected = value.is_some();
        if let Some(value) = value
            && (!was || slot.history.back().is_none_or(|r| r.value != value))
        {
            slot.sequence += 1;
            if slot.history.len() == HISTORY {
                slot.history.pop_front();
            }
            slot.history.push_back(Ref::new(Reading {
                vtable: &READING,
                refs: AtomicU32::new(1),
                device: &devices[index],
                sequence: slot.sequence,
                timestamp: now,
                value,
            }));
        }
        if was != slot.connected {
            tracing::info!(device = index, connected = !was, "input device");
            let (current, previous) = if was {
                (0, STATUS_CONNECTED)
            } else {
                (STATUS_CONNECTED, 0)
            };
            events.extend(
                self.callbacks
                    .iter()
                    .filter(|r| r.matches(devices, index) && r.status & STATUS_CONNECTED != 0)
                    .map(|r| r.event(index, now, current, previous)),
            );
        }
    }
}

#[cfg(windows)]
fn host() -> Box<dyn Source> {
    Box::new(host::Host::default())
}

#[cfg(not(windows))]
fn host() -> Box<dyn Source> {
    struct Nothing;
    impl Source for Nothing {
        fn pad(&mut self, _: usize) -> Option<PadState> {
            None
        }
        fn keys(&mut self) -> Vec<KeyState> {
            Vec::new()
        }
        fn rumble(&mut self, _: usize, _: u16, _: u16) {}
    }
    Box::new(Nothing)
}

static HUB: LazyLock<&'static Hub> = LazyLock::new(|| Hub::start(host()));

type This = *const Object;
type Out = *mut *const c_void;

/// The DLL's only export (ordinal 1): the input object, static and shared.
pub extern "system" fn GameInputCreate(out: *mut This) -> HRESULT {
    tracing::info!("GameInputCreate");
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes room for a pointer.
    unsafe { out.write(&HUB.object) };
    S_OK
}

fn hub(this: This) -> &'static Hub {
    // SAFETY: `this` is a hub's object; hubs are never freed.
    unsafe { &*(*this).hub }
}

/// Clears a COM out pointer and returns `hr`.
fn fail(out: Out, hr: HRESULT) -> HRESULT {
    if !out.is_null() {
        // SAFETY: checked non-null; the title passes room for a pointer.
        unsafe { out.write(std::ptr::null()) };
    }
    hr
}

/// Gives the title a reference to `reading`, or fails as with none.
fn hand(out: Out, reading: Option<&Ref>) -> HRESULT {
    match reading {
        _ if out.is_null() => E_INVALIDARG,
        Some(reading) => {
            // SAFETY: checked non-null; the title passes room for a pointer.
            unsafe { out.write(reading.share().cast()) };
            S_OK
        }
        None => fail(out, READING_NOT_FOUND),
    }
}

extern "system" fn no_interface(_: *const c_void, _iid: *const c_void, out: Out) -> HRESULT {
    tracing::warn!("input QueryInterface not implemented");
    fail(out, E_NOINTERFACE)
}
/// The input object and devices live as long as the process.
extern "system" fn add_ref(_: *const c_void) -> u32 {
    1
}

extern "system" fn timestamp(_: This) -> u64 {
    now()
}

extern "system" fn current_reading(
    this: This,
    kind: u32,
    device: *const Device,
    out: Out,
) -> HRESULT {
    let hub = hub(this);
    let state = hub.state();
    let newest = |i: usize| {
        state.slots[i]
            .history
            .back()
            .filter(|r| r.kind() & kind != 0)
    };
    let found = if device.is_null() {
        (0..DEVICES)
            .filter(|&i| state.slots[i].connected)
            .filter_map(newest)
            .max_by_key(|r| r.timestamp)
    } else {
        match hub.index(device) {
            None => return fail(out, E_INVALIDARG),
            Some(i) if !state.slots[i].connected => return fail(out, DEVICE_DISCONNECTED),
            Some(i) => newest(i),
        }
    };
    tracing::trace!(
        kind = format_args!("{kind:#x}"),
        device = ?hub.index(device),
        sequence = found.map(|r| r.sequence),
        "current reading"
    );
    hand(out, found)
}

/// The reading after (`forward`) or before `reference` on its device.
fn relative(
    this: This,
    reference: *const Reading,
    kind: u32,
    device: *const Device,
    out: Out,
    forward: bool,
) -> HRESULT {
    if reference.is_null() {
        return fail(out, E_INVALIDARG);
    }
    let hub = hub(this);
    // SAFETY: a reading we handed out and the title still holds.
    let reference = unsafe { &*reference };
    // shortcut: with no device given only the reference's device is walked,
    // not every device's readings in time order; the title walks
    // only keyboard readings (one device) and the current pad's previous one.
    let Some(index) = hub.index(reference.device) else {
        return fail(out, E_INVALIDARG);
    };
    if !device.is_null() && !std::ptr::eq(device, reference.device) {
        return fail(out, E_INVALIDARG);
    }
    let state = hub.state();
    let history = &state.slots[index].history;
    if history
        .front()
        .is_none_or(|oldest| reference.sequence < oldest.sequence)
    {
        return fail(out, REFERENCE_TOO_OLD);
    }
    let wanted = |r: &&Ref| r.kind() & kind != 0;
    let found = if forward {
        history
            .iter()
            .filter(|r| r.sequence > reference.sequence)
            .find(wanted)
    } else {
        history
            .iter()
            .rev()
            .filter(|r| r.sequence < reference.sequence)
            .find(wanted)
    };
    hand(out, found)
}
extern "system" fn next_reading(
    this: This,
    reference: *const Reading,
    kind: u32,
    device: *const Device,
    out: Out,
) -> HRESULT {
    relative(this, reference, kind, device, out, true)
}
extern "system" fn previous_reading(
    this: This,
    reference: *const Reading,
    kind: u32,
    device: *const Device,
    out: Out,
) -> HRESULT {
    relative(this, reference, kind, device, out, false)
}
/// The device's reading at `time`, among those still kept.
extern "system" fn temporal_reading(
    this: This,
    time: u64,
    device: *const Device,
    out: Out,
) -> HRESULT {
    let hub = hub(this);
    let Some(index) = hub.index(device) else {
        return fail(out, E_INVALIDARG);
    };
    let state = hub.state();
    let history = &state.slots[index].history;
    hand(out, history.iter().rev().find(|r| r.timestamp <= time))
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn token(out: *mut u64) -> HRESULT {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)) };
    }
    S_OK
}

// shortcut: reading callbacks never run; the title registers none
// (it polls).
extern "system" fn register_reading(
    _: This,
    _device: *const c_void,
    _kind: u32,
    _threshold: f32,
    _context: *mut c_void,
    _callback: *const c_void,
    out: *mut u64,
) -> HRESULT {
    tracing::warn!("input reading callbacks are never called");
    token(out)
}

/// Device callbacks run on our poll thread when a device comes or goes.
/// Enumeration reports the devices already there: blocking on the caller's
/// thread before we return (the title registers holding a lock its callback
/// takes again), asynchronous on the next poll.
extern "system" fn register_device(
    this: This,
    device: *const Device,
    kind: u32,
    status: u32,
    enumeration: u32,
    context: *mut c_void,
    callback: Option<DeviceCallback>,
    out: *mut u64,
) -> HRESULT {
    let Some(callback) = callback else {
        return E_INVALIDARG;
    };
    let hub = hub(this);
    let registration = Registration {
        token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
        device: device as usize,
        kind,
        status,
        context: context as usize,
        callback,
    };
    let mut found = Vec::new();
    {
        let mut state = hub.state();
        if enumeration != 0 && status & STATUS_CONNECTED != 0 {
            let now = now();
            found = (0..DEVICES)
                .filter(|&i| state.slots[i].connected && registration.matches(&hub.devices, i))
                .map(|i| registration.event(i, now, STATUS_CONNECTED, 0))
                .collect();
        }
        tracing::info!(
            kind = format_args!("{kind:#x}"),
            enumeration,
            devices = found.len(),
            "input device callback"
        );
        state.callbacks.push(registration);
        if enumeration == ASYNC_ENUMERATION {
            state.pending.append(&mut found);
        }
    }
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(registration.token) };
    }
    hub.deliver(found);
    S_OK
}
/// Guide button and keyboard layout callbacks: neither ever changes here.
extern "system" fn register_other(
    _: This,
    _device: *const c_void,
    _context: *mut c_void,
    _callback: *const c_void,
    out: *mut u64,
) -> HRESULT {
    token(out)
}

fn forget(this: This, token: u64) {
    let mut state = hub(this).state();
    state.callbacks.retain(|r| r.token != token);
    state.pending.retain(|e| e.registration.token != token);
}
extern "system" fn stop_callback(this: This, token: u64) {
    forget(this, token);
}
/// Stops the callback, then waits up to `timeout` µs for a call of it that
/// is running; false on time-out, or from inside that callback (it cannot
/// wait for itself), as documented. Either way it is never called again.
extern "system" fn unregister_callback(this: This, token: u64, timeout: u64) -> bool {
    forget(this, token);
    let hub = hub(this);
    let me = std::thread::current().id();
    let deadline = Instant::now().checked_add(Duration::from_micros(timeout));
    let mut state = hub.state();
    loop {
        let running = state.running.iter().filter(|r| r.0 == token);
        if running.clone().any(|r| r.1 == me) {
            return false;
        }
        if running.count() == 0 {
            return true;
        }
        state = match deadline {
            None => hub.returned.wait(state).unwrap_or_else(PoisonError::into_inner),
            Some(deadline) => {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                    return false;
                };
                let waited = hub.returned.wait_timeout(state, left);
                waited.unwrap_or_else(PoisonError::into_inner).0
            }
        };
    }
}

/// Dispatcher and aggregate device: no title of ours asks for them.
extern "system" fn create_dispatcher(_: This, out: Out) -> HRESULT {
    tracing::warn!("input dispatcher not implemented");
    fail(out, E_NOTIMPL)
}
extern "system" fn create_aggregate(_: This, _kind: u32, out: Out) -> HRESULT {
    tracing::warn!("aggregate input device not implemented");
    fail(out, E_NOTIMPL)
}
extern "system" fn find_by_id(this: This, id: *const [u8; 32], out: Out) -> HRESULT {
    if id.is_null() || out.is_null() {
        return fail(out, E_INVALIDARG);
    }
    // SAFETY: checked non-null; the title passes a device id.
    let id = unsafe { &*id };
    let hub = hub(this);
    // The mouse only while it is there.
    let present = |d: &Device| d.index != MOUSE || hub.state().slots[MOUSE].connected;
    match hub.devices.iter().find(|d| d.info.id == *id && present(d)) {
        Some(device) => {
            // SAFETY: checked non-null.
            unsafe { out.write((device as *const Device).cast()) };
            S_OK
        }
        None => fail(out, DEVICE_NOT_FOUND),
    }
}
/// Lookup by object, platform handle or platform string: our devices have
/// none of these.
extern "system" fn find_device(_: This, _value: *const c_void, out: Out) -> HRESULT {
    fail(out, DEVICE_NOT_FOUND)
}
extern "system" fn enable_oem_device(
    _: This,
    _vendor: u16,
    _product: u16,
    _interface: u8,
    _collection: u8,
) -> HRESULT {
    S_OK
}
extern "system" fn set_focus_policy(_: This, _policy: u32) {}

static INPUT: Table<22> = Table([
    no_interface as *const (),        // 0x00
    add_ref as *const (),             // 0x08 AddRef
    add_ref as *const (),             // 0x10 Release
    timestamp as *const (),           // 0x18
    current_reading as *const (),     // 0x20
    next_reading as *const (),        // 0x28
    previous_reading as *const (),    // 0x30
    temporal_reading as *const (),    // 0x38
    register_reading as *const (),    // 0x40
    register_device as *const (),     // 0x48
    register_other as *const (),      // 0x50 guide button
    register_other as *const (),      // 0x58 keyboard layout
    stop_callback as *const (),       // 0x60
    unregister_callback as *const (), // 0x68
    create_dispatcher as *const (),   // 0x70
    create_aggregate as *const (),    // 0x78
    find_by_id as *const (),          // 0x80
    find_device as *const (),         // 0x88 by object
    find_device as *const (),         // 0x90 by platform handle
    find_device as *const (),         // 0x98 by platform string
    enable_oem_device as *const (),   // 0xa0
    set_focus_policy as *const (),    // 0xa8
]);

extern "system" fn device_info(this: *const Device) -> *const DeviceInfo {
    // SAFETY: one of our devices.
    unsafe { &(*this).info }
}
extern "system" fn device_status(this: *const Device) -> u32 {
    // SAFETY: one of our devices.
    let device = unsafe { &*this };
    if device.hub().state().slots[device.index].connected {
        STATUS_CONNECTED
    } else {
        0
    }
}
// shortcut: trigger motors are dropped (XInput has none). The host API that
// drives them without a redistributable is Windows.Gaming.Input (WinRT
// `Gamepad.Vibration`), which needs WinRT bindings this crate lacks outside
// diagnostics builds; the title sends trigger levels in slot 0x50.
extern "system" fn set_rumble(this: *const Device, params: *const [f32; 4]) {
    // SAFETY: one of our devices.
    let device = unsafe { &*this };
    let one_pad = device.hub().one_pad;
    if device.index >= PADS && !(one_pad && device.index == FALLBACK) {
        return;
    }
    let [low, high, ..] = if params.is_null() {
        [0.0; 4]
    } else {
        // SAFETY: checked non-null; four motor levels.
        unsafe { *params }
    };
    let speed = |level: f32| (level.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
    let mut source = lock(&device.hub().source);
    if one_pad {
        // The one pad is every host pad.
        for slot in 0..PADS {
            if source.pad(slot).is_some() {
                source.rumble(slot, speed(low), speed(high));
            }
        }
    } else {
        source.rumble(device.index, speed(low), speed(high));
    }
}
extern "system" fn unsupported<const SLOT: usize>(_: *const c_void) -> HRESULT {
    tracing::warn!(
        slot = format_args!("{SLOT:#x}"),
        "input device method not implemented"
    );
    E_NOTIMPL
}

static DEVICE: Table<21> = Table([
    no_interface as *const (),        // 0x00
    add_ref as *const (),             // 0x08 AddRef
    add_ref as *const (),             // 0x10 Release
    device_info as *const (),         // 0x18
    device_status as *const (),       // 0x20
    unsupported::<0x28> as *const (), // battery
    unsupported::<0x30> as *const (), // force feedback
    unsupported::<0x38> as *const (), //
    unsupported::<0x40> as *const (), //
    unsupported::<0x48> as *const (), // haptics
    set_rumble as *const (),          // 0x50
    unsupported::<0x58> as *const (), // input synchronization
    unsupported::<0x60> as *const (), //
    unsupported::<0x68> as *const (), // power off
    unsupported::<0x70> as *const (), // raw device access
    unsupported::<0x78> as *const (), //
    unsupported::<0x80> as *const (), //
    unsupported::<0x88> as *const (), //
    unsupported::<0x90> as *const (), //
    unsupported::<0x98> as *const (), //
    unsupported::<0xa0> as *const (), //
]);

fn reading<'a>(this: *const Reading) -> &'a Reading {
    // SAFETY: a reading we handed out and the title still holds.
    unsafe { &*this }
}
extern "system" fn reading_add_ref(this: *const Reading) -> u32 {
    reading(this).refs.fetch_add(1, Ordering::Relaxed) + 1
}
extern "system" fn reading_release(this: *const Reading) -> u32 {
    let left = reading(this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference is gone; `Ref::new` boxed it.
        drop(unsafe { Box::from_raw(this.cast_mut()) });
    }
    left
}
extern "system" fn input_kind(this: *const Reading) -> u32 {
    reading(this).kind()
}
extern "system" fn sequence_number(this: *const Reading, kind: u32) -> u64 {
    let reading = reading(this);
    if reading.kind() & kind != 0 {
        reading.sequence
    } else {
        0
    }
}
extern "system" fn reading_timestamp(this: *const Reading) -> u64 {
    reading(this).timestamp
}
extern "system" fn reading_device(this: *const Reading, out: *mut *const Device) {
    if !out.is_null() {
        // SAFETY: checked non-null; devices need no reference.
        unsafe { out.write(reading(this).device) };
    }
}
extern "system" fn key_count(this: *const Reading) -> u32 {
    match &reading(this).value {
        Value::Keys(keys) => keys.len() as u32,
        _ => 0,
    }
}
extern "system" fn key_state(this: *const Reading, count: u32, out: *mut KeyState) -> u32 {
    let Value::Keys(keys) = &reading(this).value else {
        return 0;
    };
    if out.is_null() {
        return 0;
    }
    let n = keys.len().min(count as usize);
    // SAFETY: the title passes room for `count` keys.
    unsafe { std::ptr::copy_nonoverlapping(keys.as_ptr(), out, n) };
    n as u32
}
extern "system" fn gamepad_state(this: *const Reading, out: *mut PadState) -> bool {
    match &reading(this).value {
        Value::Pad(state) if !out.is_null() => {
            // SAFETY: checked non-null.
            unsafe { out.write(*state) };
            true
        }
        _ => false,
    }
}
extern "system" fn mouse_state(this: *const Reading, out: *mut MouseState) -> bool {
    match &reading(this).value {
        Value::Mouse(state) if !out.is_null() => {
            // SAFETY: checked non-null; the title passes room for a v0 state.
            unsafe { out.write(*state) };
            true
        }
        _ => false,
    }
}
/// Kinds our devices do not have: no count, no state.
extern "system" fn nothing(_: *const c_void) -> usize {
    0
}

static READING: Table<25> = Table([
    no_interface as *const (),      // 0x00
    reading_add_ref as *const (),   // 0x08
    reading_release as *const (),   // 0x10
    input_kind as *const (),        // 0x18
    sequence_number as *const (),   // 0x20
    reading_timestamp as *const (), // 0x28
    reading_device as *const (),    // 0x30
    nothing as *const (),           // 0x38 raw report
    nothing as *const (),           // 0x40 controller axes, buttons, switches
    nothing as *const (),           // 0x48
    nothing as *const (),           // 0x50
    nothing as *const (),           // 0x58
    nothing as *const (),           // 0x60
    nothing as *const (),           // 0x68
    key_count as *const (),         // 0x70
    key_state as *const (),         // 0x78
    mouse_state as *const (),       // 0x80
    nothing as *const (),           // 0x88 touch
    nothing as *const (),           // 0x90
    nothing as *const (),           // 0x98 motion
    nothing as *const (),           // 0xa0 arcade stick
    nothing as *const (),           // 0xa8 flight stick
    gamepad_state as *const (),     // 0xb0
    nothing as *const (),           // 0xb8 racing wheel
    nothing as *const (),           // 0xc0 UI navigation
]);

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "gameinput",
        dlls: &["gameinput.dll"],
        // Titles import it by ordinal only.
        exports: vec![HleExport {
            name: "#1",
            address: GameInputCreate as *const () as usize,
        }],
    }
}

/// Host input: XInput pads, the keyboard while our process has focus, the
/// mouse while our window has it captured.
#[cfg(windows)]
mod host {
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyboardLayout, HKL, MAPVK_VK_TO_VSC_EX, MapVirtualKeyExW,
        VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
    };
    use windows_sys::Win32::UI::Input::XboxController::{
        XINPUT_GAMEPAD, XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_BACK,
        XINPUT_GAMEPAD_DPAD_DOWN, XINPUT_GAMEPAD_DPAD_LEFT, XINPUT_GAMEPAD_DPAD_RIGHT,
        XINPUT_GAMEPAD_DPAD_UP, XINPUT_GAMEPAD_LEFT_SHOULDER, XINPUT_GAMEPAD_LEFT_THUMB,
        XINPUT_GAMEPAD_RIGHT_SHOULDER, XINPUT_GAMEPAD_RIGHT_THUMB, XINPUT_GAMEPAD_START,
        XINPUT_GAMEPAD_X, XINPUT_GAMEPAD_Y, XINPUT_STATE, XINPUT_VIBRATION, XInputGetState,
        XInputSetState,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    use super::*;

    /// Asking XInput about an empty slot is slow; look again this often.
    const EMPTY_SLOT_RECHECK: Duration = Duration::from_secs(1);

    const BUTTONS: [(u16, u32); 14] = [
        (XINPUT_GAMEPAD_START, MENU),
        (XINPUT_GAMEPAD_BACK, VIEW),
        (XINPUT_GAMEPAD_A, A),
        (XINPUT_GAMEPAD_B, B),
        (XINPUT_GAMEPAD_X, X),
        (XINPUT_GAMEPAD_Y, Y),
        (XINPUT_GAMEPAD_DPAD_UP, UP),
        (XINPUT_GAMEPAD_DPAD_DOWN, DOWN),
        (XINPUT_GAMEPAD_DPAD_LEFT, LEFT),
        (XINPUT_GAMEPAD_DPAD_RIGHT, RIGHT),
        (XINPUT_GAMEPAD_LEFT_SHOULDER, LEFT_SHOULDER),
        (XINPUT_GAMEPAD_RIGHT_SHOULDER, RIGHT_SHOULDER),
        (XINPUT_GAMEPAD_LEFT_THUMB, LEFT_STICK),
        (XINPUT_GAMEPAD_RIGHT_THUMB, RIGHT_STICK),
    ];

    /// Raw values, no dead zone: titles apply their own.
    pub(super) fn convert(pad: &XINPUT_GAMEPAD) -> PadState {
        let stick = |v: i16| (f32::from(v) / 32767.0).max(-1.0);
        PadState {
            buttons: BUTTONS
                .iter()
                .filter(|(host, _)| pad.wButtons & host != 0)
                .fold(0, |all, (_, bit)| all | bit),
            left_trigger: f32::from(pad.bLeftTrigger) / 255.0,
            right_trigger: f32::from(pad.bRightTrigger) / 255.0,
            left_x: stick(pad.sThumbLX),
            left_y: stick(pad.sThumbLY),
            right_x: stick(pad.sThumbRX),
            right_y: stick(pad.sThumbRY),
        }
    }

    #[derive(Default)]
    pub(super) struct Host {
        empty_until: [Option<Instant>; PADS],
        /// The mouse device's reading.
        mouse: MouseState,
        /// The mouse on the pads.
        mouse_pad: MousePad,
        /// The mouse was captured at the last poll.
        captured: bool,
        /// Buttons held since the capture began ([`fresh_buttons`]).
        stale_buttons: u32,
        /// The mouse has moved the right stick once (it says so once).
        stick_moved: bool,
    }

    /// The mouse buttons held, as GameInput's bits: left, right, middle and
    /// the two side buttons. Physical buttons, whichever is the primary one.
    fn mouse_buttons() -> u32 {
        [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
            .into_iter()
            .enumerate()
            // SAFETY: plain queries.
            .filter(|&(_, vk)| unsafe { GetAsyncKeyState(i32::from(vk)) } < 0)
            .fold(0, |bits, (i, _)| bits | 1 << i)
    }

    impl Host {
        /// The mouse's part of a pad, and the log lines that show it moving.
        fn pad_from_mouse(&mut self, config: &MouseConfig, sample: &MouseSample) -> PadState {
            let pad = self.mouse_pad.pad(&config.look, sample, super::now());
            if (pad.right_x, pad.right_y) != (0.0, 0.0) {
                if !self.stick_moved {
                    self.stick_moved = true;
                    let (x, y) = (pad.right_x, pad.right_y);
                    tracing::info!(x, y, "the mouse moves the right stick");
                }
                tracing::debug!(
                    dx = sample.dx,
                    dy = sample.dy,
                    x = pad.right_x,
                    y = pad.right_y,
                    "mouse on the right stick"
                );
            }
            pad
        }
    }

    impl Source for Host {
        fn mouse(&mut self) -> MouseInput {
            let config = super::mouse_config();
            let motion = match config.mode {
                MouseMode::Off => None,
                _ => crate::modules::lifecycle::take_mouse(),
            };
            let Some(motion) = motion else {
                if self.captured {
                    // Nothing left on the stick or waiting on the wheel.
                    self.mouse_pad = MousePad::default();
                }
                self.captured = false;
                return MouseInput::default();
            };
            let held = mouse_buttons();
            if !self.captured {
                self.captured = true;
                self.stale_buttons = held;
            }
            let sample = MouseSample {
                dx: motion.dx,
                dy: motion.dy,
                wheel: motion.wheel,
                buttons: super::fresh_buttons(held, &mut self.stale_buttons),
            };
            MouseInput {
                device: config
                    .mode
                    .device()
                    .then(|| super::apply_mouse_sample(&mut self.mouse, &sample)),
                pad: if config.mode.stick() {
                    self.pad_from_mouse(config, &sample)
                } else {
                    PadState::default()
                },
            }
        }

        fn pad(&mut self, slot: usize) -> Option<PadState> {
            if self.empty_until[slot].is_some_and(|until| Instant::now() < until) {
                return None;
            }
            let mut state = XINPUT_STATE::default();
            // SAFETY: room for the state.
            if unsafe { XInputGetState(slot as u32, &mut state) } != 0 {
                self.empty_until[slot] = Some(Instant::now() + EMPTY_SLOT_RECHECK);
                return None;
            }
            self.empty_until[slot] = None;
            #[allow(unused_mut)]
            let mut pad = convert(&state.Gamepad);
            // The scripted keys (`VICTORY_KEYS`) also press the first
            // pad's buttons, by the stand-in pad's table: with a real pad
            // connected the stand-in is not there, and a title that listens
            // to the pad (the title's start screen) saw nothing.
            // (Local, 2026-11-27: the sticks and triggers too, so that a
            // scripted run can walk and turn the camera with a real pad
            // connected: W/A/S/D, I/J/K/L, Z and C as the stand-in has them.)
            // A scripted letter is where a US layout has it (`pad_key`).
            if slot == 0 {
                let keys: Vec<KeyState> = scripted()
                    .into_iter()
                    .map(|vk| KeyState {
                        scan_code: letter_position(vk).unwrap_or(0),
                        virtual_key: vk,
                        ..Default::default()
                    })
                    .collect();
                if !keys.is_empty() {
                    pad = super::merged(pad, super::fallback(&keys));
                }
            }
            Some(pad)
        }

        fn keys(&mut self) -> Vec<KeyState> {
            let mut down = scripted();
            let scripted_keys = down.len();
            if focused() {
                // Left/right modifier keys only, as devices report them; no
                // mouse buttons (below 0x08).
                let held: Vec<u8> = (0x08..=0xFE_u8)
                    .filter(|vk| !(0x10..=0x12).contains(vk) && !down.contains(vk))
                    // SAFETY: plain queries.
                    .filter(|&vk| unsafe { GetAsyncKeyState(i32::from(vk)) } < 0)
                    .collect();
                down.extend(held);
            }
            let layout = layout();
            down.into_iter()
                .enumerate()
                .map(|(i, vk)| KeyState {
                    // A scripted letter is the stand-in pad's key of that
                    // name, where a US layout has it (`pad_key`).
                    scan_code: (i < scripted_keys)
                        .then_some(vk)
                        .and_then(letter_position)
                        // SAFETY: plain query.
                        .unwrap_or_else(|| unsafe {
                            MapVirtualKeyExW(u32::from(vk), MAPVK_VK_TO_VSC_EX, layout)
                        }),
                    virtual_key: vk,
                    // shortcut: no characters (code point 0);
                    // the title reads scan codes and virtual keys only.
                    ..Default::default()
                })
                .collect()
        }

        fn rumble(&mut self, slot: usize, low: u16, high: u16) {
            let speeds = XINPUT_VIBRATION {
                wLeftMotorSpeed: low,
                wRightMotorSpeed: high,
            };
            // SAFETY: a valid vibration; an empty slot just fails.
            unsafe { XInputSetState(slot as u32, &speeds) };
        }
    }

    /// The keyboard layout of the foreground window's thread, the one the
    /// user types with; this thread's own can be another.
    fn layout() -> HKL {
        // SAFETY: plain queries; no foreground window gives thread 0, this
        // thread.
        unsafe {
            GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut()))
        }
    }

    /// Debugging aid: `VICTORY_KEYS=<seconds>:<key>,...` holds each key for
    /// 0.2 s that long after input starts (`<from>-<to>:<key>`: all that
    /// time), with or without focus. Keys as [`key_code`] names them (the
    /// stand-in pad's table maps them to buttons). Also the keys of [`live`]
    /// (`VICTORY_KEYS_FILE`).
    fn scripted() -> Vec<u8> {
        static SCRIPT: LazyLock<(Instant, Vec<(Duration, Duration, u8)>)> = LazyLock::new(|| {
            let list = std::env::var("VICTORY_KEYS").unwrap_or_default();
            let keys = list.split(',').filter_map(|entry| {
                let (at, key) = entry.split_once(':')?;
                let vk = key_code(key)?;
                let time = |t: &str| Duration::try_from_secs_f64(t.trim().parse().ok()?).ok();
                let (from, to) = match at.split_once('-') {
                    Some((from, to)) => (time(from)?, time(to)?),
                    None => (time(at)?, time(at)? + Duration::from_millis(200)),
                };
                Some((from, to, vk))
            });
            (Instant::now(), keys.collect())
        });
        let (start, keys) = &*SCRIPT;
        let now = start.elapsed();
        let mut down: Vec<u8> = keys
            .iter()
            .filter(|&&(from, to, _)| (from..to).contains(&now))
            .map(|&(_, _, vk)| vk)
            .collect();
        for vk in live() {
            if !down.contains(&vk) {
                down.push(vk);
            }
        }
        down
    }

    /// A key [`live`] holds: from `from` for `hold`.
    struct LiveKey {
        from: Instant,
        hold: Duration,
        vk: u8,
    }

    /// One line of `VICTORY_KEYS_FILE`: `<key> [<hold s> [<after s>]]`, held
    /// 0.2 s by default, starting `after` seconds after it is read (0 by
    /// default). `None` for a line that names no key.
    fn live_line(line: &str, read: Instant) -> Option<LiveKey> {
        let mut words = line.split_whitespace();
        let vk = key_code(words.next()?)?;
        let mut seconds = || {
            let seconds = words.next()?.parse::<f64>().ok()?;
            Duration::try_from_secs_f64(seconds).ok()
        };
        let hold = seconds()
            .unwrap_or(Duration::from_millis(200))
            .min(Duration::from_secs(60));
        let after = seconds().unwrap_or_default().min(Duration::from_secs(600));
        Some(LiveKey {
            from: read + after,
            hold,
            vk,
        })
    }

    /// Debugging aid for a driver outside the process:
    /// `VICTORY_KEYS_FILE=<file>`, a text file the driver appends lines to
    /// while the title runs, each `<key> [<hold seconds> [<after seconds>]]`
    /// (keys as [`key_code`] names them), e.g. `Enter`, `W 3` (walk ahead
    /// for three seconds) or `Enter 0.2 5`. A thread of ours reads what was
    /// appended every 50 ms; lines in the file before the run are skipped,
    /// and a file emptied or replaced is read from its start. With or without
    /// focus, as [`scripted`]. The keys held now.
    fn live() -> Vec<u8> {
        use std::io::{Read, Seek, SeekFrom};
        static KEYS: Mutex<Vec<LiveKey>> = Mutex::new(Vec::new());
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(|| {
            let Some(path) = std::env::var_os("VICTORY_KEYS_FILE") else {
                return;
            };
            tracing::info!(
                file = %std::path::Path::new(&path).display(),
                "keys are read from a file as it grows (VICTORY_KEYS_FILE)"
            );
            let reader = move || {
                // Skip what is there already.
                let mut at = std::fs::metadata(&path).map_or(0, |m| m.len());
                let mut rest = String::new();
                loop {
                    std::thread::sleep(Duration::from_millis(50));
                    let Ok(mut file) = std::fs::File::open(&path) else {
                        continue;
                    };
                    let len = file.metadata().map_or(0, |m| m.len());
                    if len < at {
                        // Emptied or replaced: read it from the start.
                        at = 0;
                        rest.clear();
                    }
                    if len == at || file.seek(SeekFrom::Start(at)).is_err() {
                        continue;
                    }
                    let mut bytes = Vec::new();
                    let Ok(n) = file.read_to_end(&mut bytes) else {
                        continue;
                    };
                    at += n as u64;
                    rest.push_str(&String::from_utf8_lossy(&bytes));
                    let read = Instant::now();
                    // Whole lines only; a line still being written waits.
                    let Some(end) = rest.rfind('\n') else {
                        continue;
                    };
                    let lines: String = rest.drain(..=end).collect();
                    let mut keys = lock(&KEYS);
                    for line in lines.lines().filter(|l| !l.trim().is_empty()) {
                        match live_line(line, read) {
                            Some(key) => keys.push(key),
                            None => tracing::warn!(line, "VICTORY_KEYS_FILE: not a key line"),
                        }
                    }
                }
            };
            let spawned = std::thread::Builder::new()
                .name("victory-keys-file".into())
                .spawn(reader);
            if let Err(e) = spawned {
                tracing::warn!(%e, "VICTORY_KEYS_FILE: no thread to read it");
            }
        });
        let now = Instant::now();
        let mut keys = lock(&KEYS);
        keys.retain(|k| now < k.from + k.hold);
        keys.iter().filter(|k| k.from <= now).map(|k| k.vk).collect()
    }

    #[test]
    fn live_key_lines() {
        let t = Instant::now();
        let k = live_line("Enter", t).unwrap();
        assert_eq!((k.vk, k.from, k.hold), (0x0D, t, Duration::from_millis(200)));
        let k = live_line("  w 3  ", t).unwrap();
        assert_eq!((k.vk, k.hold), (b'W', Duration::from_secs(3)));
        let k = live_line("Up 0.5 2", t).unwrap();
        assert_eq!(
            (k.vk, k.from, k.hold),
            (0x26, t + Duration::from_secs(2), Duration::from_millis(500))
        );
        // The stand-in pad's new keys can be scripted too.
        assert_eq!(live_line("Space 1", t).unwrap().vk, 0x20);
        assert_eq!(live_line("shift", t).unwrap().vk, 0xA0);
        // Holds are kept to a minute; unknown keys and bad numbers say
        // nothing or fall back.
        assert_eq!(live_line("S 999", t).unwrap().hold, Duration::from_secs(60));
        assert_eq!(live_line("D x", t).unwrap().hold, Duration::from_millis(200));
        assert!(live_line("Hyper", t).is_none());
        assert!(live_line("", t).is_none());
    }

    /// The foreground window is one of ours (the title's or our fallback).
    fn focused() -> bool {
        let mut process = 0;
        // SAFETY: plain queries; a null window gives process 0.
        unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
            process == GetCurrentProcessId()
        }
    }

    #[test]
    fn host_pads_convert_to_console_pads() {
        let pad = XINPUT_GAMEPAD {
            wButtons: XINPUT_GAMEPAD_A | XINPUT_GAMEPAD_START | XINPUT_GAMEPAD_DPAD_LEFT,
            bLeftTrigger: 255,
            sThumbLX: -32768,
            sThumbLY: 32767,
            ..Default::default()
        };
        let state = convert(&pad);
        assert_eq!(state.buttons, A | MENU | LEFT);
        assert_eq!(
            (
                state.left_trigger,
                state.left_x,
                state.left_y,
                state.right_x
            ),
            (1.0, -1.0, 1.0, 0.0)
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::HleResolver;
    use crate::HostPolicy;
    use victory_loader::Provenance;
    use victory_pe::ImportSymbol;

    #[derive(Default)]
    struct FakeHost {
        pads: [Option<PadState>; PADS],
        keys: Vec<KeyState>,
        mouse: MouseInput,
        rumble: Vec<(usize, u16, u16)>,
    }

    struct Fake(Arc<Mutex<FakeHost>>);

    impl Source for Fake {
        fn pad(&mut self, slot: usize) -> Option<PadState> {
            self.0.lock().unwrap().pads[slot]
        }
        fn keys(&mut self) -> Vec<KeyState> {
            self.0.lock().unwrap().keys.clone()
        }
        fn mouse(&mut self) -> MouseInput {
            self.0.lock().unwrap().mouse
        }
        fn rumble(&mut self, slot: usize, low: u16, high: u16) {
            self.0.lock().unwrap().rumble.push((slot, low, high));
        }
    }

    fn fake() -> (&'static Hub, Arc<Mutex<FakeHost>>) {
        fake_with(false)
    }

    fn fake_with(one_pad: bool) -> (&'static Hub, Arc<Mutex<FakeHost>>) {
        let host = Arc::new(Mutex::new(FakeHost::default()));
        let hub = Hub::new(Box::new(Fake(Arc::clone(&host))), one_pad);
        hub.poll();
        (hub, host)
    }

    /// A key as a US keyboard has it: letters at their place.
    fn key(virtual_key: u8) -> KeyState {
        KeyState {
            scan_code: letter_position(virtual_key).unwrap_or(u32::from(virtual_key) + 0x100),
            virtual_key,
            ..Default::default()
        }
    }

    fn slot<F: Copy, T>(object: *const T, offset: usize) -> F {
        // SAFETY: our objects start with their table, which has the slot.
        let f = unsafe { *(*(object as *const *const *const ())).add(offset / 8) };
        // SAFETY: the caller names the slot's signature.
        unsafe { std::mem::transmute_copy(&f) }
    }

    /// Device callbacks seen: device index, current and previous status.
    type Log = Mutex<Vec<(usize, u32, u32)>>;

    extern "system" fn record(
        _token: u64,
        context: *mut c_void,
        device: *const Device,
        _timestamp: u64,
        current: u32,
        previous: u32,
    ) {
        // SAFETY: the test passes its log and one of the hub's devices.
        let (log, index) = unsafe { (&*(context as *const Log), (*device).index) };
        log.lock().unwrap().push((index, current, previous));
    }

    fn register(hub: &Hub, kind: u32, enumeration: u32, log: &Log) -> u64 {
        type Register = extern "system" fn(
            This,
            *const Device,
            u32,
            u32,
            u32,
            *mut c_void,
            Option<DeviceCallback>,
            *mut u64,
        ) -> HRESULT;
        let mut token = 0;
        let context = log as *const Log as *mut c_void;
        let register = slot::<Register, _>(&hub.object, 0x48);
        let hr = register(
            &hub.object,
            std::ptr::null(),
            kind,
            1,
            enumeration,
            context,
            Some(record),
            &mut token,
        );
        assert_eq!(hr, S_OK);
        assert_ne!(token, 0);
        token
    }

    fn result(hr: HRESULT, out: *const c_void) -> Result<*const Reading, HRESULT> {
        if hr == S_OK {
            Ok(out.cast())
        } else {
            assert!(out.is_null());
            Err(hr)
        }
    }

    fn current(hub: &Hub, kind: u32, device: usize) -> Result<*const Reading, HRESULT> {
        type Current = extern "system" fn(This, u32, *const Device, Out) -> HRESULT;
        let mut out = std::ptr::null();
        let hr = slot::<Current, _>(&hub.object, 0x20)(
            &hub.object,
            kind,
            &hub.devices[device],
            &mut out,
        );
        result(hr, out)
    }

    fn walk(hub: &Hub, offset: usize, from: *const Reading) -> Result<*const Reading, HRESULT> {
        type Walk = extern "system" fn(This, *const Reading, u32, *const Device, Out) -> HRESULT;
        let mut out = std::ptr::null();
        let device = reading(from).device;
        let hr =
            slot::<Walk, _>(&hub.object, offset)(&hub.object, from, GAMEPAD_KIND, device, &mut out);
        result(hr, out)
    }

    fn pad(reading: *const Reading) -> PadState {
        let mut state = PadState::default();
        let get =
            slot::<extern "system" fn(*const Reading, *mut PadState) -> bool, _>(reading, 0xb0);
        assert!(get(reading, &mut state));
        state
    }

    fn stamp(reading: *const Reading) -> (u64, u64) {
        let time = slot::<extern "system" fn(*const Reading) -> u64, _>(reading, 0x28);
        let sequence = slot::<extern "system" fn(*const Reading, u32) -> u64, _>(reading, 0x20);
        (time(reading), sequence(reading, GAMEPAD_KIND))
    }

    fn release(reading: *const Reading) {
        slot::<extern "system" fn(*const Reading) -> u32, _>(reading, 0x10)(reading);
    }

    #[test]
    fn ordinal_one_resolves_to_create() {
        let r = HleResolver::new(HostPolicy::none());
        assert_eq!(
            r.classify("GameInput.dll", &ImportSymbol::Ordinal(1)),
            Some(Provenance::Hle)
        );
        assert_eq!(r.classify("GameInput.dll", &ImportSymbol::Ordinal(2)), None);
    }

    /// The default mouse switches.
    const LOOK: LookSettings = LookSettings {
        sensitivity: 1.0,
        invert_y: false,
        dead_zone: 0.24,
    };

    /// The newest reading of device `index`, a pad's.
    fn newest_pad(hub: &Hub, index: usize) -> PadState {
        match &hub.state().slots[index].history.back().unwrap().value {
            Value::Pad(p) => *p,
            _ => unreachable!(),
        }
    }

    #[test]
    fn mouse_readings_connect_and_disconnect_in_both_pad_modes() {
        type Find = extern "system" fn(This, *const [u8; 32], Out) -> HRESULT;
        for one_pad in [false, true] {
            let (hub, host) = fake_with(one_pad);
            let log = Log::default();
            register(hub, MOUSE_KIND, 2, &log);
            assert!(log.lock().unwrap().is_empty());
            let find = slot::<Find, _>(&hub.object, 0x80);
            let id = hub.devices[MOUSE].info.id;
            let mut out = std::ptr::null();
            assert_eq!(find(&hub.object, &id, &mut out), DEVICE_NOT_FOUND);

            let sample = MouseState {
                position_x: 30,
                position_y: -12,
                buttons: 1,
                ..Default::default()
            };
            host.lock().unwrap().mouse.device = Some(sample);
            hub.poll();
            let r = current(hub, MOUSE_KIND, MOUSE).unwrap();
            let mut got = MouseState::default();
            let get =
                slot::<extern "system" fn(*const Reading, *mut MouseState) -> bool, _>(r, 0x80);
            assert!(get(r, &mut got));
            assert_eq!(got, sample);
            assert!(!get(r, std::ptr::null_mut()));
            let gamepad =
                slot::<extern "system" fn(*const Reading, *mut PadState) -> bool, _>(r, 0xb0);
            assert!(!gamepad(r, &mut PadState::default()));
            release(r);
            assert_eq!(find(&hub.object, &id, &mut out), S_OK);
            assert_eq!(out, (&hub.devices[MOUSE] as *const Device).cast());

            host.lock().unwrap().mouse.device = None;
            hub.poll();
            assert_eq!(current(hub, MOUSE_KIND, MOUSE), Err(DEVICE_DISCONNECTED));
            assert_eq!(find(&hub.object, &id, &mut out), DEVICE_NOT_FOUND);
            assert_eq!(
                *log.lock().unwrap(),
                [(MOUSE, STATUS_CONNECTED, 0), (MOUSE, 0, STATUS_CONNECTED)]
            );
        }
    }

    #[test]
    fn mouse_samples_add_up_on_the_device() {
        let mut mouse = MouseState::default();
        let sample = |dx, dy, wheel, buttons| MouseSample {
            dx,
            dy,
            wheel,
            buttons,
        };
        let first = apply_mouse_sample(&mut mouse, &sample(12, -5, 0, 0b11));
        let expected = MouseState {
            position_x: 12,
            position_y: -5,
            buttons: 0b11,
            ..Default::default()
        };
        assert_eq!(first, expected);
        let second = apply_mouse_sample(&mut mouse, &sample(3, 4, -120, 0b10));
        let expected = MouseState {
            position_x: 15,
            position_y: -1,
            wheel_y: -120,
            buttons: 0b10,
            ..Default::default()
        };
        assert_eq!(second, expected);
    }

    #[test]
    fn a_still_mouse_leaves_the_stick_at_rest() {
        let mut look = Look::default();
        for at in [0, 8_000, 16_000] {
            assert_eq!(look.stick(&LOOK, (0, 0), at), (0.0, 0.0));
        }
        assert_eq!(deflect(0.0, 0.0, 0.24), (0.0, 0.0));
        assert_eq!(deflect(f32::NAN, 0.0, 0.24), (0.0, 0.0));
    }

    #[test]
    fn the_least_mouse_motion_is_just_past_the_dead_zone() {
        let mut look = Look::default();
        let (x, y) = look.stick(&LOOK, (1, 0), 0);
        assert!(x > 0.24 && x < 0.25, "{x}");
        assert_eq!(y, 0.0);
        // It stays there for a few polls while the mouse is still, so that
        // the title, reading once a frame, sees it.
        for at in (8_000..LOOK_WINDOW).step_by(8_000) {
            let (x, _) = look.stick(&LOOK, (0, 0), at);
            assert!(x > 0.24, "{at}: {x}");
        }
        // Half the speed of a full push: half way past the dead zone.
        let (x, _) = Look::default().stick(&LOOK, (72, 0), 0);
        assert!((x - 0.62).abs() < 1e-4, "{x}");
        // A lower sensitivity pushes less for the same motion.
        let low = LookSettings {
            sensitivity: 0.5,
            ..LOOK
        };
        assert!(Look::default().stick(&low, (72, 0), 0).0 < x);
    }

    #[test]
    fn fast_mouse_motion_is_a_full_push_and_no_more() {
        let (x, y) = Look::default().stick(&LOOK, (1000, 0), 0);
        assert!((x - 1.0).abs() < 1e-6 && y == 0.0, "{x}, {y}");
        let (x, y) = Look::default().stick(&LOOK, (-3000, 3000), 0);
        assert!((x.hypot(y) - 1.0).abs() < 1e-6, "{x}, {y}");
        assert!(x < 0.0 && y < 0.0 && (x - y).abs() < 1e-6);
    }

    #[test]
    fn the_mouse_turns_the_stick_its_way() {
        let stick = |settings: &LookSettings, motion| Look::default().stick(settings, motion, 0);
        let (x, y) = stick(&LOOK, (50, 0));
        assert!(x > 0.0 && y == 0.0, "right: {x}, {y}");
        let (x, y) = stick(&LOOK, (-50, 0));
        assert!(x < 0.0 && y == 0.0, "left: {x}, {y}");
        // Pushed away the mouse goes up the screen (its y less): the stick
        // up, which a pad's reading has positive.
        let (x, y) = stick(&LOOK, (0, -50));
        assert!(x == 0.0 && y > 0.0, "up: {x}, {y}");
        let (_, y) = stick(&LOOK, (0, 50));
        assert!(y < 0.0, "down: {y}");
        let inverted = LookSettings {
            invert_y: true,
            ..LOOK
        };
        let (_, y) = stick(&inverted, (0, -50));
        assert!(y < 0.0, "up, inverted: {y}");
    }

    #[test]
    fn the_stick_comes_to_rest_within_the_window() {
        let mut look = Look::default();
        assert!(look.stick(&LOOK, (40, -10), 0).0 > 0.0);
        assert!(look.stick(&LOOK, (0, 0), LOOK_WINDOW - 1).0 > 0.0);
        assert_eq!(look.stick(&LOOK, (0, 0), LOOK_WINDOW), (0.0, 0.0));
        // Each poll's motion counts for the window from its own poll.
        let one = Look::default().stick(&LOOK, (10, 0), 0);
        look.stick(&LOOK, (10, 0), 100_000);
        look.stick(&LOOK, (10, 0), 130_000);
        assert_eq!(look.stick(&LOOK, (0, 0), 100_000 + LOOK_WINDOW), one);
        assert_eq!(look.stick(&LOOK, (0, 0), 130_000 + LOOK_WINDOW), (0.0, 0.0));
    }

    #[test]
    fn wheel_notches_are_short_dpad_presses() {
        let mut wheel = Wheel::default();
        // A notch up: right, held for the press, then let go for the gap.
        assert_eq!(wheel.buttons(120, 0), RIGHT);
        assert_eq!(wheel.buttons(0, WHEEL_PRESS - 1), RIGHT);
        assert_eq!(wheel.buttons(0, WHEEL_PRESS), 0);
        // Two notches down during the gap: two presses of left after it.
        assert_eq!(wheel.buttons(-240, WHEEL_PRESS + 1), 0);
        let next = WHEEL_PRESS + WHEEL_GAP;
        assert_eq!(wheel.buttons(0, next), LEFT);
        assert_eq!(wheel.buttons(0, next + WHEEL_PRESS), 0);
        assert_eq!(wheel.buttons(0, next + WHEEL_PRESS + WHEEL_GAP), LEFT);
        let end = next + 2 * (WHEEL_PRESS + WHEEL_GAP);
        assert_eq!(wheel.buttons(0, end), 0);
        // A fine wheel's small turns add up to a notch.
        assert_eq!(wheel.buttons(40, end), 0);
        assert_eq!(wheel.buttons(40, end), 0);
        assert_eq!(wheel.buttons(40, end + 1), RIGHT);
        // A fast spin presses a few times, not on and on.
        let mut wheel = Wheel::default();
        wheel.buttons(120 * 20, 0);
        let presses = (0..40)
            .map(|i| i * (WHEEL_PRESS + WHEEL_GAP))
            .filter(|&at| wheel.buttons(0, at) == RIGHT)
            .count();
        assert_eq!(presses, WHEEL_QUEUE as usize);
    }

    #[test]
    fn mouse_buttons_press_the_triggers_and_the_right_stick() {
        let mut pad = MousePad::default();
        let mut press = |buttons| {
            let sample = MouseSample {
                buttons,
                ..Default::default()
            };
            pad.pad(&LOOK, &sample, 0)
        };
        let p = press(MOUSE_LEFT);
        assert_eq!((p.right_trigger, p.left_trigger, p.buttons), (1.0, 0.0, 0));
        let p = press(MOUSE_RIGHT);
        assert_eq!((p.right_trigger, p.left_trigger, p.buttons), (0.0, 1.0, 0));
        assert_eq!(press(MOUSE_MIDDLE).buttons, RIGHT_STICK);
        // The side buttons press nothing.
        assert_eq!(press(0x8 | 0x10), PadState::default());
    }

    #[test]
    fn a_click_held_when_the_capture_began_counts_once_let_go() {
        // Held as the window came to the front.
        let mut stale = MOUSE_LEFT;
        assert_eq!(fresh_buttons(MOUSE_LEFT, &mut stale), 0);
        assert_eq!(fresh_buttons(MOUSE_LEFT | MOUSE_RIGHT, &mut stale), MOUSE_RIGHT);
        assert_eq!(fresh_buttons(MOUSE_RIGHT, &mut stale), MOUSE_RIGHT);
        assert_eq!(fresh_buttons(MOUSE_LEFT, &mut stale), MOUSE_LEFT);
    }

    #[test]
    fn the_mouse_reaches_the_stand_in_and_the_first_host_pad() {
        let mouse = PadState {
            right_x: 0.5,
            right_y: -0.3,
            right_trigger: 1.0,
            ..Default::default()
        };
        // No host pad: the stand-in has it.
        let (hub, host) = fake();
        host.lock().unwrap().mouse.pad = mouse;
        hub.poll();
        assert_eq!(newest_pad(hub, FALLBACK), mouse);
        // A host pad in slot 0 has it too: of each axis the one pushed
        // further.
        host.lock().unwrap().pads[0] = Some(PadState {
            buttons: A,
            right_x: -0.8,
            right_y: 0.1,
            ..Default::default()
        });
        hub.poll();
        let both = PadState {
            buttons: A,
            right_x: -0.8,
            right_y: -0.3,
            right_trigger: 1.0,
            ..Default::default()
        };
        assert_eq!(newest_pad(hub, 0), both);
        // A second pad does not.
        host.lock().unwrap().pads[1] = Some(PadState::default());
        hub.poll();
        assert_eq!(newest_pad(hub, 1), PadState::default());
        // One pad for all: it has the mouse beside a host pad's input.
        let (hub, host) = fake_with(true);
        host.lock().unwrap().mouse.pad = mouse;
        host.lock().unwrap().pads[2] = Some(PadState {
            left_x: 0.4,
            ..Default::default()
        });
        hub.poll();
        assert_eq!(newest_pad(hub, FALLBACK), PadState { left_x: 0.4, ..mouse });
    }

    #[test]
    fn keys_and_buttons_by_name() {
        assert_eq!(key_code("Enter"), Some(0x0D));
        assert_eq!(key_code(" esc "), Some(0x1B));
        assert_eq!(key_code("w"), Some(b'W'));
        assert_eq!(key_code("7"), Some(b'7'));
        let named = ["Space", "Shift", "Ctrl", "Alt", "RShift", "rctrl", "RAlt"].map(key_code);
        let keys = [0x20, 0xA0, 0xA2, 0xA4, 0xA1, 0xA3, 0xA5].map(Some);
        assert_eq!(named, keys);
        assert_eq!(key_code("F8"), None);
        assert_eq!(key_code(""), None);
        assert_eq!(button_code("rt"), Some(RIGHT_TRIGGER));
        assert_eq!(button_code(" Menu"), Some(MENU));
        assert_eq!(button_code("LS"), Some(LEFT_STICK));
        assert_eq!(button_code("None"), Some(0));
        assert_eq!(button_code("Start"), None);
    }

    #[test]
    fn the_left_hand_keys_press_buttons_on_the_stand_in_pad() {
        let pad = |vk: u8| fallback_with(&FALLBACK_BUTTONS, &[key(vk)]);
        assert_eq!(pad(0x20).buttons, X); // Space
        assert_eq!(pad(0xA0).buttons, A); // left Shift
        assert_eq!(pad(0xA2).buttons, LEFT_STICK); // left Ctrl
        assert_eq!(pad(b'R').buttons, B);
        assert_eq!(pad(b'G').buttons, Y);
        // The keys there were before still are.
        assert_eq!(pad(0x0D).buttons, A);
        assert_eq!(pad(b'X').buttons, X);
        assert_eq!(pad(b'Q').buttons, LEFT_SHOULDER);
        assert_eq!((pad(b'Z').left_trigger, pad(b'Z').buttons), (1.0, 0));
        assert_eq!((pad(b'C').right_trigger, pad(b'C').buttons), (1.0, 0));
        // Digits and the right Shift press nothing.
        assert_eq!(pad(b'1'), PadState::default());
        assert_eq!(pad(0xA1), PadState::default());
    }

    #[test]
    fn pad_keys_bind_keys_anew() {
        let spec = "Space=A, shift=lt ,R=none,Q=RB,Q=LB,F1=A,Tab,X=Fire";
        let (table, bad) = pad_keys(spec, &FALLBACK_BUTTONS);
        assert_eq!(bad, ["F1=A", "Tab", "X=Fire"]);
        let pad = |vk: u8| fallback_with(&table, &[key(vk)]);
        // Space presses A instead of X, Shift the left trigger instead of A.
        assert_eq!(pad(0x20).buttons, A);
        assert_eq!((pad(0xA0).left_trigger, pad(0xA0).buttons), (1.0, 0));
        assert_eq!(pad(b'R'), PadState::default());
        // A key named twice presses both.
        assert_eq!(pad(b'Q').buttons, LEFT_SHOULDER | RIGHT_SHOULDER);
        // What it does not name, or names wrongly, is as it was.
        assert_eq!(pad(0x0D).buttons, A);
        assert_eq!(pad(b'X').buttons, X);
        assert_eq!(pad(b'C').right_trigger, 1.0);
        // The sticks are not in the table.
        assert_eq!(pad(b'W').left_y, 1.0);
        assert_eq!(pad_keys("", &FALLBACK_BUTTONS), (FALLBACK_BUTTONS.to_vec(), vec![]));
    }

    #[test]
    fn the_stand_in_pad_reads_letters_by_their_place() {
        let pad = |keys: &[KeyState]| fallback_with(&FALLBACK_BUTTONS, keys);
        // An AZERTY keyboard: the key above S is marked Z, the one left of S
        // is Q.
        let at = |scan_code, virtual_key| KeyState {
            scan_code,
            virtual_key,
            ..Default::default()
        };
        let p = pad(&[at(0x11, b'Z'), at(0x1E, b'Q')]);
        assert_eq!((p.left_x, p.left_y, p.left_trigger), (-1.0, 1.0, 0.0));
        // Its key marked W is in the bottom row, where the left trigger is;
        // the one marked A is the left shoulder's.
        let p = pad(&[at(0x2C, b'W'), at(0x10, b'A')]);
        assert_eq!((p.left_x, p.left_y, p.left_trigger), (0.0, 0.0, 1.0));
        assert_eq!(p.buttons, LEFT_SHOULDER);
        // A letter in none of the places presses nothing (Dvorak's S, right
        // of L).
        assert_eq!(pad(&[at(0x27, b'S')]), PadState::default());
        // Keys that are no letters are the same on every layout.
        assert_eq!(pad(&[at(0x1C, 0x0D)]).buttons, A);
        assert_eq!(pad(&[at(0x39, 0x20)]).buttons, X);
    }

    #[test]
    fn mouse_switches() {
        let config = |vars: &[(&str, &str)]| {
            let vars: Vec<(String, String)> =
                vars.iter().map(|&(n, v)| (n.into(), v.into())).collect();
            MouseConfig::parse(move |name| {
                vars.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
            })
        };
        let defaults = config(&[]);
        assert_eq!(defaults.mode, MouseMode::Stick);
        assert_eq!(defaults.look, LOOK);
        assert!(defaults.capture_at_start());
        let set = config(&[
            ("VICTORY_MOUSE", " Both"),
            ("VICTORY_MOUSE_SENS", "2.5"),
            ("VICTORY_MOUSE_INVERT_Y", "1"),
            ("VICTORY_MOUSE_DEADZONE", "0"),
            ("VICTORY_MOUSE_CAPTURE", "0"),
        ]);
        assert_eq!((set.mode, set.mode.device(), set.mode.stick()), (MouseMode::Both, true, true));
        let look = LookSettings {
            sensitivity: 2.5,
            invert_y: true,
            dead_zone: 0.0,
        };
        assert_eq!(set.look, look);
        assert!(!set.capture_at_start());
        // Values not understood keep the defaults.
        let bad = config(&[
            ("VICTORY_MOUSE", "trackball"),
            ("VICTORY_MOUSE_SENS", "-1"),
            ("VICTORY_MOUSE_INVERT_Y", "yes"),
            ("VICTORY_MOUSE_DEADZONE", "1"),
            ("VICTORY_MOUSE_CAPTURE", ""),
        ]);
        assert_eq!((bad.mode, bad.look, bad.capture), (MouseMode::Stick, LOOK, true));
        let device = config(&[("VICTORY_MOUSE", "device")]).mode;
        assert!(device.device() && !device.stick());
        // Off: never captured.
        let off = config(&[("VICTORY_MOUSE", "off")]);
        assert!(!off.capture_at_start() && !off.mode.device() && !off.mode.stick());
    }

    #[test]
    fn pads_connect_report_and_disconnect() {
        let (hub, host) = fake();
        let log = Log::default();
        register(hub, GAMEPAD_KIND, 2, &log);
        // Blocking enumeration ran before registration returned: with no
        // host pad the keyboard's stand-in is the only one.
        assert_eq!(*log.lock().unwrap(), [(FALLBACK, STATUS_CONNECTED, 0)]);

        host.lock().unwrap().pads[1] = Some(PadState {
            buttons: A,
            left_x: 0.5,
            ..Default::default()
        });
        hub.poll();
        assert_eq!(
            log.lock().unwrap()[1..],
            [(1, STATUS_CONNECTED, 0), (FALLBACK, 0, STATUS_CONNECTED)]
        );

        let first = current(hub, GAMEPAD_KIND, 1).unwrap();
        assert_eq!(pad(first).buttons, A);
        assert_eq!(pad(first).left_x, 0.5);
        // No change, no new reading.
        hub.poll();
        let again = current(hub, GAMEPAD_KIND, 1).unwrap();
        assert_eq!(again, first);
        release(again);

        std::thread::sleep(Duration::from_millis(2));
        host.lock().unwrap().pads[1].as_mut().unwrap().buttons = B;
        hub.poll();
        let second = current(hub, GAMEPAD_KIND, 1).unwrap();
        assert_eq!(pad(second).buttons, B);
        let (t1, s1) = stamp(first);
        let (t2, s2) = stamp(second);
        assert!(t2 > t1 && s2 == s1 + 1);
        assert!(t2 <= now());

        // The title's edge check: previous of current, and back again.
        assert_eq!(walk(hub, 0x30, second), Ok(first));
        assert_eq!(walk(hub, 0x28, first), Ok(second));
        assert_eq!(walk(hub, 0x28, second), Err(READING_NOT_FOUND));
        assert_eq!(walk(hub, 0x30, first), Err(READING_NOT_FOUND));
        for r in [first, first, second, second] {
            release(r);
        }

        host.lock().unwrap().pads[1] = None;
        hub.poll();
        assert_eq!(
            log.lock().unwrap()[3..],
            [(1, 0, STATUS_CONNECTED), (FALLBACK, STATUS_CONNECTED, 0)]
        );
        assert_eq!(current(hub, GAMEPAD_KIND, 1), Err(DEVICE_DISCONNECTED));
        // The stand-in is back, at rest.
        let rest = current(hub, GAMEPAD_KIND, FALLBACK).unwrap();
        assert_eq!(pad(rest), PadState::default());
        release(rest);
    }

    #[test]
    fn keys_feed_the_keyboard_and_the_stand_in_pad() {
        let (hub, host) = fake();
        let log = Log::default();
        register(hub, KEYBOARD_KIND, 2, &log);
        assert_eq!(*log.lock().unwrap(), [(KEYBOARD, STATUS_CONNECTED, 0)]);

        let keys = vec![key(b'W'), key(0x0D), key(b'L'), key(b'C')];
        host.lock().unwrap().keys = keys.clone();
        hub.poll();
        let r = current(hub, KEYBOARD_KIND, KEYBOARD).unwrap();
        let count = slot::<extern "system" fn(*const Reading) -> u32, _>(r, 0x70);
        let state =
            slot::<extern "system" fn(*const Reading, u32, *mut KeyState) -> u32, _>(r, 0x78);
        assert_eq!(count(r), 4);
        let mut got = [KeyState::default(); 8];
        assert_eq!(state(r, 8, got.as_mut_ptr()), 4);
        assert_eq!(got[..4], keys[..]);
        release(r);

        let r = current(hub, GAMEPAD_KIND, FALLBACK).unwrap();
        assert_eq!(
            pad(r),
            PadState {
                buttons: A,
                left_y: 1.0,
                right_x: 1.0,
                right_trigger: 1.0,
                ..Default::default()
            }
        );
        release(r);
        // A keyboard reading is no gamepad reading.
        assert_eq!(current(hub, GAMEPAD_KIND, KEYBOARD), Err(READING_NOT_FOUND));
    }

    #[test]
    fn a_host_pad_feeds_the_one_pad_which_never_goes() {
        let (hub, host) = fake_with(true);
        let log = Log::default();
        register(hub, GAMEPAD_KIND, 2, &log);
        assert_eq!(*log.lock().unwrap(), [(FALLBACK, STATUS_CONNECTED, 0)]);
        let pad = |hub: &Hub| match &hub.state().slots[FALLBACK].history.back().unwrap().value {
            Value::Pad(p) => *p,
            _ => unreachable!(),
        };
        host.lock().unwrap().keys = vec![key(b'D')];
        hub.poll();
        assert_eq!(pad(hub).left_x, 1.0);
        // A pad is switched on, in any slot: its input arrives, beside the
        // keyboard's, and no device comes or goes.
        host.lock().unwrap().pads[2] = Some(PadState { buttons: A, left_y: -0.5, ..Default::default() });
        hub.poll();
        let p = pad(hub);
        assert_eq!((p.buttons, p.left_x, p.left_y), (A, 1.0, -0.5));
        let device: *const Device = &hub.devices[FALLBACK];
        set_rumble(device, &[1.0, 0.0, 0.0, 0.0]);
        assert_eq!(host.lock().unwrap().rumble, [(2, u16::MAX, 0)]);
        // And off again.
        host.lock().unwrap().pads[2] = None;
        host.lock().unwrap().keys.clear();
        hub.poll();
        assert_eq!(pad(hub), PadState::default());
        assert_eq!(log.lock().unwrap().len(), 1);
        assert!(!hub.state().slots[2].connected);
    }

    #[test]
    fn async_enumeration_waits_for_the_poll_and_unregistering_stops_callbacks() {
        let (hub, host) = fake();
        let log = Log::default();
        let token = register(hub, GAMEPAD_KIND, ASYNC_ENUMERATION, &log);
        assert!(log.lock().unwrap().is_empty());
        hub.poll();
        assert_eq!(*log.lock().unwrap(), [(FALLBACK, STATUS_CONNECTED, 0)]);

        let unregister = slot::<extern "system" fn(This, u64, u64) -> bool, _>(&hub.object, 0x68);
        assert!(unregister(&hub.object, token, 5000));
        host.lock().unwrap().pads[0] = Some(PadState::default());
        hub.poll();
        assert_eq!(log.lock().unwrap().len(), 1);
    }

    #[test]
    fn unregistering_waits_for_a_running_callback() {
        use std::sync::atomic::AtomicBool;
        static INSIDE: AtomicBool = AtomicBool::new(false);
        static LEAVE: AtomicBool = AtomicBool::new(false);
        static FROM_INSIDE: AtomicU32 = AtomicU32::new(0);
        extern "system" fn slow(
            token: u64,
            context: *mut c_void,
            _: *const Device,
            _: u64,
            _: u32,
            _: u32,
        ) {
            // From inside its own callback, unregistering fails at once.
            let unregister = slot::<extern "system" fn(This, u64, u64) -> bool, _>(context, 0x68);
            if !unregister(context.cast(), token, 0) {
                FROM_INSIDE.fetch_add(1, Ordering::SeqCst);
            }
            INSIDE.store(true, Ordering::SeqCst);
            while !LEAVE.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let (hub, host) = fake();
        type Register = extern "system" fn(
            This,
            *const Device,
            u32,
            u32,
            u32,
            *mut c_void,
            Option<DeviceCallback>,
            *mut u64,
        ) -> HRESULT;
        let register = slot::<Register, _>(&hub.object, 0x48);
        let mut token = 0;
        let context = (&raw const hub.object).cast_mut().cast();
        assert_eq!(
            register(&hub.object, std::ptr::null(), GAMEPAD_KIND, 1, 0, context, Some(slow), &mut token),
            S_OK
        );
        host.lock().unwrap().pads[1] = Some(PadState::default());
        let poller = std::thread::spawn(|| hub.poll());
        while !INSIDE.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let unregister = slot::<extern "system" fn(This, u64, u64) -> bool, _>(&hub.object, 0x68);
        assert!(!unregister(&hub.object, token, 5000), "times out while it runs");
        let leave = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(50));
            LEAVE.store(true, Ordering::SeqCst);
        });
        let start = Instant::now();
        assert!(unregister(&hub.object, token, u64::MAX), "waits for it");
        assert!(start.elapsed() >= Duration::from_millis(40));
        assert_eq!(FROM_INSIDE.load(Ordering::SeqCst), 1);
        poller.join().unwrap();
        leave.join().unwrap();
    }

    #[test]
    fn devices_are_found_by_id_and_rumble_reaches_the_host() {
        let (hub, host) = fake();
        host.lock().unwrap().pads[2] = Some(PadState::default());
        hub.poll();
        let device = &hub.devices[2] as *const Device;
        let info = slot::<extern "system" fn(*const Device) -> *const u8, _>(device, 0x18);
        // SAFETY: the info has the id at +0x20.
        let id = unsafe { *(info(device).add(0x20) as *const [u8; 32]) };
        assert_ne!(id, [0; 32]);

        type Find = extern "system" fn(This, *const [u8; 32], Out) -> HRESULT;
        let find = slot::<Find, _>(&hub.object, 0x80);
        let mut out = std::ptr::null();
        assert_eq!(find(&hub.object, &id, &mut out), S_OK);
        assert_eq!(out, device.cast());
        assert_eq!(find(&hub.object, &[1; 32], &mut out), DEVICE_NOT_FOUND);
        assert!(out.is_null());

        type Rumble = extern "system" fn(*const Device, *const [f32; 4]);
        let rumble = slot::<Rumble, _>(device, 0x50);
        rumble(device, &[0.5, 1.0, 1.0, 1.0]);
        rumble(&hub.devices[FALLBACK], &[1.0; 4]);
        rumble(device, std::ptr::null());
        assert_eq!(host.lock().unwrap().rumble, [(2, 32767, 65535), (2, 0, 0)]);
    }
}
