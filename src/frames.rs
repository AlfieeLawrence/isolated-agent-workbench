//! Frame buffers, change rectangles, scaling, and stale-screen checks.

pub const TILE: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn clamp(self, width: u32, height: u32) -> Option<Self> {
        if self.x >= width || self.y >= height || self.w == 0 || self.h == 0 {
            return None;
        }
        Some(Self {
            w: self.w.min(width - self.x),
            h: self.h.min(height - self.y),
            ..self
        })
    }

    pub fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            w: (self.x + self.w).max(other.x + other.w) - x,
            h: (self.y + self.h).max(other.y + other.h) - y,
        }
    }

    fn area(self) -> u64 {
        u64::from(self.w) * u64::from(self.h)
    }
}

/// Joins rectangles when sending them together costs little more than apart.
pub fn merge(rects: Vec<Rect>) -> Vec<Rect> {
    const OVERHEAD: u64 = 6_000;
    let mut out: Vec<Rect> = Vec::new();
    for mut rect in rects {
        loop {
            let near = out
                .iter()
                .position(|o| o.union(rect).area() <= o.area() + rect.area() + OVERHEAD);
            match near {
                Some(index) => rect = out.swap_remove(index).union(rect),
                None => break,
            }
        }
        out.push(rect);
    }
    if out.len() > 8 {
        let all = out.iter().copied().reduce(Rect::union);
        return all.into_iter().collect();
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Frame {
    /// Shrinks with area averaging so small text stays readable. Never enlarges.
    pub fn fit(&self, max_width: u32, max_height: u32) -> Frame {
        let scale = f64::min(
            f64::from(max_width) / f64::from(self.width),
            f64::from(max_height) / f64::from(self.height),
        );
        if scale >= 1.0 {
            return self.clone();
        }
        let width = ((f64::from(self.width) * scale) as u32).max(1);
        let height = ((f64::from(self.height) * scale) as u32).max(1);
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            let y0 = y * self.height / height;
            let y1 = ((y + 1) * self.height / height).max(y0 + 1);
            for x in 0..width {
                let x0 = x * self.width / width;
                let x1 = ((x + 1) * self.width / width).max(x0 + 1);
                let mut sum = [0u32; 3];
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        let at = ((yy * self.width + xx) * 3) as usize;
                        for (total, value) in sum.iter_mut().zip(&self.rgb[at..at + 3]) {
                            *total += u32::from(*value);
                        }
                    }
                }
                let count = (y1 - y0) * (x1 - x0);
                rgb.extend(sum.map(|total| (total / count) as u8));
            }
        }
        Frame { width, height, rgb }
    }

    /// One hash per 64-pixel tile.
    pub fn tiles(&self) -> Vec<u64> {
        let columns = self.width.div_ceil(TILE) as usize;
        let rows = self.height.div_ceil(TILE) as usize;
        let mut out = vec![0xcbf2_9ce4_8422_2325u64; columns * rows];
        let stride = self.width as usize * 3;
        for (y, line) in self.rgb.chunks_exact(stride).enumerate() {
            let row = y / TILE as usize * columns;
            for (column, part) in line.chunks(TILE as usize * 3).enumerate() {
                let hash = &mut out[row + column];
                for chunk in part.chunks(8) {
                    let mut word = [0u8; 8];
                    word[..chunk.len()].copy_from_slice(chunk);
                    *hash = (*hash ^ u64::from_le_bytes(word))
                        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                        .rotate_left(23);
                }
            }
        }
        out
    }
}

pub fn tile_index(width: u32, x: u32, y: u32) -> usize {
    (y / TILE * width.div_ceil(TILE) + x / TILE) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32) -> Frame {
        Frame {
            width,
            height,
            rgb: vec![10; (width * height * 3) as usize],
        }
    }

    #[test]
    fn a_change_is_seen_only_in_its_own_tile() {
        let before = frame(1280, 800);
        let mut after = before.clone();
        after.rgb[((100 * 1280 + 200) * 3) as usize] = 99;
        let (a, b) = (before.tiles(), after.tiles());
        let changed: Vec<usize> = (0..a.len()).filter(|i| a[*i] != b[*i]).collect();
        assert_eq!(changed, vec![tile_index(1280, 200, 100)]);
    }

    #[test]
    fn scaling_keeps_the_shape_and_never_enlarges() {
        let small = frame(1280, 800).fit(640, 640);
        assert_eq!((small.width, small.height), (640, 400));
        assert_eq!(small.rgb.len(), 640 * 400 * 3);
        assert_eq!(frame(100, 50).fit(1000, 1000).width, 100);
    }

    #[test]
    fn near_rectangles_merge_and_far_ones_do_not() {
        let r = |x, y, w, h| Rect { x, y, w, h };
        assert_eq!(merge(vec![r(0, 0, 10, 10), r(12, 0, 10, 10)]).len(), 1);
        assert_eq!(
            merge(vec![r(0, 0, 200, 200), r(1000, 600, 200, 200)]).len(),
            2
        );
        assert!(r(1300, 0, 5, 5).clamp(1280, 800).is_none());
        assert_eq!(r(1270, 0, 50, 5).clamp(1280, 800).unwrap().w, 10);
    }
}
