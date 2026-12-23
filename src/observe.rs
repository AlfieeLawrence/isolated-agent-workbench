use std::env;
#[cfg(target_os = "linux")]
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{
    broker::sha256_hex,
    encoding::base64_encode,
    frames::Frame,
    png::encode_rgb_png,
    session::{SessionView, now_ms},
};
#[cfg(target_os = "linux")]
use crate::{frames::Rect, x11::Display};

pub const DESKTOP_WIDTH: u32 = 1280;
pub const DESKTOP_HEIGHT: u32 = 800;
pub const MAX_FRAME_BYTES: usize = 4_000_000;
pub const MAX_SNAPSHOT_BYTES: usize = 8_000_000;
pub const GUEST_USER: &str = "guest";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopMode {
    Xvfb,
    Synthetic,
}

impl DesktopMode {
    pub fn from_env() -> Self {
        match env::var("WORKBENCH_DESKTOP_MODE").ok().as_deref() {
            Some("xvfb") => Self::Xvfb,
            Some("synthetic") => Self::Synthetic,
            _ if env::var("DISPLAY").ok().filter(|v| !v.is_empty()).is_some() => Self::Xvfb,
            _ => Self::Synthetic,
        }
    }

    pub fn provider_name(self) -> &'static str {
        match self {
            Self::Xvfb => "xvfb-isolated",
            Self::Synthetic => "synthetic-framebuffer",
        }
    }
}

/// The guest screen. The synthetic one exists for tests without an X server.
#[derive(Clone)]
pub enum Screen {
    Synthetic,
    #[cfg(target_os = "linux")]
    X11(Arc<Display>),
}

impl Screen {
    pub fn open(mode: DesktopMode) -> Result<Self, String> {
        match mode {
            DesktopMode::Synthetic => Ok(Self::Synthetic),
            #[cfg(target_os = "linux")]
            DesktopMode::Xvfb => {
                let display = Display::open()?;
                if (display.width, display.height) != (DESKTOP_WIDTH, DESKTOP_HEIGHT) {
                    return Err("the guest display has an unexpected size".to_owned());
                }
                Ok(Self::X11(Arc::new(display)))
            }
            #[cfg(not(target_os = "linux"))]
            DesktopMode::Xvfb => Err("the guest desktop runs only on Linux".to_owned()),
        }
    }

    pub fn capture(&self) -> Result<Frame, String> {
        match self {
            Self::Synthetic => Ok(Frame {
                width: DESKTOP_WIDTH,
                height: DESKTOP_HEIGHT,
                rgb: render_synthetic_desktop(),
            }),
            #[cfg(target_os = "linux")]
            Self::X11(display) => display.capture(Rect {
                x: 0,
                y: 0,
                w: display.width,
                h: display.height,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameMetadata {
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    pub byte_length: usize,
    pub captured_at_ms: u64,
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuestSnapshot {
    pub schema_version: u8,
    pub host_access: String,
    pub frame_png_base64: String,
    pub frame: FrameMetadata,
    pub session: SessionView,
}

pub fn snapshot(
    mode: DesktopMode,
    frame: &Frame,
    session: SessionView,
) -> Result<GuestSnapshot, String> {
    let png = encode_rgb_png(frame.width, frame.height, &frame.rgb)?;
    if png.len() > MAX_FRAME_BYTES {
        return Err("guest frame exceeded the size limit".to_owned());
    }
    Ok(GuestSnapshot {
        schema_version: 2,
        host_access: "none".to_owned(),
        frame: FrameMetadata {
            width: frame.width,
            height: frame.height,
            sha256: sha256_hex(&png),
            byte_length: png.len(),
            captured_at_ms: now_ms(),
            provider: mode.provider_name().to_owned(),
        },
        frame_png_base64: base64_encode(&png),
        session,
    })
}

fn render_synthetic_desktop() -> Vec<u8> {
    let mut rgb = vec![0u8; (DESKTOP_WIDTH * DESKTOP_HEIGHT * 3) as usize];
    fill_rect(&mut rgb, 0, 0, DESKTOP_WIDTH, DESKTOP_HEIGHT, [28, 42, 58]);
    fill_rect(&mut rgb, 0, 0, DESKTOP_WIDTH, 36, [18, 24, 32]);
    fill_rect(&mut rgb, 24, 72, 520, 220, [236, 239, 241]);
    fill_rect(&mut rgb, 24, 72, 520, 28, [46, 90, 136]);
    draw_text(&mut rgb, 16, 12, "ISOLATED GUEST DESKTOP", [230, 236, 240]);
    draw_text(&mut rgb, 36, 80, "HUMAN INPUT", [255, 255, 255]);
    draw_text(&mut rgb, 40, 120, "USER GUEST", [20, 28, 36]);
    draw_text(&mut rgb, 40, 148, "NO HOST DISPLAY", [20, 28, 36]);
    draw_text(&mut rgb, 40, 176, "SYNTHETIC TEST SCREEN", [20, 28, 36]);
    let clock = format!("UTC {}", now_ms() / 1000 % 86_400);
    draw_text(&mut rgb, 40, 214, &clock, [20, 28, 36]);
    rgb
}

fn fill_rect(rgb: &mut [u8], x: u32, y: u32, w: u32, h: u32, color: [u8; 3]) {
    for yy in y..(y + h).min(DESKTOP_HEIGHT) {
        for xx in x..(x + w).min(DESKTOP_WIDTH) {
            let idx = ((yy * DESKTOP_WIDTH + xx) * 3) as usize;
            rgb[idx..idx + 3].copy_from_slice(&color);
        }
    }
}

fn draw_text(rgb: &mut [u8], x: u32, y: u32, text: &str, color: [u8; 3]) {
    let mut cursor = x;
    for ch in text.chars() {
        draw_glyph(rgb, cursor, y, ch, color);
        cursor = cursor.saturating_add(8);
        if cursor + 8 >= DESKTOP_WIDTH {
            break;
        }
    }
}

fn draw_glyph(rgb: &mut [u8], x: u32, y: u32, ch: char, color: [u8; 3]) {
    let glyph = glyph_bits(ch);
    for (row, bits) in glyph.iter().enumerate() {
        for col in 0..5 {
            if bits & (1 << (4 - col)) != 0 {
                let xx = x + col;
                let yy = y + row as u32;
                if xx < DESKTOP_WIDTH && yy < DESKTOP_HEIGHT {
                    let idx = ((yy * DESKTOP_WIDTH + xx) * 3) as usize;
                    rgb[idx..idx + 3].copy_from_slice(&color);
                }
            }
        }
    }
}

fn glyph_bits(ch: char) -> [u8; 7] {
    match ch {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0E],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x0E, 0x11, 0x01, 0x06, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        _ => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{encoding::base64_decode, png::inspect_png};

    #[test]
    fn synthetic_frame_is_a_valid_png_without_host_paths() {
        let frame = Screen::open(DesktopMode::Synthetic)
            .unwrap()
            .capture()
            .unwrap();
        let shot = snapshot(DesktopMode::Synthetic, &frame, SessionView::default()).unwrap();
        let info = inspect_png(&base64_decode(&shot.frame_png_base64).unwrap()).unwrap();
        assert_eq!((info.width, info.height), (DESKTOP_WIDTH, DESKTOP_HEIGHT));
        assert_eq!(shot.host_access, "none");
        let text = serde_json::to_string(&shot).unwrap();
        assert!(!text.contains("/Users/") && !text.contains("C:\\\\"));
    }
}
