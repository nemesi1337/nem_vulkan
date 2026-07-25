//! Global dispatch registries.
//!
//! Vulkan dispatchable handles (`VkInstance`, `VkDevice`, `VkQueue`,
//! `VkCommandBuffer`) begin with a pointer to the loader's dispatch table. We
//! key our per-instance / per-device data on that first word (the "dispatch
//! key") so that, e.g., a `VkQueue` handed to `vkQueuePresentKHR` resolves back
//! to its owning device's data.

use ash::vk;
use ash::vk::Handle;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;

use crate::loader_structs::{PfnGdpa, PfnGipa};
use crate::overlay::Overlay;

/// Per-instance data, created in `vkCreateInstance`.
pub struct InstanceData {
    pub handle: vk::Instance,
    /// `ash` wrapper loaded from the *next* layer's `vkGetInstanceProcAddr`, so
    /// its function pointers chain downward (never back into us).
    pub instance: ash::Instance,
    /// The next layer's `vkGetInstanceProcAddr`, used for pass-through.
    pub next_gipa: PfnGipa,
}

// The raw Vulkan handles/function pointers are not auto-Send/Sync, but access is
// externally synchronised by the maps below and the layer contract.
unsafe impl Send for InstanceData {}
unsafe impl Sync for InstanceData {}

/// Per-device data, created in `vkCreateDevice`.
pub struct DeviceData {
    pub handle: vk::Device,
    /// `ash` device loaded via the device chain's next `vkGetDeviceProcAddr`.
    pub device: ash::Device,
    /// Kept for provenance / future multi-device handling.
    #[allow(dead_code)]
    pub physical_device: vk::PhysicalDevice,
    /// Dispatch key of the owning instance (provenance).
    #[allow(dead_code)]
    pub instance_key: usize,
    /// The next layer's `vkGetDeviceProcAddr`, used for pass-through.
    pub next_gdpa: PfnGdpa,

    // Next-layer swapchain/present entry points (present iff the device enabled
    // `VK_KHR_swapchain`). We call these to chain downward.
    pub pfn_create_swapchain: Option<vk::PFN_vkCreateSwapchainKHR>,
    pub pfn_destroy_swapchain: Option<vk::PFN_vkDestroySwapchainKHR>,
    pub pfn_get_swapchain_images: Option<vk::PFN_vkGetSwapchainImagesKHR>,
    pub pfn_queue_present: Option<vk::PFN_vkQueuePresentKHR>,

    /// Overlay renderer state. `None` if this device can't host the overlay
    /// (no graphics queue or no swapchain support).
    pub overlay: Mutex<Option<Overlay>>,
}

unsafe impl Send for DeviceData {}
unsafe impl Sync for DeviceData {}

static INSTANCES: Lazy<Mutex<HashMap<usize, Arc<InstanceData>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static DEVICES: Lazy<Mutex<HashMap<usize, Arc<DeviceData>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Read the loader dispatch key (first word) of a dispatchable handle.
///
/// # Safety
/// `handle` must be a valid, non-null dispatchable Vulkan handle.
pub unsafe fn dispatch_key<H: Handle>(handle: H) -> usize {
    unsafe { *(handle.as_raw() as *const usize) }
}

pub fn insert_instance(data: Arc<InstanceData>) {
    let key = unsafe { dispatch_key(data.handle) };
    INSTANCES.lock().insert(key, data);
}

pub fn instance_by_key(key: usize) -> Option<Arc<InstanceData>> {
    INSTANCES.lock().get(&key).cloned()
}

pub fn remove_instance(handle: vk::Instance) -> Option<Arc<InstanceData>> {
    let key = unsafe { dispatch_key(handle) };
    INSTANCES.lock().remove(&key)
}

pub fn insert_device(data: Arc<DeviceData>) {
    let key = unsafe { dispatch_key(data.handle) };
    DEVICES.lock().insert(key, data);
}

pub fn device_by_key(key: usize) -> Option<Arc<DeviceData>> {
    DEVICES.lock().get(&key).cloned()
}

/// Look up device data from any device-level dispatchable handle (device or queue).
///
/// # Safety
/// `handle` must be a valid device-level dispatchable Vulkan handle.
pub unsafe fn device_from_handle<H: Handle>(handle: H) -> Option<Arc<DeviceData>> {
    device_by_key(unsafe { dispatch_key(handle) })
}

pub fn remove_device(handle: vk::Device) -> Option<Arc<DeviceData>> {
    let key = unsafe { dispatch_key(handle) };
    DEVICES.lock().remove(&key)
}
