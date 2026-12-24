//! Contract tests for the platform backend: `Element` / `Desktop` against real apps.
//!
//! The same tests run against every [`Kit`]; the apps in `test-apps/` have the same
//! controls, initial state and log lines. Building them needs the .NET SDK.
//!
//! The app is the independent witness. Reads are compared with its fixed
//! initial state; actions are confirmed by the event log it writes, never by reading
//! back through the backend alone.
//!
//! Needs an interactive desktop session: takes the mouse, keyboard and foreground.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use automata_tools::{Desktop, UIElement};
use ui_automata::{ClickType, Desktop as _, Element, ToggleValue};

/// Mouse, keyboard and foreground are global, so tests run one at a time.
static DESKTOP_LOCK: Mutex<()> = Mutex::new(());

/// UI toolkit of the app under test.
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum Kit {
    Wpf,
    Avalonia11,
    Avalonia12,
}

impl Kit {
    fn process_name(self) -> &'static str {
        match self {
            Kit::Wpf => "Automata.TestApp.Wpf",
            Kit::Avalonia11 | Kit::Avalonia12 => "Automata.TestApp.Avalonia",
        }
    }

    // ── How the toolkits differ in what they expose. Workflow authors hit the same. ──

    /// AT-SPI has no class; Avalonia gives it only for controls that have no name.
    fn class_of_named_control(self, class: &str) -> Option<String> {
        cfg!(windows).then(|| class.into())
    }

    /// Avalonia does not mark modal windows as dialogs.
    fn dialog_role(self) -> &'static str {
        if self == Kit::Wpf { "dialog" } else { "window" }
    }

    fn hyperlink_role(self) -> &'static str {
        if self == Kit::Wpf { "hyperlink" } else { "button" }
    }

    /// Avalonia tree items are nameless, only the text inside has the name.
    fn names_tree_items(self) -> bool {
        self == Kit::Wpf
    }

    /// Avalonia does not tell which data grid row is selected.
    fn reports_selected_row(self) -> bool {
        self == Kit::Wpf
    }

    /// Avalonia 11 has no selection on a combo box; its text is the selected value.
    fn reports_combo_selection(self) -> bool {
        self != Kit::Avalonia11
    }

    /// Avalonia 11 editable combo box: typed text is not the text of the combo itself.
    fn reports_typed_combo_text(self) -> bool {
        self != Kit::Avalonia11
    }

    /// Avalonia 11 menu items support neither expand nor invoke, tree items no expand:
    /// only the mouse works.
    fn has_menu_and_tree_patterns(self) -> bool {
        self != Kit::Avalonia11
    }

    /// Build the app once per test run and return its executable.
    fn exe(self) -> &'static Path {
        static EXES: [OnceLock<PathBuf>; 3] = [const { OnceLock::new() }; 3];
        EXES[self as usize].get_or_init(|| {
            let (dir, version) = match self {
                Kit::Wpf => ("wpf", "12.2.2"),
                Kit::Avalonia11 => ("avalonia", "11.3.20"),
                Kit::Avalonia12 => ("avalonia", "12.2.2"),
            };
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
            let out = Command::new("dotnet")
                .args(["build", "-nologo", "-v", "q"])
                .arg(format!("-p:AvaloniaVersion={version}"))
                .arg(root.join("test-apps").join(dir))
                .output()
                .expect("dotnet not found: the test apps need the .NET SDK");
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
            let name = self.process_name();
            root.join(format!("target/test-apps/{version}/bin/{name}/debug/{name}{}", std::env::consts::EXE_SUFFIX))
        })
    }
}

struct App {
    kit: Kit,
    child: Child,
    log: PathBuf,
    window: UIElement,
    desktop: Desktop,
    _lock: MutexGuard<'static, ()>,
}

impl App {
    fn start(kit: Kit) -> App {
        let lock = DESKTOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        automata_tools::init();
        let log = std::env::temp_dir().join(format!("automata-fixture-{}.log", std::process::id()));
        std::fs::write(&log, "").unwrap();
        let mut child = Command::new(kit.exe()).arg(&log).spawn().unwrap();
        let desktop = Desktop::new();
        let window = poll(Duration::from_secs(20), || {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("test app exited on start: {status}");
            }
            let ready = std::fs::read_to_string(&log).unwrap().contains("ready\n");
            if ready { window_of(&desktop, child.id()) } else { None }
        });
        let Some(window) = window else {
            let _ = child.kill();
            panic!("fixture window did not appear");
        };
        App { kit, child, log, window, desktop, _lock: lock }
    }

    fn find(&self, role: &str, name: &str) -> UIElement {
        poll(Duration::from_secs(2), || {
            find_in(&self.window, &|e| e.name().as_deref() == Some(name) && e.role() == role)
        })
        .unwrap_or_else(|| panic!("no [role={role}][name={name}] in:\n{}", self.dump()))
    }

    fn tree_item(&self, name: &str) -> UIElement {
        if self.kit.names_tree_items() {
            return self.find("tree item", name);
        }
        // parent() also visits wrapper elements that children() skips.
        let mut item = self.find("text", name);
        while item.role() != "tree item" {
            item = Element::parent(&item).expect("text outside of a tree item");
        }
        item
    }

    fn expect_combo_value(&self, combo: &UIElement, value: &str) {
        eventually(&format!("{value} selected"), || {
            if self.kit.reports_combo_selection() {
                combo.selection_text().unwrap().as_deref() == Some(value)
            } else {
                combo.selection_text().unwrap().is_none() && Element::text(combo).unwrap() == value
            }
        });
    }

    fn top_level_windows(&self) -> Vec<UIElement> {
        let mut windows = self.desktop.application_windows().unwrap();
        windows.retain(|w| w.process_id().is_ok_and(|p| p == self.child.id()));
        windows
    }

    fn find_top_level(&self, role: &str, name: &str) -> UIElement {
        poll(Duration::from_secs(3), || {
            self.top_level_windows()
                .into_iter()
                .find(|w| w.role() == role && w.name().as_deref() == Some(name))
        })
        .unwrap_or_else(|| panic!("no top-level [role={role}][name={name}]"))
    }

    fn capture(&self, (x, y, w, h): (i32, i32, i32, i32)) -> image::RgbImage {
        let png = self.desktop.capture_region(x, y, w as u32, h as u32).unwrap();
        image::load_from_memory(&png).unwrap().to_rgb8()
    }

    fn dump(&self) -> String {
        descendants(&self.window)
            .iter()
            .map(|e| format!("  {} {:?}\n", e.role(), e.name()))
            .collect()
    }

    /// Wait until the app itself reports `line`.
    fn expect_log(&self, line: &str) {
        self.expect_log_sequence(&[line]);
    }

    /// Wait until the app reports `lines` in this order, other lines allowed between.
    fn expect_log_sequence(&self, lines: &[&str]) {
        let log = || std::fs::read_to_string(&self.log).unwrap();
        poll(Duration::from_secs(5), || {
            let log = log();
            let mut seen = log.lines();
            lines.iter().all(|want| seen.any(|l| l == *want)).then_some(())
        })
        .unwrap_or_else(|| panic!("app never logged {lines:?}, log:\n{}", log()));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.log);
    }
}

fn poll<T>(timeout: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Accessibility state may lag behind the app's own log line.
fn eventually(what: &str, mut f: impl FnMut() -> bool) {
    poll(Duration::from_secs(2), || f().then_some(())).unwrap_or_else(|| panic!("never: {what}"));
}

fn window_of(desktop: &Desktop, pid: u32) -> Option<UIElement> {
    let windows = desktop.application_windows().unwrap();
    windows.into_iter().find(|w| w.process_id().is_ok_and(|p| p == pid))
}

/// First match in document order; stops there, as each step is a cross-process call.
fn find_in(root: &UIElement, matches: &dyn Fn(&UIElement) -> bool) -> Option<UIElement> {
    Element::children(root).unwrap_or_default().into_iter().find_map(|child| {
        if matches(&child) { Some(child) } else { find_in(&child, matches) }
    })
}

fn descendants(root: &UIElement) -> Vec<UIElement> {
    let mut out = vec![];
    for child in Element::children(root).unwrap_or_default() {
        let nested = descendants(&child);
        out.push(child);
        out.extend(nested);
    }
    out
}

/// Run every shared test against every toolkit, as `wpf::menu`, `avalonia12::menu`, ...
macro_rules! shared_tests {
    ($($(#[$meta:meta])* $name:ident,)*) => {
        #[cfg(target_os = "windows")]
        mod wpf { $(#[test] $(#[$meta])* fn $name() { super::$name(super::Kit::Wpf) })* }
        #[cfg(target_os = "windows")]
        mod avalonia11 { $(#[test] $(#[$meta])* fn $name() { super::$name(super::Kit::Avalonia11) })* }
        mod avalonia12 { $(#[test] $(#[$meta])* fn $name() { super::$name(super::Kit::Avalonia12) })* }
    };
}

shared_tests! {
    reads_initial_state,
    navigates_to_parent,
    sees_changes_made_by_the_app,
    mouse,
    double_click,
    keyboard,
    #[cfg_attr(windows, ignore = "known bug: with a non-Latin default layout press_key drops the modifier and types the letter")]
    keyboard_shortcut,
    control_patterns,
    combo_box,
    menu,
    clicks_item_in_popup,
    owned_windows,
    hotkey_in_second_top_level_window,
    unsupported_patterns_are_errors,
    scrolls_into_view,
    window_state_and_foreground,
    captures_screen_region,
    captures_popup,
    #[cfg_attr(windows, ignore = "known bug: uiautomation 0.22 makes width and height one pixel too large")]
    bounds_are_exact,
    closed_window_goes_stale,
    opens_application,
    list_windows_program,
    list_windows_program_shows_owned_windows,
    element_tree_program,
    ui_workflow_program,
}

fn reads_initial_state(kit: Kit) {
    let app = App::start(kit);
    let w = &app.window;

    assert_eq!(Element::name(w).as_deref(), Some("contract fixture"));
    assert_eq!(Element::role(w), "window");
    assert_eq!(Element::process_id(w).unwrap(), app.child.id());
    assert_eq!(w.process_name().as_deref(), Some(app.kit.process_name()));

    let btn = app.find("button", "btn1");
    assert_eq!(btn.automation_id().as_deref(), Some("btn1"));
    assert_eq!(btn.class_name(), app.kit.class_of_named_control("Button"));
    assert_eq!(btn.help_text().as_deref(), Some("btn1 help"));
    assert_eq!(Element::text(&btn).unwrap(), "btn1");
    assert!(Element::is_enabled(&btn).unwrap());
    assert!(Element::is_visible(&btn).unwrap());
    assert!(!Element::is_enabled(&app.find("button", "btnOff")).unwrap());
    assert_eq!(btn.toggle_state().unwrap(), None);
    assert_eq!(btn.is_selected().unwrap(), None);
    assert_eq!(btn.selection_text().unwrap(), None);

    let (wx, wy, ww, wh) = Element::bounds(w).unwrap();
    let (x, y, bw, bh) = Element::bounds(&btn).unwrap();
    assert!(bw > 0 && bh > 0);
    assert!(x >= wx && y >= wy && x + bw <= wx + ww && y + bh <= wy + wh);

    assert_eq!(app.find("check box", "cbOn").toggle_state().unwrap(), Some(ToggleValue::On));
    assert_eq!(app.find("check box", "cbOff").toggle_state().unwrap(), Some(ToggleValue::Off));
    assert_eq!(
        app.find("check box", "cbMixed").toggle_state().unwrap(),
        Some(ToggleValue::Indeterminate)
    );

    // A toggle button is a "button" that has a toggle state.
    assert_eq!(app.find("button", "tgl").toggle_state().unwrap(), Some(ToggleValue::Off));
    assert_eq!(app.find("radio button", "radio1").is_selected().unwrap(), Some(true));
    assert_eq!(app.find("radio button", "radio2").is_selected().unwrap(), Some(false));

    assert_eq!(Element::text(&app.find("edit", "tb1")).unwrap(), "abc");
    app.expect_combo_value(&app.find("combo box", "combo1"), "green");

    app.find("tab", "tabs1");
    assert_eq!(app.find("tab item", "Tab A").is_selected().unwrap(), Some(true));
    assert_eq!(app.find("tab item", "Tab B").is_selected().unwrap(), Some(false));
    app.find("text", "content A");

    let rows: Vec<_> = descendants(&app.find("data grid", "grid1"))
        .into_iter()
        .filter(|e| e.role() == "data item")
        .collect();
    let selected: Vec<_> = rows.iter().map(|r| r.is_selected().unwrap()).collect();
    if app.kit.reports_selected_row() {
        assert_eq!(selected, [Some(false), Some(true), Some(false)]);
    } else {
        assert_eq!(selected, [None; 3]);
    }
    assert!(descendants(&rows[1]).iter().any(|c| Element::text(c).unwrap() == "beta"));

    app.find("tree", "tree1");
    app.tree_item("Leaf 1");
    assert!(!descendants(w).iter().any(|e| e.name().as_deref() == Some("Leaf 2")));

    // Children's names only, without the element's own.
    let inner = Element::inner_text(&app.find("list", "list1")).unwrap();
    assert!(inner.starts_with("Item 1\nItem 2\n"), "{inner}");
}

fn navigates_to_parent(kit: Kit) {
    let app = App::start(kit);
    let btn = app.find("button", "btn1");
    assert!(btn.has_parent());
    assert!(app.window.has_parent());
    let mut cur = btn;
    while cur.hwnd() != app.window.hwnd() {
        cur = Element::parent(&cur).expect("reached the root without passing the window");
    }
}

fn sees_changes_made_by_the_app(kit: Kit) {
    let app = App::start(kit);
    let (btn, tb) = (app.find("button", "btnLater"), app.find("edit", "tbLater"));
    app.expect_log("timer");
    eventually("btnLater enabled", || Element::is_enabled(&btn).unwrap());
    eventually("tbLater updated", || Element::text(&tb).unwrap() == "after");
    app.find("button", "btnTitle").invoke().unwrap();
    app.expect_log("title");
    eventually("new title", || Element::name(&app.window).as_deref() == Some("contract fixture 2"));
}

fn mouse(kit: Kit) {
    let app = App::start(kit);
    Element::activate_window(&app.window).unwrap();
    let btn = app.find("button", "btn1");

    Element::hover(&btn).unwrap();
    app.expect_log("hover btn1");
    Element::click(&btn).unwrap();
    app.expect_log("click btn1");
    // Coordinates are percentages of the bounding box.
    btn.click_at(10.0, 50.0, ClickType::Right).unwrap();
    app.expect_log("mouse btn1 Right x1 left-half");
    btn.click_at(90.0, 50.0, ClickType::Middle).unwrap();
    app.expect_log("mouse btn1 Middle x1 right-half");
    btn.click_at(10.0, 50.0, ClickType::Double).unwrap();
    app.expect_log("mouse btn1 Left x2 left-half");
    btn.click_at(90.0, 50.0, ClickType::Triple).unwrap();
    app.expect_log("mouse btn1 Left x3 right-half");
}

fn double_click(kit: Kit) {
    let app = App::start(kit);
    Element::activate_window(&app.window).unwrap();
    app.find("button", "btn1").double_click().unwrap();
    // The centre may round to either half.
    let log = || std::fs::read_to_string(&app.log).unwrap();
    eventually("double click logged", || log().contains("mouse btn1 Left x2 "));
}

fn keyboard(kit: Kit) {
    let app = App::start(kit);
    Element::activate_window(&app.window).unwrap();
    let tb = app.find("edit", "tb1");
    Element::focus(&tb).unwrap();
    app.expect_log("focus tb1");
    tb.press_key("{end}").unwrap();
    tb.type_text("def").unwrap();
    app.expect_log("text tb1=abcdef");
    // Non-Latin text, and `{}` is `press_key` syntax: must arrive literally.
    tb.type_text("\u{044f}{x}").unwrap();
    app.expect_log("text tb1=abcdef\u{044f}{x}");
    eventually("typed text readable", || Element::text(&tb).unwrap() == "abcdef\u{044f}{x}");
}

fn keyboard_shortcut(kit: Kit) {
    let app = App::start(kit);
    Element::activate_window(&app.window).unwrap();
    let tb = app.find("edit", "tb1");
    Element::focus(&tb).unwrap();
    app.expect_log("focus tb1");
    tb.press_key("ctrl+a").unwrap();
    tb.press_key("{delete}").unwrap();
    app.expect_log("text tb1=");
}

fn control_patterns(kit: Kit) {
    let app = App::start(kit);

    app.find("button", "btn1").invoke().unwrap();
    app.expect_log("click btn1");

    let tb = app.find("edit", "tb1");
    tb.set_value("hello").unwrap();
    app.expect_log("text tb1=hello");
    eventually("value readable", || Element::text(&tb).unwrap() == "hello");
    tb.set_value("\u{41f}\u{443}\u{442}\u{44c} 1").unwrap();
    app.expect_log("text tb1=\u{41f}\u{443}\u{442}\u{44c} 1");
    tb.set_value("").unwrap();
    app.expect_log("text tb1=");
    eventually("empty value readable", || Element::text(&tb).unwrap().is_empty());

    let cb = app.find("check box", "cbOn");
    cb.toggle().unwrap();
    app.expect_log("toggle cbOn=False");
    eventually("cbOn off", || cb.toggle_state().unwrap() == Some(ToggleValue::Off));

    let tgl = app.find("button", "tgl");
    tgl.toggle().unwrap();
    app.expect_log("toggle tgl=True");
    eventually("tgl on", || tgl.toggle_state().unwrap() == Some(ToggleValue::On));

    let radio = app.find("radio button", "radio2");
    radio.invoke().unwrap();
    app.expect_log("toggle radio2=True");
    eventually("radio2 selected", || radio.is_selected().unwrap() == Some(true));
    eventually("radio1 deselected", || {
        app.find("radio button", "radio1").is_selected().unwrap() == Some(false)
    });

    app.find(app.kit.hyperlink_role(), "link1").invoke().unwrap();
    app.expect_log("click link1");

    let combo = app.find("combo box", "combo1");
    combo.select_item("red").unwrap();
    app.expect_log("combo red");
    combo.select_item("~blu").unwrap();
    app.expect_log("combo blue");
    app.expect_combo_value(&combo, "blue");

    let tab = app.find("tab item", "Tab B");
    tab.invoke().unwrap();
    app.expect_log("tab Tab B");
    eventually("Tab B selected", || tab.is_selected().unwrap() == Some(true));
    app.find("text", "content B");

    if !app.kit.has_menu_and_tree_patterns() {
        assert!(app.tree_item("Node 2").expand_collapse(true).is_err());
        return;
    }
    app.tree_item("Node 2").expand_collapse(true).unwrap();
    app.expect_log("expand Node 2");
    app.tree_item("Leaf 2");
    app.tree_item("Node 1").expand_collapse(false).unwrap();
    app.expect_log("collapse Node 1");
}

fn combo_box(kit: Kit) {
    let app = App::start(kit);
    let combo = app.find("combo box", "combo1");
    combo.expand_collapse(true).unwrap();
    app.expect_log("combo opened");
    app.find("list item", "red");
    combo.expand_collapse(false).unwrap();
    app.expect_log("combo closed");

    // Picking an item by typing the start of its name.
    Element::activate_window(&app.window).unwrap();
    Element::focus(&combo).unwrap();
    combo.type_text("blue").unwrap();
    app.expect_log("combo blue");
    app.expect_combo_value(&combo, "blue");

    let editable = app.find("combo box", "combo2");
    let field = descendants(&editable)
        .into_iter()
        .find(|e| e.role() == "edit")
        .expect("no text field in the editable combo box");
    field.set_value("150").unwrap();
    app.expect_log("text combo2=150");
    eventually("field text", || Element::text(&field).unwrap() == "150");
    // Avalonia 11 shows typed text only in the inner field.
    let combo_text = if app.kit.reports_typed_combo_text() { "150" } else { "" };
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(Element::text(&editable).unwrap(), combo_text);
}

fn menu(kit: Kit) {
    let app = App::start(kit);
    let file = app.find("menu item", "menuFile");
    if app.kit.has_menu_and_tree_patterns() {
        file.expand_collapse(true).unwrap();
        app.find("menu item", "menuOpen").invoke().unwrap();
    } else {
        assert!(file.expand_collapse(true).is_err() && file.invoke().is_err());
        Element::activate_window(&app.window).unwrap();
        Element::click(&file).unwrap();
        Element::click(&app.find("menu item", "menuOpen")).unwrap();
    }
    app.expect_log("menu menuOpen");
}

fn clicks_item_in_popup(kit: Kit) {
    let app = App::start(kit);
    Element::activate_window(&app.window).unwrap();
    let tb = app.find("edit", "tbAuto");
    Element::focus(&tb).unwrap();
    tb.type_text("s").unwrap();
    // A WPF popup is a window of its own, so look from the desktop down.
    let item = poll(Duration::from_secs(3), || {
        app.top_level_windows()
            .iter()
            .flat_map(descendants)
            .find(|e| e.role() == "list item" && e.name().as_deref() == Some("suggest two"))
    })
    .expect("popup item not found from the desktop");
    Element::click(&item).unwrap();
    app.expect_log("popup suggest two");
}

fn owned_windows(kit: Kit) {
    let app = App::start(kit);
    // Owned windows are descendants of the owner.
    let dialog = app.kit.dialog_role();
    for (button, role, title) in
        [("btnChild", "window", "child window"), ("btnModal", dialog, "child dialog")]
    {
        app.find("button", button).invoke().unwrap();
        let child = app.find(role, title);
        let done = descendants(&child)
            .into_iter()
            .find(|e| e.role() == "button" && e.name().as_deref() == Some("done"))
            .expect("no button in the owned window");
        done.invoke().unwrap();
        eventually("owned window handle is stale", || !child.has_parent());
    }
    app.expect_log_sequence(&["click done", "click done", "modal closed"]);
}

fn hotkey_in_second_top_level_window(kit: Kit) {
    let app = App::start(kit);
    app.find("button", "btnTopLevel").invoke().unwrap();
    let second = app.find_top_level("window", "top-level window");
    assert_ne!(second.hwnd(), app.window.hwnd());
    Element::activate_window(&second).unwrap();
    second.press_key("{ctrl}{shift}{enter}").unwrap();
    app.expect_log("hotkey ctrl+shift+enter");
}

/// WPF only: Avalonia cannot open a modal window without an owner.
#[test]
#[cfg(target_os = "windows")]
fn modal_without_owner_is_top_level_dialog() {
    let app = App::start(Kit::Wpf);
    app.find("button", "btnLogin").invoke().unwrap();
    let login = app.find_top_level("dialog", "login dialog");
    assert_ne!(login.hwnd(), app.window.hwnd());
}

fn unsupported_patterns_are_errors(kit: Kit) {
    let app = App::start(kit);
    let (btn, label) = (app.find("button", "btn1"), app.find("text", "cell red"));
    assert!(btn.toggle().is_err());
    assert!(btn.set_value("x").is_err());
    assert!(btn.expand_collapse(true).is_err());
    assert!(btn.select_item("x").is_err());
    assert!(label.invoke().is_err());
    assert!(app.find("combo box", "combo1").select_item("no such item").is_err());
}

fn scrolls_into_view(kit: Kit) {
    let app = App::start(kit);
    let item = app.find("list item", "Item 40");
    assert!(!Element::is_visible(&item).unwrap());
    item.scroll_into_view().unwrap();
    app.expect_log("Item 40 in viewport");
    eventually("Item 40 visible", || Element::is_visible(&item).unwrap());
}

#[test]
#[cfg(target_os = "windows")]
fn message_box() {
    let app = App::start(Kit::Wpf);
    app.find("button", "btnMessageBox").invoke().unwrap();
    let dialog = app.find("dialog", "message box");
    assert_eq!(dialog.class_name().as_deref(), Some("#32770"));
    // The button caption is localized.
    let ok = descendants(&dialog)
        .into_iter()
        .find(|e| e.role() == "button" && e.automation_id().as_deref() == Some("2"))
        .expect("no OK button");
    ok.invoke().unwrap();
    app.expect_log("message box closed");
    eventually("dialog handle is stale", || !dialog.has_parent());
}

fn window_state_and_foreground(kit: Kit) {
    let app = App::start(kit);
    let w = &app.window;
    // The engine tells windows apart by hwnd, so it must be present and unique.
    let hwnd = w.hwnd().expect("window without hwnd");
    let same = app.desktop.application_windows().unwrap();
    assert_eq!(same.iter().filter(|x| x.hwnd() == Some(hwnd)).count(), 1);

    w.maximize_window().unwrap();
    app.expect_log("state Maximized");
    Element::minimize_window(w).unwrap();
    app.expect_log("state Minimized");
    eventually("lost foreground", || app.desktop.foreground_hwnd() != Some(hwnd));

    Element::activate_window(w).unwrap();
    app.expect_log_sequence(&["state Minimized", "activated"]);
    eventually("in foreground", || app.desktop.foreground_hwnd() == Some(hwnd));
    assert_eq!(app.desktop.foreground_window().and_then(|f| f.hwnd()), Some(hwnd));
    assert!(app.desktop.hwnd_z_order().contains(&hwnd));
}

fn captures_screen_region(kit: Kit) {
    let app = App::start(kit);
    Element::activate_window(&app.window).unwrap();
    let cell = |name| Element::bounds(&app.find("text", name)).unwrap();
    let (red, yellow) = (cell("cell red"), cell("cell yellow"));
    // Where the four cells meet, relative to the picture.
    let (mid_x, mid_y) = (yellow.0 - red.0, yellow.1 - red.1);
    let (w, h) = (mid_x * 2, mid_y * 2);

    // Both sides of every border: a picture off by one pixel, flipped or skewed fails.
    let wrong_pixels = || {
        let picture = app.capture((red.0, red.1, w, h));
        assert_eq!(picture.dimensions(), (w as u32, h as u32));
        let mut wrong = vec![];
        for (y, bottom) in [(0, false), (mid_y - 1, false), (mid_y, true), (h - 2, true)] {
            for (x, right) in [(0, false), (mid_x - 1, false), (mid_x, true), (w - 2, true)] {
                let expected = match (bottom, right) {
                    (false, false) => [255, 0, 0],
                    (false, true) => [0, 255, 0],
                    (true, false) => [0, 0, 255],
                    (true, true) => [255, 255, 0],
                };
                let actual = picture.get_pixel(x as u32, y as u32).0;
                if actual != expected {
                    wrong.push(format!("{x},{y}: {actual:?} instead of {expected:?}"));
                }
            }
        }
        wrong
    };
    poll(Duration::from_secs(2), || wrong_pixels().is_empty().then_some(()))
        .unwrap_or_else(|| panic!("wrong pixels: {:#?}", wrong_pixels()));

    assert!(app.desktop.capture_region(red.0, red.1, 0, 10).is_err());
}

fn bounds_are_exact(kit: Kit) {
    let app = App::start(kit);
    let cell = |name| Element::bounds(&app.find("text", name)).unwrap();
    let (red, yellow) = (cell("cell red"), cell("cell yellow"));
    assert_eq!((red.0 + red.2, red.1 + red.3), (yellow.0, yellow.1), "the cells touch");
}

/// A drop-down is a window of its own, it must be in the picture like anything on the screen.
fn captures_popup(kit: Kit) {
    let app = App::start(kit);
    Element::activate_window(&app.window).unwrap();
    let combo = app.find("combo box", "combo1");
    let is_magenta = |item: (i32, i32, i32, i32)| {
        // Right of the text, away from the border.
        app.capture(item).get_pixel(item.2 as u32 - 8, item.3 as u32 / 2).0 == [255, 0, 255]
    };
    combo.expand_collapse(true).unwrap();
    app.expect_log("combo opened");
    // The item moves while the drop-down is opening.
    let item = poll(Duration::from_secs(2), || {
        let item = Element::bounds(&app.find("list item", "red")).unwrap();
        is_magenta(item).then_some(item)
    })
    .expect("open drop-down is not in the picture");
    combo.expand_collapse(false).unwrap();
    app.expect_log("combo closed");
    eventually("closed drop-down gone from the picture", || !is_magenta(item));
}

fn closed_window_goes_stale(kit: Kit) {
    let mut app = App::start(kit);
    let btn = app.find("button", "btn1");
    Element::close(&app.window).unwrap();
    app.expect_log("closed");
    app.child.wait().unwrap();
    assert!(window_of(&app.desktop, app.child.id()).is_none());
    assert_eq!(Element::name(&btn), None);
    assert!(!btn.has_parent());
    // UIA reports an empty list for a moment before it starts failing.
    eventually("children of a stale handle fail", || Element::children(&btn).is_err());
    assert!(Element::bounds(&btn).is_err());
    assert!(btn.invoke().is_err());
}

fn opens_application(kit: Kit) {
    let _lock = DESKTOP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    automata_tools::init();
    let desktop = Desktop::new();
    let pid = desktop.open_application(kit.exe().to_str().unwrap()).unwrap();
    // The system is the witness here: the app writes no log when started without arguments.
    let started = is_running(pid, kit);
    let window = poll(Duration::from_secs(10), || window_of(&desktop, pid));
    let closed = window.as_ref().is_some_and(|w| {
        let _ = Element::close(w);
        poll(Duration::from_secs(5), || (!is_running(pid, kit)).then_some(())).is_some()
    });
    if !closed {
        kill(pid);
    }
    assert!(started, "returned pid is not the launched process");
    assert!(window.is_some(), "no window for the launched pid");
    assert!(closed, "close() did not end the app");
    assert!(desktop.open_application("/no/such/app.exe").is_err());
}

#[cfg(target_os = "windows")]
fn is_running(pid: u32, kit: Kit) -> bool {
    // `tasklist` cuts long names.
    let out = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}")]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&kit.process_name()[..20])
}

#[cfg(target_os = "linux")]
fn is_running(pid: u32, kit: Kit) -> bool {
    std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| exe.ends_with(kit.process_name()))
}

fn kill(pid: u32) {
    let pid = pid.to_string();
    let _ = if cfg!(windows) {
        Command::new("taskkill").args(["/F", "/PID", &pid]).status()
    } else {
        Command::new("kill").arg(&pid).status()
    };
}

// ── Command-line programs ─────────────────────────────────────────────────────

/// Run to the end; returns whether it succeeded, stdout and stderr.
fn run(exe: &str, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(exe).args(args).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
    (out.status.success(), text(out.stdout), text(out.stderr))
}

fn list_windows_program(kit: Kit) {
    let app = App::start(kit);
    let (ok, out, err) = run(env!("CARGO_BIN_EXE_list-windows"), &[]);
    assert!(ok, "{err}");
    let hwnd = format!("  hwnd    : {:#x}\n", app.window.hwnd().unwrap());
    let block = out.split("--- Window #").find(|b| b.contains(&hwnd)).expect("window not listed");
    let (x, y, w, h) = Element::bounds(&app.window).unwrap();
    for line in [
        format!("  process : {} (pid {})\n", kit.process_name(), app.child.id()),
        "  title   : contract fixture\n".into(),
        "  type    : window\n".into(),
        format!("  bounds  : x={x} y={y} w={w} h={h}\n"),
    ] {
        assert!(block.contains(&line), "no {line:?} in:\n{block}");
    }
}

fn list_windows_program_shows_owned_windows(kit: Kit) {
    let app = App::start(kit);
    app.find("button", "btnChild").invoke().unwrap();
    app.find("window", "child window");
    app.find("button", "btnModal").invoke().unwrap();
    app.find(kit.dialog_role(), "child dialog");

    let (ok, out, err) = run(env!("CARGO_BIN_EXE_list-windows"), &[]);
    assert!(ok, "{err}");
    let main = out.find("\n  title   : contract fixture\n").expect("no main window");
    for title in ["child window", "child dialog"] {
        // Indented: listed under its owner.
        let owned = out.find(&format!("\n      title   : {title}\n"));
        assert!(owned.is_some_and(|at| at > main), "no {title} under the main window:\n{out}");
    }
}

fn element_tree_program(kit: Kit) {
    const EXE: &str = env!("CARGO_BIN_EXE_element-tree");
    let app = App::start(kit);

    // The whole window as YAML.
    let hwnd = format!("{:#x}", app.window.hwnd().unwrap());
    let (ok, out, err) = run(EXE, &["--hwnd", &hwnd]);
    assert!(ok, "{err}");
    let tree: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
    assert_eq!((&tree["role"], &tree["name"]), (&"window".into(), &"contract fixture".into()));
    let node = |id: &str| find_node(&tree, id).unwrap_or_else(|| panic!("no {id} in:\n{out}"));
    assert_eq!(node("btn1")["role"], "button");
    assert_eq!(node("tb1")["text"], "abc");
    assert_eq!(node("cbOn")["toggle_state"], true);
    assert_eq!(node("cbMixed")["toggle_state"], "indeterminate");
    let (x, y, w, h) = Element::bounds(&app.find("button", "btn1")).unwrap();
    let rect = ["x", "y", "width", "height"].map(|k| node("btn1")[k].as_i64().unwrap() as i32);
    assert_eq!(rect, [x, y, w, h]);

    // Only what matches a selector, as `[role=..][name=..]..` lines.
    let select = |args: &[&str]| run(EXE, &[&["--process", kit.process_name()], args].concat());
    let (ok, out, err) = select(&["--selector", ">> [role=button][name~=tn1]"]);
    assert!(ok, "{err}");
    let class = kit.class_of_named_control("Button").map_or(String::new(), |c| format!("[class={c}]"));
    let line = format!("[role=button][name=\"btn1\"][id=btn1]{class} rect=({x},{y},{w},{h})\n");
    assert_eq!(out, line);

    // Children are indented.
    let (_, out, _) = select(&["--selector", ">> [id=tabs1]", "--depth", "1"]);
    assert!(out.starts_with("[role=tab]"), "{out}");
    assert!(out.contains("\n  [role=tab item][name=\"Tab A\"]"), "{out}");

    let (ok, out, err) = select(&["--selector", ">> [name=nothing]"]);
    assert!(!ok && out.is_empty() && err.contains("(no matches)"), "{out}{err}");
    let (ok, _, err) = run(EXE, &["--process", "no.such.process"]);
    assert!(!ok && err.contains("No windows found"), "{err}");
}

fn find_node<'a>(node: &'a serde_yaml::Value, id: &str) -> Option<&'a serde_yaml::Value> {
    if node["id"] == id {
        return Some(node);
    }
    node["children"].as_sequence()?.iter().find_map(|c| find_node(c, id))
}

/// Without a terminal it reports progress as JSON lines, as when run by the test stand.
fn ui_workflow_program(kit: Kit) {
    let app = App::start(kit);
    let dir = std::env::temp_dir().join(format!("automata-workflow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let dir_arg = dir.to_str().unwrap();
    let log = dir.join("run.log");
    let workflow = |extra: &[&str]| {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/workflow.yml");
        let common = [
            script, "--create-goldens", "--log-path", log.to_str().unwrap(),
            "--", "--process", kit.process_name(), "--text", "from yml", "--dir", dir_arg,
        ];
        let (ok, out, err) = run(env!("CARGO_BIN_EXE_ui-workflow"), &[&common, extra].concat());
        let events: Vec<serde_json::Value> = out
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}\n{err}")))
            .collect();
        let names: Vec<_> = events
            .iter()
            .map(|e| format!("{} {}", e["type"].as_str().unwrap(), e["phase"].as_str().unwrap_or("")))
            .collect();
        (ok, names, out)
    };

    let (ok, events, out) = workflow(&[]);
    assert!(ok, "{out}");
    assert_eq!(
        events,
        [
            "PhaseStarted fill", "PhaseCompleted fill", "PhaseSkipped skipped",
            "PhaseStarted click", "PhaseCompleted click", "Completed ",
        ]
    );
    app.expect_log_sequence(&["text tb1=from yml", "toggle cbOff=True", "combo blue", "click btn1"]);
    let run_log = std::fs::read_to_string(&log).unwrap();
    assert!(run_log.contains("outputs: ") && run_log.contains("from yml"), "{run_log}");
    let golden = image::open(dir.join("golden.png")).unwrap().to_rgb8();
    assert_eq!(golden.get_pixel(golden.width() - 4, golden.height() - 4).0, [255, 0, 0]);

    let (ok, events, out) = workflow(&["--button", "nothing"]);
    assert!(!ok, "{out}");
    assert_eq!(events.last().unwrap(), "Failed ", "{out}");
    assert!(events.contains(&"PhaseFailed click".into()), "{out}");

    std::fs::remove_dir_all(&dir).unwrap();
}
