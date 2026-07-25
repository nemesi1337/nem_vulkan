//! Swapchain interception and per-swapchain overlay GPU resources.

use ash::vk;

use crate::dispatch;

/// GPU resources needed to draw the egui overlay into one swapchain's images.
/// The egui [`Renderer`](egui_ash_renderer::Renderer) itself lives on the
/// [`Overlay`](crate::overlay::Overlay), shared across swapchains.
pub struct SwapchainResources {
    pub format: vk::Format,
    pub extent: vk::Extent2D,
    pub images: Vec<vk::Image>,
    pub views: Vec<vk::ImageView>,
    pub render_pass: vk::RenderPass,
    pub framebuffers: Vec<vk::Framebuffer>,
    pub command_pool: vk::CommandPool,
    pub command_buffers: Vec<vk::CommandBuffer>,
    /// Signalled when the overlay draw for an image finishes; present waits on it.
    pub overlay_semaphores: Vec<vk::Semaphore>,
    /// Guards reuse of each per-image command buffer.
    pub fences: Vec<vk::Fence>,
}

pub fn is_srgb(format: vk::Format) -> bool {
    matches!(
        format,
        vk::Format::R8G8B8A8_SRGB
            | vk::Format::B8G8R8A8_SRGB
            | vk::Format::A8B8G8R8_SRGB_PACK32
            | vk::Format::R8G8B8_SRGB
            | vk::Format::B8G8R8_SRGB
    )
}

impl SwapchainResources {
    /// Build overlay resources for a freshly created swapchain.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn new(
        device: &ash::Device,
        graphics_family: u32,
        get_swapchain_images: vk::PFN_vkGetSwapchainImagesKHR,
        swapchain: vk::SwapchainKHR,
        device_handle: vk::Device,
        format: vk::Format,
        extent: vk::Extent2D,
    ) -> Result<Self, vk::Result> {
        unsafe {
            // Query swapchain images via the next layer.
            let mut count = 0u32;
            let _ =
                (get_swapchain_images)(device_handle, swapchain, &mut count, std::ptr::null_mut());
            let mut images = vec![vk::Image::null(); count as usize];
            let res =
                (get_swapchain_images)(device_handle, swapchain, &mut count, images.as_mut_ptr());
            if res != vk::Result::SUCCESS {
                return Err(res);
            }

            // One color attachment that loads the game's frame and stores our
            // composite; the render pass performs the PRESENT_SRC<->COLOR
            // layout transitions for us.
            let attachment = vk::AttachmentDescription {
                format,
                samples: vk::SampleCountFlags::TYPE_1,
                load_op: vk::AttachmentLoadOp::LOAD,
                store_op: vk::AttachmentStoreOp::STORE,
                stencil_load_op: vk::AttachmentLoadOp::DONT_CARE,
                stencil_store_op: vk::AttachmentStoreOp::DONT_CARE,
                initial_layout: vk::ImageLayout::PRESENT_SRC_KHR,
                final_layout: vk::ImageLayout::PRESENT_SRC_KHR,
                ..Default::default()
            };
            let color_ref = vk::AttachmentReference {
                attachment: 0,
                layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            };
            let subpass = vk::SubpassDescription::default()
                .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                .color_attachments(std::slice::from_ref(&color_ref));
            let dependency = vk::SubpassDependency {
                src_subpass: vk::SUBPASS_EXTERNAL,
                dst_subpass: 0,
                src_stage_mask: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                dst_stage_mask: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                src_access_mask: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                dst_access_mask: vk::AccessFlags::COLOR_ATTACHMENT_READ
                    | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                ..Default::default()
            };
            let attachments = [attachment];
            let subpasses = [subpass];
            let dependencies = [dependency];
            let rp_info = vk::RenderPassCreateInfo::default()
                .attachments(&attachments)
                .subpasses(&subpasses)
                .dependencies(&dependencies);
            let render_pass = device.create_render_pass(&rp_info, None)?;

            // Image views + framebuffers.
            let mut views = Vec::with_capacity(images.len());
            let mut framebuffers = Vec::with_capacity(images.len());
            for &image in &images {
                let view_info = vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(format)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    });
                let view = device.create_image_view(&view_info, None)?;
                views.push(view);

                let fb_attachments = [view];
                let fb_info = vk::FramebufferCreateInfo::default()
                    .render_pass(render_pass)
                    .attachments(&fb_attachments)
                    .width(extent.width)
                    .height(extent.height)
                    .layers(1);
                framebuffers.push(device.create_framebuffer(&fb_info, None)?);
            }

            // Command pool + one command buffer per image.
            let pool_info = vk::CommandPoolCreateInfo::default()
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
                .queue_family_index(graphics_family);
            let command_pool = device.create_command_pool(&pool_info, None)?;
            let alloc_info = vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(images.len() as u32);
            let command_buffers = device.allocate_command_buffers(&alloc_info)?;

            // Per-image sync objects.
            let mut overlay_semaphores = Vec::with_capacity(images.len());
            let mut fences = Vec::with_capacity(images.len());
            for _ in 0..images.len() {
                overlay_semaphores
                    .push(device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?);
                let fence_info =
                    vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
                fences.push(device.create_fence(&fence_info, None)?);
            }

            Ok(Self {
                format,
                extent,
                images,
                views,
                render_pass,
                framebuffers,
                command_pool,
                command_buffers,
                overlay_semaphores,
                fences,
            })
        }
    }

    /// Destroy all GPU resources. The caller must ensure the device is idle.
    /// (The shared egui renderer is owned by [`Overlay`](crate::overlay::Overlay).)
    pub unsafe fn destroy(self, device: &ash::Device) {
        unsafe {
            for &fb in &self.framebuffers {
                device.destroy_framebuffer(fb, None);
            }
            for &view in &self.views {
                device.destroy_image_view(view, None);
            }
            for &sem in &self.overlay_semaphores {
                device.destroy_semaphore(sem, None);
            }
            for &fence in &self.fences {
                device.destroy_fence(fence, None);
            }
            device.destroy_command_pool(self.command_pool, None);
            device.destroy_render_pass(self.render_pass, None);
        }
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

        // Set up overlay resources for this swapchain (best-effort).
        let mut guard = data.overlay.lock();
        if let Some(overlay) = guard.as_mut() {
            match SwapchainResources::new(
                &data.device,
                overlay.graphics_family,
                data.pfn_get_swapchain_images.unwrap(),
                swapchain,
                device,
                ci.image_format,
                ci.image_extent,
            ) {
                Ok(res) => {
                    log::info!(
                        "overlay ready for swapchain {swapchain:?} ({}x{}, {:?}, {} images)",
                        res.extent.width,
                        res.extent.height,
                        res.format,
                        res.images.len()
                    );
                    // Replace any stale resources for a recreated handle value.
                    if let Some(old) = overlay.swapchains.remove(&swapchain.as_raw()) {
                        let _ = data.device.device_wait_idle();
                        old.destroy(&data.device);
                    }
                    overlay.ensure_renderer(
                        &data.device,
                        res.render_pass,
                        res.format,
                        res.images.len(),
                    );
                    overlay.swapchains.insert(swapchain.as_raw(), res);
                }
                Err(e) => log::error!("failed to build overlay for swapchain: {e:?}"),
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
            if let Some(overlay) = data.overlay.lock().as_mut()
                && let Some(res) = overlay.swapchains.remove(&swapchain.as_raw())
            {
                let _ = data.device.device_wait_idle();
                res.destroy(&data.device);
            }
            if let Some(destroy) = data.pfn_destroy_swapchain {
                destroy(device, swapchain, p_allocator);
            }
        }
    });
}

use ash::vk::Handle as _;
