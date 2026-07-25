//! A reusable global input subsystem for Vulkan overlays on Linux.
//!
//! A Vulkan layer has no window or event loop, so this reads `/dev/input/event*`
//! directly (works under Wayland, unlike X11 global grabs). It solves the things
//! every overlay needs:
//!
//! 1. **An "overlay active" gate.** [`OverlayInput`] tracks a single active flag.
//!    While inactive, ordinary keyboard/pointer input is ignored and devices are
//!    left alone (the host app sees everything). While active, input is collected
//!    for the overlay and devices are *grabbed* so the host app stops receiving
//!    it. You never gate individual input paths yourself — you drain events and
//!    read [`is_active`](OverlayInput::is_active).
//!
//! 2. **Hotkey bindings.** [`bind_key`](OverlayInput::bind_key) registers an
//!    action for a key that fires on press **regardless of the active state** —
//!    so you can bind e.g. Insert to toggle the overlay even while it's inactive.
//!    Bound keys are consumed (not forwarded to the overlay UI).
//!
//! 3. **Text + navigation input.** Character keys become [`Event::Text`] via a
//!    built-in US layout; editing/navigation keys become [`Event::Key`]. Events
//!    are toolkit-neutral; enable the `egui` feature for an `InputFrame::to_egui`
//!    converter.
//!
//! 4. **Hotplug / reconnect.** An inotify-backed monitor attaches to input
//!    devices as they appear, so a keyboard or mouse that is unplugged and
//!    reconnected is picked up again and re-grabbed while the overlay is active.
//!
//! ```no_run
//! use nem_vulkan_input::{InputConfig, KeyCode, OverlayInput};
//!
//! let input = OverlayInput::start(InputConfig::default());
//! input.bind_key(KeyCode::KEY_INSERT, |inp| { inp.toggle_active(); });
//!
//! // Each overlay frame:
//! input.set_screen(1920, 1080);
//! let frame = input.frame();
//! // consume `frame.events` (neutral); `frame.active` is whether the overlay has focus.
//! // With the `egui` feature: `frame.to_egui(pixels_per_point)`.
//! ```

mod event;
mod layout;
#[cfg(feature = "egui")]
mod egui_conv;

pub use event::{Event, Key, Modifiers, PointerButton};
#[cfg(feature = "egui")]
pub use egui_conv::EguiInput;

use std::collections::HashSet;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use evdev::{Device, EventSummary, InputEvent, RelativeAxisCode};
use parking_lot::Mutex;

use layout::us_char;

/// Re-exported so callers can name keys for [`OverlayInput::bind_key`] without a
/// direct `evdev` dependency.
pub use evdev::KeyCode;

type Binding = Arc<dyn Fn(&OverlayInput) + Send + Sync>;

/// Configuration for [`OverlayInput::start`].
#[derive(Clone, Debug)]
pub struct InputConfig {
    /// Grab (`EVIOCGRAB`) input devices while the overlay is active, so the host
    /// application does not also receive the input. Default `true`.
    pub grab_when_active: bool,
    /// Safety-net rescan interval for (re)connected devices. inotify handles the
    /// common case promptly; this bounds how long a missed event can go unnoticed.
    /// Default 1s.
    pub hotplug_interval: Duration,
    /// Directory of evdev nodes to watch. Default `/dev/input`.
    pub input_dir: PathBuf,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            grab_when_active: true,
            hotplug_interval: Duration::from_secs(1),
            input_dir: PathBuf::from("/dev/input"),
        }
    }
}

/// A pending pointer action, resolved to an [`Event`] by [`OverlayInput::frame`].
#[derive(Clone, Copy)]
enum PointerAction {
    Button(PointerButton, bool),
    Scroll(f32, f32),
}

/// Everything an overlay needs from the input system for one frame.
pub struct InputFrame {
    /// Neutral events (keyboard + text + pointer) since the last call. Empty
    /// while inactive.
    pub events: Vec<Event>,
    /// The virtual cursor in framebuffer pixels, `Some` only while active.
    pub cursor_px: Option<(f32, f32)>,
    /// Whether the overlay is currently active (has input focus).
    pub active: bool,
}

/// The global overlay input system. Create one per process with
/// [`start`](OverlayInput::start) and share the returned `Arc`.
pub struct OverlayInput {
    active: AtomicBool,
    grab_when_active: bool,
    hotplug_interval: Duration,
    input_dir: PathBuf,

    screen_w: AtomicU32,
    screen_h: AtomicU32,
    cursor: Mutex<(f32, f32)>,
    mods: Mutex<Modifiers>,
    caps: AtomicBool,

    key_events: Mutex<Vec<Event>>,
    pointer: Mutex<Vec<PointerAction>>,
    bindings: Mutex<Vec<(KeyCode, Binding)>>,

    /// Paths of devices with a live reader thread (keeps us from double-opening).
    tracked: Mutex<HashSet<PathBuf>>,
}

impl OverlayInput {
    /// Start the input system: spawn the hotplug monitor (which attaches a reader
    /// thread per relevant device). Returns a shared handle.
    pub fn start(config: InputConfig) -> Arc<Self> {
        let this = Self::new(config);
        let monitor = this.clone();
        let _ = std::thread::Builder::new()
            .name("nem-input-hotplug".into())
            .spawn(move || monitor.hotplug_loop());
        this
    }

    /// Construct the system without starting the device monitor (see [`start`]).
    fn new(config: InputConfig) -> Arc<Self> {
        Arc::new(Self {
            active: AtomicBool::new(false),
            grab_when_active: config.grab_when_active,
            hotplug_interval: config.hotplug_interval,
            input_dir: config.input_dir,
            screen_w: AtomicU32::new(0),
            screen_h: AtomicU32::new(0),
            cursor: Mutex::new((0.0, 0.0)),
            mods: Mutex::new(Modifiers::default()),
            caps: AtomicBool::new(false),
            key_events: Mutex::new(Vec::new()),
            pointer: Mutex::new(Vec::new()),
            bindings: Mutex::new(Vec::new()),
            tracked: Mutex::new(HashSet::new()),
        })
    }

    // --- active-state gate --------------------------------------------------

    /// Whether the overlay currently has input focus.
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Set the active state. Transitioning to active recenters the cursor and, if
    /// configured, grabs devices (handled by the reader threads).
    pub fn set_active(&self, active: bool) {
        let was = self.active.swap(active, Ordering::Relaxed);
        if active && !was {
            self.center_cursor();
        }
    }

    /// Toggle the active state, returning the new value.
    pub fn toggle_active(&self) -> bool {
        let now = !self.active.fetch_xor(true, Ordering::Relaxed);
        if now {
            self.center_cursor();
        }
        now
    }

    // --- hotkey bindings ----------------------------------------------------

    /// Bind `key` to an action that fires on key-down **regardless of the active
    /// state**. The key is consumed (not forwarded to the overlay). Rebinding the
    /// same key replaces the previous action. Typical use: toggle the overlay.
    pub fn bind_key(&self, key: KeyCode, action: impl Fn(&OverlayInput) + Send + Sync + 'static) {
        let mut b = self.bindings.lock();
        b.retain(|(k, _)| *k != key);
        b.push((key, Arc::new(action)));
    }

    /// Remove a binding.
    pub fn unbind_key(&self, key: KeyCode) {
        self.bindings.lock().retain(|(k, _)| *k != key);
    }

    // --- per-frame output ---------------------------------------------------

    /// Report the framebuffer size so the virtual cursor can be clamped.
    pub fn set_screen(&self, width: u32, height: u32) {
        self.screen_w.store(width, Ordering::Relaxed);
        self.screen_h.store(height, Ordering::Relaxed);
    }

    /// The virtual cursor position in framebuffer pixels.
    pub fn cursor_px(&self) -> (f32, f32) {
        *self.cursor.lock()
    }

    /// Collect this frame's input as neutral [`Event`]s (framebuffer pixels).
    ///
    /// While inactive, `events` is empty and `cursor_px` is `None`; while active
    /// it includes the queued keyboard/text events plus pointer motion, buttons
    /// and scroll. With the `egui` feature, call `InputFrame::to_egui`.
    pub fn frame(&self) -> InputFrame {
        let active = self.is_active();
        let mut events = std::mem::take(&mut *self.key_events.lock());

        let (cx, cy) = *self.cursor.lock();

        if active {
            events.push(Event::PointerMoved { x: cx, y: cy });
            let modifiers = self.current_mods();
            for action in std::mem::take(&mut *self.pointer.lock()) {
                match action {
                    PointerAction::Button(button, pressed) => events.push(Event::PointerButton {
                        x: cx,
                        y: cy,
                        button,
                        pressed,
                        modifiers,
                    }),
                    PointerAction::Scroll(dx, dy) => {
                        events.push(Event::Scroll { x: dx, y: dy })
                    }
                }
            }
        } else {
            // Not focused: discard any stray queued input.
            self.pointer.lock().clear();
        }

        InputFrame {
            events,
            cursor_px: active.then_some((cx, cy)),
            active,
        }
    }

    // --- internals ----------------------------------------------------------

    fn current_mods(&self) -> Modifiers {
        let mut m = *self.mods.lock();
        m.caps = self.caps.load(Ordering::Relaxed);
        m
    }

    fn screen(&self) -> (f32, f32) {
        (
            self.screen_w.load(Ordering::Relaxed) as f32,
            self.screen_h.load(Ordering::Relaxed) as f32,
        )
    }

    fn center_cursor(&self) {
        let (w, h) = self.screen();
        *self.cursor.lock() = (w / 2.0, h / 2.0);
    }

    fn clamp_cursor(&self) {
        let (w, h) = self.screen();
        let mut c = self.cursor.lock();
        if w > 0.0 {
            c.0 = c.0.clamp(0.0, w);
        }
        if h > 0.0 {
            c.1 = c.1.clamp(0.0, h);
        }
    }

    /// Watch `/dev/input` for (re)connected devices and attach a reader to any
    /// relevant one we're not already reading. Uses inotify for prompt detection
    /// with a periodic rescan as a safety net. Reader threads untrack themselves
    /// on exit, so a reconnected node is re-attached.
    fn hotplug_loop(self: Arc<Self>) {
        self.scan_once();

        // inotify for prompt reconnect detection; fall back to periodic polling.
        let ify = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if ify >= 0 {
            if let Ok(dir) = CString::new(self.input_dir.as_os_str().as_bytes()) {
                // IN_ATTRIB catches udev setting node permissions after creation.
                unsafe {
                    libc::inotify_add_watch(
                        ify,
                        dir.as_ptr(),
                        libc::IN_CREATE | libc::IN_ATTRIB | libc::IN_MOVED_TO,
                    );
                }
            }
        } else {
            log::debug!("input: inotify unavailable; using periodic rescan only");
        }

        let timeout_ms = self.hotplug_interval.as_millis().min(i32::MAX as u128) as i32;
        let mut buf = [0u8; 4096];
        loop {
            if ify >= 0 {
                let mut pfd = libc::pollfd {
                    fd: ify,
                    events: libc::POLLIN,
                    revents: 0,
                };
                unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
                // Drain queued events; we don't parse them — any event ⇒ rescan.
                loop {
                    let n = unsafe {
                        libc::read(ify, buf.as_mut_ptr() as *mut libc::c_void, buf.len())
                    };
                    if n <= 0 {
                        break;
                    }
                }
            } else {
                std::thread::sleep(self.hotplug_interval);
            }
            self.scan_once();
        }
    }

    fn scan_once(self: &Arc<Self>) {
        let entries = match std::fs::read_dir(&self.input_dir) {
            Ok(e) => e,
            Err(e) => {
                log::warn!("cannot read {:?}: {e}", self.input_dir);
                return;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_event_node = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"));
            if !is_event_node || self.tracked.lock().contains(&path) {
                continue;
            }
            match Device::open(&path) {
                Ok(device) if is_relevant(&device) => {
                    self.tracked.lock().insert(path.clone());
                    let reader = self.clone();
                    let name = path.clone();
                    let _ = std::thread::Builder::new()
                        .name("nem-input-reader".into())
                        .spawn(move || reader.read_device(name, device));
                    log::info!("input: attached reader for {path:?}");
                }
                // Irrelevant node: don't track it (cheap to re-check next scan).
                Ok(_) => {}
                // Unreadable (permissions/gone): skip; retried next scan.
                Err(e) => log::debug!("input: cannot open {path:?}: {e}"),
            }
        }
    }

    /// Blocking-with-timeout read loop for one device. Polls the fd so it can
    /// reconcile the grab state promptly when the overlay toggles, even if the
    /// device is otherwise idle. Exits (and untracks) when the device disappears.
    fn read_device(self: Arc<Self>, path: PathBuf, mut device: Device) {
        // Non-blocking + poll lets us wake to (un)grab without waiting for input.
        let _ = device.set_nonblocking(true);
        let fd = device.as_raw_fd();
        let mut grabbed = false;

        loop {
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // 100ms: bounds how long an idle device waits before (un)grabbing.
            let rc = unsafe { libc::poll(&mut pfd, 1, 100) };
            if rc < 0 {
                break;
            }
            if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                break; // device removed
            }
            if pfd.revents & libc::POLLIN != 0 {
                match device.fetch_events() {
                    Ok(events) => {
                        for ev in events {
                            self.handle_event(ev);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => break, // device removed
                }
            }

            // Reconcile the grab with the active state.
            if self.grab_when_active {
                let want = self.is_active();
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
        self.tracked.lock().remove(&path);
        log::info!("input: reader for {path:?} stopped");
    }

    fn handle_event(&self, ev: InputEvent) {
        match ev.destructure() {
            EventSummary::Key(_, code, value) => self.handle_key(code, value),
            EventSummary::RelativeAxis(_, code, value) => self.handle_rel(code, value),
            _ => {}
        }
    }

    fn handle_key(&self, code: KeyCode, value: i32) {
        // value: 0 = release, 1 = press, 2 = autorepeat.
        let pressed = value != 0;

        // Bindings fire on press regardless of active state, and consume the key.
        if value == 1 {
            let binding = self
                .bindings
                .lock()
                .iter()
                .find(|(k, _)| *k == code)
                .map(|(_, a)| a.clone());
            if let Some(action) = binding {
                action(self);
                return;
            }
        }

        // Track modifier/lock state at all times so it's correct when the overlay
        // opens.
        match code {
            KeyCode::KEY_LEFTSHIFT | KeyCode::KEY_RIGHTSHIFT => {
                self.mods.lock().shift = pressed;
                return;
            }
            KeyCode::KEY_LEFTCTRL | KeyCode::KEY_RIGHTCTRL => {
                self.mods.lock().ctrl = pressed;
                return;
            }
            KeyCode::KEY_LEFTALT | KeyCode::KEY_RIGHTALT => {
                self.mods.lock().alt = pressed;
                return;
            }
            KeyCode::KEY_CAPSLOCK => {
                if value == 1 {
                    self.caps.fetch_xor(true, Ordering::Relaxed);
                }
                return;
            }
            _ => {}
        }

        // Everything below is overlay input — only while active.
        if !self.is_active() {
            return;
        }
        match code {
            KeyCode::BTN_LEFT => return self.push_button(PointerButton::Primary, pressed),
            KeyCode::BTN_RIGHT => return self.push_button(PointerButton::Secondary, pressed),
            KeyCode::BTN_MIDDLE => return self.push_button(PointerButton::Middle, pressed),
            _ => {}
        }

        let modifiers = self.current_mods();
        // Editing/navigation keys as neutral key events.
        if let Some(key) = nav_key(code) {
            self.key_events.lock().push(Event::Key {
                key,
                pressed,
                repeat: value == 2,
                modifiers,
            });
        }
        // Character input on press/autorepeat, unless a command modifier is held
        // (Ctrl+C should not type "c").
        if (value == 1 || value == 2)
            && !modifiers.ctrl
            && !modifiers.alt
            && let Some(c) = us_char(code, modifiers.shift, modifiers.caps)
        {
            self.key_events.lock().push(Event::Text(c.to_string()));
        }
    }

    fn push_button(&self, button: PointerButton, pressed: bool) {
        self.pointer.lock().push(PointerAction::Button(button, pressed));
    }

    fn handle_rel(&self, code: RelativeAxisCode, value: i32) {
        if !self.is_active() {
            return;
        }
        match code {
            RelativeAxisCode::REL_X => {
                self.cursor.lock().0 += value as f32;
                self.clamp_cursor();
            }
            RelativeAxisCode::REL_Y => {
                self.cursor.lock().1 += value as f32;
                self.clamp_cursor();
            }
            RelativeAxisCode::REL_WHEEL => {
                self.pointer.lock().push(PointerAction::Scroll(0.0, value as f32))
            }
            RelativeAxisCode::REL_HWHEEL => {
                self.pointer.lock().push(PointerAction::Scroll(value as f32, 0.0))
            }
            _ => {}
        }
    }
}

/// A device is worth reading if it looks like a keyboard (has Esc) or a pointer
/// (relative X axis or a left button). Filters out power-button "keyboards" etc.
fn is_relevant(device: &Device) -> bool {
    let is_keyboard = device
        .supported_keys()
        .is_some_and(|k| k.contains(KeyCode::KEY_ESC));
    let is_pointer = device
        .supported_relative_axes()
        .is_some_and(|a| a.contains(RelativeAxisCode::REL_X))
        || device
            .supported_keys()
            .is_some_and(|k| k.contains(KeyCode::BTN_LEFT));
    is_keyboard || is_pointer
}

/// Map an evdev key to a neutral navigation/editing key (the subset a menu cares
/// about). Printable characters are delivered as [`Event::Text`] instead.
fn nav_key(code: KeyCode) -> Option<Key> {
    Some(match code {
        KeyCode::KEY_TAB => Key::Tab,
        KeyCode::KEY_UP => Key::ArrowUp,
        KeyCode::KEY_DOWN => Key::ArrowDown,
        KeyCode::KEY_LEFT => Key::ArrowLeft,
        KeyCode::KEY_RIGHT => Key::ArrowRight,
        KeyCode::KEY_ENTER | KeyCode::KEY_KPENTER => Key::Enter,
        KeyCode::KEY_SPACE => Key::Space,
        KeyCode::KEY_ESC => Key::Escape,
        KeyCode::KEY_BACKSPACE => Key::Backspace,
        KeyCode::KEY_HOME => Key::Home,
        KeyCode::KEY_END => Key::End,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make() -> Arc<OverlayInput> {
        OverlayInput::new(InputConfig::default())
    }

    #[test]
    fn inactive_by_default_and_toggles() {
        let i = make();
        assert!(!i.is_active());
        assert!(i.toggle_active());
        assert!(i.is_active());
        i.set_active(false);
        assert!(!i.is_active());
    }

    #[test]
    fn frame_is_empty_while_inactive() {
        let i = make();
        // Queue would-be input; while inactive it must not surface.
        i.handle_key(KeyCode::KEY_TAB, 1);
        i.handle_key(KeyCode::KEY_A, 1);
        let f = i.frame();
        assert!(f.events.is_empty());
        assert!(f.cursor_px.is_none());
        assert!(!f.active);
    }

    #[test]
    fn activating_centers_cursor() {
        let i = make();
        i.set_screen(800, 600);
        i.set_active(true);
        assert_eq!(i.cursor_px(), (400.0, 300.0));
    }

    #[test]
    fn binding_fires_regardless_of_active_state_and_consumes_key() {
        let i = make();
        i.bind_key(KeyCode::KEY_INSERT, |inp| {
            inp.toggle_active();
        });
        i.handle_key(KeyCode::KEY_INSERT, 1);
        assert!(i.is_active());
        i.handle_key(KeyCode::KEY_INSERT, 1);
        assert!(!i.is_active());
        // The bound key is consumed, not queued as an overlay event.
        assert!(i.frame().events.is_empty());
    }

    #[test]
    fn active_frame_carries_nav_key_and_pointer_move() {
        let i = make();
        i.set_screen(100, 100);
        i.set_active(true); // centers cursor at (50, 50)
        i.handle_key(KeyCode::KEY_TAB, 1);
        let f = i.frame();
        assert!(f.active);
        assert_eq!(f.cursor_px, Some((50.0, 50.0)));
        assert!(
            f.events
                .iter()
                .any(|e| matches!(e, Event::Key { key: Key::Tab, .. }))
        );
        assert!(
            f.events
                .iter()
                .any(|e| matches!(e, Event::PointerMoved { .. }))
        );
    }

    fn text_of(events: &[Event]) -> String {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Text(s) => Some(s.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn text_input_us_layout_with_shift_and_caps() {
        let i = make();
        i.set_active(true);

        i.handle_key(KeyCode::KEY_A, 1); // "a"
        i.handle_key(KeyCode::KEY_LEFTSHIFT, 1);
        i.handle_key(KeyCode::KEY_B, 1); // "B"
        i.handle_key(KeyCode::KEY_1, 1); // "!" (shift held)
        i.handle_key(KeyCode::KEY_LEFTSHIFT, 0);
        i.handle_key(KeyCode::KEY_CAPSLOCK, 1);
        i.handle_key(KeyCode::KEY_C, 1); // "C" (caps)
        i.handle_key(KeyCode::KEY_1, 1); // "1" (no shift)

        assert_eq!(text_of(&i.frame().events), "aB!C1");
    }

    #[test]
    fn command_modifier_suppresses_text() {
        let i = make();
        i.set_active(true);
        i.handle_key(KeyCode::KEY_LEFTCTRL, 1);
        i.handle_key(KeyCode::KEY_C, 1); // Ctrl+C: no text
        assert!(text_of(&i.frame().events).is_empty());
    }

    #[cfg(feature = "egui")]
    #[test]
    fn egui_conversion_scales_and_passes_text() {
        let i = make();
        i.set_screen(200, 100);
        i.set_active(true); // cursor at (100, 50) px
        i.handle_key(KeyCode::KEY_A, 1);
        let egui_in = i.frame().to_egui(2.0);
        assert!(egui_in.active);
        // Pixels halved into points.
        assert_eq!(egui_in.cursor, Some(egui::pos2(50.0, 25.0)));
        assert!(
            egui_in
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::Text(t) if t == "a"))
        );
        assert!(egui_in.events.iter().any(|e| matches!(
            e,
            egui::Event::PointerMoved(p) if *p == egui::pos2(50.0, 25.0)
        )));
    }
}
