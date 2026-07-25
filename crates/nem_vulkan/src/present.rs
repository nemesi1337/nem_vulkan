//! `vkQueuePresentKHR` interception: draw the overlay into each presented image,
//! then chain to the real present with our overlay semaphore(s) as the wait.

use ash::vk;
use ash::vk::Handle;

use crate::dispatch;

pub unsafe extern "system" fn queue_present(
    queue: vk::Queue,
    p_present_info: *const vk::PresentInfoKHR<'_>,
) -> vk::Result {
    crate::guard(vk::Result::ERROR_DEVICE_LOST, || unsafe {
        let data = match dispatch::device_from_handle(queue) {
            Some(d) => d,
            None => return vk::Result::ERROR_DEVICE_LOST,
        };
        let present = match data.pfn_queue_present {
            Some(f) => f,
            None => return vk::Result::ERROR_DEVICE_LOST,
        };

        let info = &*p_present_info;
        let app_wait: &[vk::Semaphore] = if info.wait_semaphore_count == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(info.p_wait_semaphores, info.wait_semaphore_count as usize)
        };
        let swapchains: &[vk::SwapchainKHR] =
            std::slice::from_raw_parts(info.p_swapchains, info.swapchain_count as usize);
        let image_indices: &[u32] =
            std::slice::from_raw_parts(info.p_image_indices, info.swapchain_count as usize);

        // Draw the overlay into each swapchain image. Each app wait semaphore may
        // only be consumed once, so only the first draw waits on them.
        let mut overlay_waits: Vec<vk::Semaphore> = Vec::with_capacity(swapchains.len());
        {
            let mut guard = data.overlay.lock();
            if let Some(overlay) = guard.as_mut() {
                // One present = one frame; update timing once, then draw each swapchain.
                overlay.fps.tick();
                let snapshot = overlay.fps.snapshot();
                for (i, (sc, &image_index)) in
                    swapchains.iter().zip(image_indices.iter()).enumerate()
                {
                    let waits: &[vk::Semaphore] = if i == 0 { app_wait } else { &[] };
                    if let Some(sem) = overlay.draw(
                        &data.device,
                        sc.as_raw(),
                        image_index as usize,
                        waits,
                        &snapshot,
                    ) {
                        overlay_waits.push(sem);
                    }
                }
            }
        }

        // If we drew into every swapchain, present waits on our semaphores instead.
        if overlay_waits.len() == swapchains.len() && !overlay_waits.is_empty() {
            let mut modified = *info;
            modified.wait_semaphore_count = overlay_waits.len() as u32;
            modified.p_wait_semaphores = overlay_waits.as_ptr();
            present(queue, &modified)
        } else {
            present(queue, p_present_info)
        }
    })
}
