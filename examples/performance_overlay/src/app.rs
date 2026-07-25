//! `GameOverlayApp` — the consumer's [`OverlayApp`] implementation: it turns the
//! global evdev input state into egui events and builds the HUD/menu UI.

use ash::vk;
use nem_vulkan_egui::{FrameContext, InputState, OverlayApp};

use crate::input;
use crate::menu::MenuState;
use crate::ui;

/// Per-device presentation state: the diagnostics menu + its settings.
pub struct GameOverlayApp {
    menu: MenuState,
}

impl GameOverlayApp {
    pub fn new() -> Self {
        Self {
            menu: MenuState::new(),
        }
    }
}

impl OverlayApp for GameOverlayApp {
    fn input(&mut self, extent: vk::Extent2D) -> InputState {
        // The input subsystem gates everything on its own active state and builds
        // the egui events (keyboard + pointer) for us; we just pick the scale and
        // hand it the framebuffer size for cursor clamping.
        let ppp = self.menu.settings.scale;
        let input = input::handle();
        input.set_screen(extent.width, extent.height);

        let e = input.frame().to_egui(ppp);
        InputState {
            events: e.events,
            pixels_per_point: ppp,
            focused: e.active,
            cursor: e.cursor,
        }
    }

    fn ui(&mut self, ctx: &egui::Context, frame: &FrameContext, cursor: Option<egui::Pos2>) {
        ui::build(ctx, frame, &mut self.menu, cursor);
    }
}
