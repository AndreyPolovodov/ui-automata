//! Thin calls to the AT-SPI D-Bus interfaces.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use zbus::blocking::{Connection, connection::Builder};
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Type};

use crate::{Result, platform};

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";

/// Bits of the AT-SPI state set (`AtspiStateType`).
pub mod state {
    pub const CHECKED: u32 = 4;
    pub const DEFUNCT: u32 = 6;
    pub const ENABLED: u32 = 8;
    pub const EXPANDABLE: u32 = 9;
    pub const EXPANDED: u32 = 10;
    pub const SELECTABLE: u32 = 22;
    pub const SELECTED: u32 = 23;
    pub const SHOWING: u32 = 25;
    pub const VISIBLE: u32 = 30;
    pub const INDETERMINATE: u32 = 32;
    pub const CHECKABLE: u32 = 41;
}

/// Address of an accessible object: the application's bus name and the object path.
#[derive(Clone, PartialEq, Debug)]
pub struct Object {
    pub bus: String,
    pub path: OwnedObjectPath,
}

type Reference = (String, OwnedObjectPath);

impl From<Reference> for Object {
    fn from((bus, path): Reference) -> Self {
        Object { bus, path }
    }
}

fn connection() -> Result<&'static Connection> {
    static CONNECTION: OnceLock<Connection> = OnceLock::new();
    if let Some(c) = CONNECTION.get() {
        return Ok(c);
    }
    let session = Connection::session().map_err(platform)?;
    let address: String = session
        .call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &())
        .and_then(|reply| reply.body().deserialize())
        .map_err(platform)?;
    let connection = Builder::address(address.as_str())
        // A hung application must not hang the workflow.
        .map(|b| b.method_timeout(Duration::from_secs(5)))
        .and_then(Builder::build)
        .map_err(platform)?;
    Ok(CONNECTION.get_or_init(|| connection))
}

/// The applications registered with AT-SPI.
pub fn applications() -> Result<Vec<Object>> {
    let path = OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root").map_err(platform)?;
    Object { bus: "org.a11y.atspi.Registry".into(), path }.children()
}

impl Object {
    fn call<R>(&self, interface: &str, method: &str, args: &(impl serde::Serialize + DynamicType)) -> Result<R>
    where
        R: serde::de::DeserializeOwned + Type,
    {
        connection()?
            .call_method(Some(self.bus.as_str()), &self.path, Some(interface), method, args)
            .and_then(|reply| reply.body().deserialize())
            .map_err(platform)
    }

    fn property<R>(&self, interface: &str, name: &str) -> Result<R>
    where
        R: TryFrom<OwnedValue>,
        R::Error: std::fmt::Display,
    {
        let value: OwnedValue =
            self.call("org.freedesktop.DBus.Properties", "Get", &(interface, name))?;
        value.try_into().map_err(platform)
    }

    pub fn name(&self) -> Result<String> {
        self.property(ACCESSIBLE, "Name")
    }

    pub fn description(&self) -> Result<String> {
        self.property(ACCESSIBLE, "Description")
    }

    pub fn accessible_id(&self) -> Result<String> {
        self.property(ACCESSIBLE, "AccessibleId")
    }

    pub fn parent(&self) -> Result<Object> {
        let value: OwnedValue =
            self.call("org.freedesktop.DBus.Properties", "Get", &(ACCESSIBLE, "Parent"))?;
        Reference::try_from(value).map(Into::into).map_err(platform)
    }

    pub fn children(&self) -> Result<Vec<Object>> {
        let children: Vec<Reference> = self.call(ACCESSIBLE, "GetChildren", &())?;
        Ok(children.into_iter().map(Into::into).collect())
    }

    /// Number of the role in `AtspiRole`.
    pub fn role(&self) -> Result<u32> {
        self.call(ACCESSIBLE, "GetRole", &())
    }

    pub fn attributes(&self) -> Result<HashMap<String, String>> {
        self.call(ACCESSIBLE, "GetAttributes", &())
    }

    pub fn interfaces(&self) -> Result<Vec<String>> {
        self.call(ACCESSIBLE, "GetInterfaces", &())
    }

    pub fn has_interface(&self, name: &str) -> Result<bool> {
        let name = format!("org.a11y.atspi.{name}");
        Ok(self.interfaces()?.contains(&name))
    }

    pub fn states(&self) -> Result<States> {
        let words: Vec<u32> = self.call(ACCESSIBLE, "GetState", &())?;
        Ok(States(words))
    }

    /// Screen coordinates: x, y, width, height.
    pub fn extents(&self) -> Result<(i32, i32, i32, i32)> {
        const SCREEN: u32 = 0;
        self.call("org.a11y.atspi.Component", "GetExtents", &(SCREEN,))
    }

    pub fn grab_focus(&self) -> Result<bool> {
        self.call("org.a11y.atspi.Component", "GrabFocus", &())
    }

    pub fn text(&self) -> Result<String> {
        self.call("org.a11y.atspi.Text", "GetText", &(0i32, -1i32))
    }

    pub fn set_text(&self, text: &str) -> Result<bool> {
        self.call("org.a11y.atspi.EditableText", "SetTextContents", &(text,))
    }

    /// Names of the actions, in the order of their indexes.
    pub fn actions(&self) -> Result<Vec<String>> {
        if !self.has_interface("Action")? {
            return Ok(vec![]);
        }
        let actions: Vec<(String, String, String)> =
            self.call("org.a11y.atspi.Action", "GetActions", &())?;
        // Those names are translated for the user, the real ones have to be asked one by one.
        (0..actions.len() as i32)
            .map(|index| self.call("org.a11y.atspi.Action", "GetName", &(index,)))
            .collect()
    }

    pub fn do_action(&self, index: usize) -> Result<bool> {
        self.call("org.a11y.atspi.Action", "DoAction", &(index as i32,))
    }

    pub fn selected_child(&self) -> Result<Object> {
        let child: Reference = self.call("org.a11y.atspi.Selection", "GetSelectedChild", &(0i32,))?;
        Ok(child.into())
    }

    pub fn process_id(&self) -> Result<u32> {
        let dbus = Object {
            bus: "org.freedesktop.DBus".into(),
            path: OwnedObjectPath::try_from("/org/freedesktop/DBus").map_err(platform)?,
        };
        dbus.call("org.freedesktop.DBus", "GetConnectionUnixProcessID", &(self.bus.as_str(),))
    }
}

pub struct States(Vec<u32>);

impl States {
    pub fn has(&self, bit: u32) -> bool {
        self.0.get(bit as usize / 32).is_some_and(|word| word & (1 << (bit % 32)) != 0)
    }
}
