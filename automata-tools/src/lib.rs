//! What the programs need from the backend of the current system.

#[cfg(target_os = "windows")]
pub use automata_windows::{Desktop, ElementNode, UIElement, snapshot_tree};

#[cfg(target_os = "linux")]
pub use automata_linux::{Desktop, UIElement};

#[cfg(target_os = "linux")]
#[path = "../../automata-windows/src/element_node.rs"]
mod element_node;
#[cfg(target_os = "linux")]
mod snapshot;
#[cfg(target_os = "linux")]
pub use {element_node::ElementNode, snapshot::snapshot_tree};

#[path = "../../automata-windows/src/logging.rs"]
mod logging;
pub use logging::*;

/// Call once on every thread that uses the backend.
pub fn init() {
    #[cfg(target_os = "windows")]
    automata_windows::init_com();
}
