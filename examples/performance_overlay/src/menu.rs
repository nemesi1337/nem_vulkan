//! Diagnostics menu framework: a registry of [`DiagnosticPanel`]s plus the
//! built-in panels (FPS/frametime, Vulkan info, log console, settings).
//!
//! Panels receive read-only [`FrameContext`] and a mutable [`Settings`] so they
//! can both display live data and expose interactive controls (driven by the
//! mouse or keyboard navigation).

use ash::vk;
use nem_vulkan_egui::FrameContext;

/// User-adjustable overlay settings, edited by the settings panel.
#[derive(Clone)]
pub struct Settings {
    /// egui pixels-per-point (overlay scale).
    pub scale: f32,
    /// HUD background opacity.
    pub hud_opacity: u8,
    pub show_hud: bool,
    pub show_frametime_graph: bool,
    /// Free-text field, purely to exercise keyboard text input in the overlay.
    pub note: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scale: 1.0,
            hud_opacity: 150,
            show_hud: true,
            show_frametime_graph: true,
            note: String::new(),
        }
    }
}

/// A registerable diagnostics panel.
pub trait DiagnosticPanel: Send {
    fn title(&self) -> &str;
    fn show(&mut self, ui: &mut egui::Ui, frame: &FrameContext, settings: &mut Settings);
}

/// The menu's persistent state: its settings and registered panels.
pub struct MenuState {
    pub settings: Settings,
    pub panels: Vec<Box<dyn DiagnosticPanel>>,
}

impl MenuState {
    pub fn new() -> Self {
        Self {
            settings: Settings::default(),
            panels: vec![
                Box::new(FpsPanel),
                Box::new(VulkanInfoPanel),
                Box::new(LogPanel),
                Box::new(SettingsPanel),
            ],
        }
    }
}

// ---------------------------------------------------------------------------
// Built-in panels
// ---------------------------------------------------------------------------

struct FpsPanel;
impl DiagnosticPanel for FpsPanel {
    fn title(&self) -> &str {
        "Performance"
    }
    fn show(&mut self, ui: &mut egui::Ui, frame: &FrameContext, settings: &mut Settings) {
        let f = frame.fps;
        egui::Grid::new("fps_grid").num_columns(2).show(ui, |ui| {
            ui.label("FPS");
            ui.label(egui::RichText::new(format!("{:.0}", f.fps)).strong());
            ui.end_row();
            ui.label("Frame");
            ui.label(format!("{:.2} ms", f.frame_ms));
            ui.end_row();
            ui.label("Min / Max");
            ui.label(format!("{:.2} / {:.2} ms", f.min_ms, f.max_ms));
            ui.end_row();
            ui.label("1% low");
            ui.label(format!("{:.2} ms", f.low1_ms));
            ui.end_row();
        });
        if settings.show_frametime_graph {
            ui.add_space(4.0);
            frametime_plot(ui, &f.history_ms);
        }
    }
}

/// A lightweight frametime sparkline (avoids pulling in egui_plot).
fn frametime_plot(ui: &mut egui::Ui, history_ms: &[f32]) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 48.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, egui::Color32::from_black_alpha(120));
    if history_ms.len() < 2 {
        return;
    }
    let max = history_ms
        .iter()
        .cloned()
        .fold(1.0_f32, f32::max)
        .max(8.0_f32);
    let n = history_ms.len();
    let points: Vec<egui::Pos2> = history_ms
        .iter()
        .enumerate()
        .map(|(i, &ms)| {
            let x = rect.left() + rect.width() * (i as f32 / (n - 1) as f32);
            let y = rect.bottom() - rect.height() * (ms / max).clamp(0.0, 1.0);
            egui::pos2(x, y)
        })
        .collect();
    painter.add(egui::Shape::line(
        points,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 220, 120)),
    ));
    painter.text(
        rect.left_top() + egui::vec2(4.0, 2.0),
        egui::Align2::LEFT_TOP,
        format!("{max:.0} ms"),
        egui::FontId::proportional(10.0),
        egui::Color32::GRAY,
    );
}

struct VulkanInfoPanel;
impl DiagnosticPanel for VulkanInfoPanel {
    fn title(&self) -> &str {
        "Vulkan"
    }
    fn show(&mut self, ui: &mut egui::Ui, frame: &FrameContext, _settings: &mut Settings) {
        let v = frame.vulkan;
        egui::Grid::new("vk_grid").num_columns(2).show(ui, |ui| {
            ui.label("Device");
            ui.label(egui::RichText::new(&v.device_name).strong());
            ui.end_row();
            ui.label("Type");
            ui.label(&v.device_type);
            ui.end_row();
            ui.label("API");
            ui.label(format!(
                "{}.{}.{}",
                vk::api_version_major(v.api_version),
                vk::api_version_minor(v.api_version),
                vk::api_version_patch(v.api_version),
            ));
            ui.end_row();
            ui.label("Driver");
            ui.label(format!("0x{:x}", v.driver_version));
            ui.end_row();
            ui.label("Swapchain");
            let s = &frame.swapchain;
            match s.format {
                Some(fmt) => ui.label(format!(
                    "{}x{} · {} img · {:?}",
                    s.width, s.height, s.images, fmt
                )),
                None => ui.label("—"),
            };
            ui.end_row();
        });
    }
}

struct LogPanel;
impl DiagnosticPanel for LogPanel {
    fn title(&self) -> &str {
        "Log"
    }
    fn show(&mut self, ui: &mut egui::Ui, _frame: &FrameContext, _settings: &mut Settings) {
        let logs = crate::logging::recent_logs();
        egui::ScrollArea::vertical()
            .max_height(160.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in &logs {
                    ui.label(egui::RichText::new(line).monospace().size(11.0));
                }
            });
    }
}

struct SettingsPanel;
impl DiagnosticPanel for SettingsPanel {
    fn title(&self) -> &str {
        "Settings"
    }
    fn show(&mut self, ui: &mut egui::Ui, _frame: &FrameContext, settings: &mut Settings) {
        ui.add(egui::Slider::new(&mut settings.scale, 0.5..=2.5).text("Scale"));
        let mut opacity = settings.hud_opacity as f32;
        if ui
            .add(egui::Slider::new(&mut opacity, 0.0..=255.0).text("HUD opacity"))
            .changed()
        {
            settings.hud_opacity = opacity as u8;
        }
        ui.checkbox(&mut settings.show_hud, "Show HUD");
        ui.checkbox(&mut settings.show_frametime_graph, "Frametime graph");
        ui.horizontal(|ui| {
            ui.label("Note:");
            ui.text_edit_singleline(&mut settings.note);
        });
    }
}
