use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer, Deserializer};
use serde::de::{self, Visitor};
use std::fmt;

use crate::AutomataError;

/// Three-state toggle value for `TogglePattern` (CheckBox, ToggleButton).
///
/// Serializes as `true` / `false` / `"indeterminate"` so YAML configs can use
/// `state: true`, `state: false`, or `state: "indeterminate"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleValue {
    On,
    Off,
    Indeterminate,
}

impl ToggleValue {
    /// Convert from a plain bool (backwards-compat helper used in `SetToggle`).
    pub fn from_bool(b: bool) -> Self {
        if b { ToggleValue::On } else { ToggleValue::Off }
    }
}

impl fmt::Display for ToggleValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToggleValue::On            => f.write_str("on"),
            ToggleValue::Off           => f.write_str("off"),
            ToggleValue::Indeterminate => f.write_str("indeterminate"),
        }
    }
}

impl Serialize for ToggleValue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            ToggleValue::On            => s.serialize_bool(true),
            ToggleValue::Off           => s.serialize_bool(false),
            ToggleValue::Indeterminate => s.serialize_str("indeterminate"),
        }
    }
}

impl<'de> Deserialize<'de> for ToggleValue {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct TV;
        impl<'de> Visitor<'de> for TV {
            type Value = ToggleValue;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "true, false, or \"indeterminate\"")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<ToggleValue, E> {
                Ok(if v { ToggleValue::On } else { ToggleValue::Off })
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<ToggleValue, E> {
                match v {
                    "indeterminate" => Ok(ToggleValue::Indeterminate),
                    "on"  | "true"  => Ok(ToggleValue::On),
                    "off" | "false" => Ok(ToggleValue::Off),
                    _ => Err(E::invalid_value(de::Unexpected::Str(v), &self)),
                }
            }
        }
        d.deserialize_any(TV)
    }
}

// ── Browser / TabInfo ─────────────────────────────────────────────────────────

/// Basic info about a browser tab.
#[derive(Debug, Clone)]
pub struct TabInfo {
    pub title: String,
    pub url: String,
}

/// CDP browser: operations for controlling browser sessions and tabs.
pub trait Browser: Send + Sync + 'static {
    /// Ensure the browser is running with CDP enabled.
    fn ensure(&self) -> Result<(), AutomataError>;
    /// Open a new tab at `url` (or about:blank). Returns the CDP tab ID.
    fn open_tab(&self, url: Option<&str>) -> Result<String, AutomataError>;
    /// Close a tab by CDP target ID.
    fn close_tab(&self, tab_id: &str) -> Result<(), AutomataError>;
    /// Bring a tab to the foreground (switch to it).
    fn activate_tab(&self, tab_id: &str) -> Result<(), AutomataError>;
    /// Navigate a tab to a URL.
    fn navigate(&self, tab_id: &str, url: &str) -> Result<(), AutomataError>;
    /// Evaluate a JS expression in a tab. Returns the string result.
    fn eval(&self, tab_id: &str, expr: &str) -> Result<String, AutomataError>;
    /// Title + URL of a specific tab.
    fn tab_info(&self, tab_id: &str) -> Result<TabInfo, AutomataError>;
    /// All open tabs: (tab_id, TabInfo).
    fn tabs(&self) -> Result<Vec<(String, TabInfo)>, AutomataError>;
}

/// Type of mouse click to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClickType {
    Left,
    Double,
    Triple,
    Right,
    Middle,
}

/// What to look for in [`Element::search`]: a property with any of the values.
pub struct SearchPart<'a> {
    pub attr: SearchAttr,
    pub values: &'a [String],
    /// Otherwise the property only contains the value, in any letter case.
    pub exact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchAttr {
    Role,
    Name,
    AutomationId,
    Class,
    Help,
}

/// A UI element handle. Implementations wrap platform-specific COM/UIA objects.
///
/// All property methods return `None` / empty on a stale handle; interaction
/// methods return `Err(AutomataError::Platform(...))` on staleness or failure.
pub trait Element: Clone + 'static {
    // ── Properties ───────────────────────────────────────────────────────────

    /// Localized name / label of the element. `None` if empty or unavailable.
    fn name(&self) -> Option<String>;

    /// Localized role string from `GetLocalizedControlType` (e.g. "button", "pane", "tool bar").
    fn role(&self) -> String;

    /// Value text (ValuePattern) or name fallback.
    fn text(&self) -> Result<String, AutomataError>;

    /// Direct children's names joined by newlines, excluding the element's own name.
    fn inner_text(&self) -> Result<String, AutomataError>;

    fn is_enabled(&self) -> Result<bool, AutomataError>;
    fn is_visible(&self) -> Result<bool, AutomataError>;
    fn process_id(&self) -> Result<u32, AutomataError>;
    /// Process name (without .exe) for this element's owning process.
    /// Returns `None` on non-Windows or if the lookup fails.
    fn process_name(&self) -> Option<String> {
        None
    }
    /// Native window handle (HWND as u64) for this element's owning window.
    /// Returns `None` on non-Windows or if the lookup fails.
    fn hwnd(&self) -> Option<u64> {
        None
    }

    /// UIA AutomationId property. `None` if empty or unavailable.
    fn automation_id(&self) -> Option<String> {
        None
    }

    /// UIA ClassName property. `None` if empty or unavailable.
    fn class_name(&self) -> Option<String> {
        None
    }

    /// UIA HelpText property (tooltip text). `None` if empty or unavailable.
    fn help_text(&self) -> Option<String> {
        None
    }

    /// Bounding box as `(x, y, width, height)`.
    fn bounds(&self) -> Result<(i32, i32, i32, i32), AutomataError>;

    /// Direct children. Returns `Err` on a stale handle.
    fn children(&self) -> Result<Vec<Self>, AutomataError>;

    /// Returns `false` when the element has been detached from the accessibility
    /// tree (e.g. a dismissed dialog). Root windows have the desktop as parent so
    /// they return `true`. Default returns `true` for platforms that don't implement it.
    fn has_parent(&self) -> bool {
        true
    }

    /// Navigate to this element's parent. Returns `None` at the root or on error.
    fn parent(&self) -> Option<Self> {
        None
    }

    /// Parent in the tree that `children()` walks. `None` at the root or on error.
    fn tree_parent(&self) -> Option<Self> {
        self.parent()
    }

    /// Descendants that fit all `parts`, depth-first: every one, or just the first.
    ///
    /// The platform finds them in one request, while a walk asks about each element. It may
    /// ignore a part it cannot look for, so compare the result with the whole selector step.
    /// `None` when the platform cannot search this way.
    fn search(&self, _parts: &[SearchPart], _all: bool) -> Option<Vec<Self>> {
        None
    }

    /// Whether both handles point to the same element. `false` when it is not known.
    fn is_same(&self, _other: &Self) -> bool {
        false
    }

    // ── Interactions ─────────────────────────────────────────────────────────

    fn click(&self) -> Result<(), AutomataError>;
    fn double_click(&self) -> Result<(), AutomataError>;

    /// Move the mouse cursor to the centre of the element without clicking.
    fn hover(&self) -> Result<(), AutomataError>;

    /// Click at a position expressed as fractions of the element's bounding box.
    fn click_at(&self, x_pct: f64, y_pct: f64, kind: ClickType) -> Result<(), AutomataError>;

    fn type_text(&self, text: &str) -> Result<(), AutomataError>;
    fn press_key(&self, key: &str) -> Result<(), AutomataError>;

    /// Set a field's value directly via IValuePattern (avoids needing to
    /// select-all + type). Preferred over `type_text` for pre-filled fields.
    fn set_value(&self, value: &str) -> Result<(), AutomataError>;

    fn focus(&self) -> Result<(), AutomataError>;

    /// Activate this element via UIA's `IInvokePattern::Invoke()`.
    ///
    /// Unlike `click()`, `invoke()` does not require a valid bounding rect —
    /// it works on off-screen elements whose bounds are `(0,0,1,1)` because they
    /// are scrolled out of view.  Prefer this over `Click` + `ScrollIntoView`
    /// for items in virtualised or scrollable lists (e.g. Settings nav items,
    /// WinUI ListView rows) where mouse-wheel scrolling causes elastic snap-back.
    ///
    /// Also tries `SelectionItemPattern` when `InvokePattern` is unavailable.
    /// Returns an error if neither pattern is supported — does not fall back to `click()`.
    fn invoke(&self) -> Result<(), AutomataError> {
        // Default: fall back to click for platforms that don't override this.
        self.click()
    }

    /// Query the toggle state of this element (CheckBox, ToggleButton, etc.).
    /// Returns `Some(ToggleValue::On/Off/Indeterminate)` or
    /// `None` if the element does not support `TogglePattern`.
    fn toggle_state(&self) -> Result<Option<ToggleValue>, AutomataError> {
        Ok(None)
    }

    /// Query the selection state of this element (RadioButton, ListItem, etc.).
    /// Returns `Some(true)` if selected, `Some(false)` if not selected,
    /// `None` if the element does not support `SelectionItemPattern`.
    fn is_selected(&self) -> Result<Option<bool>, AutomataError> {
        Ok(None)
    }

    /// Get the name of the currently selected item via `ISelectionProvider.GetSelection()`.
    /// Returns `Some(name)` if the element implements `SelectionPattern` and has a selection,
    /// `None` if the pattern is not supported or selection is empty.
    fn selection_text(&self) -> Result<Option<String>, AutomataError> {
        Ok(None)
    }

    /// Select the item with the given display name inside this container.
    /// Uses `IItemContainerPattern.FindItemByProperty()` when available (no expand needed),
    /// falling back to expand + find child by name + `SelectionItemPattern.Select()` + collapse.
    /// Returns `Err` if the item is not found or selection fails.
    fn select_item(&self, value: &str) -> Result<(), AutomataError> {
        let _ = value;
        Err(AutomataError::Platform(
            "select_item: not supported on this platform".into(),
        ))
    }

    /// Toggle this element via `ITogglePattern::Toggle()`.
    /// Returns `Err` if `TogglePattern` is not supported.
    /// Prefer `SetToggle` action for idempotent state setting.
    fn toggle(&self) -> Result<(), AutomataError> {
        self.click()
    }

    /// Expand or collapse this element via `IExpandCollapsePattern`.
    /// Returns `Err` if the element does not support `ExpandCollapsePattern`.
    fn expand_collapse(&self, expand: bool) -> Result<(), AutomataError> {
        let _ = expand;
        Err(AutomataError::Platform(
            "expand_collapse: not supported on this platform".into(),
        ))
    }

    /// Scroll ancestor containers until this element is within their visible
    /// viewport. Uses `ScrollItemPattern` when supported; falls back to a
    /// geometric ancestor walk with `ScrollPattern`.
    fn scroll_into_view(&self) -> Result<(), AutomataError>;

    fn activate_window(&self) -> Result<(), AutomataError>;
    fn minimize_window(&self) -> Result<(), AutomataError>;
    fn maximize_window(&self) -> Result<(), AutomataError>;
    fn close(&self) -> Result<(), AutomataError>;
}

/// Whose top-level windows to look for, see [`Desktop::windows_of`].
#[derive(Debug, Clone, Copy)]
pub enum WindowOwner<'a> {
    /// Process name without `.exe`, case-insensitive.
    Process(&'a str),
    Pid(u32),
    /// One exact window.
    Hwnd(u64),
}

/// Platform desktop: discovers windows and provides foreground state.
pub trait Desktop: Send + 'static {
    type Elem: Element;
    type Browser: Browser;

    /// CDP browser handle. Used by the workflow engine for browser automation.
    fn browser(&self) -> &Self::Browser;

    /// All top-level application windows currently visible.
    fn application_windows(&self) -> Result<Vec<Self::Elem>, AutomataError>;

    /// Top-level application windows of one program, or one known window.
    ///
    /// Listing every window waits for each program that does not respond, about 10 s.
    /// A platform overrides this to leave the windows of other programs alone.
    ///
    /// Empty when there are none. An error when they exist but none of them responds.
    fn windows_of(&self, owner: WindowOwner) -> Result<Vec<Self::Elem>, AutomataError> {
        let mut windows = self.application_windows()?;
        windows.retain(|w| match owner {
            WindowOwner::Process(name) => w
                .process_name()
                .is_some_and(|n| n.to_lowercase() == name.to_lowercase()),
            WindowOwner::Pid(pid) => w.process_id().is_ok_and(|p| p == pid),
            WindowOwner::Hwnd(hwnd) => w.hwnd() == Some(hwnd),
        });
        Ok(windows)
    }

    /// Launch an executable by name or full path. Returns the process ID.
    fn open_application(&self, exe: &str) -> Result<u32, AutomataError>;

    /// The element for the current OS foreground window (`GetForegroundWindow`).
    /// Returns `None` if there is no foreground window or the lookup fails.
    fn foreground_window(&self) -> Option<Self::Elem>;

    /// Raw HWND as `u64` for process-ownership checks without a full element
    /// query. Returns `None` on non-Windows or when nothing is focused.
    fn foreground_hwnd(&self) -> Option<u64>;

    /// All currently visible tooltip windows on the desktop.
    /// Returns an empty vec on non-Windows or if none are present.
    fn tooltip_windows(&self) -> Vec<Self::Elem> {
        vec![]
    }

    /// How long the pointer travels to a click target before the press (`defaults.mouse_move`).
    /// The workflow runner sets it at the start of every workflow and subflow.
    fn set_mouse_move(&self, travel: std::time::Duration) {
        let _ = travel;
    }

    /// Top-level window handles in Z-order (topmost first).
    ///
    /// Used by the anchor resolver to prefer the topmost window of a process
    /// when multiple windows match the same filter. Returns an empty vec on
    /// non-Windows or if the enumeration fails.
    fn hwnd_z_order(&self) -> Vec<u64> {
        vec![]
    }

    /// Capture a rectangular region of the screen and return PNG-encoded bytes.
    ///
    /// `x`, `y` are screen-space coordinates of the top-left corner.
    /// `w`, `h` are pixel dimensions.
    /// Returns `Err` on non-Windows platforms or if the capture fails.
    fn capture_region(&self, x: i32, y: i32, w: u32, h: u32) -> Result<Vec<u8>, AutomataError> {
        let _ = (x, y, w, h);
        Err(AutomataError::Platform(
            "capture_region: not supported on this platform".into(),
        ))
    }
}
