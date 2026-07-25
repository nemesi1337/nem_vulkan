//! Demonstrates `nem_vulkan`'s generic command interception.
//!
//! Beyond the overlay (which rides on the built-in present hook), this registers
//! a pass-through `vkQueueSubmit` intercept that logs the app's GPU submissions
//! at trace level — a template for capture/benchmark/debug layers. It is
//! purely observational: it resolves and calls the next layer unchanged.

use nem_vulkan_egui::intercept_command;
use nem_vulkan_egui::nem_vulkan::ash::vk;
use nem_vulkan_egui::nem_vulkan::intercept::next_device_pfn;

/// Intercepted `vkQueueSubmit`: count the batches, then forward to the next layer.
unsafe extern "system" fn on_queue_submit(
    queue: vk::Queue,
    submit_count: u32,
    p_submits: *const vk::SubmitInfo<'_>,
    fence: vk::Fence,
) -> vk::Result {
    let next: vk::PFN_vkQueueSubmit = match unsafe { next_device_pfn(queue, c"vkQueueSubmit") } {
        Some(f) => f,
        None => return vk::Result::ERROR_DEVICE_LOST,
    };
    log::trace!("vkQueueSubmit: {submit_count} batch(es)");
    unsafe { next(queue, submit_count, p_submits, fence) }
}

intercept_command!(device "vkQueueSubmit" => on_queue_submit as vk::PFN_vkQueueSubmit);
