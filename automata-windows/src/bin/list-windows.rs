/// List all top-level windows, each followed by the windows it owns (dialogs, child windows).
///
/// Usage:  list-windows

#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
fn main() {
    use ui_automata::Desktop;

    automata_windows::init_logging(None);
    automata_windows::init_com();

    match Desktop::application_windows(&automata_windows::Desktop::new()) {
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
        Ok(windows) => {
            for (i, w) in windows.iter().enumerate() {
                print_window(w, &format!("#{}", i + 1), "");
            }
        }
    }
}

/// Owned windows are children of their owner in the accessibility tree, not of the desktop.
#[cfg(target_os = "windows")]
fn print_window<E: ui_automata::Element>(w: &E, number: &str, indent: &str) {
    let pid = w.process_id().unwrap_or(0);
    let process = w.process_name().unwrap_or_else(|| format!("unknown-{pid}"));
    let (x, y, width, height) = w.bounds().unwrap_or_default();
    println!("{indent}--- Window {number} ---");
    println!("{indent}  hwnd    : {:#x}", w.hwnd().unwrap_or(0));
    println!("{indent}  process : {process} (pid {pid})");
    println!("{indent}  title   : {}", w.name().unwrap_or_default());
    println!("{indent}  type    : {}", w.role());
    println!("{indent}  class   : {}", w.class_name().unwrap_or_default());
    println!("{indent}  id      : {}", w.automation_id().unwrap_or_default());
    println!("{indent}  bounds  : x={x} y={y} w={width} h={height}");

    let children = w.children().unwrap_or_default();
    let owned = children.iter().filter(|c| matches!(c.role().as_str(), "window" | "dialog"));
    for (i, o) in owned.enumerate() {
        print_window(o, &format!("{number}.{}", i + 1), &format!("{indent}    "));
    }
}
