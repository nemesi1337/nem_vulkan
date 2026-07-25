//! `vkCreateSwapchainKHR` / `vkDestroySwapchainKHR` interception.
//!
//! The framework chains to the next layer, queries the resulting images, and
//! forwards create/destroy events to the device's [`DeviceHook`](crate::DeviceHook).
//! It owns no GPU rendering resources itself — those belong to the hook.

use ash::vk;

use crate::dispatch;

/// Query all images of a freshly created swapchain via the next layer.
unsafe fn swapchain_images(
    get: vk::PFN_vkGetSwapchainImagesKHR,
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
) -> Vec<vk::Image> {
    unsafe {
        let mut count = 0u32;
        let _ = get(device, swapchain, &mut count, std::ptr::null_mut());
        let mut images = vec![vk::Image::null(); count as usize];
        let res = get(device, swapchain, &mut count, images.as_mut_ptr());
        if res != vk::Result::SUCCESS {
            images.clear();
        }
        images
    }
}

pub unsafe extern "system" fn create_swapchain(
    device: vk::Device,
    p_create_info: *const vk::SwapchainCreateInfoKHR<'_>,
    p_allocator: *const vk::AllocationCallbacks<'_>,
    p_swapchain: *mut vk::SwapchainKHR,
) -> vk::Result {
    crate::guard(vk::Result::ERROR_INITIALIZATION_FAILED, || unsafe {
        let data = match dispatch::device_from_handle(device) {
            Some(d) => d,
            None => return vk::Result::ERROR_INITIALIZATION_FAILED,
        };
        let create = match data.pfn_create_swapchain {
            Some(f) => f,
            None => return vk::Result::ERROR_INITIALIZATION_FAILED,
        };

        // Chain to the next layer first.
        let result = create(device, p_create_info, p_allocator, p_swapchain);
        if result != vk::Result::SUCCESS {
            return result;
        }
        let swapchain = *p_swapchain;
        let ci = &*p_create_info;

        // Notify the hook (best-effort): query the images and hand them over.
        if let (Some(get), Some(hook)) =
            (data.pfn_get_swapchain_images, data.hook.lock().as_mut())
        {
            let images = swapchain_images(get, device, swapchain);
            if images.is_empty() {
                log::error!("failed to query images for swapchain {swapchain:?}");
            } else {
                hook.swapchain_created(
                    &data.device,
                    swapchain,
                    ci.image_format,
                    ci.image_extent,
                    &images,
                );
            }
        }
        vk::Result::SUCCESS
    })
}

pub unsafe extern "system" fn destroy_swapchain(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    p_allocator: *const vk::AllocationCallbacks<'_>,
) {
    crate::guard((), || unsafe {
        if let Some(data) = dispatch::device_from_handle(device) {
            if let Some(hook) = data.hook.lock().as_mut() {
                hook.swapchain_destroyed(&data.device, swapchain);
            }
            if let Some(destroy) = data.pfn_destroy_swapchain {
                destroy(device, swapchain, p_allocator);
            }
        }
    });
}
