//! The consumer seam: the [`DeviceHook`] trait the framework calls at
//! swapchain/present/destroy time, the [`HookedDevice`] facts handed to the
//! factory, and the factory registry the driver uses to build per-device state.
//!
//! The framework owns all loader-interface, dispatch, and present-rewiring
//! plumbing and knows nothing about rendering. A consumer supplies behaviour by
//! implementing [`DeviceHook`] and registering a factory (usually via
//! [`export_layer!`](crate::export_layer)).

use ash::vk;
use once_cell::sync::OnceCell;

use crate::info::VulkanInfo;

/// Facts about a freshly hooked device, handed to the [`DeviceHookFactory`].
///
/// The framework has already created the device (via the next layer), picked a
/// graphics queue the app requested, and cached the physical-device facts. The
/// hook borrows these to build whatever per-device state it needs (e.g. a GPU
/// allocator or renderer); it must not retain the borrows past construction.
pub struct HookedDevice<'a> {
    /// `ash` instance loaded against the next layer's `vkGetInstanceProcAddr`.
    pub instance: &'a ash::Instance,
    /// `ash` device loaded against the next layer's `vkGetDeviceProcAddr`.
    pub device: &'a ash::Device,
    pub physical_device: vk::PhysicalDevice,
    /// First graphics-capable queue the app created for this device.
    pub graphics_queue: vk::Queue,
    pub graphics_family: u32,
    /// Static device facts (name, api/driver version, type).
    pub info: &'a VulkanInfo,
}

/// Per-device behaviour supplied by a consumer of the framework.
///
/// The framework calls these from inside the corresponding intercepted Vulkan
/// entry points. All Vulkan/GPU state the hook needs is its own; the framework
/// only forwards the events and rewires present synchronisation around the
/// semaphore returned by [`present`](DeviceHook::present).
pub trait DeviceHook: Send {
    /// A swapchain was created. `images` are its images (already queried by the
    /// framework via the next layer). Build any per-swapchain resources here.
    ///
    /// # Safety
    /// Called from within `vkCreateSwapchainKHR` with valid handles; `device`
    /// and `swapchain` are live for the duration of the call.
    unsafe fn swapchain_created(
        &mut self,
        device: &ash::Device,
        swapchain: vk::SwapchainKHR,
        format: vk::Format,
        extent: vk::Extent2D,
        images: &[vk::Image],
    );

    /// A swapchain is about to be destroyed. Free its per-swapchain resources.
    ///
    /// # Safety
    /// Called from within `vkDestroySwapchainKHR`, before the swapchain is
    /// passed to the next layer's destroy.
    unsafe fn swapchain_destroyed(&mut self, device: &ash::Device, swapchain: vk::SwapchainKHR);

    /// One image of `swapchain` is being presented. Draw into it if desired and
    /// return a semaphore the present must now wait on (signalled when the
    /// hook's work for this image completes), or `None` to leave the app's wait
    /// semaphores unchanged for this swapchain.
    ///
    /// `wait` are the semaphores the present would otherwise wait on; the hook
    /// should make its own submission wait on them so it composites after the
    /// app's frame. The framework only rewires the present when *every*
    /// swapchain in the call returned a semaphore.
    ///
    /// # Safety
    /// Called from within `vkQueuePresentKHR` with valid handles.
    unsafe fn present(
        &mut self,
        device: &ash::Device,
        swapchain: vk::SwapchainKHR,
        image_index: u32,
        wait: &[vk::Semaphore],
    ) -> Option<vk::Semaphore>;

    /// Called once per `vkQueuePresentKHR`, before the per-swapchain
    /// [`present`](DeviceHook::present) calls. A natural place to advance
    /// per-frame state (frame timing, animation clocks).
    fn frame(&mut self) {}

    /// The device is being destroyed. Free all GPU resources; the device is
    /// still alive here (this runs before the next layer's `vkDestroyDevice`).
    ///
    /// # Safety
    /// Called from within `vkDestroyDevice` with `device` still valid.
    unsafe fn destroy(&mut self, _device: &ash::Device) {}
}

/// Builds a [`DeviceHook`] for a newly hooked device, or `None` if this device
/// can't host one (e.g. no graphics queue, or the consumer opts out).
pub type DeviceHookFactory =
    Box<dyn Fn(&HookedDevice) -> Option<Box<dyn DeviceHook>> + Send + Sync>;

static FACTORY: OnceCell<DeviceHookFactory> = OnceCell::new();

/// Register the factory that builds a [`DeviceHook`] for each hooked device.
///
/// Normally invoked for you by [`export_layer!`](crate::export_layer). The
/// factory is registered on the loader's first call into the layer
/// (negotiation), which always precedes any `vkCreateDevice`. Calling this more
/// than once is a no-op after the first.
pub fn register_hook<F>(f: F)
where
    F: Fn(&HookedDevice) -> Option<Box<dyn DeviceHook>> + Send + Sync + 'static,
{
    let _ = FACTORY.set(Box::new(f));
}

/// Build the hook for a freshly hooked device, if a factory has been registered.
pub(crate) fn build_hook(dev: &HookedDevice) -> Option<Box<dyn DeviceHook>> {
    FACTORY.get().and_then(|f| f(dev))
}
