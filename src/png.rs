//! PNG helpers for guest frames.

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_PNG_EDGE: u32 = 8192;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngInfo {
    pub width: u32,
    pub height: u32,
}

pub fn encode_rgb_png(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > MAX_PNG_EDGE || height > MAX_PNG_EDGE {
        return Err("PNG dimensions are out of bounds".to_owned());
    }
    if rgb.len() != width as usize * height as usize * 3 {
        return Err("PNG pixel buffer length does not match dimensions".to_owned());
    }
    let mut out = Vec::with_capacity(rgb.len() / 8 + 1024);
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(rgb))
        .map_err(|_| "could not encode the guest frame".to_owned())?;
    Ok(out)
}

pub fn inspect_png(bytes: &[u8]) -> Result<PngInfo, String> {
    if bytes.len() < 24 || !bytes.starts_with(PNG_MAGIC) {
        return Err("frame is not a PNG image".to_owned());
    }
    if &bytes[12..16] != b"IHDR" {
        return Err("PNG is missing IHDR".to_owned());
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    if width == 0 || height == 0 || width > MAX_PNG_EDGE || height > MAX_PNG_EDGE {
        return Err("PNG dimensions are out of bounds".to_owned());
    }
    Ok(PngInfo { width, height })
}

#[cfg(test)]
mod tests {
    use super::{encode_rgb_png, inspect_png};

    #[test]
    fn encodes_and_inspects_a_compressed_frame() {
        let png = encode_rgb_png(640, 400, &vec![40; 640 * 400 * 3]).unwrap();
        let info = inspect_png(&png).unwrap();
        assert_eq!((info.width, info.height), (640, 400));
        assert!(png.len() < 40_000, "flat frames must compress well");
    }

    #[test]
    fn rejects_wrong_sizes_and_other_data() {
        assert!(encode_rgb_png(2, 2, &[0; 3]).is_err());
        assert!(encode_rgb_png(0, 2, &[]).is_err());
        assert!(inspect_png(b"not a png").is_err());
    }
}
