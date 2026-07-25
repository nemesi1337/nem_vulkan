//! The egui overlay: a [`DeviceHook`] implementation that composites an egui UI
//! onto each presented swapchain image.

use ash::vk;
use ash::vk::Handle;
use egui_ash_renderer::{Options, Renderer};
use gpu_allocator::vulkan::{Allocator, AllocatorCreateDesc};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use nem_vulkan::{DeviceHook, HookedDevice, SwapchainInfo, VulkanInfo};

use crate::app::{FrameContext, OverlayApp};
use crate::fps::{FpsSnapshot, FpsTracker};
use crate::swapchain_resources::{is_srgb, SwapchainResources};

/// Per-device egui overlay state.
///
/// A single [`Renderer`] is shared across all of the device's swapchains so the
/// font atlas (emitted once by the egui `Context`) stays resident. Each
/// swapchain keeps its own render pass / framebuffers / sync objects.
pub struct Overlay {
    pub allocator: Arc<Mutex<Allocator>>,
    pub ctx: egui::Context,
    pub graphics_queue: vk::Queue,
    pub graphics_family: u32,
    pub start: Instant,
    pub fps: FpsTracker,
    /// Most recent frame-timing snapshot, refreshed each [`DeviceHook::frame`].
    pub last_snapshot: FpsSnapshot,
    pub vulkan: VulkanInfo,
    /// Consumer-supplied presentation + input for this device.
    pub app: Box<dyn OverlayApp>,
    pub renderer: Option<Renderer>,
    pub renderer_format: vk::Format,
    /// Overlay GPU resources, keyed by `VkSwapchainKHR` raw handle.
    pub swapchains: HashMap<u64, SwapchainResources>,
}

impl Overlay {
    pub fn new(
        allocator: Arc<Mutex<Allocator>>,
        graphics_queue: vk::Queue,
        graphics_family: u32,
        vulkan: VulkanInfo,
        app: Box<dyn OverlayApp>,
    ) -> Self {
        Self {
            allocator,
            ctx: egui::Context::default(),
            graphics_queue,
            graphics_family,
            start: Instant::now(),
            fps: FpsTracker::new(),
            last_snapshot: FpsSnapshot::default(),
            vulkan,
            app,
            renderer: None,
            renderer_format: vk::Format::UNDEFINED,
            swapchains: HashMap::new(),
        }
    }

    /// Build the overlay hook for a newly hooked device: create a GPU allocator
    /// for the device and wrap the consumer's [`OverlayApp`]. Returns `None`
    /// (device hosts no overlay) if the allocator can't be created.
    pub fn new_hook(hooked: &HookedDevice, app: Box<dyn OverlayApp>) -> Option<Box<dyn DeviceHook>> {
        let allocator = match Allocator::new(&AllocatorCreateDesc {
            instance: hooked.instance.clone(),
            device: hooked.device.clone(),
            physical_device: hooked.physical_device,
            debug_settings: Default::default(),
            buffer_device_address: false,
            allocation_sizes: Default::default(),
        }) {
            Ok(a) => a,
            Err(e) => {
                log::error!("failed to create GPU allocator: {e}");
                return None;
            }
        };
        Some(Box::new(Overlay::new(
            Arc::new(Mutex::new(allocator)),
            hooked.graphics_queue,
            hooked.graphics_family,
            hooked.info.clone(),
            app,
        )))
    }

    /// Ensure the shared renderer exists and targets a pipeline compatible with
    /// `format`. Cheap after the first swapchain unless the format changes.
    pub fn ensure_renderer(
        &mut self,
        device: &ash::Device,
        render_pass: vk::RenderPass,
        format: vk::Format,
        image_count: usize,
    ) {
        match self.renderer.as_mut() {
            None => {
                match Renderer::with_gpu_allocator(
                    self.allocator.clone(),
                    device.clone(),
                    render_pass,
                    Options {
                        in_flight_frames: image_count.max(1),
                        srgb_framebuffer: is_srgb(format),
                        ..Default::default()
                    },
                ) {
                    Ok(r) => {
                        self.renderer = Some(r);
                        self.renderer_format = format;
                    }
                    Err(e) => log::error!("failed to create egui renderer: {e}"),
                }
            }
            Some(r) => {
                if self.renderer_format != format {
                    match r.set_render_pass(render_pass) {
                        Ok(()) => self.renderer_format = format,
                        Err(e) => log::error!("egui set_render_pass failed: {e}"),
                    }
                }
            }
        }
    }

    /// Record and submit the overlay draw for one swapchain image. Waits on
    /// `wait_semaphores` (the app's present-wait semaphores) and returns the
    /// semaphore the present must now wait on.
    unsafe fn draw(
        &mut self,
        device: &ash::Device,
        swapchain_raw: u64,
        image_index: usize,
        wait_semaphores: &[vk::Semaphore],
        snapshot: &FpsSnapshot,
    ) -> Option<vk::Semaphore> {
        // Split-borrow the independent fields we need at once.
        let Overlay {
            ctx,
            graphics_queue,
            start,
            vulkan,
            app,
            renderer,
            swapchains,
            ..
        } = self;
        let renderer = renderer.as_mut()?;
        let res = swapchains.get_mut(&swapchain_raw)?;
        if image_index >= res.command_buffers.len() {
            return None;
        }
        let extent = res.extent;
        let queue = *graphics_queue;
        let ctx = ctx.clone();
        let time = start.elapsed().as_secs_f64();

        // Ask the app for this frame's input (events, scale, focus, cursor).
        let input = app.input(extent);
        let ppp = input.pixels_per_point;
        ctx.set_pixels_per_point(ppp);

        let frame = FrameContext {
            fps: snapshot,
            vulkan,
            swapchain: SwapchainInfo {
                format: Some(res.format),
                width: extent.width,
                height: extent.height,
                images: res.images.len() as u32,
            },
            extent,
            elapsed: time,
            pixels_per_point: ppp,
        };

        // The framebuffer is `extent` pixels; egui works in points, so the
        // logical screen is pixels divided by pixels-per-point.
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(extent.width as f32 / ppp, extent.height as f32 / ppp),
            )),
            time: Some(time),
            focused: input.focused,
            events: input.events,
            ..Default::default()
        };
        let cursor_for_ui = input.cursor;
        let full = ctx.run(raw_input, |ctx| app.ui(ctx, &frame, cursor_for_ui));
        let ppp = full.pixels_per_point;
        let primitives = ctx.tessellate(full.shapes, ppp);

        unsafe {
            // Upload new/changed textures before recording the frame.
            if let Err(e) =
                renderer.set_textures(queue, res.command_pool, &full.textures_delta.set)
            {
                log::error!("egui set_textures failed: {e}");
                return None;
            }

            let cmd = res.command_buffers[image_index];
            let fence = res.fences[image_index];
            if device.wait_for_fences(&[fence], true, u64::MAX).is_err()
                || device.reset_fences(&[fence]).is_err()
                || device
                    .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                    .is_err()
            {
                return None;
            }

            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            if device.begin_command_buffer(cmd, &begin).is_err() {
                return None;
            }
            let rp_begin = vk::RenderPassBeginInfo::default()
                .render_pass(res.render_pass)
                .framebuffer(res.framebuffers[image_index])
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent,
                });
            device.cmd_begin_render_pass(cmd, &rp_begin, vk::SubpassContents::INLINE);
            if let Err(e) = renderer.cmd_draw(cmd, extent, ppp, &primitives) {
                log::error!("egui cmd_draw failed: {e}");
            }
            device.cmd_end_render_pass(cmd);
            if device.end_command_buffer(cmd).is_err() {
                return None;
            }

            let wait_stages: Vec<vk::PipelineStageFlags> = wait_semaphores
                .iter()
                .map(|_| vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                .collect();
            let signal = [res.overlay_semaphores[image_index]];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(wait_semaphores)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(std::slice::from_ref(&cmd))
                .signal_semaphores(&signal);
            if device.queue_submit(queue, &[submit], fence).is_err() {
                return None;
            }

            let _ = renderer.free_textures(&full.textures_delta.free);
            Some(res.overlay_semaphores[image_index])
        }
    }
}

impl DeviceHook for Overlay {
    unsafe fn swapchain_created(
        &mut self,
        device: &ash::Device,
        swapchain: vk::SwapchainKHR,
        format: vk::Format,
        extent: vk::Extent2D,
        images: &[vk::Image],
    ) {
        let raw = swapchain.as_raw();
        match unsafe {
            SwapchainResources::new(device, self.graphics_family, images.to_vec(), format, extent)
        } {
            Ok(res) => {
                log::info!(
                    "overlay ready for swapchain {swapchain:?} ({}x{}, {:?}, {} images)",
                    res.extent.width,
                    res.extent.height,
                    res.format,
                    res.images.len()
                );
                // Replace any stale resources for a recreated handle value.
                if let Some(old) = self.swapchains.remove(&raw) {
                    let _ = unsafe { device.device_wait_idle() };
                    unsafe { old.destroy(device) };
                }
                self.ensure_renderer(device, res.render_pass, res.format, res.images.len());
                self.swapchains.insert(raw, res);
            }
            Err(e) => log::error!("failed to build overlay for swapchain: {e:?}"),
        }
    }

    unsafe fn swapchain_destroyed(&mut self, device: &ash::Device, swapchain: vk::SwapchainKHR) {
        if let Some(res) = self.swapchains.remove(&swapchain.as_raw()) {
            let _ = unsafe { device.device_wait_idle() };
            unsafe { res.destroy(device) };
        }
    }

    unsafe fn present(
        &mut self,
        device: &ash::Device,
        swapchain: vk::SwapchainKHR,
        image_index: u32,
        wait: &[vk::Semaphore],
    ) -> Option<vk::Semaphore> {
        let snapshot = self.last_snapshot.clone();
        unsafe { self.draw(device, swapchain.as_raw(), image_index as usize, wait, &snapshot) }
    }

    fn frame(&mut self) {
        // One present = one frame; update timing once for all swapchains.
        self.fps.tick();
        self.last_snapshot = self.fps.snapshot();
    }

    /// Tear down all GPU resources. Must run while the device is still alive.
    /// Drops the renderer here so its `Drop` (which frees GPU memory via the
    /// device) runs before `vkDestroyDevice`.
    unsafe fn destroy(&mut self, device: &ash::Device) {
        unsafe {
            let _ = device.device_wait_idle();
            for (_, res) in self.swapchains.drain() {
                res.destroy(device);
            }
            self.renderer = None;
        }
    }
}
