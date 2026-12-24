//! Linux backend: elements come from AT-SPI (D-Bus), windows, input and pictures from X11.
//!
//! Roles, names and the window hierarchy follow the Windows backend, so that the same
//! workflows run on both. The contract is `automata-tools/tests/backend.rs`.
#![cfg(target_os = "linux")]

mod atspi;
mod desktop;
mod element;
mod keyboard;
mod x11;

pub use desktop::{Desktop, NoBrowser};
pub use element::UIElement;

type Result<T> = std::result::Result<T, ui_automata::AutomataError>;

fn platform(e: impl std::fmt::Display) -> ui_automata::AutomataError {
    ui_automata::AutomataError::Platform(e.to_string())
}
