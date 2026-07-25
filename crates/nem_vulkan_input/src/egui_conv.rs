//! egui conversion, enabled by the `egui` feature.
//!
//! Turns a neutral [`InputFrame`] into `egui::Event`s, scaling pixel coordinates
//! to egui points via `pixels_per_point`.

use crate::InputFrame;
use crate::event::{Event, Key, Modifiers, PointerButton};

/// egui-ready input for one overlay frame.
pub struct EguiInput {
    /// egui events for this frame (empty while inactive).
    pub events: Vec<egui::Event>,
    /// The virtual cursor in egui points, `Some` only while active.
    pub cursor: Option<egui::Pos2>,
    /// Whether the overlay is active (has input focus).
    pub active: bool,
}

impl InputFrame {
    /// Convert this frame's neutral events to egui events. `pixels_per_point` is
    /// the egui scale; pixel coordinates are divided by it (egui works in points).
    pub fn to_egui(&self, pixels_per_point: f32) -> EguiInput {
        let ppp = if pixels_per_point > 0.0 {
            pixels_per_point
        } else {
            1.0
        };
        let pt = |x: f32, y: f32| egui::pos2(x / ppp, y / ppp);

        let events = self
            .events
            .iter()
            .map(|e| match e {
                Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                } => egui::Event::Key {
                    key: to_egui_key(*key),
                    physical_key: None,
                    pressed: *pressed,
                    repeat: *repeat,
                    modifiers: to_egui_mods(*modifiers),
                },
                Event::Text(s) => egui::Event::Text(s.clone()),
                Event::PointerMoved { x, y } => egui::Event::PointerMoved(pt(*x, *y)),
                Event::PointerButton {
                    x,
                    y,
                    button,
                    pressed,
                    modifiers,
                } => egui::Event::PointerButton {
                    pos: pt(*x, *y),
                    button: to_egui_button(*button),
                    pressed: *pressed,
                    modifiers: to_egui_mods(*modifiers),
                },
                Event::Scroll { x, y } => egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(*x, *y),
                    modifiers: egui::Modifiers::default(),
                },
            })
            .collect();

        EguiInput {
            events,
            cursor: self.cursor_px.map(|(x, y)| pt(x, y)),
            active: self.active,
        }
    }
}

fn to_egui_mods(m: Modifiers) -> egui::Modifiers {
    egui::Modifiers {
        alt: m.alt,
        ctrl: m.ctrl,
        shift: m.shift,
        mac_cmd: false,
        command: m.ctrl,
    }
}

fn to_egui_button(b: PointerButton) -> egui::PointerButton {
    match b {
        PointerButton::Primary => egui::PointerButton::Primary,
        PointerButton::Secondary => egui::PointerButton::Secondary,
        PointerButton::Middle => egui::PointerButton::Middle,
    }
}

fn to_egui_key(k: Key) -> egui::Key {
    match k {
        Key::Tab => egui::Key::Tab,
        Key::ArrowUp => egui::Key::ArrowUp,
        Key::ArrowDown => egui::Key::ArrowDown,
        Key::ArrowLeft => egui::Key::ArrowLeft,
        Key::ArrowRight => egui::Key::ArrowRight,
        Key::Enter => egui::Key::Enter,
        Key::Space => egui::Key::Space,
        Key::Escape => egui::Key::Escape,
        Key::Backspace => egui::Key::Backspace,
        Key::Home => egui::Key::Home,
        Key::End => egui::Key::End,
    }
}
