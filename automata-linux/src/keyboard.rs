//! Keyboard input through XTEST.
//!
//! X11 has keys, not characters: a character is typed by finding the key and the keyboard
//! layout that produce it, whatever layout is active now.

use std::thread::sleep;
use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::wrapper::ConnectionExt as _;

use crate::x11::{connection, fake_input};
use crate::{Result, platform};

const SHIFT: u32 = 0xffe1;
const RETURN: u32 = 0xff0d;
const TAB: u32 = 0xff09;

#[derive(Debug, PartialEq, Clone)]
enum Token {
    Modifier(u32),
    /// Keys pressed one after another, while the modifiers before them are held.
    Keys(Vec<u32>),
}

/// Same syntax as on Windows: `{ctrl}a`, `{alt}(xy)`, `{enter}`, `ctrl+shift+s`, `{{}`.
fn parse(keys: &str) -> Result<Vec<Token>> {
    if !keys.contains('{') {
        let parts: Vec<&str> = keys.split('+').collect();
        let modifiers = parts.iter().map_while(|p| modifier(p)).collect::<Vec<_>>();
        if !modifiers.is_empty() && modifiers.len() < parts.len() {
            let rest = parts[modifiers.len()..].join("+");
            let mut tokens: Vec<_> = modifiers.into_iter().map(Token::Modifier).collect();
            tokens.push(Token::Keys(rest.chars().map(keysym).collect()));
            return Ok(tokens);
        }
    }
    let mut tokens = vec![];
    let mut rest = keys;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c == '{' {
            // `{}}` is a literal brace, so the name has at least one character.
            let first = rest.chars().next().map_or(0, char::len_utf8);
            let end = rest[first..].find('}').ok_or_else(|| platform(format!("bad keys: {keys:?}")))? + first;
            let name = &rest[..end];
            rest = &rest[end + 1..];
            tokens.push(match (modifier(name), special(name)) {
                (Some(m), _) => Token::Modifier(m),
                (_, Some(k)) => Token::Keys(vec![k]),
                _ => return Err(platform(format!("unknown key {{{name}}}"))),
            });
        } else if c == '(' && matches!(tokens.last(), Some(Token::Modifier(_))) {
            let end = rest.find(')').ok_or_else(|| platform(format!("bad keys: {keys:?}")))?;
            tokens.push(Token::Keys(rest[..end].chars().map(keysym).collect()));
            rest = &rest[end + 1..];
        } else {
            tokens.push(Token::Keys(vec![keysym(c)]));
        }
    }
    Ok(tokens)
}

fn modifier(name: &str) -> Option<u32> {
    Some(match name.to_lowercase().as_str() {
        "ctrl" | "control" => 0xffe3,
        "shift" => SHIFT,
        "alt" => 0xffe9,
        "win" | "lwin" => 0xffeb,
        _ => return None,
    })
}

fn special(name: &str) -> Option<u32> {
    let upper = name.to_uppercase();
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        return (1..=24).contains(&n).then_some(0xffbd + n);
    }
    Some(match upper.as_str() {
        "ENTER" | "RETURN" => RETURN,
        "TAB" => TAB,
        "ESC" | "ESCAPE" => 0xff1b,
        "BACK" | "BACKSPACE" => 0xff08,
        "DEL" | "DELETE" => 0xffff,
        "INS" | "INSERT" => 0xff63,
        "HOME" => 0xff50,
        "LEFT" => 0xff51,
        "UP" => 0xff52,
        "RIGHT" => 0xff53,
        "DOWN" => 0xff54,
        "PRIOR" | "PAGEUP" | "PAGE_UP" => 0xff55,
        "NEXT" | "PAGEDOWN" | "PAGE_DOWN" => 0xff56,
        "END" => 0xff57,
        "SPACE" => 0x20,
        "(" | ")" | "{" | "}" => name.chars().next()? as u32,
        _ => return None,
    })
}

fn keysym(c: char) -> u32 {
    // Cyrillic keysyms go in the order of KOI8, capitals 0x20 after small letters.
    const CYRILLIC: &str = "юабцдефгхийклмнопярстужвьызшэщчъ";
    let small = c.to_lowercase().next().unwrap_or(c);
    if let Some(i) = CYRILLIC.chars().position(|k| k == small) {
        return 0x6c0 + i as u32 + if c == small { 0 } else { 0x20 };
    }
    match c {
        '\n' | '\r' => RETURN,
        '\t' => TAB,
        'ё' => 0x6a3,
        'Ё' => 0x6b3,
        '№' => 0x6b0,
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32,
        _ => 0x0100_0000 + c as u32,
    }
}

struct Keymap {
    first: u8,
    per_key: usize,
    keysyms: Vec<u32>,
}

impl Keymap {
    fn load() -> Result<Self> {
        let c = connection()?;
        let (min, max) = (c.setup().min_keycode, c.setup().max_keycode);
        let map = c.get_keyboard_mapping(min, max - min + 1).map_err(platform)?.reply().map_err(platform)?;
        Ok(Keymap { first: min, per_key: map.keysyms_per_keycode as usize, keysyms: map.keysyms })
    }

    /// Key code, layout number and whether Shift is needed.
    fn find(&self, keysym: u32) -> Option<(u8, u8, bool)> {
        // The first four columns are: layout 0, with Shift, layout 1, with Shift.
        (0..self.per_key.min(4)).find_map(|column| {
            let key = self.keysyms.chunks(self.per_key).position(|k| k[column] == keysym)?;
            Some((self.first + key as u8, column as u8 / 2, column % 2 == 1))
        })
    }

    fn unused(&self) -> Option<u8> {
        let key = self.keysyms.chunks(self.per_key).rposition(|k| k.iter().all(|s| *s == 0))?;
        Some(self.first + key as u8)
    }
}

/// Switches layouts and puts the original one back.
struct Layout {
    original: u8,
    current: u8,
}

const CORE_KEYBOARD: u16 = 0x100;

impl Layout {
    fn load() -> Result<Self> {
        let c = connection()?;
        c.xkb_use_extension(1, 0).map_err(platform)?.reply().map_err(platform)?;
        let state = c.xkb_get_state(CORE_KEYBOARD).map_err(platform)?.reply().map_err(platform)?;
        let original = u8::from(state.locked_group);
        Ok(Layout { original, current: original })
    }

    fn switch(&mut self, layout: u8) -> Result<()> {
        if layout != self.current {
            let c = connection()?;
            let none = Default::default();
            c.xkb_latch_lock_state(CORE_KEYBOARD, none, none, true, xkb::Group::from(layout), none, false, 0)
                .map_err(platform)?;
            c.sync().map_err(platform)?;
            self.current = layout;
        }
        Ok(())
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        let _ = self.switch(self.original);
    }
}

fn press(code: u8) -> Result<()> {
    fake_input(KEY_PRESS_EVENT, code, 0, 0)
}

fn release(code: u8) -> Result<()> {
    fake_input(KEY_RELEASE_EVENT, code, 0, 0)
}

/// Type a character no layout has, by assigning it to an unused key for a moment.
fn type_unmapped(map: &Keymap, keysym: u32) -> Result<()> {
    let code = map.unused().ok_or_else(|| platform("no unused key to type a character with"))?;
    let c = connection()?;
    let assign = |keysym| -> Result<()> {
        c.change_keyboard_mapping(1, code, 2, &[keysym, keysym]).map_err(platform)?;
        c.sync().map_err(platform)?;
        // Applications read the new mapping in their own time.
        sleep(Duration::from_millis(100));
        Ok(())
    };
    assign(keysym)?;
    let typed = press(code).and_then(|_| release(code));
    assign(0)?;
    typed
}

fn send(tokens: &[Token]) -> Result<()> {
    let map = Keymap::load()?;
    let mut layout = Layout::load()?;
    let mut held = vec![];
    let mut send_all = || -> Result<()> {
        for token in tokens {
            match token {
                Token::Modifier(m) => {
                    let (code, ..) = map.find(*m).ok_or_else(|| platform("modifier key not found"))?;
                    press(code)?;
                    held.push(code);
                }
                Token::Keys(keys) => {
                    for &key in keys {
                        let Some((code, group, shift)) = map.find(key) else {
                            type_unmapped(&map, key)?;
                            continue;
                        };
                        layout.switch(group)?;
                        let shift = shift.then(|| map.find(SHIFT)).flatten().map(|(code, ..)| code);
                        shift.map_or(Ok(()), press)?;
                        press(code)?;
                        release(code)?;
                        shift.map_or(Ok(()), release)?;
                    }
                    while let Some(code) = held.pop() {
                        release(code)?;
                    }
                }
            }
        }
        Ok(())
    };
    let result = send_all();
    // A modifier left pressed would break all further input on the machine.
    for code in held {
        let _ = release(code);
    }
    result
}

pub fn press_keys(keys: &str) -> Result<()> {
    send(&parse(keys)?)
}

pub fn type_text(text: &str) -> Result<()> {
    send(&[Token::Keys(text.chars().map(keysym).collect())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_key_syntax() {
        use Token::*;
        const CTRL: u32 = 0xffe3;
        let ok = |keys| parse(keys).unwrap();
        assert_eq!(ok("ctrl+shift+s"), [Modifier(CTRL), Modifier(SHIFT), Keys(vec![b's' as u32])]);
        assert_eq!(ok("{ctrl}{shift}{enter}"), [Modifier(CTRL), Modifier(SHIFT), Keys(vec![RETURN])]);
        assert_eq!(ok("{ctrl}(ac)"), [Modifier(CTRL), Keys(vec![b'a' as u32, b'c' as u32])]);
        assert_eq!(ok("{F4}{}}+"), [Keys(vec![0xffc1]), Keys(vec![b'}' as u32]), Keys(vec![b'+' as u32])]);
        assert!(parse("{nokey}").is_err() && parse("{enter").is_err());
    }

    #[test]
    fn cyrillic_keysyms() {
        assert_eq!(['а', 'я', 'ъ', 'А', 'ё'].map(keysym), [0x6c1, 0x6d1, 0x6df, 0x6e1, 0x6a3]);
    }
}
