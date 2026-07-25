//! Generic interception of arbitrary Vulkan commands.
//!
//! The framework intercepts a fixed set of lifecycle/swapchain/present commands
//! itself. Consumers can intercept *any other* command by registering a
//! trampoline with [`intercept_command!`](crate::intercept_command).
//!
//! Rust can't synthesise an `extern "system"` trampoline for an arbitrary
//! Vulkan signature, so the consumer writes the trampoline function themselves
//! (its signature is spelled out by ash's `PFN_vk*` types) and calls
//! [`next_device_pfn`](crate::intercept::next_device_pfn) /
//! [`next_instance_pfn`](crate::intercept::next_instance_pfn) inside it to reach
//! the next layer:
//!
//! ```ignore
//! use nem_vulkan::ash::vk;
//!
//! unsafe extern "system" fn on_submit(
//!     queue: vk::Queue, count: u32, submits: *const vk::SubmitInfo, fence: vk::Fence,
//! ) -> vk::Result {
//!     let next: vk::PFN_vkQueueSubmit =
//!         match nem_vulkan::intercept::next_device_pfn(queue, c"vkQueueSubmit") {
//!             Some(f) => f,
//!             None => return vk::Result::ERROR_DEVICE_LOST,
//!         };
//!     // ...pre-hook...
//!     let r = next(queue, count, submits, fence);
//!     // ...post-hook...
//!     r
//! }
//!
//! nem_vulkan::intercept_command!(device "vkQueueSubmit" => on_submit as vk::PFN_vkQueueSubmit);
//! ```
//!
//! Registration is collected at link time via [`inventory`], so intercepts are
//! visible to `vkGetInstanceProcAddr` / `vkGetDeviceProcAddr` before the loader
//! ever queries them — no explicit init call required.

use std::ffi::CStr;

use ash::vk;
use ash::vk::Handle;

use crate::dispatch;

/// Which proc-addr path a consumer intercept is reachable through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InterceptLevel {
    /// Resolvable via `vkGetInstanceProcAddr`.
    Instance,
    /// Resolvable via `vkGetDeviceProcAddr` (and `vkGetInstanceProcAddr`).
    Device,
}

/// A consumer-registered command intercept. Construct these with
/// [`intercept_command!`](crate::intercept_command) rather than by hand.
pub struct InterceptEntry {
    /// The Vulkan command name, e.g. `"vkQueueSubmit"`.
    pub name: &'static str,
    /// Which proc-addr path resolves it.
    pub level: InterceptLevel,
    /// The consumer's trampoline, type-erased to the loader's void fn pointer.
    pub pfn: unsafe extern "system" fn(),
}

inventory::collect!(InterceptEntry);

/// Find a consumer-registered intercept for `name` reachable at `level`.
pub(crate) fn lookup(name: &[u8], level: InterceptLevel) -> vk::PFN_vkVoidFunction {
    for e in inventory::iter::<InterceptEntry> {
        let matches = e.name.as_bytes() == name
            && (e.level == level || (level == InterceptLevel::Instance && e.level == InterceptLevel::Device));
        if matches {
            return Some(e.pfn);
        }
    }
    None
}

/// Resolve the next layer's implementation of a **device-level** command from
/// any device-level dispatchable handle (device, queue, or command buffer).
///
/// For use inside consumer trampolines registered with
/// [`intercept_command!`](crate::intercept_command). Returns `None` if the
/// handle is unknown or the next layer doesn't provide the command.
///
/// # Safety
/// `handle` must be a valid device-level dispatchable handle, and `T` must be
/// the correct `PFN_vk*` type for `name` (a pointer-sized function pointer).
pub unsafe fn next_device_pfn<H: Handle, T: Copy>(handle: H, name: &CStr) -> Option<T> {
    let data = unsafe { dispatch::device_from_handle(handle) }?;
    // Resolved once per (device, command) and cached; the hot path is a shared
    // read + short linear scan, not a driver `vkGetDeviceProcAddr` per call.
    let f = data.next_device_command(name)?;
    // SAFETY: `T` is a function pointer of the same size as `f` (caller contract).
    Some(unsafe { std::mem::transmute_copy::<unsafe extern "system" fn(), T>(&f) })
}

/// Resolve the next layer's implementation of an **instance-level** command from
/// any instance-level dispatchable handle (instance or physical device).
///
/// # Safety
/// `handle` must be a valid instance-level dispatchable handle, and `T` must be
/// the correct `PFN_vk*` type for `name` (a pointer-sized function pointer).
pub unsafe fn next_instance_pfn<H: Handle, T: Copy>(handle: H, name: &CStr) -> Option<T> {
    let key = unsafe { dispatch::dispatch_key(handle) };
    let data = dispatch::instance_by_key(key)?;
    // Resolved once per (instance, command) and cached (see `next_device_pfn`).
    let f = data.next_instance_command(name)?;
    // SAFETY: `T` is a function pointer of the same size as `f` (caller contract).
    Some(unsafe { std::mem::transmute_copy::<unsafe extern "system" fn(), T>(&f) })
}

/// Register a consumer trampoline as an intercept for a Vulkan command.
///
/// `$handler` is your `unsafe extern "system" fn` with the command's exact
/// signature; `$pfn` is the matching ash `PFN_vk*` type. Use `device` for
/// commands resolved via `vkGetDeviceProcAddr` and `instance` for those resolved
/// via `vkGetInstanceProcAddr`.
///
/// ```ignore
/// nem_vulkan::intercept_command!(device "vkQueueSubmit" => on_submit as vk::PFN_vkQueueSubmit);
/// ```
#[macro_export]
macro_rules! intercept_command {
    (device $name:literal => $handler:path as $pfn:ty) => {
        $crate::intercept_command!(@submit $name, Device, $handler, $pfn);
    };
    (instance $name:literal => $handler:path as $pfn:ty) => {
        $crate::intercept_command!(@submit $name, Instance, $handler, $pfn);
    };
    (@submit $name:literal, $level:ident, $handler:path, $pfn:ty) => {
        $crate::inventory::submit! {
            $crate::intercept::InterceptEntry {
                name: $name,
                level: $crate::intercept::InterceptLevel::$level,
                // SAFETY: fn item -> fn pointer, then type-erase to the loader's
                // void fn pointer; both are the same pointer-sized fn pointer.
                pfn: unsafe {
                    ::core::mem::transmute::<$pfn, unsafe extern "system" fn()>(
                        $handler as $pfn,
                    )
                },
            }
        }
    };
}
