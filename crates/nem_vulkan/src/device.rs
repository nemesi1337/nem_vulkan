//! `vkCreateDevice` / `vkDestroyDevice` interception + device layer chaining.

use ash::vk;
use gpu_allocator::vulkan::{Allocator, AllocatorCreateDesc};
use parking_lot::Mutex;
use std::ffi::CStr;
use std::sync::Arc;

use crate::dispatch::{self, DeviceData};
use crate::loader_structs::{
    PfnGdpa, PfnGipa, VkLayerDeviceCreateInfo, LOADER_DEVICE_CREATE_INFO, VK_LAYER_LINK_INFO,
};
use crate::app::DeviceContext;
use crate::info::VulkanInfo;

/// Walk the `pNext` chain of a `VkDeviceCreateInfo`, find the loader link info,
/// extract the next layer's instance/device proc-addr functions, and advance the
/// chain for the next layer down.
unsafe fn chain_device(p_create_info: *const vk::DeviceCreateInfo) -> Option<(PfnGipa, PfnGdpa)> {
    let mut p_next = unsafe { (*p_create_info).p_next } as *mut vk::BaseOutStructure;
    while !p_next.is_null() {
        let base = unsafe { &mut *p_next };
        if base.s_type == vk::StructureType::from_raw(LOADER_DEVICE_CREATE_INFO) {
            let ci = p_next as *mut VkLayerDeviceCreateInfo;
            if unsafe { (*ci).function } == VK_LAYER_LINK_INFO {
                let layer_info = unsafe { (*ci).u.p_layer_info };
                let gipa = unsafe { (*layer_info).pfn_next_get_instance_proc_addr };
                let gdpa = unsafe { (*layer_info).pfn_next_get_device_proc_addr };
                unsafe { (*ci).u.p_layer_info = (*layer_info).p_next };
                return Some((gipa?, gdpa?));
            }
        }
        p_next = base.p_next;
    }
    None
}

pub unsafe extern "system" fn create_device(
    physical_device: vk::PhysicalDevice,
    p_create_info: *const vk::DeviceCreateInfo<'_>,
    p_allocator: *const vk::AllocationCallbacks<'_>,
    p_device: *mut vk::Device,
) -> vk::Result {
    crate::guard(vk::Result::ERROR_INITIALIZATION_FAILED, || unsafe {
        let (next_gipa, next_gdpa) = match chain_device(p_create_info) {
            Some(x) => x,
            None => {
                log::error!("vkCreateDevice: no loader link info found");
                return vk::Result::ERROR_INITIALIZATION_FAILED;
            }
        };

        // A physical device shares its instance's dispatch key.
        let instance_key = dispatch::dispatch_key(physical_device);
        let inst = match dispatch::instance_by_key(instance_key) {
            Some(i) => i,
            None => {
                log::error!("vkCreateDevice: unknown instance for physical device");
                return vk::Result::ERROR_INITIALIZATION_FAILED;
            }
        };

        let create: vk::PFN_vkCreateDevice = std::mem::transmute(
            next_gipa(inst.handle, c"vkCreateDevice".as_ptr()).expect("next vkCreateDevice"),
        );
        let result = create(physical_device, p_create_info, p_allocator, p_device);
        if result != vk::Result::SUCCESS {
            return result;
        }

        let handle = *p_device;
        // Load the ash Device using the *device chain's* next GetDeviceProcAddr,
        // which resolves device functions in the layer below us. (The instance
        // chain's get_device_proc_addr is null here, so we must not use it.)
        let device = ash::Device::load_with(
            |name| std::mem::transmute(next_gdpa(handle, name.as_ptr())),
            handle,
        );

        // Fetch next-layer swapchain/present entry points (present iff the app
        // enabled VK_KHR_swapchain).
        let get_dev = |n: &CStr| next_gdpa(handle, n.as_ptr());
        let pfn_create_swapchain: Option<vk::PFN_vkCreateSwapchainKHR> =
            get_dev(c"vkCreateSwapchainKHR").map(|f| std::mem::transmute(f));
        let pfn_destroy_swapchain: Option<vk::PFN_vkDestroySwapchainKHR> =
            get_dev(c"vkDestroySwapchainKHR").map(|f| std::mem::transmute(f));
        let pfn_get_swapchain_images: Option<vk::PFN_vkGetSwapchainImagesKHR> =
            get_dev(c"vkGetSwapchainImagesKHR").map(|f| std::mem::transmute(f));
        let pfn_queue_present: Option<vk::PFN_vkQueuePresentKHR> =
            get_dev(c"vkQueuePresentKHR").map(|f| std::mem::transmute(f));

        // Try to set up the overlay: needs a graphics queue that the app created,
        // swapchain support, and a GPU allocator.
        let overlay = build_overlay(
            &inst.instance,
            &device,
            physical_device,
            p_create_info,
            pfn_queue_present.is_some(),
        );

        dispatch::insert_device(Arc::new(DeviceData {
            handle,
            device,
            physical_device,
            instance_key,
            next_gdpa,
            pfn_create_swapchain,
            pfn_destroy_swapchain,
            pfn_get_swapchain_images,
            pfn_queue_present,
            overlay: Mutex::new(overlay),
        }));
        log::info!("gameoverlay layer attached to VkDevice {handle:?}");
        vk::Result::SUCCESS
    })
}

/// Build the overlay for a device if it can host one: it must present, expose a
/// graphics queue the app created, and support a GPU allocator.
unsafe fn build_overlay(
    instance: &ash::Instance,
    device: &ash::Device,
    physical_device: vk::PhysicalDevice,
    p_create_info: *const vk::DeviceCreateInfo<'_>,
    has_present: bool,
) -> Option<Overlay> {
    if !has_present {
        return None;
    }
    unsafe {
        let ci = &*p_create_info;
        let queue_infos = std::slice::from_raw_parts(
            ci.p_queue_create_infos,
            ci.queue_create_info_count as usize,
        );
        let family_props = instance.get_physical_device_queue_family_properties(physical_device);

        // Pick the first requested family that supports graphics.
        let graphics_family = queue_infos.iter().map(|q| q.queue_family_index).find(|&f| {
            family_props
                .get(f as usize)
                .is_some_and(|p| p.queue_flags.contains(vk::QueueFlags::GRAPHICS))
        })?;
        let graphics_queue = device.get_device_queue(graphics_family, 0);

        let allocator = match Allocator::new(&AllocatorCreateDesc {
            instance: instance.clone(),
            device: device.clone(),
            physical_device,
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

        // Cache static device facts to hand the app each frame.
        let props = instance.get_physical_device_properties(physical_device);
        let vulkan = VulkanInfo {
            device_name: CStr::from_ptr(props.device_name.as_ptr())
                .to_string_lossy()
                .into_owned(),
            api_version: props.api_version,
            driver_version: props.driver_version,
            device_type: format!("{:?}", props.device_type),
        };

        // Ask the consumer to build its overlay app for this device. If no
        // factory was registered, this device simply hosts no overlay.
        let app = crate::app::build_app(&DeviceContext { vulkan: &vulkan })?;

        Some(Overlay::new(
            Arc::new(std::sync::Mutex::new(allocator)),
            graphics_queue,
            graphics_family,
            vulkan,
            app,
        ))
    }
}

pub unsafe extern "system" fn destroy_device(
    device: vk::Device,
    p_allocator: *const vk::AllocationCallbacks<'_>,
) {
    crate::guard((), || unsafe {
        if device == vk::Device::null() {
            return;
        }
        if let Some(data) = dispatch::remove_device(device) {
            // Take the overlay out and drop it (renderer + allocator free GPU
            // memory via the device) *before* vkDestroyDevice.
            let overlay = data.overlay.lock().take();
            if let Some(mut overlay) = overlay {
                overlay.destroy(&data.device);
            }
            let alloc = p_allocator.as_ref();
            data.device.destroy_device(alloc);
        }
    });
}
