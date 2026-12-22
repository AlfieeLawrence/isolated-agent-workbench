use std::{
    env,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    activity::McpActivitySnapshot,
    broker::sha256_hex,
    encoding::base64_encode,
    png::{encode_rgb_png, inspect_png},
};

pub const DESKTOP_WIDTH: u32 = 1280;
pub const DESKTOP_HEIGHT: u32 = 720;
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameMetadata {
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    pub byte_length: usize,
    pub captured_at_epoch_secs: u64,
    pub provider: String,
    pub guest_user: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedFrame {
    pub png: Vec<u8>,
    pub metadata: FrameMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObserveMeta {
    pub schema_version: u8,
    pub available: bool,
    pub host_display_access: bool,
    pub host_input_passthrough: bool,
    pub viewer_input_enabled: bool,
    pub frame: Option<FrameMetadata>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuestSnapshot {
    pub schema_version: u8,
    pub guest_id: String,
    pub phase: String,
    pub desktop_provider: String,
    pub guest_user: String,
    pub host_access: String,
    pub frame_png_base64: String,
    pub frame: FrameMetadata,
    pub activity: McpActivitySnapshot,
}

pub fn capture_frame(mode: DesktopMode) -> Result<CapturedFrame, String> {
    let rgb = match mode {
        DesktopMode::Synthetic => render_synthetic_desktop(),
        DesktopMode::Xvfb => capture_x11_rgb()?,
    };
    let png = encode_rgb_png(DESKTOP_WIDTH, DESKTOP_HEIGHT, &rgb)?;
    if png.len() > MAX_FRAME_BYTES {
        return Err("guest frame exceeded the size limit".to_owned());
    }
    inspect_png(&png)?;
    Ok(CapturedFrame {
        metadata: FrameMetadata {
            width: DESKTOP_WIDTH,
            height: DESKTOP_HEIGHT,
            sha256: sha256_hex(&png),
            byte_length: png.len(),
            captured_at_epoch_secs: now_secs(),
            provider: mode.provider_name().to_owned(),
            guest_user: GUEST_USER.to_owned(),
        },
        png,
    })
}

pub fn snapshot_from_parts(
    mode: DesktopMode,
    frame: &CapturedFrame,
    activity: McpActivitySnapshot,
) -> GuestSnapshot {
    GuestSnapshot {
        schema_version: 1,
        guest_id: "workbench-readonly-guest".to_owned(),
        phase: "guest-desktop".to_owned(),
        desktop_provider: mode.provider_name().to_owned(),
        guest_user: GUEST_USER.to_owned(),
        host_access: "none".to_owned(),
        frame_png_base64: base64_encode(&frame.png),
        frame: frame.metadata.clone(),
        activity,
    }
}

pub fn observe_meta(mode: DesktopMode, frame: &CapturedFrame) -> ObserveMeta {
    ObserveMeta {
        schema_version: 1,
        available: true,
        host_display_access: false,
        host_input_passthrough: false,
        viewer_input_enabled: true,
        frame: Some(frame.metadata.clone()),
        reason: format!(
            "isolated guest display is attached via {}; MCP pixel export stays disabled and human viewer input is host-only",
            mode.provider_name()
        ),
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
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
    draw_text(&mut rgb, 40, 176, "AI INPUT OFF", [20, 28, 36]);
    let clock = format!("UTC {}", now_secs() % 86_400);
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

fn capture_x11_rgb() -> Result<Vec<u8>, String> {
    let display = env::var("DISPLAY").unwrap_or_else(|_| ":99".to_owned());
    if display != ":99" && display != ":99.0" {
        return Err("guest capture is allowed only on the isolated :99 display".to_owned());
    }
    let output = Command::new("xwd")
        .args(["-root", "-silent", "-display", ":99"])
        .output()
        .map_err(|_| "could not capture the guest X11 display".to_owned())?;
    if !output.status.success() {
        return Err("guest X11 capture failed".to_owned());
    }
    if output.stdout.len() > 16 * 1024 * 1024 {
        return Err("guest X11 capture exceeded the size limit".to_owned());
    }
    xwd_to_rgb(&output.stdout)
}

fn xwd_to_rgb(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() < 100 {
        return Err("XWD capture is truncated".to_owned());
    }
    let header_size = read_be_u32(bytes, 0)? as usize;
    let width = read_be_u32(bytes, 16)?;
    let height = read_be_u32(bytes, 20)?;
    let byte_order = read_be_u32(bytes, 28)?;
    let bits_per_pixel = read_be_u32(bytes, 44)?;
    let bytes_per_line = read_be_u32(bytes, 48)? as usize;
    let red_mask = read_be_u32(bytes, 56)?;
    let green_mask = read_be_u32(bytes, 60)?;
    let blue_mask = read_be_u32(bytes, 64)?;
    let ncolors = read_be_u32(bytes, 76)? as usize;
    if width != DESKTOP_WIDTH || height != DESKTOP_HEIGHT {
        return Err("guest display size is not the expected 1280x720".to_owned());
    }
    if header_size < 100 || header_size > bytes.len() {
        return Err("XWD header size is invalid".to_owned());
    }
    let colormap_bytes = ncolors.saturating_mul(12);
    let pixel_offset = header_size
        .checked_add(colormap_bytes)
        .ok_or_else(|| "XWD offset overflow".to_owned())?;
    let pixel_bytes = bytes_per_line
        .checked_mul(height as usize)
        .ok_or_else(|| "XWD pixel buffer overflow".to_owned())?;
    if pixel_offset + pixel_bytes > bytes.len() {
        return Err("XWD pixel data is truncated".to_owned());
    }
    if bits_per_pixel != 24 && bits_per_pixel != 32 {
        return Err("guest XWD pixel format is unsupported".to_owned());
    }

    let mut rgb = vec![0u8; (DESKTOP_WIDTH * DESKTOP_HEIGHT * 3) as usize];
    let pixels = &bytes[pixel_offset..pixel_offset + pixel_bytes];
    let bpp = (bits_per_pixel / 8) as usize;
    for y in 0..height as usize {
        let row = &pixels[y * bytes_per_line..y * bytes_per_line + (width as usize * bpp)];
        for x in 0..width as usize {
            let src = &row[x * bpp..x * bpp + bpp];
            let pixel = match (bpp, byte_order) {
                (4, 0) => u32::from_le_bytes([src[0], src[1], src[2], src[3]]),
                (4, _) => u32::from_be_bytes([src[0], src[1], src[2], src[3]]),
                (3, 0) => u32::from_le_bytes([src[0], src[1], src[2], 0]),
                (3, _) => u32::from_be_bytes([0, src[0], src[1], src[2]]),
                _ => return Err("guest XWD pixel format is unsupported".to_owned()),
            };
            let dest = (y * width as usize + x) * 3;
            rgb[dest] = scale_mask(pixel, red_mask);
            rgb[dest + 1] = scale_mask(pixel, green_mask);
            rgb[dest + 2] = scale_mask(pixel, blue_mask);
        }
    }
    Ok(rgb)
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "XWD header is truncated".to_owned())?;
    Ok(u32::from_be_bytes(slice.try_into().unwrap()))
}

fn scale_mask(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    let value = (pixel & mask) >> shift;
    if max == 0 {
        0
    } else {
        ((value * 255) / max) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::{DesktopMode, capture_frame};
    use crate::png::inspect_png;

    #[test]
    fn synthetic_desktop_produces_a_bounded_png() {
        let frame = capture_frame(DesktopMode::Synthetic).unwrap();
        let info = inspect_png(&frame.png).unwrap();
        assert_eq!(info.width, 1280);
        assert_eq!(info.height, 720);
        assert_eq!(frame.metadata.guest_user, "guest");
        assert_eq!(frame.metadata.provider, "synthetic-framebuffer");
        assert!(frame.metadata.sha256.starts_with("sha256:"));
    }
}
