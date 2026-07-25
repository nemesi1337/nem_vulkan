//! Global input for the overlay, backed by [`nem_vulkan_input`].
//!
//! The reusable subsystem owns evdev reading, the overlay-active gate, device
//! grabbing, and hotplug/reconnect. Here we just start it once and bind Insert to
//! toggle the diagnostics menu; per-frame input is drained in
//! [`GameOverlayApp::input`](crate::app::GameOverlayApp).
//!
//! Grabbing (so the host game stops seeing input while the menu is open) is on by
//! default; set `GAMEOVERLAY_GRAB=0` to disable it.

use std::sync::Arc;

use nem_vulkan_input::{InputConfig, KeyCode, OverlayInput};
use once_cell::sync::OnceCell;

static INPUT: OnceCell<Arc<OverlayInput>> = OnceCell::new();

/// Start the global input listener exactly once for the process.
pub fn ensure_started() {
    INPUT.get_or_init(|| {
        let grab = std::env::var("GAMEOVERLAY_GRAB").ok().as_deref() != Some("0");
        let input = OverlayInput::start(InputConfig {
            grab_when_active: grab,
            ..Default::default()
        });
        // Insert toggles the diagnostics menu, whether or not it's already open.
        input.bind_key(KeyCode::KEY_INSERT, |inp| {
            let shown = inp.toggle_active();
            log::info!("diagnostics menu {}", if shown { "shown" } else { "hidden" });
        });
        log::info!("input listener started; press Insert to toggle the menu");
        input
    });
}

/// The shared input handle. Panics if [`ensure_started`] hasn't run.
pub fn handle() -> Arc<OverlayInput> {
    INPUT.get().expect("input listener not started").clone()
}

/// Whether the diagnostics menu (overlay) is currently active.
pub fn menu_visible() -> bool {
    INPUT.get().is_some_and(|i| i.is_active())
}
