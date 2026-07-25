//! egui UI construction: an always-on FPS HUD plus the Insert-toggled
//! diagnostics menu (rendered from the registered [`DiagnosticPanel`]s).

use crate::menu::MenuState;
use vulkan_driver_egui::FrameContext;

/// Build the overlay UI for one frame.
pub fn build(
    ctx: &egui::Context,
    frame: &FrameContext,
    menu: &mut MenuState,
    cursor: Option<egui::Pos2>,
) {
    if menu.settings.show_hud {
        hud(ctx, frame, menu.settings.hud_opacity);
    }
    if crate::input::menu_visible() {
        show_menu(ctx, frame, menu);
    }
    if let Some(pos) = cursor {
        draw_cursor(ctx, pos);
    }
}

/// Draw our own mouse cursor (the OS cursor is grabbed away while the menu is up).
fn draw_cursor(ctx: &egui::Context, pos: egui::Pos2) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("gameoverlay_cursor"),
    ));
    // A simple arrow pointer with the hotspot at `pos`.
    let tip = pos;
    let poly = vec![
        tip,
        tip + egui::vec2(0.0, 17.0),
        tip + egui::vec2(4.5, 12.5),
        tip + egui::vec2(11.0, 12.0),
    ];
    painter.add(egui::Shape::convex_polygon(
        poly,
        egui::Color32::WHITE,
        egui::Stroke::new(1.0_f32, egui::Color32::BLACK),
    ));
}

/// Compact always-on HUD in the top-left corner.
fn hud(ctx: &egui::Context, frame: &FrameContext, opacity: u8) {
    let fps = frame.fps;
    egui::Area::new(egui::Id::new("gameoverlay_hud"))
        .fixed_pos(egui::pos2(10.0, 10.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(egui::Color32::from_black_alpha(opacity))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .corner_radius(4.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("{:.0}", fps.fps))
                                .color(fps_color(fps.fps))
                                .size(22.0)
                                .strong(),
                        );
                        ui.label(egui::RichText::new("FPS").color(egui::Color32::LIGHT_GRAY).size(12.0));
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(format!("{:.1} ms", fps.frame_ms))
                                .color(egui::Color32::from_gray(200))
                                .size(14.0),
                        );
                    });
                });
        });
}

/// The Insert-toggled diagnostics window: every registered panel as a section.
fn show_menu(ctx: &egui::Context, frame: &FrameContext, menu: &mut MenuState) {
    let MenuState { settings, panels } = menu;
    egui::Window::new("gameoverlay diagnostics")
        .default_pos(egui::pos2(10.0, 64.0))
        .default_width(320.0)
        .show(ctx, |ui| {
            ui.label(
                egui::RichText::new("Insert to toggle · mouse or Tab/arrows to navigate")
                    .size(11.0)
                    .color(egui::Color32::GRAY),
            );
            for panel in panels.iter_mut() {
                ui.separator();
                egui::CollapsingHeader::new(panel.title())
                    .default_open(true)
                    .show(ui, |ui| {
                        panel.show(ui, frame, settings);
                    });
            }
        });
}

/// Green when smooth, yellow mid, red when choppy.
fn fps_color(fps: f32) -> egui::Color32 {
    if fps >= 60.0 {
        egui::Color32::from_rgb(120, 230, 120)
    } else if fps >= 30.0 {
        egui::Color32::from_rgb(230, 220, 120)
    } else {
        egui::Color32::from_rgb(230, 120, 120)
    }
}
