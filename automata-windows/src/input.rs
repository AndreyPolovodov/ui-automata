/// Raw mouse and keyboard input — no UIA element required.

#[cfg(target_os = "windows")]
pub use windows_impl::*;

#[cfg(target_os = "windows")]
mod windows_impl {
    use std::mem::size_of;

    use uiautomation::inputs::{Keyboard, Parser};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_KEYUP, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

    use crate::mouse::ClickType;

    fn send_mouse_events(events: &[MOUSEINPUT]) {
        let inputs: Vec<INPUT> = events
            .iter()
            .map(|mi| INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 { mi: *mi },
            })
            .collect();
        unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    }

    fn mi(flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS) -> MOUSEINPUT {
        MOUSEINPUT {
            dx: 0,
            dy: 0,
            mouseData: 0,
            dwFlags: flags,
            time: 0,
            dwExtraInfo: 0,
        }
    }

    /// Move the cursor to screen coordinates `(x, y)`.
    pub fn mouse_move(x: i32, y: i32) -> Result<(), String> {
        unsafe { SetCursorPos(x, y) }.map_err(|e| format!("SetCursorPos failed: {e}"))
    }

    /// Press the left button at `(x1, y1)`, move to `(x2, y2)`, then release.
    pub fn mouse_drag(x1: i32, y1: i32, x2: i32, y2: i32) -> Result<(), String> {
        mouse_move(x1, y1)?;
        send_mouse_events(&[mi(MOUSEEVENTF_LEFTDOWN)]);
        std::thread::sleep(std::time::Duration::from_millis(500));
        mouse_move(x2, y2)?;
        std::thread::sleep(std::time::Duration::from_millis(500));
        send_mouse_events(&[mi(MOUSEEVENTF_LEFTUP)]);
        Ok(())
    }

    /// Move the cursor to `(x, y)` and send a click.
    pub fn mouse_click(x: i32, y: i32, button: ClickType) -> Result<(), String> {
        mouse_move(x, y)?;
        click_here(button);
        Ok(())
    }

    /// Send a click at the current cursor position.
    pub(crate) fn click_here(button: ClickType) {
        match button {
            ClickType::Left => {
                send_mouse_events(&[mi(MOUSEEVENTF_LEFTDOWN), mi(MOUSEEVENTF_LEFTUP)]);
            }
            ClickType::Right => {
                send_mouse_events(&[mi(MOUSEEVENTF_RIGHTDOWN), mi(MOUSEEVENTF_RIGHTUP)]);
            }
            ClickType::Double => {
                send_mouse_events(&[
                    mi(MOUSEEVENTF_LEFTDOWN),
                    mi(MOUSEEVENTF_LEFTUP),
                    mi(MOUSEEVENTF_LEFTDOWN),
                    mi(MOUSEEVENTF_LEFTUP),
                ]);
            }
            ClickType::Triple => {
                send_mouse_events(&[
                    mi(MOUSEEVENTF_LEFTDOWN),
                    mi(MOUSEEVENTF_LEFTUP),
                    mi(MOUSEEVENTF_LEFTDOWN),
                    mi(MOUSEEVENTF_LEFTUP),
                    mi(MOUSEEVENTF_LEFTDOWN),
                    mi(MOUSEEVENTF_LEFTUP),
                ]);
            }
            ClickType::Middle => {
                send_mouse_events(&[mi(MOUSEEVENTF_MIDDLEDOWN), mi(MOUSEEVENTF_MIDDLEUP)]);
            }
        }
    }

    /// Move the mouse to `(x, y)` then scroll the wheel.
    /// `delta_x` scrolls horizontally (positive = right), `delta_y` vertically (positive = up).
    /// Each unit is one wheel detent (120 Windows scroll units).
    pub fn mouse_scroll(x: i32, y: i32, delta_x: i32, delta_y: i32) -> Result<(), String> {
        mouse_move(x, y)?;
        if delta_y != 0 {
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: (delta_y * 120) as u32,
                        dwFlags: MOUSEEVENTF_WHEEL,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
        }
        if delta_x != 0 {
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: (delta_x * 120) as u32,
                        dwFlags: MOUSEEVENTF_HWHEEL,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
        }
        Ok(())
    }

    /// Press keys, not characters: `e` is the E key whatever the keyboard layout is, as when a
    /// person presses it. Letters, digits and `;=,-./[]\'` with the backtick stand for the keys
    /// of the US keyboard; use [`type_text`] for text.
    ///
    /// Modifiers: `{ctrl}v`, `{alt}{f4}`, `{shift}(ab)` (`()` groups keys held with the modifier).
    /// Special keys: `{enter}`, `{tab}`, `{esc}`, `{home}`, `{end}`, `{delete}`, `{backspace}`, `{up}`, `{down}`.
    pub fn key_press(keys: &str) -> Result<(), String> {
        for chord in parse_keys(&normalise_key(keys))? {
            press_chord(&chord).map_err(|e| format!("key_press failed: {e}"))?;
        }
        Ok(())
    }

    #[derive(Debug, PartialEq)]
    enum Key {
        /// `{enter}`: uiautomation knows these names.
        Named(String),
        /// Virtual key code. uiautomation takes a letter for a character and looks for it in the
        /// current layout; a Russian one has no Latin letters, so no key would be pressed.
        Code(u8),
    }

    /// Keys pressed one by one while the modifiers (`{ctrl}{shift}`) are held.
    #[derive(Debug, PartialEq)]
    struct Chord {
        modifiers: String,
        keys: Vec<Key>,
    }

    fn parse_keys(keys: &str) -> Result<Vec<Chord>, String> {
        let mut chords = vec![];
        let mut modifiers = String::new();
        let mut group: Option<Vec<Key>> = None;
        let mut rest = keys;
        while let Some(ch) = rest.chars().next() {
            let key = if ch == '{' {
                let end = rest.find('}').ok_or_else(|| format!("no closing brace in {keys:?}"))?;
                let (name, tail) = rest.split_at(end + 1);
                rest = tail;
                let parsed = Parser::new(false)
                    .parse_input(name)
                    .ok()
                    // Key names are longer than one character; {(} is the character itself.
                    .filter(|_| name.chars().count() > 3)
                    .ok_or_else(|| format!("unknown key {name:?} in {keys:?}"))?;
                if parsed.iter().all(|input| input.is_holdkey_only()) {
                    modifiers.push_str(name);
                    continue;
                }
                Key::Named(name.to_string())
            } else {
                rest = &rest[ch.len_utf8()..];
                if ch == '(' && group.is_none() && !modifiers.is_empty() {
                    group = Some(vec![]);
                    continue;
                }
                if ch == ')' && group.is_some() {
                    let keys = group.take().unwrap_or_default();
                    chords.push(Chord { modifiers: std::mem::take(&mut modifiers), keys });
                    continue;
                }
                Key::Code(key_code(ch).ok_or_else(|| {
                    format!(
                        "no key for {ch:?} in {keys:?}: use TypeText for text, \
                         or name the key, such as {{shift}}/ for a question mark"
                    )
                })?)
            };
            match &mut group {
                Some(group) => group.push(key),
                None => chords.push(Chord {
                    modifiers: std::mem::take(&mut modifiers),
                    keys: vec![key],
                }),
            }
        }
        if group.is_some() {
            return Err(format!("no closing parenthesis in {keys:?}"));
        }
        if !modifiers.is_empty() {
            // A modifier pressed alone, such as {alt} for the menu.
            chords.push(Chord { modifiers, keys: vec![] });
        }
        Ok(chords)
    }

    /// Code of the key that has `ch` on the US keyboard. The Russian layout has the same codes.
    fn key_code(ch: char) -> Option<u8> {
        Some(match ch.to_ascii_uppercase() {
            c @ ('A'..='Z' | '0'..='9' | ' ') => c as u8,
            ';' => 0xBA,
            '=' => 0xBB,
            ',' => 0xBC,
            '-' => 0xBD,
            '.' => 0xBE,
            '/' => 0xBF,
            '`' => 0xC0,
            '[' => 0xDB,
            '\\' => 0xDC,
            ']' => 0xDD,
            '\'' => 0xDE,
            _ => return None,
        })
    }

    fn press_chord(chord: &Chord) -> uiautomation::Result<()> {
        // Releases the modifiers when dropped, also after an error.
        let mut held = Keyboard::new();
        if !chord.modifiers.is_empty() {
            held.begin_hold_keys(&chord.modifiers)?;
        }
        for key in &chord.keys {
            match key {
                Key::Named(name) => Keyboard::new().send_keys(name)?,
                Key::Code(code) => press_code(*code)?,
            }
        }
        held.end_hold_keys()
    }

    fn press_code(code: u8) -> uiautomation::Result<()> {
        /// The pause that uiautomation makes after each event.
        const PAUSE: std::time::Duration = std::time::Duration::from_millis(50);
        for flags in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] {
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(code.into()),
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            };
            if unsafe { SendInput(&[input], size_of::<INPUT>() as i32) } == 0 {
                return Err(windows::core::Error::from_win32().to_string().into());
            }
            std::thread::sleep(PAUSE);
        }
        Ok(())
    }

    /// Convert `ctrl+shift+a` style combos to uiautomation `{ctrl}{shift}a` syntax.
    /// Passes through strings that already contain `{` unchanged.
    fn normalise_key(keys: &str) -> std::borrow::Cow<'_, str> {
        if keys.contains('{') {
            return std::borrow::Cow::Borrowed(keys);
        }
        const MODIFIERS: &[&str] = &["ctrl", "alt", "shift", "win"];
        let parts: Vec<&str> = keys.split('+').collect();
        let (mods, rest) = parts.split_at(
            parts
                .iter()
                .take_while(|p| MODIFIERS.contains(&p.to_lowercase().as_str()))
                .count(),
        );
        if mods.is_empty() {
            return std::borrow::Cow::Borrowed(keys);
        }
        let mut out = String::new();
        for m in mods {
            out.push('{');
            out.push_str(&m.to_lowercase());
            out.push('}');
        }
        out.push_str(&rest.join("+"));
        std::borrow::Cow::Owned(out)
    }

    /// Type Unicode text at the current keyboard focus, character by character.
    pub fn type_text(text: &str) -> Result<(), String> {
        uiautomation::inputs::Keyboard::new()
            .send_text(text)
            .map_err(|e| format!("type_text failed: {e}"))
    }

    #[cfg(test)]
    mod tests {
        use super::{Chord, Key, normalise_key, parse_keys};

        fn chord(modifiers: &str, keys: Vec<Key>) -> Chord {
            Chord { modifiers: modifiers.into(), keys }
        }

        fn named(name: &str) -> Key {
            Key::Named(name.into())
        }

        #[test]
        fn letters_digits_and_signs_are_key_codes() {
            for (keys, code) in [("e", b'E'), ("E", b'E'), ("7", b'7'), ("/", 0xBF), ("[", 0xDB)] {
                assert_eq!(parse_keys(keys), Ok(vec![chord("", vec![Key::Code(code)])]));
            }
        }

        #[test]
        fn modifiers_hold_the_next_key_only() {
            assert_eq!(
                parse_keys("{ctrl}{shift}ea{enter}"),
                Ok(vec![
                    chord("{ctrl}{shift}", vec![Key::Code(b'E')]),
                    chord("", vec![Key::Code(b'A')]),
                    chord("", vec![named("{enter}")]),
                ])
            );
        }

        #[test]
        fn modifiers_hold_a_group() {
            assert_eq!(
                parse_keys("{ctrl}(k{f4})c"),
                Ok(vec![
                    chord("{ctrl}", vec![Key::Code(b'K'), named("{f4}")]),
                    chord("", vec![Key::Code(b'C')]),
                ])
            );
        }

        #[test]
        fn modifier_alone_is_pressed() {
            assert_eq!(parse_keys("{alt}"), Ok(vec![chord("{alt}", vec![])]));
        }

        #[test]
        fn plus_syntax() {
            let expected = Ok(vec![chord("{ctrl}{shift}", vec![Key::Code(b'S')])]);
            assert_eq!(parse_keys(&normalise_key("ctrl+shift+s")), expected);
        }

        /// A character that is not on a key of its own is an error, not text.
        #[test]
        fn text_and_bad_syntax_are_rejected() {
            for keys in ["у", "?", "{ctrl}у", "(", "{nokey}", "{ctrl", "{ctrl}(a", "{{}", "{}}", "{(}"] {
                assert!(parse_keys(keys).is_err(), "{keys}");
            }
        }
    }
}

// ── Non-Windows stubs ──────────────────────────────────────────────────────────

#[cfg(not(target_os = "windows"))]
pub fn mouse_move(_x: i32, _y: i32) -> Result<(), String> {
    Err("mouse_move is only supported on Windows".into())
}

#[cfg(not(target_os = "windows"))]
pub fn mouse_drag(_x1: i32, _y1: i32, _x2: i32, _y2: i32) -> Result<(), String> {
    Err("mouse_drag is only supported on Windows".into())
}

#[cfg(not(target_os = "windows"))]
pub fn mouse_click(_x: i32, _y: i32, _button: crate::ClickType) -> Result<(), String> {
    Err("mouse_click is only supported on Windows".into())
}

#[cfg(not(target_os = "windows"))]
pub fn mouse_scroll(_x: i32, _y: i32, _delta_x: i32, _delta_y: i32) -> Result<(), String> {
    Err("mouse_scroll is only supported on Windows".into())
}

#[cfg(not(target_os = "windows"))]
pub fn key_press(_keys: &str) -> Result<(), String> {
    Err("key_press is only supported on Windows".into())
}

#[cfg(not(target_os = "windows"))]
pub fn type_text(_text: &str) -> Result<(), String> {
    Err("type_text is only supported on Windows".into())
}
