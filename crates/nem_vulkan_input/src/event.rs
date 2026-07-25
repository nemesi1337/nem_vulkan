//! Toolkit-neutral input events emitted by [`OverlayInput`](crate::OverlayInput).
//!
//! Coordinates are in framebuffer **pixels**. Character input arrives as
//! [`Event::Text`]; the editing/navigation keys a UI needs (Backspace, Enter,
//! arrows, …) arrive as [`Event::Key`]. With the `egui` feature enabled,
//! [`InputFrame::to_egui`](crate::InputFrame::to_egui) converts a frame's events
//! to `egui::Event`s (scaling pixels to points).

/// Active modifier keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Caps Lock latched on.
    pub caps: bool,
}

/// A pointer button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}

/// The editing / navigation keys the overlay forwards. Printable characters are
/// delivered as [`Event::Text`] instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Enter,
    Space,
    Escape,
    Backspace,
    Home,
    End,
}

/// An input event in toolkit-neutral terms (pixel coordinates).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A navigation/editing key changed state.
    Key {
        key: Key,
        pressed: bool,
        /// Autorepeat (a held key firing again), not a fresh press.
        repeat: bool,
        modifiers: Modifiers,
    },
    /// Typed text (one or more characters), already resolved through the layout.
    Text(String),
    /// The virtual cursor moved, in framebuffer pixels.
    PointerMoved { x: f32, y: f32 },
    /// A pointer button changed state, at framebuffer pixel `(x, y)`.
    PointerButton {
        x: f32,
        y: f32,
        button: PointerButton,
        pressed: bool,
        modifiers: Modifiers,
    },
    /// Scroll wheel movement, in lines.
    Scroll { x: f32, y: f32 },
}
