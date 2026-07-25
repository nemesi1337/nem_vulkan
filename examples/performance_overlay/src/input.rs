//! Global keyboard + mouse input via evdev.
//!
//! A Vulkan layer has no window/event loop, so we read `/dev/input/event*`
//! directly (works under Wayland, unlike X11 global grabs). The user must have
//! read access to those nodes — being in the `input` group is enough.
//!
//! Insert toggles the diagnostics menu. While the menu is open we track a
//! virtual cursor from relative mouse motion, forward pointer/scroll/keys to
//! egui, and **grab** the input devices (`EVIOCGRAB`) so the host game does not
//! also receive them. Grabbing is released when the menu closes, and the kernel
//! auto-releases on process exit, so a crash can't wedge input. Set
//! `GAMEOVERLAY_GRAB=0` to disable grabbing (the game will then also see input
//! and the OS cursor will move independently of ours).

use evdev::{Device, EventSummary, KeyCode, RelativeAxisCode};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Once;
use std::thread;

static MENU_VISIBLE: AtomicBool = AtomicBool::new(false);
static INIT: Once = Once::new();

/// Queued egui keyboard events (navigation) since the last frame.
static EVENTS: Lazy<Mutex<Vec<egui::Event>>> = Lazy::new(|| Mutex::new(Vec::new()));
/// Live modifier state, shared across reader threads.
static MODS: Lazy<Mutex<egui::Modifiers>> = Lazy::new(|| Mutex::new(egui::Modifiers::default()));
/// Virtual cursor position in framebuffer pixels.
static CURSOR: Lazy<Mutex<(f32, f32)>> = Lazy::new(|| Mutex::new((0.0, 0.0)));
/// Queued pointer button / scroll actions since the last frame.
static POINTER: Lazy<Mutex<Vec<PointerAction>>> = Lazy::new(|| Mutex::new(Vec::new()));
static SCREEN_W: AtomicU32 = AtomicU32::new(0);
static SCREEN_H: AtomicU32 = AtomicU32::new(0);

/// A pending pointer action, resolved to an egui event by the overlay (which
/// knows the pixels-per-point needed to place it).
#[derive(Clone, Copy)]
pub enum PointerAction {
    Button(egui::PointerButton, bool),
    Scroll(f32, f32),
}

/// Whether the diagnostics menu is currently toggled on.
pub fn menu_visible() -> bool {
    MENU_VISIBLE.load(Ordering::Relaxed)
}

/// The overlay reports the current swapchain size so we can clamp the cursor.
pub fn set_screen(w: u32, h: u32) {
    SCREEN_W.store(w, Ordering::Relaxed);
    SCREEN_H.store(h, Ordering::Relaxed);
}

/// Drain the egui keyboard events queued since the last frame.
pub fn take_events() -> Vec<egui::Event> {
    std::mem::take(&mut EVENTS.lock())
}

/// Current virtual cursor position, in framebuffer pixels.
pub fn cursor_px() -> (f32, f32) {
    *CURSOR.lock()
}

/// Drain the pointer actions queued since the last frame.
pub fn take_pointer_actions() -> Vec<PointerAction> {
    std::mem::take(&mut POINTER.lock())
}

fn screen() -> (f32, f32) {
    (
        SCREEN_W.load(Ordering::Relaxed) as f32,
        SCREEN_H.load(Ordering::Relaxed) as f32,
    )
}

fn clamp_cursor() {
    let (w, h) = screen();
    let mut c = CURSOR.lock();
    if w > 0.0 {
        c.0 = c.0.clamp(0.0, w);
    }
    if h > 0.0 {
        c.1 = c.1.clamp(0.0, h);
    }
}

fn center_cursor() {
    let (w, h) = screen();
    *CURSOR.lock() = (w / 2.0, h / 2.0);
}

/// Start the global input listener exactly once for the process.
pub fn ensure_started() {
    INIT.call_once(|| {
        let _ = thread::Builder::new()
            .name("gameoverlay-input".into())
            .spawn(discover_and_listen);
    });
}

/// Enumerate keyboards + mice and spawn a blocking reader thread for each.
fn discover_and_listen() {
    let allow_grab = std::env::var("GAMEOVERLAY_GRAB").ok().as_deref() != Some("0");
    let mut spawned = 0usize;
    for (path, device) in evdev::enumerate() {
        let has_insert = device
            .supported_keys()
            .is_some_and(|k| k.contains(KeyCode::KEY_INSERT));
        let is_pointer = device
            .supported_relative_axes()
            .is_some_and(|a| a.contains(RelativeAxisCode::REL_X))
            || device
                .supported_keys()
                .is_some_and(|k| k.contains(KeyCode::BTN_LEFT));
        if !has_insert && !is_pointer {
            continue;
        }
        spawned += 1;
        let _ = thread::Builder::new()
            .name("gameoverlay-input-dev".into())
            .spawn(move || read_device(path, device, allow_grab));
    }

    if spawned == 0 {
        log::warn!(
            "no readable keyboard/mouse found; is the process in the `input` group? \
             (read access to /dev/input/event*)"
        );
    } else {
        log::info!("input listener watching {spawned} device(s); press Insert to toggle the menu");
    }
}

/// Blocking read loop for one input device, grabbing it while the menu is open.
fn read_device(path: PathBuf, mut device: Device, allow_grab: bool) {
    let mut grabbed = false;
    loop {
        // Collect the batch (dropping the borrow of `device`) before grabbing.
        let events: Vec<_> = match device.fetch_events() {
            Ok(events) => events.collect(),
            Err(e) => {
                log::warn!("evdev read error on {path:?}: {e}; stopping reader");
                break;
            }
        };
        for ev in events {
            match ev.destructure() {
                EventSummary::Key(_, code, value) => handle_key(code, value),
                EventSummary::RelativeAxis(_, code, value) => handle_rel(code, value),
                _ => {}
            }
        }

        // Take exclusive control of the device while the menu is open.
        if allow_grab {
            let want = menu_visible();
            if want != grabbed {
                let ok = if want {
                    device.grab().is_ok()
                } else {
                    device.ungrab().is_ok()
                };
                if ok {
                    grabbed = want;
                }
            }
        }
    }
    if grabbed {
        let _ = device.ungrab();
    }
}

/// Handle a key/button event.
fn handle_key(code: KeyCode, value: i32) {
    // value: 0 = release, 1 = press, 2 = autorepeat.
    let pressed = value != 0;

    match code {
        KeyCode::KEY_LEFTSHIFT | KeyCode::KEY_RIGHTSHIFT => {
            MODS.lock().shift = pressed;
            return;
        }
        KeyCode::KEY_LEFTCTRL | KeyCode::KEY_RIGHTCTRL => {
            MODS.lock().ctrl = pressed;
            return;
        }
        KeyCode::KEY_LEFTALT | KeyCode::KEY_RIGHTALT => {
            MODS.lock().alt = pressed;
            return;
        }
        KeyCode::KEY_INSERT => {
            if value == 1 {
                let now = !MENU_VISIBLE.fetch_xor(true, Ordering::Relaxed);
                if now {
                    center_cursor();
                }
                log::info!("diagnostics menu {}", if now { "shown" } else { "hidden" });
            }
            return;
        }
        KeyCode::BTN_LEFT => return push_button(egui::PointerButton::Primary, pressed),
        KeyCode::BTN_RIGHT => return push_button(egui::PointerButton::Secondary, pressed),
        KeyCode::BTN_MIDDLE => return push_button(egui::PointerButton::Middle, pressed),
        _ => {}
    }

    // Navigation keys only matter while the menu is open.
    if !menu_visible() {
        return;
    }
    if let Some(key) = egui_key(code) {
        let modifiers = *MODS.lock();
        EVENTS.lock().push(egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: value == 2,
            modifiers,
        });
    }
}

fn push_button(button: egui::PointerButton, pressed: bool) {
    if menu_visible() {
        POINTER.lock().push(PointerAction::Button(button, pressed));
    }
}

/// Handle a relative-axis event (mouse motion / wheel) while the menu is open.
fn handle_rel(code: RelativeAxisCode, value: i32) {
    if !menu_visible() {
        return;
    }
    match code {
        RelativeAxisCode::REL_X => {
            CURSOR.lock().0 += value as f32;
            clamp_cursor();
        }
        RelativeAxisCode::REL_Y => {
            CURSOR.lock().1 += value as f32;
            clamp_cursor();
        }
        RelativeAxisCode::REL_WHEEL => POINTER.lock().push(PointerAction::Scroll(0.0, value as f32)),
        RelativeAxisCode::REL_HWHEEL => {
            POINTER.lock().push(PointerAction::Scroll(value as f32, 0.0))
        }
        _ => {}
    }
}

/// Map an evdev key to an egui navigation key (only keys the menu cares about).
fn egui_key(code: KeyCode) -> Option<egui::Key> {
    Some(match code {
        KeyCode::KEY_TAB => egui::Key::Tab,
        KeyCode::KEY_UP => egui::Key::ArrowUp,
        KeyCode::KEY_DOWN => egui::Key::ArrowDown,
        KeyCode::KEY_LEFT => egui::Key::ArrowLeft,
        KeyCode::KEY_RIGHT => egui::Key::ArrowRight,
        KeyCode::KEY_ENTER | KeyCode::KEY_KPENTER => egui::Key::Enter,
        KeyCode::KEY_SPACE => egui::Key::Space,
        KeyCode::KEY_ESC => egui::Key::Escape,
        KeyCode::KEY_BACKSPACE => egui::Key::Backspace,
        KeyCode::KEY_HOME => egui::Key::Home,
        KeyCode::KEY_END => egui::Key::End,
        _ => return None,
    })
}
