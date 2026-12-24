//! `ui_automata::Desktop` over AT-SPI and X11.

use std::process::{Command, Stdio};

use ui_automata::{AutomataError, Browser, Element, TabInfo};

use crate::element::{UIElement, all_windows};
use crate::{Result, platform, x11};

#[derive(Default)]
pub struct Desktop {
    browser: NoBrowser,
}

impl Desktop {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ui_automata::Desktop for Desktop {
    type Elem = UIElement;
    type Browser = NoBrowser;

    fn browser(&self) -> &NoBrowser {
        &self.browser
    }

    /// Windows without an owner; the owned ones are children of their owners.
    fn application_windows(&self) -> Result<Vec<UIElement>> {
        let mut windows = all_windows()?;
        windows.retain(|w| w.owner().is_none());
        Ok(windows)
    }

    fn open_application(&self, exe: &str) -> Result<u32> {
        let mut child = Command::new(exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| platform(format!("{exe}: {e}")))?;
        let pid = child.id();
        // Otherwise it stays a zombie after it exits.
        std::thread::spawn(move || child.wait());
        Ok(pid)
    }

    fn foreground_window(&self) -> Option<UIElement> {
        let active = self.foreground_hwnd()?;
        all_windows().ok()?.into_iter().find(|w| w.hwnd() == Some(active))
    }

    fn foreground_hwnd(&self) -> Option<u64> {
        x11::active_window().map(u64::from)
    }

    fn hwnd_z_order(&self) -> Vec<u64> {
        x11::stacking().into_iter().map(u64::from).collect()
    }

    fn capture_region(&self, x: i32, y: i32, w: u32, h: u32) -> Result<Vec<u8>> {
        if w == 0 || h == 0 {
            return Err(platform("capture_region: zero-size region"));
        }
        let mut png = std::io::Cursor::new(vec![]);
        x11::capture(x, y, w, h)?.write_to(&mut png, image::ImageFormat::Png).map_err(platform)?;
        Ok(png.into_inner())
    }
}

/// Browser automation is not ported.
#[derive(Default)]
pub struct NoBrowser;

fn no_browser<T>() -> Result<T> {
    Err(AutomataError::Platform("browser automation is not supported on Linux".into()))
}

impl Browser for NoBrowser {
    fn ensure(&self) -> Result<()> {
        no_browser()
    }
    fn open_tab(&self, _: Option<&str>) -> Result<String> {
        no_browser()
    }
    fn close_tab(&self, _: &str) -> Result<()> {
        no_browser()
    }
    fn activate_tab(&self, _: &str) -> Result<()> {
        no_browser()
    }
    fn navigate(&self, _: &str, _: &str) -> Result<()> {
        no_browser()
    }
    fn eval(&self, _: &str, _: &str) -> Result<String> {
        no_browser()
    }
    fn tab_info(&self, _: &str) -> Result<TabInfo> {
        no_browser()
    }
    fn tabs(&self) -> Result<Vec<(String, TabInfo)>> {
        no_browser()
    }
}
