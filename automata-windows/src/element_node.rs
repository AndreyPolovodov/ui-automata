//! Also compiled into `automata-tools`, so it must stay platform independent.

/// A node of an element tree snapshot.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ElementNode {
    pub role: String,
    pub name: String,
    #[serde(rename = "id", skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Toggle state for checkboxes and toggle buttons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toggle_state: Option<ui_automata::ToggleValue>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ElementNode>,
}

// ── Element impl for in-memory selector evaluation ───────────────────────────

type R<T> = std::result::Result<T, ui_automata::AutomataError>;

impl ui_automata::Element for ElementNode {
    fn name(&self) -> Option<String> {
        if self.name.is_empty() {
            None
        } else {
            Some(self.name.clone())
        }
    }
    fn role(&self) -> String {
        self.role.clone()
    }
    fn automation_id(&self) -> Option<String> {
        self.automation_id.clone()
    }
    fn class_name(&self) -> Option<String> {
        self.class_name.clone()
    }
    fn bounds(&self) -> R<(i32, i32, i32, i32)> {
        Ok((self.x, self.y, self.width, self.height))
    }
    fn children(&self) -> R<Vec<Self>> {
        Ok(self.children.clone())
    }
    fn text(&self) -> R<String> {
        Ok(self.text.clone().unwrap_or_default())
    }

    fn toggle_state(&self) -> R<Option<ui_automata::ToggleValue>> {
        Ok(self.toggle_state)
    }

    // ── not meaningful on a snapshot ─────────────────────────────────────────
    fn inner_text(&self) -> R<String> {
        Ok(String::new())
    }
    fn is_enabled(&self) -> R<bool> {
        Ok(true)
    }
    fn is_visible(&self) -> R<bool> {
        Ok(true)
    }
    fn process_id(&self) -> R<u32> {
        Ok(0)
    }
    fn click(&self) -> R<()> {
        unimplemented!("snapshot")
    }
    fn double_click(&self) -> R<()> {
        unimplemented!("snapshot")
    }
    fn hover(&self) -> R<()> {
        unimplemented!("snapshot")
    }
    fn click_at(&self, _: f64, _: f64, _: ui_automata::ClickType) -> R<()> {
        unimplemented!("snapshot")
    }
    fn type_text(&self, _: &str) -> R<()> {
        unimplemented!("snapshot")
    }
    fn press_key(&self, _: &str) -> R<()> {
        unimplemented!("snapshot")
    }
    fn set_value(&self, _: &str) -> R<()> {
        unimplemented!("snapshot")
    }
    fn focus(&self) -> R<()> {
        unimplemented!("snapshot")
    }
    fn scroll_into_view(&self) -> R<()> {
        unimplemented!("snapshot")
    }
    fn activate_window(&self) -> R<()> {
        unimplemented!("snapshot")
    }
    fn minimize_window(&self) -> R<()> {
        unimplemented!("snapshot")
    }
    fn maximize_window(&self) -> R<()> {
        unimplemented!("snapshot")
    }
    fn close(&self) -> R<()> {
        unimplemented!("snapshot")
    }
}
