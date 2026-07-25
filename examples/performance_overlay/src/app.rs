//! `GameOverlayApp` — the consumer's [`OverlayApp`] implementation: it turns the
//! global evdev input state into egui events and builds the HUD/menu UI.

use ash::vk;
use vulkan_driver_egui::{FrameContext, InputState, OverlayApp};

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
        // Apply overlay scale. Pointer coordinates are framebuffer pixels; egui
        // works in points, so we divide by pixels-per-point.
        let ppp = self.menu.settings.scale;
        input::set_screen(extent.width, extent.height);

        let menu_open = input::menu_visible();
        let cursor_px = input::cursor_px();
        let cursor_pt = egui::pos2(cursor_px.0 / ppp, cursor_px.1 / ppp);

        // Keyboard events plus, while the menu is open, mouse pointer events.
        let mut events = input::take_events();
        if menu_open {
            events.push(egui::Event::PointerMoved(cursor_pt));
            for action in input::take_pointer_actions() {
                match action {
                    input::PointerAction::Button(button, pressed) => {
                        events.push(egui::Event::PointerButton {
                            pos: cursor_pt,
                            button,
                            pressed,
                            modifiers: egui::Modifiers::default(),
                        });
                    }
                    input::PointerAction::Scroll(dx, dy) => {
                        events.push(egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Line,
                            delta: egui::vec2(dx, dy),
                            modifiers: egui::Modifiers::default(),
                        });
                    }
                }
            }
        }

        InputState {
            events,
            pixels_per_point: ppp,
            focused: menu_open,
            cursor: menu_open.then_some(cursor_pt),
        }
    }

    fn ui(&mut self, ctx: &egui::Context, frame: &FrameContext, cursor: Option<egui::Pos2>) {
        ui::build(ctx, frame, &mut self.menu, cursor);
    }
}
