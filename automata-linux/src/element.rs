//! `ui_automata::Element` over an AT-SPI object.

use std::cell::Cell;
use std::thread::sleep;
use std::time::Duration;

use ui_automata::{AutomataError, ClickType, Element, ToggleValue};

use crate::atspi::{self, Object, state};
use crate::{Result, keyboard, platform, x11};

#[derive(Clone)]
pub struct UIElement {
    object: Object,
    /// Never changes; asked for more often than anything else.
    role: Cell<Option<u32>>,
}

impl From<Object> for UIElement {
    fn from(object: Object) -> Self {
        UIElement { object, role: Cell::new(None) }
    }
}

/// `AtspiRole` numbers to the role names of the Windows backend.
fn role_name(role: u32) -> &'static str {
    match role {
        2 | 16 => "dialog",            // alert, dialog
        5 => "calendar",
        7 => "check box",
        8 | 35 | 45 => "menu item",    // check menu item, menu item, radio menu item
        10 | 47 | 57 | 58 => "header item",
        11 => "combo box",
        PANEL | 87 | 99 => "group",    // form, grouping
        23 | 69 => "window",           // frame, window
        26 | 27 => "image",            // icon, image
        29 | 116 => "text",            // label, static
        31 | 98 => "list",             // list, list box
        32 => "list item",
        33 | 41 => "menu",             // menu, popup menu
        34 => "menu bar",
        37 => "tab item",
        38 => "tab",
        40 | 61 | 79 => "edit",        // password text, text, entry
        42 => "progress bar",
        43 | 62 | 129 => "button",     // button, toggle button, menu button
        44 => "radio button",
        48 => "scroll bar",
        SCROLL_PANE => "pane",
        50 => "separator",
        51 => "slider",
        52 => "spinner",
        54 => "status bar",
        55 => "table",
        56 | 90 => "data item",        // table cell, table row
        63 => "tool bar",
        64 => "tool tip",
        65 => "tree",
        66 => "data grid",             // tree table
        71 => "header",
        82 | 94 | 95 => "document",    // document frame, text, web
        88 => "hyperlink",
        91 => "tree item",
        104 => "title bar",
        _ => "custom",
    }
}

const PANEL: u32 = 39;
const SCROLL_PANE: u32 = 49;
const APPLICATION: u32 = 75;

/// What Avalonia says about the name: it is the control's own, or just its type.
struct Name {
    name: Option<String>,
    class: Option<String>,
}

fn click_point((x, y, w, h): (i32, i32, i32, i32), x_pct: f64, y_pct: f64) -> (i32, i32) {
    ((x as f64 + w as f64 * x_pct / 100.0) as i32, (y as f64 + h as f64 * y_pct / 100.0) as i32)
}

impl UIElement {
    fn role_number(&self) -> Result<u32> {
        if let Some(role) = self.role.get() {
            return Ok(role);
        }
        let role = self.object.role()?;
        self.role.set(Some(role));
        Ok(role)
    }

    fn read_name(&self) -> Result<Name> {
        let name = Some(self.object.name()?).filter(|n| !n.is_empty());
        let attributes = self.object.attributes()?;
        let is_type_name = attributes.get("toolkit").is_some_and(|t| t == "Avalonia")
            && !attributes.contains_key("explicit-name");
        Ok(if is_type_name { Name { name: None, class: name } } else { Name { name, class: None } })
    }

    /// Layout containers and template parts. UIA hides them, AT-SPI does not.
    fn is_wrapper(&self) -> bool {
        matches!(self.role_number(), Ok(PANEL | SCROLL_PANE))
            && self.read_name().is_ok_and(|n| n.name.is_none())
    }

    /// Windows of an application, wherever they are in the hierarchy of owners.
    pub(crate) fn windows_of(application: &Object) -> Result<Vec<UIElement>> {
        Ok(application.children()?.into_iter().map(UIElement::from).collect())
    }

    fn application(&self) -> Result<Object> {
        let mut object = self.object.clone();
        while object.role()? != APPLICATION {
            object = object.parent()?;
        }
        Ok(object)
    }

    fn is_window(&self) -> bool {
        const ALERT: u32 = 2;
        const DIALOG: u32 = 16;
        const FRAME: u32 = 23;
        const WINDOW: u32 = 69;
        matches!(self.role_number(), Ok(ALERT | DIALOG | FRAME | WINDOW))
            && self.object.parent().and_then(|p| p.role()).is_ok_and(|role| role == APPLICATION)
    }

    fn window(&self) -> Result<u32> {
        self.hwnd().map(|w| w as u32).ok_or_else(|| AutomataError::Internal("not a window".into()))
    }

    /// The window that owns this one. On Windows such windows are children of the owner.
    pub(crate) fn owner(&self) -> Option<u32> {
        x11::owner(self.window().ok()?)
    }

    fn owned_windows(&self) -> Result<Vec<UIElement>> {
        let own = self.window()?;
        let mut windows = Self::windows_of(&self.application()?)?;
        windows.retain(|w| w.owner() == Some(own));
        Ok(windows)
    }

    fn has_state(&self, bit: u32) -> Result<bool> {
        Ok(self.object.states()?.has(bit))
    }

    /// Run the first of `wanted` actions the element has; `false` if it has none.
    fn act(&self, wanted: &[&str]) -> Result<bool> {
        let actions = self.object.actions()?;
        let Some(index) = wanted.iter().find_map(|w| actions.iter().position(|a| a == w)) else {
            return Ok(false);
        };
        if !self.object.do_action(index)? {
            return Err(platform(format!("action '{}' was refused", actions[index])));
        }
        Ok(true)
    }

    fn unsupported(&self, what: &str) -> AutomataError {
        AutomataError::Internal(format!(
            "{what}: element '{}' does not support it",
            self.name().unwrap_or_default()
        ))
    }

    fn click_with(&self, x_pct: f64, y_pct: f64, button: u8, times: u32) -> Result<()> {
        let (x, y) = click_point(self.bounds()?, x_pct, y_pct);
        let (expected, actual) = (self.process_id()?, x11::pid_at(x, y)?);
        if actual != Some(expected) {
            return Err(platform(format!(
                "click point ({x},{y}) is over process {actual:?}, expected {expected} - wrong window in foreground"
            )));
        }
        x11::click(x, y, button, times)
    }

    fn check_keyboard_target(&self) -> Result<()> {
        let expected = self.process_id()?;
        let actual = x11::active_window().and_then(x11::window_pid);
        if actual != Some(expected) {
            return Err(platform(format!(
                "foreground window is process {actual:?}, expected {expected} - refusing keyboard input"
            )));
        }
        Ok(())
    }

    fn descendant(&self, matches: &dyn Fn(&UIElement) -> bool) -> Option<UIElement> {
        self.children().ok()?.into_iter().find_map(|child| {
            if matches(&child) { Some(child) } else { child.descendant(matches) }
        })
    }
}

impl Element for UIElement {
    fn name(&self) -> Option<String> {
        self.read_name().ok()?.name
    }

    fn role(&self) -> String {
        self.role_number().map(role_name).unwrap_or_default().into()
    }

    fn text(&self) -> Result<String> {
        if self.object.has_interface("Text")? {
            return self.object.text();
        }
        Ok(self.read_name()?.name.unwrap_or_default())
    }

    fn inner_text(&self) -> Result<String> {
        let names: Vec<_> = self.children()?.iter().filter_map(Element::name).collect();
        Ok(names.join("\n"))
    }

    fn is_enabled(&self) -> Result<bool> {
        self.has_state(state::ENABLED)
    }

    fn is_visible(&self) -> Result<bool> {
        let states = self.object.states()?;
        Ok(states.has(state::VISIBLE) && states.has(state::SHOWING))
    }

    fn process_id(&self) -> Result<u32> {
        self.object.process_id()
    }

    fn process_name(&self) -> Option<String> {
        // Not `comm`: the kernel cuts it to 15 characters.
        let exe = std::fs::read_link(format!("/proc/{}/exe", self.process_id().ok()?)).ok()?;
        Some(exe.file_name()?.to_string_lossy().into_owned())
    }

    /// The X11 window id.
    fn hwnd(&self) -> Option<u64> {
        if !self.is_window() {
            return None;
        }
        let handle = self.object.attributes().ok()?.get("avalonia-window-handle").and_then(|h| h.parse().ok());
        handle.or_else(|| x11::find_window(self.process_id().ok()?, &self.name()?).map(u64::from))
    }

    fn automation_id(&self) -> Option<String> {
        self.object.accessible_id().ok().filter(|id| !id.is_empty())
    }

    /// Known only for Avalonia controls without a name of their own.
    fn class_name(&self) -> Option<String> {
        self.read_name().ok()?.class
    }

    fn help_text(&self) -> Option<String> {
        self.object.description().ok().filter(|d| !d.is_empty())
    }

    fn bounds(&self) -> Result<(i32, i32, i32, i32)> {
        self.object.extents()
    }

    fn children(&self) -> Result<Vec<Self>> {
        let mut children = if self.is_window() { self.owned_windows().unwrap_or_default() } else { vec![] };
        for object in self.object.children()? {
            let child = UIElement::from(object);
            if child.is_wrapper() {
                children.extend(child.children().unwrap_or_default());
            } else {
                children.push(child);
            }
        }
        Ok(children)
    }

    fn has_parent(&self) -> bool {
        self.object.parent().is_ok() && self.has_state(state::DEFUNCT).is_ok_and(|defunct| !defunct)
    }

    fn parent(&self) -> Option<Self> {
        if self.is_window() {
            let owner = u64::from(self.owner()?);
            let windows = Self::windows_of(&self.application().ok()?).ok()?;
            return windows.into_iter().find(|w| w.hwnd() == Some(owner));
        }
        let parent = UIElement::from(self.object.parent().ok()?);
        if parent.is_wrapper() { parent.parent() } else { Some(parent) }
    }

    fn click(&self) -> Result<()> {
        self.click_with(50.0, 50.0, x11::LEFT, 1)
    }

    fn double_click(&self) -> Result<()> {
        self.click_with(50.0, 50.0, x11::LEFT, 2)
    }

    fn hover(&self) -> Result<()> {
        let (x, y) = click_point(self.bounds()?, 50.0, 50.0);
        x11::move_mouse(x, y)
    }

    fn click_at(&self, x_pct: f64, y_pct: f64, kind: ClickType) -> Result<()> {
        let (button, times) = match kind {
            ClickType::Left => (x11::LEFT, 1),
            ClickType::Double => (x11::LEFT, 2),
            ClickType::Triple => (x11::LEFT, 3),
            ClickType::Right => (x11::RIGHT, 1),
            ClickType::Middle => (x11::MIDDLE, 1),
        };
        self.click_with(x_pct, y_pct, button, times)
    }

    fn type_text(&self, text: &str) -> Result<()> {
        self.check_keyboard_target()?;
        keyboard::type_text(text)
    }

    fn press_key(&self, key: &str) -> Result<()> {
        self.check_keyboard_target()?;
        keyboard::press_keys(key)
    }

    fn set_value(&self, value: &str) -> Result<()> {
        if !self.object.has_interface("EditableText")? {
            return Err(self.unsupported("SetValue"));
        }
        if self.object.set_text(value)? { Ok(()) } else { Err(platform("SetValue was refused")) }
    }

    fn focus(&self) -> Result<()> {
        if self.object.grab_focus()? { Ok(()) } else { Err(platform("focus was refused")) }
    }

    fn invoke(&self) -> Result<()> {
        if self.act(&["click", "press", "activate", "jump", "select"])? {
            return Ok(());
        }
        Err(self.unsupported("Invoke"))
    }

    fn toggle_state(&self) -> Result<Option<ToggleValue>> {
        let states = self.object.states()?;
        Ok(states.has(state::CHECKABLE).then(|| {
            if states.has(state::INDETERMINATE) {
                ToggleValue::Indeterminate
            } else {
                ToggleValue::from_bool(states.has(state::CHECKED))
            }
        }))
    }

    fn is_selected(&self) -> Result<Option<bool>> {
        let states = self.object.states()?;
        Ok(states.has(state::SELECTABLE).then(|| states.has(state::SELECTED)))
    }

    fn selection_text(&self) -> Result<Option<String>> {
        if !self.object.has_interface("Selection")? {
            return Ok(None);
        }
        let selected = self.object.selected_child().ok().and_then(|o| UIElement::from(o).name());
        // A closed Avalonia combo box has no items to point to, but shows the selected one.
        Ok(selected.or_else(|| {
            let text = (self.role() == "combo box").then(|| self.object.text().ok()).flatten();
            text.filter(|t| !t.is_empty())
        }))
    }

    fn select_item(&self, value: &str) -> Result<()> {
        let matches = |name: &str| match value.strip_prefix('~') {
            Some(part) => name.contains(part),
            None => name == value,
        };
        self.expand_collapse(true)?;
        let item = self.descendant(&|e| e.role() == "list item" && e.name().is_some_and(|n| matches(&n)));
        let result = match item {
            Some(item) if item.act(&["select"])? => Ok(()),
            Some(item) => Err(item.unsupported("Select")),
            None => Err(AutomataError::Internal(format!(
                "select_item: item '{value}' not found in '{}'",
                self.name().unwrap_or_default()
            ))),
        };
        let _ = self.expand_collapse(false);
        result
    }

    fn toggle(&self) -> Result<()> {
        if self.act(&["toggle"])? { Ok(()) } else { Err(self.unsupported("Toggle")) }
    }

    fn expand_collapse(&self, expand: bool) -> Result<()> {
        let states = self.object.states()?;
        if !states.has(state::EXPANDABLE) {
            return Err(self.unsupported("ExpandCollapse"));
        }
        if states.has(state::EXPANDED) == expand || self.act(&["expand or collapse"])? {
            return Ok(());
        }
        Err(self.unsupported("ExpandCollapse"))
    }

    /// Turn the mouse wheel over the container that hides the element.
    fn scroll_into_view(&self) -> Result<()> {
        let hidden_by = |container: (i32, i32, i32, i32)| -> Result<Option<u8>> {
            let ((_, y, _, h), (_, top, _, height)) = (self.bounds()?, container);
            Ok(if y < top {
                Some(x11::WHEEL_UP)
            } else if y + h > top + height {
                Some(x11::WHEEL_DOWN)
            } else {
                None
            })
        };
        let mut ancestor = self.parent();
        while let Some(container) = ancestor {
            let area = container.bounds()?;
            let (x, y) = click_point(area, 50.0, 50.0);
            let mut before = None;
            while let Some(wheel) = hidden_by(area)? {
                let position = self.bounds()?;
                if before == Some(position) {
                    return Err(AutomataError::Internal(format!(
                        "scroll_into_view: '{}' could not be scrolled into view",
                        self.name().unwrap_or_default()
                    )));
                }
                before = Some(position);
                x11::click(x, y, wheel, 1)?;
                sleep(Duration::from_millis(100));
            }
            ancestor = container.parent();
        }
        Ok(())
    }

    fn activate_window(&self) -> Result<()> {
        x11::activate(self.window()?)
    }

    fn minimize_window(&self) -> Result<()> {
        x11::minimize(self.window()?)
    }

    fn maximize_window(&self) -> Result<()> {
        x11::maximize(self.window()?)
    }

    fn close(&self) -> Result<()> {
        x11::close(self.window()?)
    }
}

/// All windows of all applications, owned ones included.
pub(crate) fn all_windows() -> Result<Vec<UIElement>> {
    let applications = atspi::applications()?;
    // An application that is closing or hung must not hide the others.
    let mut windows: Vec<_> =
        applications.iter().flat_map(|a| UIElement::windows_of(a).unwrap_or_default()).collect();
    windows.retain(|w| w.hwnd().is_some());
    Ok(windows)
}
