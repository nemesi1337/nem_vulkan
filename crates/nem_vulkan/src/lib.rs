//! `nem_vulkan` — reusable machinery for building an **implicit Vulkan layer**
//! (a "driver hook") on Linux.
//!
//! This crate is the framework: it owns the loader-interface negotiation, the
//! instance/device/swapchain layer chaining, the per-instance/device dispatch
//! registries, and the present-time rewiring. It never creates its own Vulkan
//! objects — it borrows the hooked app's. It knows nothing about rendering.
//!
//! A consumer supplies behaviour by implementing [`DeviceHook`] and registering
//! a factory. The final `cdylib` the loader discovers is produced by the
//! consumer crate, which emits the one exported symbol via [`export_layer!`].
//!
//! ```ignore
//! use nem_vulkan::{DeviceHook, HookedDevice};
//!
//! struct MyHook;
//! impl DeviceHook for MyHook { /* swapchain_created / present / ... */ }
//!
//! nem_vulkan::export_layer!(|_dev: &HookedDevice| -> Option<Box<dyn DeviceHook>> {
//!     Some(Box::new(MyHook))
//! });
//! ```
//!
//! For an egui overlay built on top of this, see the `nem_vulkan_egui` crate.

#![allow(non_snake_case)]

// Re-exported so consumers (and the `export_layer!` / `intercept_command!`
// macros) build against the exact same `ash` version as this crate — a version
// mismatch would be a type error, which is the point.
pub use ash;
// Re-exported so `intercept_command!` can reference it as `$crate::inventory`.
pub use inventory;

mod device;
mod dispatch;
mod entry;
mod guard;
mod hook;
mod info;
mod instance;
mod loader_structs;
mod present;
mod swapchain;

/// Generic interception of arbitrary Vulkan commands (see [`intercept_command!`]).
pub mod intercept;

/// Build-time helper for generating the Vulkan implicit-layer manifest.
pub use nem_vulkan_manifest as manifest;

pub(crate) use guard::guard;

pub use entry::negotiate;
pub use hook::{register_hook, DeviceHook, DeviceHookFactory, HookedDevice};
pub use info::{SwapchainInfo, VulkanInfo};
pub use loader_structs::VkNegotiateLayerInterface;

/// Emit the exported `vkNegotiateLoaderLayerInterfaceVersion` symbol the Vulkan
/// loader requires, wiring it to this framework and registering the consumer's
/// [`DeviceHook`] factory.
///
/// `$factory` is a `Fn(&HookedDevice) -> Option<Box<dyn DeviceHook>> + Send + Sync`.
/// It is registered on the loader's first call into the layer (negotiation),
/// which always precedes any `vkCreateDevice`, so the factory is guaranteed to
/// be present before a hook is built.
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
            REG.call_once(|| $crate::register_hook($factory));
            unsafe { $crate::negotiate(p) }
        }
    };
}
