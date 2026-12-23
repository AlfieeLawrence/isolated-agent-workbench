//! Direct connection to the guest's own X server. It refuses any other display.

use std::sync::atomic::{AtomicUsize, Ordering};

use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        damage::{self, ConnectionExt as _},
        xfixes::ConnectionExt as _,
        xproto::{ConnectionExt as _, ImageFormat, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, Window},
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

use crate::{
    frames::{Frame, Rect},
    input::keysym,
};

pub const GUEST_DISPLAY: &str = ":99";
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;
const SHIFT: u32 = 0xffe1;

pub struct Display {
    conn: RustConnection,
    root: Window,
    pub width: u32,
    pub height: u32,
}

fn lost<E>(_: E) -> String {
    "the guest display is unavailable".to_owned()
}

impl Display {
    pub fn open() -> Result<Self, String> {
        let (conn, index) = x11rb::connect(Some(GUEST_DISPLAY))
            .map_err(|_| "the guest desktop is still starting")?;
        let screen = &conn.setup().roots[index];
        let (root, width, height) = (
            screen.root,
            u32::from(screen.width_in_pixels),
            u32::from(screen.height_in_pixels),
        );
        Ok(Self {
            conn,
            root,
            width,
            height,
        })
    }

    pub fn capture(&self, rect: Rect) -> Result<Frame, String> {
        let data = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                rect.x as i16,
                rect.y as i16,
                rect.w as u16,
                rect.h as u16,
                !0,
            )
            .map_err(lost)?
            .reply()
            .map_err(lost)?
            .data;
        let pixels = (rect.w * rect.h) as usize;
        if data.len() < pixels * 4 {
            return Err("the guest display has an unsupported pixel format".to_owned());
        }
        let mut rgb = vec![0u8; pixels * 3];
        for (out, px) in rgb
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(data.as_chunks::<4>().0)
        {
            out[0] = px[2];
            out[1] = px[1];
            out[2] = px[0];
        }
        Ok(Frame {
            width: rect.w,
            height: rect.h,
            rgb,
        })
    }

    pub fn full(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: self.width,
            h: self.height,
        }
    }

    /// Starts change tracking and returns a tracker for `changes`.
    pub fn track_changes(&self) -> Result<Tracker, String> {
        self.conn
            .damage_query_version(1, 1)
            .map_err(lost)?
            .reply()
            .map_err(lost)?;
        self.conn
            .xfixes_query_version(5, 0)
            .map_err(lost)?
            .reply()
            .map_err(lost)?;
        let id = self.conn.generate_id().map_err(lost)?;
        let region = self.conn.generate_id().map_err(lost)?;
        self.conn
            .damage_create(id, self.root, damage::ReportLevel::NON_EMPTY)
            .map_err(lost)?;
        self.conn.xfixes_create_region(region, &[]).map_err(lost)?;
        self.conn.flush().map_err(lost)?;
        Ok(Tracker { id, region })
    }

    /// Blocks until something on the guest screen changes.
    pub fn wait_for_change(&self) -> Result<(), String> {
        loop {
            if let Event::DamageNotify(_) = self.conn.wait_for_event().map_err(lost)? {
                return Ok(());
            }
        }
    }

    pub fn changes(&self, tracker: &Tracker) -> Result<Vec<Rect>, String> {
        self.conn
            .damage_subtract(tracker.id, x11rb::NONE, tracker.region)
            .map_err(lost)?;
        let region = self
            .conn
            .xfixes_fetch_region(tracker.region)
            .map_err(lost)?
            .reply()
            .map_err(lost)?;
        Ok(region
            .rectangles
            .iter()
            .filter_map(|r| {
                Rect {
                    x: r.x.max(0) as u32,
                    y: r.y.max(0) as u32,
                    w: u32::from(r.width),
                    h: u32::from(r.height),
                }
                .clamp(self.width, self.height)
            })
            .collect())
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<(), String> {
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, x, y, 0)
            .map(|_| ())
            .map_err(lost)
    }

    fn sync(&self) -> Result<(), String> {
        self.conn
            .get_input_focus()
            .map_err(lost)?
            .reply()
            .map(|_| ())
            .map_err(lost)
    }

    pub fn move_to(&self, x: u32, y: u32) -> Result<(), String> {
        self.fake(MOTION, 0, x as i16, y as i16)?;
        self.sync()
    }

    pub fn button(&self, button: u8, down: bool) -> Result<(), String> {
        self.fake(
            if down { BUTTON_PRESS } else { BUTTON_RELEASE },
            button,
            0,
            0,
        )?;
        self.sync()
    }

    pub fn click(&self, button: u8) -> Result<(), String> {
        self.button(button, true)?;
        self.button(button, false)
    }

    fn keymap(&self) -> Result<Keymap, String> {
        let (min, max) = (self.conn.setup().min_keycode, self.conn.setup().max_keycode);
        let reply = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(lost)?
            .reply()
            .map_err(lost)?;
        Ok(Keymap {
            min,
            per: reply.keysyms_per_keycode as usize,
            syms: reply.keysyms,
        })
    }

    pub fn chord(&self, modifiers: &[u32], key: u32) -> Result<(), String> {
        let map = self.keymap()?;
        let (code, shifted) = map
            .find(key)
            .ok_or("that key is not available in the guest")?;
        let mut held = Vec::new();
        for sym in modifiers {
            held.push(map.find(*sym).ok_or("modifier is not available")?.0);
        }
        if shifted && !modifiers.contains(&SHIFT) {
            held.push(map.find(SHIFT).ok_or("modifier is not available")?.0);
        }
        for code in &held {
            self.fake(KEY_PRESS_EVENT, *code, 0, 0)?;
        }
        self.fake(KEY_PRESS_EVENT, code, 0, 0)?;
        self.fake(KEY_RELEASE_EVENT, code, 0, 0)?;
        for code in held.iter().rev() {
            self.fake(KEY_RELEASE_EVENT, *code, 0, 0)?;
        }
        self.sync()
    }

    /// Gives a spare key the symbol for a character the guest keyboard lacks.
    /// The key keeps it, because programs read the layout after the key arrives.
    fn teach(&self, map: &Keymap, sym: u32) -> Result<u8, String> {
        static TURN: AtomicUsize = AtomicUsize::new(0);
        let spare = map.spare();
        let code = *spare
            .iter()
            .find(|(_, unused)| *unused)
            .or_else(|| spare.get(TURN.fetch_add(1, Ordering::Relaxed) % spare.len().max(1)))
            .map(|(code, _)| code)
            .ok_or("that character is not available in the guest")?;
        self.conn
            .change_keyboard_mapping(1, code, 2, &[sym, sym])
            .map_err(lost)?;
        self.sync()?;
        std::thread::sleep(std::time::Duration::from_millis(40));
        Ok(code)
    }

    pub fn type_text(&self, text: &str) -> Result<(), String> {
        let mut map = self.keymap()?;
        let shift = map.find(SHIFT).ok_or("modifier is not available")?.0;
        for (index, ch) in text.chars().enumerate() {
            let sym = match ch {
                '\n' => 0xff0d,
                '\t' => 0xff09,
                other => keysym(other),
            };
            match map.find(sym) {
                Some((code, shifted)) => {
                    if shifted {
                        self.fake(KEY_PRESS_EVENT, shift, 0, 0)?;
                    }
                    self.fake(KEY_PRESS_EVENT, code, 0, 0)?;
                    self.fake(KEY_RELEASE_EVENT, code, 0, 0)?;
                    if shifted {
                        self.fake(KEY_RELEASE_EVENT, shift, 0, 0)?;
                    }
                }
                None => {
                    let code = self.teach(&map, sym)?;
                    self.fake(KEY_PRESS_EVENT, code, 0, 0)?;
                    self.fake(KEY_RELEASE_EVENT, code, 0, 0)?;
                    map = self.keymap()?;
                }
            }
            if index % 24 == 23 {
                self.sync()?;
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
        }
        self.sync()
    }
}

pub struct Tracker {
    id: u32,
    region: u32,
}

struct Keymap {
    min: u8,
    per: usize,
    syms: Vec<u32>,
}

impl Keymap {
    /// Keys with no symbol, and keys that `teach` filled earlier.
    fn spare(&self) -> Vec<(u8, bool)> {
        self.syms
            .chunks_exact(self.per)
            .enumerate()
            .filter_map(|(index, keys)| {
                let code = self.min + index as u8;
                let unused = keys.iter().all(|sym| *sym == 0);
                let taught = keys.len() > 1
                    && keys[0] == keys[1]
                    && (0xa0..0xfd00).contains(&(keys[0] & 0xffff))
                    && keys[0] < 0x0200_0000;
                (unused || taught).then_some((code, unused))
            })
            .collect()
    }

    fn find(&self, sym: u32) -> Option<(u8, bool)> {
        for level in 0..self.per.min(2) {
            for (index, keys) in self.syms.chunks_exact(self.per).enumerate() {
                if keys[level] == sym {
                    return Some((self.min + index as u8, level == 1));
                }
            }
        }
        None
    }
}
