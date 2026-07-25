//! Vulkan loader <-> layer interface structs.
//!
//! These are defined in the loader's `vk_layer.h` but are *not* exposed by `ash`,
//! so we declare them here with matching `#[repr(C)]` layout. They are used to
//! negotiate the layer interface version and to walk/advance the layer chain
//! during `vkCreateInstance` / `vkCreateDevice`.

use ash::vk;
use std::ffi::c_void;

/// `VK_STRUCTURE_TYPE_LOADER_INSTANCE_CREATE_INFO` (reserved loader value)
pub const LOADER_INSTANCE_CREATE_INFO: i32 = 47;
/// `VK_STRUCTURE_TYPE_LOADER_DEVICE_CREATE_INFO` (reserved loader value)
pub const LOADER_DEVICE_CREATE_INFO: i32 = 48;
/// `VkLayerFunction::VK_LAYER_LINK_INFO`
pub const VK_LAYER_LINK_INFO: i32 = 0;
/// Highest layer interface version we support.
pub const CURRENT_LOADER_LAYER_INTERFACE_VERSION: u32 = 2;

pub type PfnGipa = vk::PFN_vkGetInstanceProcAddr;
pub type PfnGdpa = vk::PFN_vkGetDeviceProcAddr;

/// `VkNegotiateLayerInterface` — filled in by `vkNegotiateLoaderLayerInterfaceVersion`.
#[repr(C)]
pub struct VkNegotiateLayerInterface {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub loader_layer_interface_version: u32,
    pub pfn_get_instance_proc_addr: Option<PfnGipa>,
    pub pfn_get_device_proc_addr: Option<PfnGdpa>,
    pub pfn_get_physical_device_proc_addr: Option<PfnGipa>,
}

/// `VkLayerInstanceLink` — a node in the instance layer chain.
#[repr(C)]
pub struct VkLayerInstanceLink {
    pub p_next: *mut VkLayerInstanceLink,
    pub pfn_next_get_instance_proc_addr: Option<PfnGipa>,
    pub pfn_next_get_physical_device_proc_addr: Option<PfnGipa>,
}

/// The `u` union of `VkLayerInstanceCreateInfo`. Its largest member is a struct
/// of two function pointers (the create-device callback), so pad to 2 words.
#[repr(C)]
#[allow(dead_code)]
pub union VkLayerInstanceCreateInfoU {
    pub p_layer_info: *mut VkLayerInstanceLink,
    pad: [usize; 2],
}

/// `VkLayerInstanceCreateInfo` — appears in the `pNext` chain of `VkInstanceCreateInfo`.
#[repr(C)]
pub struct VkLayerInstanceCreateInfo {
    pub s_type: vk::StructureType,
    pub p_next: *const c_void,
    pub function: i32,
    pub u: VkLayerInstanceCreateInfoU,
}

/// `VkLayerDeviceLink` — a node in the device layer chain.
#[repr(C)]
pub struct VkLayerDeviceLink {
    pub p_next: *mut VkLayerDeviceLink,
    pub pfn_next_get_instance_proc_addr: Option<PfnGipa>,
    pub pfn_next_get_device_proc_addr: Option<PfnGdpa>,
}

/// The `u` union of `VkLayerDeviceCreateInfo` (all members are one word).
#[repr(C)]
#[allow(dead_code)]
pub union VkLayerDeviceCreateInfoU {
    pub p_layer_info: *mut VkLayerDeviceLink,
    pad: usize,
}

/// `VkLayerDeviceCreateInfo` — appears in the `pNext` chain of `VkDeviceCreateInfo`.
#[repr(C)]
pub struct VkLayerDeviceCreateInfo {
    pub s_type: vk::StructureType,
    pub p_next: *const c_void,
    pub function: i32,
    pub u: VkLayerDeviceCreateInfoU,
}
