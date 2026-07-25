//! `vkCreateInstance` / `vkDestroyInstance` interception + instance layer chaining.

use ash::vk;
use std::sync::Arc;

use crate::dispatch::{self, InstanceData};
use crate::loader_structs::{
    PfnGipa, VkLayerInstanceCreateInfo, LOADER_INSTANCE_CREATE_INFO, VK_LAYER_LINK_INFO,
};

/// Walk the `pNext` chain of a `VkInstanceCreateInfo`, find the loader link
/// info, extract the next layer's `vkGetInstanceProcAddr`, and advance the chain
/// so the next layer down sees the following link.
unsafe fn chain_instance(p_create_info: *const vk::InstanceCreateInfo) -> Option<PfnGipa> {
    let mut p_next = unsafe { (*p_create_info).p_next } as *mut vk::BaseOutStructure;
    while !p_next.is_null() {
        let base = unsafe { &mut *p_next };
        if base.s_type == vk::StructureType::from_raw(LOADER_INSTANCE_CREATE_INFO) {
            let ci = p_next as *mut VkLayerInstanceCreateInfo;
            if unsafe { (*ci).function } == VK_LAYER_LINK_INFO {
                let layer_info = unsafe { (*ci).u.p_layer_info };
                let next = unsafe { (*layer_info).pfn_next_get_instance_proc_addr };
                // Advance the chain for the next layer.
                unsafe { (*ci).u.p_layer_info = (*layer_info).p_next };
                return next;
            }
        }
        p_next = base.p_next;
    }
    None
}

pub unsafe extern "system" fn create_instance(
    p_create_info: *const vk::InstanceCreateInfo<'_>,
    p_allocator: *const vk::AllocationCallbacks<'_>,
    p_instance: *mut vk::Instance,
) -> vk::Result {
    crate::guard(vk::Result::ERROR_INITIALIZATION_FAILED, || unsafe {
        let next_gipa = match chain_instance(p_create_info) {
            Some(f) => f,
            None => {
                log::error!("vkCreateInstance: no loader link info found");
                return vk::Result::ERROR_INITIALIZATION_FAILED;
            }
        };

        let create: vk::PFN_vkCreateInstance = std::mem::transmute(
            next_gipa(vk::Instance::null(), c"vkCreateInstance".as_ptr())
                .expect("next vkCreateInstance"),
        );
        let result = create(p_create_info, p_allocator, p_instance);
        if result != vk::Result::SUCCESS {
            return result;
        }

        let handle = *p_instance;
        let static_fn = ash::StaticFn {
            get_instance_proc_addr: next_gipa,
        };
        let instance = ash::Instance::load(&static_fn, handle);
        dispatch::insert_instance(Arc::new(InstanceData {
            handle,
            instance,
            next_gipa,
        }));
        log::info!("gameoverlay layer attached to VkInstance {handle:?}");
        vk::Result::SUCCESS
    })
}

pub unsafe extern "system" fn destroy_instance(
    instance: vk::Instance,
    p_allocator: *const vk::AllocationCallbacks<'_>,
) {
    crate::guard((), || unsafe {
        if instance == vk::Instance::null() {
            return;
        }
        if let Some(data) = dispatch::remove_instance(instance) {
            let alloc = p_allocator.as_ref();
            data.instance.destroy_instance(alloc);
        }
    });
}
