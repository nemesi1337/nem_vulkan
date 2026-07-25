//! Emit the Vulkan implicit-layer manifest next to the built `.so`.
//!
//! After a build, `target/<profile>/VK_LAYER_NEM_performance_overlay.json` points
//! at the absolute path of `libperformance_overlay.so`. Point the loader at it
//! with `VK_ADD_LAYER_PATH=target/<profile>` (or copy it into
//! `~/.local/share/vulkan/implicit_layer.d/`), then set `ENABLE_NEM_OVERLAY=1` to
//! activate the layer for a Vulkan app.

fn main() {
    nem_vulkan_manifest::Manifest::new(
        "VK_LAYER_NEM_performance_overlay",
        "libperformance_overlay.so",
    )
    .description("nem performance overlay — egui FPS HUD + diagnostics menu")
    .api_version("1.3.280")
    .implementation_version(1)
    .disable_env("DISABLE_NEM_OVERLAY")
    // Opt-in: the layer only activates when this is set. Drop this line for an
    // always-on (MangoHud-style) layer.
    .enable_env("ENABLE_NEM_OVERLAY")
    .emit();
}
