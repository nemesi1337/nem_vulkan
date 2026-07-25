//! Plain data the framework queries and hands to a [`DeviceHook`](crate::DeviceHook).
//!
//! These describe the hooked device and a presented swapchain. They are data
//! (queried by the framework), not presentation, so they live in the core crate
//! rather than in any consumer.

use ash::vk;

/// Static Vulkan device facts, cached at device creation.
#[derive(Clone, Default)]
pub struct VulkanInfo {
    pub device_name: String,
    pub api_version: u32,
    pub driver_version: u32,
    pub device_type: String,
}

/// Info about the swapchain currently being presented.
#[derive(Clone, Copy, Default)]
pub struct SwapchainInfo {
    pub format: Option<vk::Format>,
    pub width: u32,
    pub height: u32,
    pub images: u32,
}
