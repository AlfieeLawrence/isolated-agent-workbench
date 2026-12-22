use std::{env, process::Command, sync::Mutex};

use serde::{Deserialize, Serialize};

use crate::observe::{DESKTOP_HEIGHT, DESKTOP_WIDTH, DesktopMode};

pub const MAX_INPUT_BYTES: usize = 2048;
pub const MAX_TYPE_CHARS: usize = 256;
pub const GUEST_DISPLAY: &str = ":99";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GuestInputEvent {
    Click { x: u32, y: u32, button: u8 },
    TypeText { text: String },
    Key { key: String },
    Scroll { x: u32, y: u32, delta_y: i32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuestInputResult {
    pub accepted: bool,
    pub kind: String,
    pub guest_display: String,
    pub host_input_passthrough: bool,
}

#[derive(Debug, Default, Clone)]
pub struct SyntheticInputLog {
    pub events: Vec<String>,
    pub cursor_x: u32,
    pub cursor_y: u32,
    pub typed_chars: usize,
}

static SYNTHETIC_LOG: Mutex<SyntheticInputLog> = Mutex::new(SyntheticInputLog {
    events: Vec::new(),
    cursor_x: 0,
    cursor_y: 0,
    typed_chars: 0,
});

pub fn validate_input(event: &GuestInputEvent) -> Result<(), String> {
    match event {
        GuestInputEvent::Click { x, y, button } => {
            validate_coords(*x, *y)?;
            if !matches!(button, 1..=3) {
                return Err("click button must be 1, 2, or 3".to_owned());
            }
        }
        GuestInputEvent::TypeText { text } => {
            if text.is_empty() || text.chars().count() > MAX_TYPE_CHARS {
                return Err("typed text must be between 1 and 256 characters".to_owned());
            }
            if text
                .chars()
                .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
            {
                return Err("typed text contains unsupported control characters".to_owned());
            }
        }
        GuestInputEvent::Key { key } => {
            if !allowed_key(key) {
                return Err("key is not in the guest key allowlist".to_owned());
            }
        }
        GuestInputEvent::Scroll { x, y, delta_y } => {
            validate_coords(*x, *y)?;
            if *delta_y == 0 || delta_y.abs() > 20 {
                return Err("scroll delta must be between -20 and 20 and non-zero".to_owned());
            }
        }
    }
    Ok(())
}

pub fn apply_guest_input(
    mode: DesktopMode,
    event: &GuestInputEvent,
) -> Result<GuestInputResult, String> {
    validate_input(event)?;
    match mode {
        DesktopMode::Synthetic => apply_synthetic(event),
        DesktopMode::Xvfb => apply_x11(event),
    }
}

pub fn synthetic_snapshot() -> SyntheticInputLog {
    SYNTHETIC_LOG
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

fn validate_coords(x: u32, y: u32) -> Result<(), String> {
    if x >= DESKTOP_WIDTH || y >= DESKTOP_HEIGHT {
        Err("input coordinates are outside the guest display".to_owned())
    } else {
        Ok(())
    }
}

fn allowed_key(key: &str) -> bool {
    matches!(
        key,
        "Enter"
            | "Tab"
            | "Escape"
            | "Backspace"
            | "Delete"
            | "ArrowUp"
            | "ArrowDown"
            | "ArrowLeft"
            | "ArrowRight"
            | "Home"
            | "End"
            | "PageUp"
            | "PageDown"
            | " "
    )
}

fn apply_synthetic(event: &GuestInputEvent) -> Result<GuestInputResult, String> {
    let mut log = SYNTHETIC_LOG
        .lock()
        .map_err(|_| "synthetic input log is unavailable".to_owned())?;
    match event {
        GuestInputEvent::Click { x, y, button } => {
            log.cursor_x = *x;
            log.cursor_y = *y;
            log.events.push(format!("click:{button}"));
        }
        GuestInputEvent::TypeText { text } => {
            log.typed_chars = log.typed_chars.saturating_add(text.chars().count());
            log.events.push("type".to_owned());
        }
        GuestInputEvent::Key { key } => {
            log.events.push(format!("key:{key}"));
        }
        GuestInputEvent::Scroll { x, y, delta_y } => {
            log.cursor_x = *x;
            log.cursor_y = *y;
            log.events.push(format!("scroll:{delta_y}"));
        }
    }
    if log.events.len() > 64 {
        let overflow = log.events.len() - 64;
        log.events.drain(0..overflow);
    }
    Ok(GuestInputResult {
        accepted: true,
        kind: event_kind(event).to_owned(),
        guest_display: "synthetic".to_owned(),
        host_input_passthrough: false,
    })
}

fn apply_x11(event: &GuestInputEvent) -> Result<GuestInputResult, String> {
    let display = env::var("DISPLAY").unwrap_or_default();
    if display != GUEST_DISPLAY && display != ":99.0" {
        return Err("guest input is allowed only on the isolated :99 display".to_owned());
    }
    match event {
        GuestInputEvent::Click { x, y, button } => {
            run_xdotool(&["mousemove", "--", &x.to_string(), &y.to_string()])?;
            run_xdotool(&["click", &button.to_string()])?;
        }
        GuestInputEvent::TypeText { text } => {
            run_xdotool(&["type", "--clearmodifiers", "--", text])?;
        }
        GuestInputEvent::Key { key } => {
            run_xdotool(&["key", "--clearmodifiers", xdotool_key(key)])?;
        }
        GuestInputEvent::Scroll { x, y, delta_y } => {
            run_xdotool(&["mousemove", "--", &x.to_string(), &y.to_string()])?;
            let button = if *delta_y < 0 { "4" } else { "5" };
            for _ in 0..delta_y.unsigned_abs() {
                run_xdotool(&["click", button])?;
            }
        }
    }
    Ok(GuestInputResult {
        accepted: true,
        kind: event_kind(event).to_owned(),
        guest_display: GUEST_DISPLAY.to_owned(),
        host_input_passthrough: false,
    })
}

fn run_xdotool(args: &[&str]) -> Result<(), String> {
    let status = Command::new("xdotool")
        .env("DISPLAY", GUEST_DISPLAY)
        .args(args)
        .status()
        .map_err(|_| "could not send input to the guest display".to_owned())?;
    if status.success() {
        Ok(())
    } else {
        Err("guest display rejected the input event".to_owned())
    }
}

fn xdotool_key(key: &str) -> &str {
    match key {
        "Enter" => "Return",
        " " => "space",
        other => other,
    }
}

fn event_kind(event: &GuestInputEvent) -> &'static str {
    match event {
        GuestInputEvent::Click { .. } => "click",
        GuestInputEvent::TypeText { .. } => "type_text",
        GuestInputEvent::Key { .. } => "key",
        GuestInputEvent::Scroll { .. } => "scroll",
    }
}

#[cfg(test)]
mod tests {
    use super::{GuestInputEvent, apply_guest_input, validate_input};
    use crate::observe::DesktopMode;

    #[test]
    fn accepts_bounded_human_input_and_rejects_host_escape_values() {
        let click = GuestInputEvent::Click {
            x: 10,
            y: 20,
            button: 1,
        };
        assert!(validate_input(&click).is_ok());
        let result = apply_guest_input(DesktopMode::Synthetic, &click).unwrap();
        assert!(result.accepted);
        assert!(!result.host_input_passthrough);

        assert!(
            validate_input(&GuestInputEvent::Click {
                x: 5000,
                y: 20,
                button: 1,
            })
            .is_err()
        );
        assert!(
            validate_input(&GuestInputEvent::TypeText {
                text: "a".repeat(300),
            })
            .is_err()
        );
        assert!(
            validate_input(&GuestInputEvent::Key {
                key: "XF86Launch0".to_owned(),
            })
            .is_err()
        );
    }
}
