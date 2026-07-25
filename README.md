# nem_vulkan

Build **implicit Vulkan layers** ("driver hooks") in Rust, on Linux.

`nem_vulkan` is the reusable framework: it owns the loader-interface negotiation,
the instance/device/swapchain layer chaining, the per-instance/device dispatch
registries, and the present-time rewiring. It creates no Vulkan objects of its
own — it borrows the hooked application's. You supply behaviour by implementing a
trait or registering command intercepts; the framework does the plumbing.

## Workspace layout

| Crate | Role |
| --- | --- |
| [`nem_vulkan`](crates/nem_vulkan) | The layer framework. Egui-free, no rendering. Defines the `DeviceHook` trait, `export_layer!`, and generic `intercept_command!`. |
| [`nem_vulkan_egui`](crates/nem_vulkan_egui) | An [egui](https://github.com/emilk/egui) overlay built on the framework. Implements `DeviceHook`; exposes the simpler `OverlayApp` seam + `export_overlay!`. |
| [`nem_vulkan_input`](crates/nem_vulkan_input) | Reusable evdev input for overlays: an overlay-active gate, hotkey bindings (e.g. Insert), device grabbing, text (US layout) + navigation events, and inotify hotplug/reconnect. Toolkit-neutral by default; optional `egui` feature converts events. |
| [`nem_vulkan_manifest`](crates/nem_vulkan_manifest) | Zero-dependency build-script helper that generates the Vulkan implicit-layer manifest JSON. |
| [`examples/performance_overlay`](examples/performance_overlay) | A MangoHud-style FPS/diagnostics overlay — the `cdylib` the loader loads. |

The dependency flows one way: the final `cdylib` → `nem_vulkan_egui` → `nem_vulkan`.

## Two ways to hook

**1. High-level typed hook.** Implement [`DeviceHook`](crates/nem_vulkan/src/hook.rs)
and register a factory. The framework calls you at swapchain create/destroy, per
present, and at device teardown:

```rust
use nem_vulkan::{DeviceHook, HookedDevice};

nem_vulkan::export_layer!(|_dev: &HookedDevice| -> Option<Box<dyn DeviceHook>> {
    Some(Box::new(MyHook))
});
```

**2. Generic command interception.** Intercept *any* Vulkan command by writing a
trampoline (its signature is spelled out by ash's `PFN_vk*` types) and calling the
framework's next-layer resolver inside it:

```rust
use nem_vulkan::ash::vk;

unsafe extern "system" fn on_submit(
    queue: vk::Queue, count: u32, submits: *const vk::SubmitInfo, fence: vk::Fence,
) -> vk::Result {
    let next: vk::PFN_vkQueueSubmit =
        nem_vulkan::intercept::next_device_pfn(queue, c"vkQueueSubmit").unwrap();
    let r = next(queue, count, submits, fence);
    r
}
nem_vulkan::intercept_command!(device "vkQueueSubmit" => on_submit as vk::PFN_vkQueueSubmit);
```

Registration is collected at link time (via `inventory`), so intercepts are live
before the loader ever queries the layer.

## Intercepted Vulkan API surface

- **Loader interface (built-in):** `vkNegotiateLoaderLayerInterfaceVersion`
  (exported), `vkGetInstanceProcAddr`, `vkGetDeviceProcAddr`.
- **Lifecycle (built-in):** `vkCreateInstance`, `vkDestroyInstance`,
  `vkCreateDevice`, `vkDestroyDevice`.
- **Swapchain/present (built-in, drives `DeviceHook`):** `vkCreateSwapchainKHR`,
  `vkDestroySwapchainKHR`, `vkQueuePresentKHR` (plus `vkGetSwapchainImagesKHR`,
  `vkGetDeviceQueue` used internally).
- **Anything else (consumer-registered):** any command with an ash `PFN_vk*` type,
  via `intercept_command!`.

## Generating the layer manifest

An implicit layer needs a manifest JSON the loader discovers. Generate it from the
consumer crate's `build.rs`:

```rust
// build.rs
fn main() {
    nem_vulkan_manifest::Manifest::new(
        "VK_LAYER_NEM_performance_overlay",
        "libperformance_overlay.so",
    )
    .description("nem performance overlay")
    .api_version("1.3.280")
    .disable_env("DISABLE_NEM_OVERLAY")
    .enable_env("ENABLE_NEM_OVERLAY") // omit for an always-on (MangoHud-style) layer
    .emit(); // writes <target>/<profile>/VK_LAYER_NEM_performance_overlay.json
}
```

`emit()` resolves the built `.so`'s absolute path and writes the manifest next to
it. Activation is **configurable**: set `enable_env` to make the layer opt-in, or
omit it for always-on (gated only by `disable_env`).

## Try the example

```sh
cargo build
# Point the loader at the build dir and opt in:
VK_ADD_IMPLICIT_LAYER_PATH="$PWD/target/debug" ENABLE_NEM_OVERLAY=1 vkcube
# Press Insert for the diagnostics menu. (Input needs read access to /dev/input/*
# — being in the `input` group is enough.)
```

To install system-wide instead, copy the generated JSON into
`~/.local/share/vulkan/implicit_layer.d/` (or call `.install()` in `build.rs`).

## Platform

Linux only. Uses the Vulkan loader's implicit-layer + `vk_layer.h` negotiation
interface (loader interface version 2).

## License

MIT OR Apache-2.0.
