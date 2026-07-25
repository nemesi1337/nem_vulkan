//! The consumer-facing seam for the egui overlay: the [`OverlayApp`] trait the
//! overlay calls once per present frame, the per-frame [`FrameContext`] it hands
//! over, the [`InputState`] the app feeds back, and the [`DeviceContext`] handed
//! to the app factory when a device is hooked.

use ash::vk;

use crate::fps::FpsSnapshot;
use nem_vulkan::{SwapchainInfo, VulkanInfo};

/// Read-only, per-frame data the overlay hands the app inside [`OverlayApp::ui`].
pub struct FrameContext<'a> {
    /// Frame-timing snapshot, tracked by the overlay at present time.
    pub fps: &'a FpsSnapshot,
    /// Static device facts, cached at device creation.
    pub vulkan: &'a VulkanInfo,
    /// The swapchain being presented this frame.
    pub swapchain: SwapchainInfo,
    /// Framebuffer size, in pixels.
    pub extent: vk::Extent2D,
    /// Seconds since the overlay was created (egui's clock).
    pub elapsed: f64,
    /// The pixels-per-point the app chose for this frame.
    pub pixels_per_point: f32,
}

/// What the app feeds egui for a frame, produced by [`OverlayApp::input`].
pub struct InputState {
    /// Keyboard/pointer events already resolved to egui events.
    pub events: Vec<egui::Event>,
    /// Overlay scale (egui pixels-per-point).
    pub pixels_per_point: f32,
    /// Whether the overlay is focused (e.g. its menu is open).
    pub focused: bool,
    /// A cursor to draw, in egui points, if the app wants one.
    pub cursor: Option<egui::Pos2>,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            events: Vec::new(),
            pixels_per_point: 1.0,
            focused: false,
            cursor: None,
        }
    }
}

/// Presentation + input for one hooked device. The overlay owns all Vulkan/egui
/// GPU state; the app only supplies input and builds the UI.
pub trait OverlayApp: Send {
    /// Collect this frame's input. `extent` (framebuffer pixels) lets the app
    /// resolve pointer coordinates and pick a scale.
    fn input(&mut self, extent: vk::Extent2D) -> InputState;

    /// Build the egui UI for this frame. Called inside `egui::Context::run`.
    /// `cursor` echoes back [`InputState::cursor`] for convenience.
    fn ui(&mut self, ctx: &egui::Context, frame: &FrameContext, cursor: Option<egui::Pos2>);
}

/// Handed to the app factory when a new device is hooked, so the app can stash
/// whatever device facts it needs.
pub struct DeviceContext<'a> {
    pub vulkan: &'a VulkanInfo,
}
