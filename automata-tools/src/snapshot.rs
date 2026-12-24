use ui_automata::{Desktop as _, Element};

use crate::{Desktop, ElementNode};

/// Read the whole tree of a window. Its elements can then be searched without the backend.
pub fn snapshot_tree(hwnd: u64) -> anyhow::Result<ElementNode> {
    let windows = Desktop::new().application_windows()?;
    let window = find_window(windows, hwnd).ok_or_else(|| anyhow::anyhow!("no window {hwnd:#x}"))?;
    Ok(snapshot(&window))
}

/// Owned windows are children of their owners.
fn find_window<E: Element>(windows: Vec<E>, hwnd: u64) -> Option<E> {
    windows.into_iter().find_map(|w| match w.hwnd()? {
        h if h == hwnd => Some(w),
        _ => find_window(w.children().ok()?, hwnd),
    })
}

fn snapshot<E: Element>(element: &E) -> ElementNode {
    let role = element.role();
    let name = element.name().unwrap_or_default();
    let (x, y, width, height) = element.bounds().unwrap_or_default();
    // Elsewhere the text only repeats the name.
    let text = (role == "edit").then(|| element.text().ok()).flatten().filter(|t| !t.is_empty());
    ElementNode {
        role,
        name,
        automation_id: element.automation_id(),
        class_name: element.class_name(),
        text,
        toggle_state: element.toggle_state().ok().flatten(),
        x,
        y,
        width,
        height,
        children: element.children().unwrap_or_default().iter().map(snapshot).collect(),
    }
}
