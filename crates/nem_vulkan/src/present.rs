//! `vkQueuePresentKHR` interception: let the hook draw into each presented
//! image, then chain to the real present with the hook's semaphore(s) as the wait.

use ash::vk;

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

        // Let the hook draw into each swapchain image. Each app wait semaphore
        // may only be consumed once, so only the first draw waits on them.
        let mut hook_waits: Vec<vk::Semaphore> = Vec::with_capacity(swapchains.len());
        {
            let mut guard = data.hook.lock();
            if let Some(hook) = guard.as_mut() {
                // One present = one frame; advance per-frame state once, then
                // draw each swapchain.
                hook.frame();
                for (i, (&sc, &image_index)) in
                    swapchains.iter().zip(image_indices.iter()).enumerate()
                {
                    let waits: &[vk::Semaphore] = if i == 0 { app_wait } else { &[] };
                    if let Some(sem) = hook.present(&data.device, sc, image_index, waits) {
                        hook_waits.push(sem);
                    }
                }
            }
        }

        // If the hook drew into every swapchain, present waits on its semaphores.
        if hook_waits.len() == swapchains.len() && !hook_waits.is_empty() {
            let mut modified = *info;
            modified.wait_semaphore_count = hook_waits.len() as u32;
            modified.p_wait_semaphores = hook_waits.as_ptr();
            present(queue, &modified)
        } else {
            present(queue, p_present_info)
        }
    })
}
