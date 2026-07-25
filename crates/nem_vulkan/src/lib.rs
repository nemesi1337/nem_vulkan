//! vulkan_driver_egui — reusable machinery for building an **implicit Vulkan
//! layer** that renders [egui](https://github.com/emilk/egui) on top of any
//! Vulkan application, on Linux.
//!
//! This crate is the "driver": it owns the loader interface negotiation, the
//! instance/device/swapchain layer chaining, the per-instance/device dispatch
//! registries, the per-swapchain GPU resources, the present-time rewiring, and
//! the egui [`Context`](egui::Context) + [`egui_ash_renderer`] draw plumbing. It
//! never creates its own Vulkan objects — it borrows the hooked app's.
//!
//! A consumer supplies *presentation and input* by implementing [`OverlayApp`]
//! and registering a factory. The final `cdylib` that the loader discovers is
//! produced by the consumer crate, which emits the one exported symbol via the
//! [`export_layer!`] macro.
//!
//! ```ignore
//! use vulkan_driver_egui::{DeviceContext, OverlayApp};
//!
//! vulkan_driver_egui::export_layer!(|_dev: &DeviceContext| -> Box<dyn OverlayApp> {
//!     Box::new(MyOverlay::new())
//! });
//! ```

#![allow(non_snake_case)]

// Re-exported so consumers (and the `export_layer!` macro) build against the
// exact same `ash`/`egui` versions as this crate — a version mismatch would be a
// type error, which is the point.
pub use ash;

mod device;
mod dispatch;
mod entry;
mod fps;
mod guard;
mod info;
mod instance;
mod loader_structs;
mod present;
mod swapchain;

pub(crate) use guard::guard;

pub use entry::negotiate;
pub use fps::FpsSnapshot;
pub use info::{SwapchainInfo, VulkanInfo};
pub use loader_structs::VkNegotiateLayerInterface;

/// Emit the exported `vkNegotiateLoaderLayerInterfaceVersion` symbol the Vulkan
/// loader requires, wiring it to this crate's driver and registering the
/// consumer's [`OverlayApp`] factory.
///
/// `$factory` is a `Fn(&DeviceContext) -> Box<dyn OverlayApp> + Send + Sync`.
/// It is registered on the loader's first call into the layer (negotiation),
/// which always precedes any `vkCreateDevice`, so the factory is guaranteed to
/// be present before an overlay is built.
///
/// The consumer crate must set `crate-type = ["cdylib"]` for the symbol to land
/// in the produced `.so`.
#[macro_export]
macro_rules! export_layer {
    ($factory:expr) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "system" fn vkNegotiateLoaderLayerInterfaceVersion(
            p: *mut $crate::VkNegotiateLayerInterface,
        ) -> $crate::ash::vk::Result {
            static REG: ::std::sync::Once = ::std::sync::Once::new();
            REG.call_once(|| $crate::register_app($factory));
            unsafe { $crate::negotiate(p) }
        }
    };
}
