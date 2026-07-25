//! Global dispatch registries.
//!
//! Vulkan dispatchable handles (`VkInstance`, `VkDevice`, `VkQueue`,
//! `VkCommandBuffer`) begin with a pointer to the loader's dispatch table. We
//! key our per-instance / per-device data on that first word (the "dispatch
//! key") so that, e.g., a `VkQueue` handed to `vkQueuePresentKHR` resolves back
//! to its owning device's data.
//!
//! The registries are `RwLock`s: they are written only at instance/device
//! create/destroy and read on every intercepted call, so concurrent lookups
//! (e.g. submits from several threads) proceed without blocking each other.

use ash::vk;
use ash::vk::Handle;
use once_cell::sync::Lazy;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::Arc;

use crate::hook::DeviceHook;
use crate::loader_structs::{PfnGdpa, PfnGipa};

/// A small per-object cache of next-layer function pointers, keyed by the
/// *pointer identity* of the requested command name (`CStr`).
///
/// Consumer intercepts (see [`crate::intercept`]) resolve the next layer's
/// implementation of a command on their hot path; without a cache that means a
/// `vkGet*ProcAddr` string lookup in the driver on *every* call. The names come
/// from `c"..."` literals with stable addresses, so keying on the pointer lets
/// us resolve once and then serve subsequent calls with a lock-shared linear
/// scan over a handful of entries. Negative results (`None`) are cached too.
struct PfnCache(RwLock<Vec<(usize, vk::PFN_vkVoidFunction)>>);

impl PfnCache {
    fn new() -> Self {
        Self(RwLock::new(Vec::new()))
    }

    /// Resolve `name` via `resolve`, caching the result keyed by `name`'s
    /// address. `resolve` is only called on a miss.
    fn get_or_resolve(
        &self,
        name: &CStr,
        resolve: impl FnOnce() -> vk::PFN_vkVoidFunction,
    ) -> vk::PFN_vkVoidFunction {
        let key = name.as_ptr() as usize;
        // Fast path: shared read, linear scan (typically 1-a-few entries).
        {
            let cache = self.0.read();
            for &(k, pfn) in cache.iter() {
                if k == key {
                    return pfn;
                }
            }
        }
        // Miss: resolve and insert under the write lock, re-checking in case a
        // concurrent caller inserted the same command first.
        let mut cache = self.0.write();
        for &(k, pfn) in cache.iter() {
            if k == key {
                return pfn;
            }
        }
        let resolved = resolve();
        cache.push((key, resolved));
        resolved
    }
}

/// Per-instance data, created in `vkCreateInstance`.
pub struct InstanceData {
    pub handle: vk::Instance,
    /// `ash` wrapper loaded from the *next* layer's `vkGetInstanceProcAddr`, so
    /// its function pointers chain downward (never back into us).
    pub instance: ash::Instance,
    /// The next layer's `vkGetInstanceProcAddr`, used for pass-through.
    pub next_gipa: PfnGipa,
    /// Cache of next-layer instance-command pointers (for consumer intercepts).
    pfn_cache: PfnCache,
}

// The raw Vulkan handles/function pointers are not auto-Send/Sync, but access is
// externally synchronised by the maps below and the layer contract.
unsafe impl Send for InstanceData {}
unsafe impl Sync for InstanceData {}

impl InstanceData {
    pub fn new(handle: vk::Instance, instance: ash::Instance, next_gipa: PfnGipa) -> Self {
        Self {
            handle,
            instance,
            next_gipa,
            pfn_cache: PfnCache::new(),
        }
    }

    /// The next layer's implementation of instance-level `name`, resolved once
    /// and cached. Returns `None` if the next layer doesn't provide it.
    pub fn next_instance_command(&self, name: &CStr) -> vk::PFN_vkVoidFunction {
        self.pfn_cache
            .get_or_resolve(name, || unsafe { (self.next_gipa)(self.handle, name.as_ptr()) })
    }
}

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

    /// Consumer-supplied per-device hook. `None` if this device can't host one
    /// (no graphics queue / no swapchain support, or no factory registered).
    pub hook: Mutex<Option<Box<dyn DeviceHook>>>,

    /// Cache of next-layer device-command pointers (for consumer intercepts).
    pfn_cache: PfnCache,
}

unsafe impl Send for DeviceData {}
unsafe impl Sync for DeviceData {}

/// Fields required to construct a [`DeviceData`]; the cache is added internally.
pub struct DeviceRecord {
    pub handle: vk::Device,
    pub device: ash::Device,
    pub physical_device: vk::PhysicalDevice,
    pub instance_key: usize,
    pub next_gdpa: PfnGdpa,
    pub pfn_create_swapchain: Option<vk::PFN_vkCreateSwapchainKHR>,
    pub pfn_destroy_swapchain: Option<vk::PFN_vkDestroySwapchainKHR>,
    pub pfn_get_swapchain_images: Option<vk::PFN_vkGetSwapchainImagesKHR>,
    pub pfn_queue_present: Option<vk::PFN_vkQueuePresentKHR>,
    pub hook: Option<Box<dyn DeviceHook>>,
}

impl DeviceData {
    pub fn new(r: DeviceRecord) -> Self {
        Self {
            handle: r.handle,
            device: r.device,
            physical_device: r.physical_device,
            instance_key: r.instance_key,
            next_gdpa: r.next_gdpa,
            pfn_create_swapchain: r.pfn_create_swapchain,
            pfn_destroy_swapchain: r.pfn_destroy_swapchain,
            pfn_get_swapchain_images: r.pfn_get_swapchain_images,
            pfn_queue_present: r.pfn_queue_present,
            hook: Mutex::new(r.hook),
            pfn_cache: PfnCache::new(),
        }
    }

    /// The next layer's implementation of device-level `name`, resolved once and
    /// cached. Returns `None` if the next layer doesn't provide it.
    pub fn next_device_command(&self, name: &CStr) -> vk::PFN_vkVoidFunction {
        self.pfn_cache
            .get_or_resolve(name, || unsafe { (self.next_gdpa)(self.handle, name.as_ptr()) })
    }
}

static INSTANCES: Lazy<RwLock<HashMap<usize, Arc<InstanceData>>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));
static DEVICES: Lazy<RwLock<HashMap<usize, Arc<DeviceData>>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

/// Read the loader dispatch key (first word) of a dispatchable handle.
///
/// # Safety
/// `handle` must be a valid, non-null dispatchable Vulkan handle.
pub unsafe fn dispatch_key<H: Handle>(handle: H) -> usize {
    unsafe { *(handle.as_raw() as *const usize) }
}

pub fn insert_instance(data: Arc<InstanceData>) {
    let key = unsafe { dispatch_key(data.handle) };
    INSTANCES.write().insert(key, data);
}

pub fn instance_by_key(key: usize) -> Option<Arc<InstanceData>> {
    INSTANCES.read().get(&key).cloned()
}

pub fn remove_instance(handle: vk::Instance) -> Option<Arc<InstanceData>> {
    let key = unsafe { dispatch_key(handle) };
    INSTANCES.write().remove(&key)
}

pub fn insert_device(data: Arc<DeviceData>) {
    let key = unsafe { dispatch_key(data.handle) };
    DEVICES.write().insert(key, data);
}

pub fn device_by_key(key: usize) -> Option<Arc<DeviceData>> {
    DEVICES.read().get(&key).cloned()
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
    DEVICES.write().remove(&key)
}
