pub type Result<T> = anyhow::Result<T>;

/// Window state action for [`set_window_state`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[cfg(target_os = "windows")]
mod browser;
mod clipboard;
mod desktop;
mod dialog;
#[cfg(target_os = "windows")]
mod element;
#[cfg(not(target_os = "windows"))]
#[path = "element_stub.rs"]
mod element;
mod element_info;
mod error;
mod input;
mod locator;
mod logging;
mod mouse;
mod mouse_hook;
mod overlay;
mod process;
mod selector;
mod task_view;
mod taskbar;
mod uia_probe;
mod util;
mod window;

#[cfg(target_os = "windows")]
mod element_node;
#[cfg(target_os = "windows")]
mod element_tree;
#[cfg(target_os = "windows")]
mod windows_info;

pub use clipboard::*;
pub use desktop::*;
pub use dialog::*;
pub use element::*;
pub use element_info::*;
pub use error::*;
pub use input::*;
pub use locator::*;
pub use logging::*;
pub use mouse::*;
pub use mouse_hook::*;
pub use overlay::*;
pub use process::*;
pub use selector::*;
pub use task_view::*;
pub use taskbar::*;
pub use uia_probe::*;
pub use window::*;

#[cfg(target_os = "windows")]
pub use element_node::*;
#[cfg(target_os = "windows")]
pub use element_tree::*;
#[cfg(target_os = "windows")]
pub use windows_info::*;

/// Run a UI-Automata YAML workflow from an in-memory string.
///
/// `params` is the CLI override map (snake_case keys).
#[cfg(target_os = "windows")]
pub fn run_workflow_str(
    yaml: &str,
    params: &std::collections::HashMap<String, String>,
) -> Result<()> {
    let workflow =
        ui_automata::yaml::WorkflowFile::load_from_str(yaml, params).map_err(anyhow::Error::msg)?;
    let desktop = Desktop::new();
    let mut executor = ui_automata::Executor::new(desktop);
    log::info!("running workflow '{}' ...", workflow.name);
    workflow
        .run(&mut executor, None, None)
        .map(|_| ())
        .map_err(anyhow::Error::msg)
}

/// Send `CTRL_C_EVENT` to a process by PID. Returns `true` on success.
///
/// The target process must be in the same console process group (the default
/// when spawned via `std::process::Command` without `CREATE_NEW_PROCESS_GROUP`).
#[cfg(target_os = "windows")]
pub fn send_ctrl_c(pid: u32) -> bool {
    use windows::Win32::System::Console::{CTRL_C_EVENT, GenerateConsoleCtrlEvent};
    unsafe { GenerateConsoleCtrlEvent(CTRL_C_EVENT, pid).is_ok() }
}

#[cfg(not(target_os = "windows"))]
pub fn send_ctrl_c(_pid: u32) -> bool {
    false
}

/// Initialise COM (MTA) on the calling thread. Call once before using any UIA functions.
pub fn init_com() {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        // Must be called before any window creation. Makes UIA return physical pixel
        // coordinates and GDI capture at physical resolution — consistent on HiDPI screens.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}
