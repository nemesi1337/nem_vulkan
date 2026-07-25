//! Exported layer entry points and the name -> hook dispatch tables.

use ash::vk;
use std::ffi::{c_char, CStr};

use crate::dispatch;
use crate::intercept::{self, InterceptLevel};
use crate::loader_structs::{VkNegotiateLayerInterface, CURRENT_LOADER_LAYER_INTERFACE_VERSION};

/// Transmute a concrete Vulkan function pointer into the type-erased
/// `PFN_vkVoidFunction` the loader expects, guarding the signature via `as $t`.
macro_rules! hook {
    ($name:expr, $lit:literal, $f:path, $t:ty) => {
        if $name == $lit.as_bytes() {
            let p = $f as $t;
            return Some(unsafe {
                ::core::mem::transmute::<$t, unsafe extern "system" fn()>(p)
            });
        }
    };
}

/// Functions we intercept that are reachable via `vkGetInstanceProcAddr`.
fn intercept_instance(name: &[u8]) -> vk::PFN_vkVoidFunction {
    hook!(name, "vkGetInstanceProcAddr", vkGetInstanceProcAddr, vk::PFN_vkGetInstanceProcAddr);
    hook!(name, "vkGetDeviceProcAddr", vkGetDeviceProcAddr, vk::PFN_vkGetDeviceProcAddr);
    hook!(name, "vkCreateInstance", crate::instance::create_instance, vk::PFN_vkCreateInstance);
    hook!(name, "vkDestroyInstance", crate::instance::destroy_instance, vk::PFN_vkDestroyInstance);
    hook!(name, "vkCreateDevice", crate::device::create_device, vk::PFN_vkCreateDevice);
    // Device-level hooks are also resolvable through GIPA for apps that use it.
    if let Some(f) = intercept_device(name) {
        return Some(f);
    }
    // Consumer-registered instance-level intercepts.
    intercept::lookup(name, InterceptLevel::Instance)
}

/// Functions we intercept that are reachable via `vkGetDeviceProcAddr`.
fn intercept_device(name: &[u8]) -> vk::PFN_vkVoidFunction {
    hook!(name, "vkGetDeviceProcAddr", vkGetDeviceProcAddr, vk::PFN_vkGetDeviceProcAddr);
    hook!(name, "vkDestroyDevice", crate::device::destroy_device, vk::PFN_vkDestroyDevice);
    hook!(name, "vkCreateSwapchainKHR", crate::swapchain::create_swapchain, vk::PFN_vkCreateSwapchainKHR);
    hook!(name, "vkDestroySwapchainKHR", crate::swapchain::destroy_swapchain, vk::PFN_vkDestroySwapchainKHR);
    hook!(name, "vkQueuePresentKHR", crate::present::queue_present, vk::PFN_vkQueuePresentKHR);
    // Consumer-registered device-level intercepts.
    intercept::lookup(name, InterceptLevel::Device)
}

/// The driver's implementation of `vkNegotiateLoaderLayerInterfaceVersion`.
///
/// Deliberately **not** `#[no_mangle]`: the exported symbol is emitted by the
/// consumer via [`export_layer!`](crate::export_layer), which delegates here.
///
/// # Safety
/// `p` must be null or point to a valid `VkNegotiateLayerInterface` supplied by
/// the Vulkan loader. Intended to be called only from the loader, via the
/// exported `vkNegotiateLoaderLayerInterfaceVersion` shim.
pub unsafe extern "system" fn negotiate(
    p: *mut VkNegotiateLayerInterface,
) -> vk::Result {
    crate::guard(vk::Result::SUCCESS, || unsafe {
        if let Some(s) = p.as_mut() {
            if s.loader_layer_interface_version > CURRENT_LOADER_LAYER_INTERFACE_VERSION {
                s.loader_layer_interface_version = CURRENT_LOADER_LAYER_INTERFACE_VERSION;
            }
            if s.loader_layer_interface_version >= 2 {
                s.pfn_get_instance_proc_addr = Some(vkGetInstanceProcAddr);
                s.pfn_get_device_proc_addr = Some(vkGetDeviceProcAddr);
                s.pfn_get_physical_device_proc_addr = None;
            }
        }
        vk::Result::SUCCESS
    })
}

// NOTE: intentionally *not* `#[no_mangle]`. Exporting `vkGetInstanceProcAddr` /
// `vkGetDeviceProcAddr` as global symbols causes symbol interposition (the
// loader/app can bind their own GIPA calls to ours), which breaks some apps with
// infinite recursion. The loader gets these via the negotiate struct instead, so
// they only need to exist as function pointers — not exported symbols.
pub(crate) unsafe extern "system" fn vkGetInstanceProcAddr(
    instance: vk::Instance,
    p_name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    crate::guard(None, || unsafe {
        if p_name.is_null() {
            return None;
        }
        let name = CStr::from_ptr(p_name).to_bytes();
        let hooked = intercept_instance(name);
        if hooked.is_some() {
            return hooked;
        }
        if instance == vk::Instance::null() {
            return None;
        }
        let key = dispatch::dispatch_key(instance);
        match dispatch::instance_by_key(key) {
            Some(data) => (data.next_gipa)(instance, p_name),
            None => None,
        }
    })
}

pub(crate) unsafe extern "system" fn vkGetDeviceProcAddr(
    device: vk::Device,
    p_name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    crate::guard(None, || unsafe {
        if p_name.is_null() {
            return None;
        }
        let name = CStr::from_ptr(p_name).to_bytes();
        let hooked = intercept_device(name);
        if hooked.is_some() {
            return hooked;
        }
        if device == vk::Device::null() {
            return None;
        }
        let key = dispatch::dispatch_key(device);
        match dispatch::device_by_key(key) {
            Some(data) => (data.next_gdpa)(device, p_name),
            None => None,
        }
    })
}
