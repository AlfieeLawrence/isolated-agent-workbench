//! Input that is delivered only to the guest display.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::observe::{DESKTOP_HEIGHT, DESKTOP_WIDTH, Screen};

pub const MAX_INPUT_BYTES: usize = 256 * 1024;
pub const MAX_TYPE_CHARS: usize = 2000;
pub const MAX_PASTE_CHARS: usize = 100_000;

/// Input from the person in the host viewer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GuestInputEvent {
    Click {
        x: u32,
        y: u32,
        button: u8,
    },
    Move {
        x: u32,
        y: u32,
    },
    Button {
        x: u32,
        y: u32,
        button: u8,
        down: bool,
    },
    Scroll {
        x: u32,
        y: u32,
        delta_y: i32,
    },
    TypeText {
        text: String,
    },
    /// A key name with optional modifiers, such as `Enter` or `ctrl+shift+t`.
    Key {
        key: String,
    },
    Paste {
        text: String,
    },
}

impl GuestInputEvent {
    pub fn is_movement(&self) -> bool {
        matches!(self, Self::Move { .. })
    }
}

static SYNTHETIC_LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Events the synthetic test screen received.
pub fn synthetic_log() -> Vec<String> {
    SYNTHETIC_LOG.lock().map(|v| v.clone()).unwrap_or_default()
}

pub fn validate_input(event: &GuestInputEvent) -> Result<(), String> {
    match event {
        GuestInputEvent::Click { x, y, button } | GuestInputEvent::Button { x, y, button, .. } => {
            validate_coords(*x, *y)?;
            if !matches!(button, 1..=3) {
                return Err("mouse button must be 1, 2, or 3".to_owned());
            }
            Ok(())
        }
        GuestInputEvent::Move { x, y } => validate_coords(*x, *y),
        GuestInputEvent::Scroll { x, y, delta_y } => {
            validate_coords(*x, *y)?;
            if *delta_y == 0 || delta_y.abs() > 20 {
                return Err("scroll must be between -20 and 20 and not zero".to_owned());
            }
            Ok(())
        }
        GuestInputEvent::TypeText { text } => validate_text(text, MAX_TYPE_CHARS),
        GuestInputEvent::Paste { text } => validate_text(text, MAX_PASTE_CHARS),
        GuestInputEvent::Key { key } => parse_chord(key).map(|_| ()),
    }
}

pub fn validate_text(text: &str, max: usize) -> Result<(), String> {
    if text.is_empty() || text.chars().count() > max {
        return Err(format!("text must be between 1 and {max} characters"));
    }
    if text
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t' | '\r'))
    {
        return Err("text contains unsupported control characters".to_owned());
    }
    Ok(())
}

pub fn validate_coords(x: u32, y: u32) -> Result<(), String> {
    if x >= DESKTOP_WIDTH || y >= DESKTOP_HEIGHT {
        Err("that point is outside the guest screen".to_owned())
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    pub modifiers: Vec<u32>,
    pub key: u32,
}

/// Turns `ctrl+shift+t` or `Enter` into X key symbols.
pub fn parse_chord(text: &str) -> Result<Chord, String> {
    let bad = || "key is not in the guest key list".to_owned();
    if text.is_empty() || text.len() > 40 {
        return Err(bad());
    }
    let (mods, key) = if text == "+" {
        ("", "+")
    } else if let Some(mods) = text.strip_suffix("++") {
        (mods, "+")
    } else {
        text.rsplit_once('+').unwrap_or(("", text))
    };
    let mut modifiers = Vec::new();
    for name in mods.split('+').filter(|name| !name.is_empty()) {
        let sym = match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => 0xffe3,
            "shift" => 0xffe1,
            "alt" | "option" => 0xffe9,
            "super" | "meta" | "cmd" | "win" => 0xffeb,
            _ => return Err(bad()),
        };
        if !modifiers.contains(&sym) {
            modifiers.push(sym);
        }
    }
    let mut chars = key.chars();
    let key = match (chars.next(), chars.next()) {
        (Some(ch), None) if !ch.is_control() => {
            let ch = if modifiers.is_empty() {
                ch
            } else {
                ch.to_ascii_lowercase()
            };
            keysym(ch)
        }
        _ => match key.to_ascii_lowercase().as_str() {
            "enter" | "return" => 0xff0d,
            "tab" => 0xff09,
            "escape" | "esc" => 0xff1b,
            "backspace" => 0xff08,
            "delete" | "del" => 0xffff,
            "insert" => 0xff63,
            "home" => 0xff50,
            "end" => 0xff57,
            "pageup" | "page_up" => 0xff55,
            "pagedown" | "page_down" => 0xff56,
            "arrowleft" | "left" => 0xff51,
            "arrowup" | "up" => 0xff52,
            "arrowright" | "right" => 0xff53,
            "arrowdown" | "down" => 0xff54,
            "space" => 0x20,
            other => match other.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
                Some(number @ 1..=12) => 0xffbd + number,
                _ => return Err(bad()),
            },
        },
    };
    Ok(Chord { modifiers, key })
}

pub fn keysym(ch: char) -> u32 {
    let code = ch as u32;
    if (0x20..=0x7e).contains(&code) || (0xa0..=0xff).contains(&code) {
        code
    } else {
        0x0100_0000 | code
    }
}

pub fn apply_input(screen: &Screen, event: &GuestInputEvent) -> Result<(), String> {
    validate_input(event)?;
    match screen {
        Screen::Synthetic => {
            if let Ok(mut log) = SYNTHETIC_LOG.lock() {
                log.push(format!("{event:?}"));
                let extra = log.len().saturating_sub(64);
                log.drain(0..extra);
            }
            Ok(())
        }
        #[cfg(target_os = "linux")]
        Screen::X11(display) => match event {
            GuestInputEvent::Click { x, y, button } => {
                display.move_to(*x, *y)?;
                display.click(*button)
            }
            GuestInputEvent::Move { x, y } => display.move_to(*x, *y),
            GuestInputEvent::Button { x, y, button, down } => {
                display.move_to(*x, *y)?;
                display.button(*button, *down)
            }
            GuestInputEvent::Scroll { x, y, delta_y } => {
                display.move_to(*x, *y)?;
                let button = if *delta_y < 0 { 4 } else { 5 };
                for _ in 0..delta_y.unsigned_abs() {
                    display.click(button)?;
                }
                Ok(())
            }
            GuestInputEvent::TypeText { text } => display.type_text(text),
            GuestInputEvent::Key { key } => {
                let chord = parse_chord(key)?;
                display.chord(&chord.modifiers, chord.key)
            }
            GuestInputEvent::Paste { text } => {
                clipboard::set(text)?;
                display.chord(&[0xffe1], 0xff63)
            }
        },
    }
}

#[cfg(target_os = "linux")]
pub mod clipboard {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    use crate::x11::GUEST_DISPLAY;

    /// Fills both guest selections, so Shift+Insert pastes in every program.
    pub fn set(text: &str) -> Result<(), String> {
        for selection in ["clipboard", "primary"] {
            let mut child = Command::new("xclip")
                .env("DISPLAY", GUEST_DISPLAY)
                .args(["-selection", selection, "-in"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| "the guest clipboard is unavailable".to_owned())?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            child
                .wait()
                .map_err(|_| "the guest clipboard is unavailable".to_owned())?;
        }
        Ok(())
    }

    pub fn get() -> Result<String, String> {
        let output = Command::new("timeout")
            .env("DISPLAY", GUEST_DISPLAY)
            .args(["2", "xclip", "-selection", "clipboard", "-out"])
            .stderr(Stdio::null())
            .output()
            .map_err(|_| "the guest clipboard is unavailable".to_owned())?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        let mut end = text.len().min(100_000);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_input_outside_the_guest_screen_and_oversized_text() {
        for bad in [
            GuestInputEvent::Click {
                x: 5000,
                y: 20,
                button: 1,
            },
            GuestInputEvent::Click {
                x: 10,
                y: 20,
                button: 9,
            },
            GuestInputEvent::Move {
                x: 0,
                y: DESKTOP_HEIGHT,
            },
            GuestInputEvent::TypeText {
                text: "a".repeat(MAX_TYPE_CHARS + 1),
            },
            GuestInputEvent::TypeText {
                text: "\u{1b}[A".to_owned(),
            },
            GuestInputEvent::Key {
                key: "XF86Launch0".to_owned(),
            },
            GuestInputEvent::Scroll {
                x: 1,
                y: 1,
                delta_y: 0,
            },
        ] {
            assert!(validate_input(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parses_chords() {
        assert_eq!(parse_chord("Enter").unwrap().key, 0xff0d);
        assert_eq!(parse_chord("f12").unwrap().key, 0xffc9);
        assert_eq!(parse_chord("ctrl++").unwrap().key, '+' as u32);
        let chord = parse_chord("Ctrl+Shift+T").unwrap();
        assert_eq!((chord.modifiers.len(), chord.key), (2, 't' as u32));
        assert!(parse_chord("hyper+x").is_err());
        assert!(parse_chord("f13").is_err());
    }

    #[test]
    fn synthetic_screen_records_accepted_input() {
        let event = GuestInputEvent::Click {
            x: 10,
            y: 20,
            button: 1,
        };
        apply_input(&Screen::Synthetic, &event).unwrap();
        assert!(synthetic_log().iter().any(|line| line.contains("x: 10")));
    }
}
