//! Windows, mouse and screen pictures over X11 and EWMH.

use std::sync::OnceLock;
use std::thread::sleep;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ClientMessageEvent, ConnectionExt as _,
    EventMask, ImageFormat, ImageOrder, MOTION_NOTIFY_EVENT, Window,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::{Result, platform};

pub const LEFT: u8 = 1;
pub const MIDDLE: u8 = 2;
pub const RIGHT: u8 = 3;
pub const WHEEL_UP: u8 = 4;
pub const WHEEL_DOWN: u8 = 5;

pub fn connection() -> Result<&'static RustConnection> {
    static CONNECTION: OnceLock<RustConnection> = OnceLock::new();
    if let Some(c) = CONNECTION.get() {
        return Ok(c);
    }
    let (connection, _) = x11rb::connect(None).map_err(platform)?;
    Ok(CONNECTION.get_or_init(|| connection))
}

pub fn root() -> Result<Window> {
    Ok(connection()?.setup().roots[0].root)
}

fn atom(name: &str) -> Result<u32> {
    let cookie = connection()?.intern_atom(false, name.as_bytes()).map_err(platform)?;
    Ok(cookie.reply().map_err(platform)?.atom)
}

/// A property made of 32-bit values; empty when the window does not have it.
fn property(window: Window, name: &str) -> Result<Vec<u32>> {
    let reply = connection()?
        .get_property(false, window, atom(name)?, AtomEnum::ANY, 0, 4096)
        .map_err(platform)?
        .reply()
        .map_err(platform)?;
    Ok(reply.value32().map(Iterator::collect).unwrap_or_default())
}

fn title(window: Window) -> Result<String> {
    let reply = connection()?
        .get_property(false, window, atom("_NET_WM_NAME")?, AtomEnum::ANY, 0, 4096)
        .map_err(platform)?
        .reply()
        .map_err(platform)?;
    Ok(String::from_utf8_lossy(&reply.value).into_owned())
}

pub fn window_pid(window: Window) -> Option<u32> {
    property(window, "_NET_WM_PID").ok()?.first().copied()
}

/// The window this one belongs to: set for dialogs and child windows.
pub fn owner(window: Window) -> Option<Window> {
    let owner = property(window, "WM_TRANSIENT_FOR").ok()?.first().copied()?;
    (owner != 0 && Some(owner) != root().ok()).then_some(owner)
}

/// Windows known to the window manager, topmost first.
pub fn stacking() -> Vec<Window> {
    let mut windows = root().and_then(|r| property(r, "_NET_CLIENT_LIST_STACKING")).unwrap_or_default();
    windows.reverse();
    windows
}

pub fn find_window(pid: u32, name: &str) -> Option<Window> {
    stacking()
        .into_iter()
        .find(|w| window_pid(*w) == Some(pid) && title(*w).is_ok_and(|t| t == name))
}

pub fn active_window() -> Option<Window> {
    let window = property(root().ok()?, "_NET_ACTIVE_WINDOW").ok()?.first().copied()?;
    (window != 0).then_some(window)
}

/// Ask the window manager to do something with a window.
fn request(window: Window, message: &str, data: [u32; 5]) -> Result<()> {
    let event = ClientMessageEvent::new(32, window, atom(message)?, data);
    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
    connection()?.send_event(false, root()?, mask, event).map_err(platform)?;
    connection()?.sync().map_err(platform)
}

/// EWMH source indication: a pager, i.e. a request on behalf of the user. Requests from
/// ordinary applications may be ignored to prevent focus stealing.
const PAGER: u32 = 2;

pub fn activate(window: Window) -> Result<()> {
    request(window, "_NET_ACTIVE_WINDOW", [PAGER, 0, 0, 0, 0])?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while active_window() != Some(window) {
        if Instant::now() >= deadline {
            return Err(platform(format!("window {window:#x} did not become active")));
        }
        sleep(Duration::from_millis(20));
    }
    Ok(())
}

pub fn minimize(window: Window) -> Result<()> {
    const ICONIC_STATE: u32 = 3;
    request(window, "WM_CHANGE_STATE", [ICONIC_STATE, 0, 0, 0, 0])
}

pub fn maximize(window: Window) -> Result<()> {
    const ADD: u32 = 1;
    let (vertical, horizontal) =
        (atom("_NET_WM_STATE_MAXIMIZED_VERT")?, atom("_NET_WM_STATE_MAXIMIZED_HORZ")?);
    activate(window)?;
    request(window, "_NET_WM_STATE", [ADD, vertical, horizontal, PAGER, 0])
}

pub fn close(window: Window) -> Result<()> {
    request(window, "_NET_CLOSE_WINDOW", [0, PAGER, 0, 0, 0])
}

// ── Mouse ─────────────────────────────────────────────────────────────────────

/// Synthetic input through XTEST; `kind` is the X event code.
pub fn fake_input(kind: u8, detail: u8, x: i32, y: i32) -> Result<()> {
    let c = connection()?;
    c.xtest_fake_input(kind, detail, 0, root()?, x as i16, y as i16, 0).map_err(platform)?;
    c.sync().map_err(platform)
}

pub fn move_mouse(x: i32, y: i32) -> Result<()> {
    fake_input(MOTION_NOTIFY_EVENT, 0, x, y)
}

pub fn click(x: i32, y: i32, button: u8, times: u32) -> Result<()> {
    move_mouse(x, y)?;
    for _ in 0..times {
        fake_input(BUTTON_PRESS_EVENT, button, 0, 0)?;
        fake_input(BUTTON_RELEASE_EVENT, button, 0, 0)?;
    }
    Ok(())
}

/// Process of the topmost window at a point: where a click would really land.
pub fn pid_at(x: i32, y: i32) -> Result<Option<u32>> {
    let (c, root) = (connection()?, root()?);
    let (mut window, mut pid) = (root, None);
    loop {
        let child = c
            .translate_coordinates(root, window, x as i16, y as i16)
            .map_err(platform)?
            .reply()
            .map_err(platform)?
            .child;
        if child == x11rb::NONE {
            return Ok(pid);
        }
        pid = window_pid(child).or(pid);
        window = child;
    }
}

// ── Pictures ──────────────────────────────────────────────────────────────────

pub fn capture(x: i32, y: i32, w: u32, h: u32) -> Result<image::RgbaImage> {
    let (c, root) = (connection()?, root()?);
    let image = c
        .get_image(ImageFormat::Z_PIXMAP, root, x as i16, y as i16, w as u16, h as u16, !0)
        .map_err(platform)?
        .reply()
        .map_err(|e| platform(format!("capture_region ({x},{y} {w}x{h}): {e}")))?;
    let setup = c.setup();
    let bits = setup.pixmap_formats.iter().find(|f| f.depth == image.depth).map(|f| f.bits_per_pixel);
    if bits != Some(32) || setup.image_byte_order != ImageOrder::LSB_FIRST {
        return Err(platform(format!("capture_region: unsupported screen depth {}", image.depth)));
    }
    // Pixels come as BGRX, with no padding between the rows at 32 bits per pixel.
    let mut pixels = image.data;
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    image::RgbaImage::from_raw(w, h, pixels)
        .ok_or_else(|| platform("capture_region: buffer size mismatch"))
}
