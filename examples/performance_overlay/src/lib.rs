//! gameoverlay — a MangoHud-style implicit Vulkan layer that renders an egui
//! FPS counter and a toggleable diagnostics menu on top of any Vulkan app.
//!
//! The reusable Vulkan-layer + egui "driver" lives in the [`vulkan_driver_egui`]
//! crate. This crate supplies the presentation (HUD / menu / panels), the evdev
//! input listener, and the log console, and produces the `cdylib` the loader
//! discovers.

#![allow(non_snake_case)]

use vulkan_driver_egui::{DeviceContext, OverlayApp};

mod app;
mod input;
mod logging;
mod menu;
mod ui;

use app::GameOverlayApp;

// Emit the exported `vkNegotiateLoaderLayerInterfaceVersion` symbol and register
// our overlay-app factory. The factory runs once per hooked device; the first
// time one appears we install logging and start the global input listener.
vulkan_driver_egui::export_layer!(|_dev: &DeviceContext| -> Box<dyn OverlayApp> {
    logging::init();
    input::ensure_started();
    Box::new(GameOverlayApp::new())
});
