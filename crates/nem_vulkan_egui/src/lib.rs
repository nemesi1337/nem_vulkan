//! `nem_vulkan_egui` — an [egui](https://github.com/emilk/egui) overlay built on
//! the [`nem_vulkan`] implicit-layer framework.
//!
//! It implements [`nem_vulkan::DeviceHook`] for an [`Overlay`] that composites an
//! egui UI onto each presented swapchain image, and exposes a simpler seam for
//! *its* consumers: implement [`OverlayApp`] (input + UI) and register a factory
//! with [`export_overlay!`].
//!
//! ```ignore
//! use nem_vulkan_egui::{DeviceContext, OverlayApp};
//!
//! nem_vulkan_egui::export_overlay!(|_dev: &DeviceContext| -> Box<dyn OverlayApp> {
//!     Box::new(MyApp::new())
//! });
//! ```
//!
//! The consumer crate must set `crate-type = ["cdylib"]` so the exported layer
//! symbol lands in the produced `.so`.

mod app;
mod fps;
mod overlay;
mod swapchain_resources;

// Re-exported so consumers build against the exact same `egui` / `nem_vulkan`
// (and thus `ash`) versions as this crate.
pub use egui;
pub use nem_vulkan;

pub use app::{DeviceContext, FrameContext, InputState, OverlayApp};
pub use fps::FpsSnapshot;
pub use overlay::Overlay;
// Convenience re-exports of the framework data types consumers commonly touch.
pub use nem_vulkan::{SwapchainInfo, VulkanInfo};
// Re-export the generic-interception macro so consumers can reach it without
// naming `nem_vulkan` directly.
pub use nem_vulkan::intercept_command;

/// Emit the exported `vkNegotiateLoaderLayerInterfaceVersion` symbol and register
/// an egui overlay whose per-frame UI comes from `$factory`.
///
/// `$factory` is a `Fn(&DeviceContext) -> Box<dyn OverlayApp> + Send + Sync`,
/// invoked once per hooked device. This is the egui-flavoured counterpart to
/// [`nem_vulkan::export_layer!`]: it adapts the [`OverlayApp`] into a
/// [`nem_vulkan::DeviceHook`] (building the GPU allocator + [`Overlay`]).
#[macro_export]
macro_rules! export_overlay {
    ($factory:expr) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "system" fn vkNegotiateLoaderLayerInterfaceVersion(
            p: *mut $crate::nem_vulkan::VkNegotiateLayerInterface,
        ) -> $crate::nem_vulkan::ash::vk::Result {
            static REG: ::std::sync::Once = ::std::sync::Once::new();
            REG.call_once(|| {
                let factory = $factory;
                $crate::nem_vulkan::register_hook(
                    move |hooked: &$crate::nem_vulkan::HookedDevice| -> ::core::option::Option<
                        ::std::boxed::Box<dyn $crate::nem_vulkan::DeviceHook>,
                    > {
                        let app = factory(&$crate::DeviceContext { vulkan: hooked.info });
                        $crate::Overlay::new_hook(hooked, app)
                    },
                );
            });
            unsafe { $crate::nem_vulkan::negotiate(p) }
        }
    };
}
