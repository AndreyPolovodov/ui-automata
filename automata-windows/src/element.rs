// Windows implementation of UIElement.
// Top-level module (element.rs); super:: resolves to the crate root.

use super::{
    Locator, Selector, UiError, check_click_point, check_keyboard_target, force_foreground,
    is_window_at,
};
use ui_automata::{SearchAttr, SearchPart};
use uiautomation::UIAutomation;
use uiautomation::core::UICondition;
use uiautomation::inputs::{Keyboard, Mouse};
use uiautomation::patterns::{
    UIExpandCollapsePattern, UIInvokePattern, UIItemContainerPattern, UISelectionItemPattern,
    UISelectionPattern, UITogglePattern, UIValuePattern, UIWindowPattern,
};
use uiautomation::types::{
    ControlType, Point, PropertyConditionFlags, ToggleState, TreeScope, UIProperty,
    WindowVisualState,
};
use uiautomation::variants::Variant;

fn map_err(e: impl std::fmt::Display) -> UiError {
    UiError::Platform(e.to_string())
}

fn uia_rect(r: &uiautomation::types::Rect) -> visioncortex::BoundingRect {
    let left = r.get_left();
    let top = r.get_top();
    visioncortex::BoundingRect {
        left,
        top,
        right: left + r.get_width(),
        bottom: top + r.get_height(),
    }
}

/// Pointer travel to a click target, ms: `defaults.mouse_move` of the running workflow.
static MOUSE_MOVE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn set_mouse_move(travel: std::time::Duration) {
    let ms = u64::try_from(travel.as_millis()).unwrap_or(u64::MAX);
    MOUSE_MOVE_MS.store(ms, std::sync::atomic::Ordering::Relaxed);
}

fn check_settled_pointer(
    target: Point,
    actual: Point,
    check_window: impl FnOnce(i32, i32) -> Result<(), String>,
) -> Result<(), String> {
    // Absolute mouse input can round to a neighbouring pixel.
    const TOLERANCE_PX: u32 = 2;
    let (x, y) = (actual.get_x(), actual.get_y());
    let (tx, ty) = (target.get_x(), target.get_y());
    if x.abs_diff(tx) > TOLERANCE_PX || y.abs_diff(ty) > TOLERANCE_PX {
        return Err(format!(
            "cursor at ({x},{y}), expected ({tx},{ty}) — refusing click"
        ));
    }
    // With auto_move disabled, the button press lands at the actual position.
    check_window(x, y)
}

/// Moves the pointer to `target` in `defaults.mouse_move`, checks the window under it again
/// and returns the mouse for the click. Hover keeps the library defaults: tooltips may need the travel.
fn mouse_at(target: Point, pid: u32) -> Result<Mouse, UiError> {
    /// Lets the application notice the pointer before the press that follows a fast move.
    const SETTLE: std::time::Duration = std::time::Duration::from_millis(30);
    let ms = MOUSE_MOVE_MS.load(std::sync::atomic::Ordering::Relaxed);
    let mouse = Mouse::new().move_time(ms);
    mouse.move_to(target).map_err(map_err)?;
    std::thread::sleep(SETTLE);
    let actual = Mouse::get_cursor_pos().map_err(map_err)?;
    check_settled_pointer(target, actual, |x, y| check_click_point(x, y, pid))
        .map_err(UiError::Platform)?;
    Ok(mouse.auto_move(false))
}

/// Moves the pointer with `move_to` until the element is still where the pointer was sent.
/// `point` is `None` while the element has no visible area.
///
/// A WPF drop-down list slides out for about 150 ms, and its items already answer:
/// a press at the point read first would land beside the item.
///
/// A busy program may report an item of a list that is not on the screen yet: the press would go
/// to the window below. `covered_by` names what is at the point instead of the element. Some
/// items never answer for their own point, so the wait is limited and the press follows.
fn follow<M>(
    mut point: impl FnMut() -> Result<Option<Point>, UiError>,
    mut move_to: impl FnMut(Point) -> Result<M, UiError>,
    mut covered_by: impl FnMut(Point) -> Option<String>,
) -> Result<(M, Point), UiError> {
    /// The pointer settles for 30 ms after each move, so this is at least 0.6 s.
    const ATTEMPTS: usize = 20;
    /// With the pointer settling and the pause, at least 2 s.
    const COVERED_LOOKS: usize = 34;
    const PAUSE: std::time::Duration = std::time::Duration::from_millis(30);
    /// Hover effects may resize the element by a pixel or two.
    const TOLERANCE_PX: u32 = 2;
    let (mut attempts, mut looks) = (0, 0);
    while attempts < ATTEMPTS {
        let Some(target) = point()? else {
            attempts += 1;
            std::thread::sleep(PAUSE);
            continue;
        };
        let moved = move_to(target)?;
        let stays = point()?.is_some_and(|now| {
            now.get_x().abs_diff(target.get_x()) <= TOLERANCE_PX
                && now.get_y().abs_diff(target.get_y()) <= TOLERANCE_PX
        });
        if !stays {
            attempts += 1;
            continue;
        }
        let Some(other) = covered_by(target) else {
            if looks > 0 {
                log::debug!("click: the element came under the pointer after {looks} looks");
            }
            return Ok((moved, target));
        };
        looks += 1;
        if looks == COVERED_LOOKS {
            log::debug!("click: pressing although {other} is under the pointer");
            return Ok((moved, target));
        }
        std::thread::sleep(PAUSE);
    }
    Err(UiError::Platform(
        "the element has no visible area or keeps moving — refusing click".into(),
    ))
}

/// Role of the elements of a control type. A window that is a dialog has its own: `dialog`.
fn role_of(ct: ControlType) -> String {
    let role = match ct {
        ControlType::AppBar => "app bar",
        ControlType::Button => "button",
        ControlType::Calendar => "calendar",
        ControlType::CheckBox => "check box",
        ControlType::ComboBox => "combo box",
        ControlType::Custom => "custom",
        ControlType::DataGrid => "data grid",
        ControlType::DataItem => "data item",
        ControlType::Document => "document",
        ControlType::Edit => "edit",
        ControlType::Group => "group",
        ControlType::Header => "header",
        ControlType::HeaderItem => "header item",
        ControlType::Hyperlink => "hyperlink",
        ControlType::Image => "image",
        ControlType::List => "list",
        ControlType::ListItem => "list item",
        ControlType::Menu => "menu",
        ControlType::MenuBar => "menu bar",
        ControlType::MenuItem => "menu item",
        ControlType::Pane => "pane",
        ControlType::ProgressBar => "progress bar",
        ControlType::RadioButton => "radio button",
        ControlType::ScrollBar => "scroll bar",
        ControlType::SemanticZoom => "semantic zoom",
        ControlType::Separator => "separator",
        ControlType::Slider => "slider",
        ControlType::Spinner => "spinner",
        ControlType::SplitButton => "split button",
        ControlType::StatusBar => "status bar",
        ControlType::Tab => "tab",
        ControlType::TabItem => "tab item",
        ControlType::Table => "table",
        ControlType::Text => "text",
        ControlType::Thumb => "thumb",
        ControlType::TitleBar => "title bar",
        ControlType::ToolBar => "tool bar",
        ControlType::ToolTip => "tool tip",
        ControlType::Tree => "tree",
        ControlType::TreeItem => "tree item",
        ControlType::Window => "window",
    };
    role.into()
}

/// Condition for the platform search. Leaves out what it cannot express;
/// `None` when nothing remains.
fn search_condition(auto: &UIAutomation, parts: &[SearchPart]) -> Option<UICondition> {
    let any_of = |part: &SearchPart| {
        let values = part.values.iter().map(|value| {
            let (property, value) = match part.attr {
                SearchAttr::Role if part.exact => (UIProperty::ControlType, control_type(value)?),
                SearchAttr::Role => return None,
                _ if value.is_empty() => return None,
                SearchAttr::Name => (UIProperty::Name, Variant::from(value.as_str())),
                SearchAttr::AutomationId => {
                    (UIProperty::AutomationId, Variant::from(value.as_str()))
                }
                SearchAttr::Class => (UIProperty::ClassName, Variant::from(value.as_str())),
                SearchAttr::Help => (UIProperty::HelpText, Variant::from(value.as_str())),
            };
            let flags = (!part.exact).then_some(PropertyConditionFlags::All);
            auto.create_property_condition(property, value, flags).ok()
        });
        let values: Option<Vec<_>> = values.collect();
        values?.into_iter().map(Some).reduce(|a, b| auto.create_or_condition(a?, b?).ok())?
    };
    let all = parts.iter().filter_map(any_of).map(Some);
    all.reduce(|a, b| auto.create_and_condition(a?, b?).ok())?
}

/// Control type with this role: the value for a condition.
fn control_type(role: &str) -> Option<Variant> {
    let role = if role == "dialog" { "window" } else { role };
    (ControlType::Button as i32..=ControlType::AppBar as i32)
        .find(|&id| ControlType::try_from(id).is_ok_and(|ct| role_of(ct) == role))
        .map(Variant::from)
}

/// Wraps a `uiautomation::UIElement` with a convenient automation API.
#[derive(Clone)]
pub struct UIElement {
    pub(crate) inner: uiautomation::UIElement,
}

impl UIElement {
    pub(crate) fn new(inner: uiautomation::UIElement) -> Self {
        Self { inner }
    }

    /// Moves the pointer to the point that `at` picks from the bounds of the element and returns
    /// the mouse for the click there. An element that is still moving is followed until it stops.
    fn mouse_over(
        &self,
        at: impl Fn((i32, i32, i32, i32)) -> Point,
    ) -> Result<(Mouse, Point), UiError> {
        let pid = self.process_id()?;
        follow(
            || {
                let bounds = self.bounds()?;
                Ok((bounds.2 > 0 && bounds.3 > 0).then(|| at(bounds)))
            },
            |target| {
                check_click_point(target.get_x(), target.get_y(), pid)
                    .map_err(UiError::Platform)?;
                mouse_at(target, pid)
            },
            |target| self.covered_by(target),
        )
    }

    /// What is at `point` instead of this element.
    ///
    /// An item of a list or a menu has to be there itself: the window of its list may be not on
    /// the screen yet. For the rest the window is enough: UIA may name a transparent neighbour
    /// that lets the press through, such as a layer over a WPF button.
    fn covered_by(&self, point: Point) -> Option<String> {
        use ui_automata::Element;
        if !matches!(Element::role(self).as_str(), "list item" | "menu item") {
            let mut own = Some(self.clone());
            while let Some(el) = own {
                if let Some(hwnd) = Element::hwnd(&el).filter(|&hwnd| hwnd != 0) {
                    let here = is_window_at(point.get_x(), point.get_y(), hwnd);
                    return (!here).then(|| "another window".into());
                }
                own = Element::parent(&el);
            }
            return None;
        }
        let found = UIAutomation::new_direct().and_then(|auto| auto.element_from_point(point));
        let top = match found {
            Ok(el) => UIElement::new(el),
            Err(e) => return Some(format!("unknown ({e})")),
        };
        let mut next = Some(top.clone());
        while let Some(el) = next {
            if el.is_same(self) {
                return None;
            }
            next = Element::parent(&el);
        }
        Some(format!("{} '{}'", Element::role(&top), top.name().unwrap_or_default()))
    }

    // ── Properties ───────────────────────────────────────────────────────

    pub fn name(&self) -> Option<String> {
        self.inner.get_name().ok().filter(|s| !s.is_empty())
    }

    pub fn name_or_empty(&self) -> String {
        self.inner.get_name().unwrap_or_default()
    }

    /// English role string (e.g. "button", "pane", "tool bar").
    pub fn role(&self) -> String {
        match self.inner.get_control_type() {
            Ok(ControlType::Window) if self.inner.is_dialog().unwrap_or(false) => "dialog".into(),
            Ok(ct) => role_of(ct),
            Err(_) => String::new(),
        }
    }

    pub fn id(&self) -> Option<String> {
        self.inner
            .get_automation_id()
            .ok()
            .filter(|s| !s.is_empty())
    }

    pub fn id_or_empty(&self) -> String {
        self.inner.get_automation_id().unwrap_or_default()
    }

    pub fn process_id(&self) -> Result<u32, UiError> {
        self.inner.get_process_id().map_err(map_err)
    }

    /// Bounding box as `(x, y, width, height)`.
    pub fn bounds(&self) -> Result<(i32, i32, i32, i32), UiError> {
        self.inner
            .get_bounding_rectangle()
            .map_err(map_err)
            .map(|r| (r.get_left(), r.get_top(), r.get_width(), r.get_height()))
    }

    pub fn is_enabled(&self) -> Result<bool, UiError> {
        self.inner.is_enabled().map_err(map_err)
    }

    pub fn is_visible(&self) -> Result<bool, UiError> {
        self.inner.is_offscreen().map_err(map_err).map(|off| !off)
    }

    /// Lowercase control type string (e.g. "dialog", "property grid").
    pub fn control_type(&self) -> Result<String, UiError> {
        self.inner
            .get_localized_control_type()
            .map(|s| s.to_lowercase())
            .map_err(map_err)
    }

    /// The element's own name/label text.
    pub fn text(&self) -> Result<String, UiError> {
        text_of(&self.inner).map_err(Into::into)
    }

    /// Direct children's names joined by newlines, excluding the element's own name.
    pub fn inner_text(&self) -> Result<String, UiError> {
        let mut parts = Vec::new();
        for child in self.children()? {
            let child_name = child.inner.get_name().unwrap_or_default();
            if !child_name.is_empty() {
                parts.push(child_name);
            }
        }
        Ok(parts.join("\n"))
    }

    // ── Navigation ───────────────────────────────────────────────────────

    pub fn children(&self) -> Result<Vec<UIElement>, UiError> {
        let auto = UIAutomation::new_direct().map_err(map_err)?;
        let cond = auto.create_true_condition().map_err(map_err)?;
        self.inner
            .find_all(TreeScope::Children, &cond)
            .map_err(map_err)
            .map(|v| v.into_iter().map(UIElement::new).collect())
    }

    pub fn parent(&self) -> Result<Option<UIElement>, UiError> {
        let auto = UIAutomation::new_direct().map_err(map_err)?;
        let walker = auto.get_raw_view_walker().map_err(map_err)?;
        match walker.get_parent(&self.inner) {
            Ok(p) => Ok(Some(UIElement::new(p))),
            Err(_) => Ok(None), // at root or no parent
        }
    }

    // ── Focus ────────────────────────────────────────────────────────────

    pub fn focus(&self) -> Result<(), UiError> {
        self.inner.set_focus().map_err(map_err)
    }

    // ── Window management ────────────────────────────────────────────────

    /// Bring the window to the foreground, restoring it if minimized.
    pub fn activate_window(&self) -> Result<(), UiError> {
        let handle = self.inner.get_native_window_handle().map_err(map_err)?;
        force_foreground(handle.into()).map_err(|e| UiError::Platform(e))
    }

    pub fn minimize_window(&self) -> Result<(), UiError> {
        let wp = self
            .inner
            .get_pattern::<UIWindowPattern>()
            .map_err(|_| UiError::Internal("No WindowPattern".into()))?;
        wp.set_window_visual_state(WindowVisualState::Minimized)
            .map_err(map_err)
    }

    pub fn close(&self) -> Result<(), UiError> {
        let wp = self
            .inner
            .get_pattern::<UIWindowPattern>()
            .map_err(|_| UiError::Internal("No WindowPattern".into()))?;
        wp.close().map_err(map_err)
    }

    // ── Locator ──────────────────────────────────────────────────────────

    pub fn locator(&self, selector: Selector) -> Result<Locator, UiError> {
        Ok(Locator::new(self.clone(), selector))
    }
}

// ── ui_automata::Element impl ─────────────────────────────────────────────

impl ui_automata::Element for UIElement {
    fn name(&self) -> Option<String> {
        self.inner.get_name().ok().filter(|s| !s.is_empty())
    }

    fn role(&self) -> String {
        self.role()
    }

    fn text(&self) -> Result<String, ui_automata::AutomataError> {
        text_of(&self.inner).map_err(Into::into)
    }

    fn inner_text(&self) -> Result<String, ui_automata::AutomataError> {
        let mut parts = Vec::new();
        for child in self.children()? {
            let n = child.inner.get_name().unwrap_or_default();
            if !n.is_empty() {
                parts.push(n);
            }
        }
        Ok(parts.join("\n"))
    }

    fn is_enabled(&self) -> Result<bool, ui_automata::AutomataError> {
        self.inner.is_enabled().map_err(map_err).map_err(Into::into)
    }

    fn is_visible(&self) -> Result<bool, ui_automata::AutomataError> {
        self.inner
            .is_offscreen()
            .map_err(map_err)
            .map(|off| !off)
            .map_err(Into::into)
    }

    fn process_id(&self) -> Result<u32, ui_automata::AutomataError> {
        self.inner
            .get_process_id()
            .map_err(map_err)
            .map_err(Into::into)
    }

    fn process_name(&self) -> Option<String> {
        let pid = self.inner.get_process_id().ok()?;
        crate::get_process_name(pid as i32).ok()
    }

    fn bounds(&self) -> Result<(i32, i32, i32, i32), ui_automata::AutomataError> {
        self.inner
            .get_bounding_rectangle()
            .map_err(map_err)
            .map_err(Into::into)
            .map(|r| (r.get_left(), r.get_top(), r.get_width(), r.get_height()))
    }

    fn children(&self) -> Result<Vec<Self>, ui_automata::AutomataError> {
        let auto = UIAutomation::new_direct()
            .map_err(map_err)
            .map_err(Into::<ui_automata::AutomataError>::into)?;
        let cond = auto
            .create_true_condition()
            .map_err(map_err)
            .map_err(Into::<ui_automata::AutomataError>::into)?;
        self.inner
            .find_all(TreeScope::Children, &cond)
            .map_err(map_err)
            .map_err(Into::into)
            .map(|v| v.into_iter().map(UIElement::new).collect())
    }

    fn has_parent(&self) -> bool {
        let Ok(auto) = UIAutomation::new_direct() else {
            return false;
        };
        let Ok(walker) = auto.get_raw_view_walker() else {
            return false;
        };
        walker.get_parent(&self.inner).is_ok()
    }

    fn parent(&self) -> Option<Self> {
        let auto = UIAutomation::new_direct().ok()?;
        let walker = auto.get_raw_view_walker().ok()?;
        walker.get_parent(&self.inner).ok().map(UIElement::new)
    }

    fn is_same(&self, other: &Self) -> bool {
        match (self.inner.get_runtime_id(), other.inner.get_runtime_id()) {
            (Ok(a), Ok(b)) => !a.is_empty() && a == b,
            _ => false,
        }
    }

    fn tree_parent(&self) -> Option<Self> {
        let auto = UIAutomation::new_direct().ok()?;
        let walker = auto.get_control_view_walker().ok()?;
        walker.get_parent(&self.inner).ok().map(UIElement::new)
    }

    fn search(&self, parts: &[SearchPart], all: bool) -> Option<Vec<Self>> {
        /// Code of the error that stands for an empty result.
        const NOTHING_FOUND: i32 = 0;
        // :parent can lead to an element outside the Control View. tree_parent() skips it,
        // so the parent of a match could lie outside the scope: walk the children instead.
        if !self.inner.is_control_element().ok()? {
            return None;
        }
        let auto = UIAutomation::new_direct().ok()?;
        let cond = search_condition(&auto, parts)?;
        let found = if all {
            self.inner.find_all(TreeScope::Descendants, &cond)
        } else {
            self.inner.find_first(TreeScope::Descendants, &cond).map(|el| vec![el])
        };
        match found {
            Ok(found) => Some(found.into_iter().map(UIElement::new).collect()),
            Err(e) if e.code() == NOTHING_FOUND => Some(vec![]),
            Err(e) => {
                log::debug!("search: UIA failed, walking the tree: {e}");
                None
            }
        }
    }

    fn click(&self) -> Result<(), ui_automata::AutomataError> {
        let (mouse, target) = self.mouse_over(|(x, y, w, h)| Point::new(x + w / 2, y + h / 2))?;
        mouse.click(target).map_err(map_err).map_err(Into::into)
    }

    fn double_click(&self) -> Result<(), ui_automata::AutomataError> {
        let (mouse, target) = self.mouse_over(|(x, y, w, h)| Point::new(x + w / 2, y + h / 2))?;
        mouse.double_click(target).map_err(map_err).map_err(Into::into)
    }

    fn hover(&self) -> Result<(), ui_automata::AutomataError> {
        let (x, y, w, h) = ui_automata::Element::bounds(self)?;
        let point = Point::new(x + w / 2, y + h / 2);
        Mouse::new()
            .move_to(point)
            .map_err(map_err)
            .map_err(Into::into)
    }

    fn click_at(
        &self,
        x_pct: f64,
        y_pct: f64,
        kind: ui_automata::ClickType,
    ) -> Result<(), ui_automata::AutomataError> {
        let (mouse, target) = self.mouse_over(|(x, y, w, h)| {
            Point::new(
                (x as f64 + w as f64 * x_pct / 100.0) as i32,
                (y as f64 + h as f64 * y_pct / 100.0) as i32,
            )
        })?;
        match kind {
            ui_automata::ClickType::Left => mouse.click(target),
            ui_automata::ClickType::Double => mouse.double_click(target),
            ui_automata::ClickType::Right => mouse.right_click(target),
            ui_automata::ClickType::Triple => {
                crate::input::click_here(crate::ClickType::Triple);
                Ok(())
            }
            ui_automata::ClickType::Middle => {
                crate::input::click_here(crate::ClickType::Middle);
                Ok(())
            }
        }
        .map_err(map_err)
        .map_err(Into::into)
    }

    fn type_text(&self, text: &str) -> Result<(), ui_automata::AutomataError> {
        let pid = self
            .inner
            .get_process_id()
            .map_err(map_err)
            .map_err(Into::<ui_automata::AutomataError>::into)?;
        check_keyboard_target(pid).map_err(ui_automata::AutomataError::Platform)?;
        Keyboard::new()
            .send_text(text)
            .map_err(map_err)
            .map_err(Into::into)
    }

    fn press_key(&self, key: &str) -> Result<(), ui_automata::AutomataError> {
        let pid = self
            .inner
            .get_process_id()
            .map_err(map_err)
            .map_err(Into::<ui_automata::AutomataError>::into)?;
        check_keyboard_target(pid).map_err(ui_automata::AutomataError::Platform)?;
        crate::input::key_press(key).map_err(ui_automata::AutomataError::Platform)
    }

    fn set_value(&self, value: &str) -> Result<(), ui_automata::AutomataError> {
        self.inner
            .get_pattern::<UIValuePattern>()
            .and_then(|vp| vp.set_value(value))
            .map_err(map_err)
            .map_err(Into::into)
    }

    fn focus(&self) -> Result<(), ui_automata::AutomataError> {
        self.inner.set_focus().map_err(map_err).map_err(Into::into)
    }

    fn invoke(&self) -> Result<(), ui_automata::AutomataError> {
        // Try InvokePattern first — works without bounding rect or foreground.
        if let Ok(ip) = self.inner.get_pattern::<UIInvokePattern>() {
            return ip.invoke().map_err(map_err).map_err(Into::into);
        }
        // Try SelectionItemPattern::Select() — activates XAML list nav items
        // (e.g. Windows Settings nav, WinUI ListViews) without mouse or bounds.
        if let Ok(sp) = self.inner.get_pattern::<UISelectionItemPattern>() {
            return sp.select().map_err(map_err).map_err(Into::into);
        }
        Err(ui_automata::AutomataError::Platform(format!(
            "Invoke: element '{}' supports neither InvokePattern nor SelectionItemPattern",
            self.inner.get_name().unwrap_or_default()
        )))
    }

    fn scroll_into_view(&self) -> Result<(), ui_automata::AutomataError> {
        // Fast path: try ScrollItemPattern (handles virtualised lists correctly).
        if let Ok(sip) = self
            .inner
            .get_pattern::<uiautomation::patterns::UIScrollItemPattern>()
        {
            if sip.scroll_into_view().is_ok() {
                let bounds_ok = self
                    .inner
                    .get_bounding_rectangle()
                    .map(|r| r.get_width() > 1 && r.get_height() > 1)
                    .unwrap_or(false);
                log::info!("scroll_into_view: ScrollItemPattern result — bounds_ok={bounds_ok}");
                if bounds_ok {
                    return Ok(());
                }
            }
        }

        let auto = UIAutomation::new_direct().map_err(map_err)?;
        let walker = auto.get_raw_view_walker().map_err(map_err)?;

        let tr = uia_rect(&self.inner.get_bounding_rectangle().map_err(map_err)?);
        let anchor_rect = find_clipping_ancestor(&self.inner, &tr, &walker).map_err(map_err)?;
        let anchor_rect = match anchor_rect {
            Some(r) => r,
            None => {
                log::info!(
                    "scroll_into_view: reached root without finding a clipping ancestor — element already visible"
                );
                return Ok(());
            }
        };

        scroll_until_visible(&self.inner, &tr, &anchor_rect).map_err(Into::into)
    }

    fn activate_window(&self) -> Result<(), ui_automata::AutomataError> {
        let handle = self
            .inner
            .get_native_window_handle()
            .map_err(map_err)
            .map_err(Into::<ui_automata::AutomataError>::into)?;
        force_foreground(handle.into()).map_err(|e| ui_automata::AutomataError::Platform(e))
    }

    fn minimize_window(&self) -> Result<(), ui_automata::AutomataError> {
        self.inner
            .get_pattern::<UIWindowPattern>()
            .map_err(|_| ui_automata::AutomataError::Internal("No WindowPattern".into()))?
            .set_window_visual_state(WindowVisualState::Minimized)
            .map_err(map_err)
            .map_err(Into::into)
    }

    fn maximize_window(&self) -> Result<(), ui_automata::AutomataError> {
        let handle = self
            .inner
            .get_native_window_handle()
            .map_err(map_err)
            .map_err(Into::<ui_automata::AutomataError>::into)?;
        let hwnd: windows::Win32::Foundation::HWND = handle.into();
        unsafe {
            // Restore first to clear any snap/maximized state, then maximize cleanly.
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
            );
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::SW_MAXIMIZE,
            );
        }
        Ok(())
    }

    fn close(&self) -> Result<(), ui_automata::AutomataError> {
        self.inner
            .get_pattern::<UIWindowPattern>()
            .map_err(|_| ui_automata::AutomataError::Internal("No WindowPattern".into()))?
            .close()
            .map_err(map_err)
            .map_err(Into::into)
    }

    fn toggle_state(&self) -> Result<Option<ui_automata::ToggleValue>, ui_automata::AutomataError> {
        match self.inner.get_pattern::<UITogglePattern>() {
            Ok(tp) => {
                let state = tp.get_toggle_state()
                    .map_err(|e| ui_automata::AutomataError::Platform(e.to_string()))?;
                Ok(Some(match state {
                    ToggleState::On  => ui_automata::ToggleValue::On,
                    ToggleState::Off => ui_automata::ToggleValue::Off,
                    _                => ui_automata::ToggleValue::Indeterminate,
                }))
            }
            Err(_) => Ok(None),
        }
    }

    fn is_selected(&self) -> Result<Option<bool>, ui_automata::AutomataError> {
        match self.inner.get_pattern::<UISelectionItemPattern>() {
            Ok(sp) => {
                let selected = sp.is_selected()
                    .map_err(|e| ui_automata::AutomataError::Platform(e.to_string()))?;
                Ok(Some(selected))
            }
            Err(_) => Ok(None),
        }
    }

    fn toggle(&self) -> Result<(), ui_automata::AutomataError> {
        self.inner
            .get_pattern::<UITogglePattern>()
            .map_err(|_| ui_automata::AutomataError::Internal(format!(
                "Toggle: element '{}' does not support TogglePattern",
                self.inner.get_name().unwrap_or_default()
            )))?
            .toggle()
            .map_err(|e| ui_automata::AutomataError::Platform(e.to_string()))
    }

    fn selection_text(&self) -> Result<Option<String>, ui_automata::AutomataError> {
        let Ok(sp) = self.inner.get_pattern::<UISelectionPattern>() else {
            return Ok(None);
        };
        let items = sp.get_selection().map_err(map_err)?;
        Ok(items.into_iter().next().and_then(|el| {
            el.get_name().ok().filter(|s| !s.is_empty())
        }))
    }

    fn select_item(&self, value: &str) -> Result<(), ui_automata::AutomataError> {
        // Parse value: "~text" means contains, plain string means exact.
        let (exact, needle): (bool, &str) = if let Some(s) = value.strip_prefix('~') {
            (false, s)
        } else {
            (true, value)
        };
        let matches = |name: &str| if exact { name == needle } else { name.contains(needle) };

        // For exact match, try ItemContainerPattern first (no expand needed).
        if exact {
            if let Ok(icp) = self.inner.get_pattern::<UIItemContainerPattern>() {
                use uiautomation::types::UIProperty;
                use uiautomation::variants::Variant;
                if let Ok(item) = icp.find_item_by_property(self.inner.clone(), UIProperty::Name, Variant::from(needle)) {
                    if let Ok(sip) = item.get_pattern::<UISelectionItemPattern>() {
                        return sip.select().map_err(map_err).map_err(Into::into);
                    }
                }
            }
        }
        // Fallback: expand → enumerate descendants → match → select → collapse
        let pat = self.inner.get_pattern::<UIExpandCollapsePattern>()
            .map_err(|_| ui_automata::AutomataError::Internal(format!(
                "select_item: element '{}' supports neither ItemContainerPattern nor ExpandCollapsePattern",
                self.inner.get_name().unwrap_or_default()
            )))?;
        pat.expand().map_err(map_err)?;
        let auto = UIAutomation::new_direct().map_err(map_err)?;
        let true_cond = auto.create_true_condition().map_err(map_err)?;
        let descendants = self.inner.find_all(TreeScope::Descendants, &true_cond).map_err(map_err)?;
        let item = descendants.into_iter()
            .find(|el| matches(&el.get_name().unwrap_or_default()))
            .ok_or_else(|| ui_automata::AutomataError::Internal(format!(
                "select_item: item '{value}' not found in '{}'",
                self.inner.get_name().unwrap_or_default()
            )))?;
        let result = item.get_pattern::<UISelectionItemPattern>()
            .map_err(|_| ui_automata::AutomataError::Internal(format!(
                "select_item: item '{value}' does not support SelectionItemPattern"
            )))
            .and_then(|sip| sip.select().map_err(map_err).map_err(Into::into));
        let _ = pat.collapse();
        result
    }

    fn expand_collapse(&self, expand: bool) -> Result<(), ui_automata::AutomataError> {
        let pat = self.inner.get_pattern::<UIExpandCollapsePattern>()
            .map_err(|_| ui_automata::AutomataError::Internal(format!(
                "ExpandCollapse: element '{}' does not support ExpandCollapsePattern",
                self.inner.get_name().unwrap_or_default()
            )))?;
        if expand {
            pat.expand().map_err(|e| ui_automata::AutomataError::Platform(e.to_string()))
        } else {
            pat.collapse().map_err(|e| ui_automata::AutomataError::Platform(e.to_string()))
        }
    }

    fn hwnd(&self) -> Option<u64> {
        let handle: isize = self.inner.get_native_window_handle().ok()?.into();
        Some(handle as u64)
    }

    fn automation_id(&self) -> Option<String> {
        self.inner
            .get_automation_id()
            .ok()
            .filter(|s| !s.is_empty())
    }

    fn class_name(&self) -> Option<String> {
        self.inner
            .get_classname()
            .ok()
            .filter(|s: &String| !s.is_empty())
    }

    fn help_text(&self) -> Option<String> {
        self.inner
            .get_help_text()
            .ok()
            .filter(|s| !s.is_empty())
    }
}

// ── Scroll helpers ────────────────────────────────────────────────────────────

/// Walk up the UIA ancestor chain to find the first ancestor that clips the
/// target element (i.e. at least one corner of the target falls outside the
/// ancestor's bounding rect). Returns `None` if no such ancestor is found
/// (element is already fully visible).
fn find_clipping_ancestor(
    el: &uiautomation::UIElement,
    target_rect: &visioncortex::BoundingRect,
    walker: &uiautomation::core::UITreeWalker,
) -> Result<Option<visioncortex::BoundingRect>, UiError> {
    let corners = [
        target_rect.left_top(),
        target_rect.top_right(),
        target_rect.bottom_left(),
        target_rect.right_bottom(),
    ];

    log::info!(
        "scroll_into_view: target '{}' role={} rect=[{},{} {}x{}]",
        el.get_name().unwrap_or_default(),
        el.get_control_type()
            .map(|t| format!("{t:?}"))
            .unwrap_or_default(),
        target_rect.left,
        target_rect.top,
        target_rect.right - target_rect.left,
        target_rect.bottom - target_rect.top,
    );

    let mut candidate = el.clone();
    loop {
        let parent = match walker.get_parent(&candidate) {
            Ok(p) => p,
            Err(_) => return Ok(None),
        };
        let pr = uia_rect(&parent.get_bounding_rectangle().map_err(map_err)?);
        if !pr.is_empty() && corners.iter().any(|&p| !pr.have_point_inside(p)) {
            log::info!(
                "scroll_into_view: clipping ancestor '{}' role={} rect=[{},{} {}x{}]",
                parent.get_name().unwrap_or_default(),
                parent
                    .get_control_type()
                    .map(|t| format!("{t:?}"))
                    .unwrap_or_default(),
                pr.left,
                pr.top,
                pr.right - pr.left,
                pr.bottom - pr.top,
            );
            return Ok(Some(pr));
        }
        candidate = parent;
    }
}

/// Scroll the container defined by `anchor_rect` until `el` is fully visible
/// within it, or until scrolling stalls (up to 200 ticks per pass).
fn scroll_until_visible(
    el: &uiautomation::UIElement,
    target_rect: &visioncortex::BoundingRect,
    anchor_rect: &visioncortex::BoundingRect,
) -> Result<(), UiError> {
    use super::{ScrollAxis, move_cursor, scroll_wheel};
    use std::thread;
    use std::time::Duration;

    let outside_v = target_rect.top < anchor_rect.top || target_rect.bottom > anchor_rect.bottom;
    let is_degenerate_start = target_rect.left == 0
        && target_rect.top == 0
        && target_rect.right <= 1
        && target_rect.bottom <= 1;

    // Negative = scroll down/right; positive = scroll up/left.
    // When starting degenerate we don't know which way, so begin with -1.
    let initial_delta: i32 = if is_degenerate_start {
        -1
    } else if outside_v {
        if target_rect.top > anchor_rect.bottom {
            -1
        } else {
            1
        }
    } else {
        if target_rect.left > anchor_rect.right {
            1
        } else {
            -1
        }
    };

    log::info!(
        "scroll_into_view: axis={} initial_delta={} degenerate_start={is_degenerate_start}",
        if outside_v { "vertical" } else { "horizontal" },
        initial_delta,
    );

    let anchor_center = anchor_rect.center();
    move_cursor(anchor_center.x, anchor_center.y);
    thread::sleep(Duration::from_millis(30));

    let passes: &[i32] = if is_degenerate_start {
        &[initial_delta, -initial_delta]
    } else {
        &[initial_delta]
    };

    for &delta in passes {
        log::info!("scroll_into_view: pass delta={delta}");
        let mut prev_top = i32::MIN;
        let mut prev_left = i32::MIN;

        for tick in 0..200 {
            if outside_v {
                scroll_wheel(ScrollAxis::Vertical, delta);
            } else {
                scroll_wheel(ScrollAxis::Horizontal, delta);
            }
            thread::sleep(Duration::from_millis(50));

            let nr = uia_rect(&el.get_bounding_rectangle().map_err(map_err)?);
            log::trace!(
                "scroll_into_view: tick={tick} target rect=[{},{} {}x{}]",
                nr.left,
                nr.top,
                nr.right - nr.left,
                nr.bottom - nr.top,
            );
            let new_corners = [
                nr.left_top(),
                nr.top_right(),
                nr.bottom_left(),
                nr.right_bottom(),
            ];
            if new_corners
                .iter()
                .all(|&p| anchor_rect.have_point_inside(p))
            {
                log::info!("scroll_into_view: element now visible after {tick} ticks");
                return Ok(());
            }

            let is_degenerate = nr.left == 0 && nr.top == 0 && nr.right <= 1 && nr.bottom <= 1;
            if !is_degenerate && nr.top == prev_top && nr.left == prev_left {
                log::info!("scroll_into_view: stalled at tick={tick}");
                break;
            }
            prev_top = nr.top;
            prev_left = nr.left;
        }
    }

    Err(UiError::Internal(format!(
        "scroll_into_view: '{}' could not be scrolled into view",
        el.get_name().unwrap_or_default()
    )))
}

// ── Shared helpers ────────────────────────────────────────────────────────────

/// Read the text value from a UIA element: try ValuePattern first, fall back to name.
fn text_of(el: &uiautomation::UIElement) -> Result<String, UiError> {
    if let Ok(vp) = el.get_pattern::<UIValuePattern>() {
        if let Ok(val) = vp.get_value() {
            return Ok(val);
        }
    }
    Ok(el.get_name().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::{Point, UiError, check_settled_pointer, follow};

    /// Follows an element whose centre is read as `ys` one by one; the last value stays.
    /// `None` is an element without a visible area. Returns the point of the press and all moves.
    fn follow_ys(ys: &[Option<i32>]) -> (Result<i32, UiError>, Vec<i32>) {
        let (mut read, mut moves) = (0, vec![]);
        let found = follow(
            || {
                let y = ys[read.min(ys.len() - 1)];
                read += 1;
                Ok(y.map(|y| Point::new(0, y)))
            },
            |target| {
                moves.push(target.get_y());
                Ok(())
            },
            |_| None,
        );
        (found.map(|(_, target)| target.get_y()), moves)
    }

    #[test]
    fn element_at_rest_takes_one_move() {
        let (pressed, moves) = follow_ys(&[Some(300), Some(302)]);
        assert_eq!((pressed.unwrap(), moves), (300, vec![300]));
    }

    #[test]
    fn sliding_element_is_pressed_where_it_stops() {
        let (pressed, moves) = follow_ys(&[Some(300), Some(330), Some(345), Some(360)]);
        assert_eq!((pressed.unwrap(), moves), (360, vec![300, 345, 360]));
    }

    #[test]
    fn element_without_area_is_waited_for() {
        let (pressed, moves) = follow_ys(&[None, None, Some(300)]);
        assert_eq!((pressed.unwrap(), moves), (300, vec![300]));
    }

    #[test]
    fn element_that_never_stops_is_not_pressed() {
        let ys: Vec<_> = (0..100).map(|i| Some(i * 10)).collect();
        assert!(follow_ys(&ys).0.is_err());
        assert!(follow_ys(&[None]).0.is_err());
    }

    /// Follows an element at rest that is covered for the first `covered` looks.
    fn looks_until_press(covered: usize) -> usize {
        let mut looks = 0;
        let found = follow(
            || Ok(Some(Point::new(0, 0))),
            |_| Ok(()),
            |_| {
                looks += 1;
                (looks <= covered).then(|| "dialog".to_string())
            },
        );
        assert!(found.is_ok());
        looks
    }

    #[test]
    fn covered_element_is_pressed_once_uncovered() {
        assert_eq!(looks_until_press(3), 4);
    }

    #[test]
    fn element_that_never_answers_for_its_point_is_still_pressed() {
        assert_eq!(looks_until_press(usize::MAX), 34);
    }

    #[test]
    fn element_gone_after_the_move_is_not_pressed() {
        let mut reads = 0;
        let found = follow(
            || {
                reads += 1;
                if reads == 1 { Ok(Some(Point::new(0, 0))) } else { Err(UiError::Platform("gone".into())) }
            },
            |_| Ok(()),
            |_| None,
        );
        assert!(found.is_err());
        assert_eq!(reads, 2);
    }

    #[test]
    fn rounding_is_allowed_but_window_is_checked_at_actual_position() {
        check_settled_pointer(Point::new(100, 100), Point::new(98, 102), |x, y| {
            assert_eq!((x, y), (98, 102));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn cursor_drift_on_either_axis_blocks_click() {
        for actual in [Point::new(103, 100), Point::new(100, 97)] {
            assert!(check_settled_pointer(Point::new(100, 100), actual, |_, _| Ok(())).is_err());
        }
    }

    #[test]
    fn wrong_process_blocks_click_even_if_cursor_has_not_moved() {
        let target = Point::new(100, 100);
        let result = check_settled_pointer(target, target, |_, _| Err("wrong process".into()));
        assert_eq!(result, Err("wrong process".into()));
    }
}
