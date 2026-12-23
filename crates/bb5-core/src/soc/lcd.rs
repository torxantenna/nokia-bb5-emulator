//! Display bus at 0x20022200 and the two panels on it.
//!
//! Both panels take MIPI DCS commands. The fitted driver chips are unknown (docs/MISSING.md), so
//! this implements the command set the firmware uses, not a specific part.

/// Both glasses sit upside down in the phone: for these driver chips the firmware mirrors both axes, and
/// text only comes out upright if the mounting undoes that.
const MOUNTING: u8 = 0xc0;

/// Refresh period and vertical blanking time. Assumed: 60 Hz is typical for such panels.
const FRAME: u64 = super::timer::CPU_HZ / 60;
const BLANKING: u64 = super::timer::CPU_HZ / 1000;

/// A DCS display controller with its frame memory.
pub struct Panel {
    pub width: usize,
    pub height: usize,
    /// Columns and rows of controller memory beyond each edge of the glass.
    margin: (usize, usize),
    /// 0x00RRGGBB per visible pixel.
    pub pixels: Vec<u32>,
    /// Bumped on every write to frame memory.
    pub changes: u64,
    pub sleeping: bool,
    pub on: bool,
    /// Registers loaded (bit 7) and functions working (bit 6). A good panel inverts both on every
    /// sleep-out command, even when already awake; the firmware resets the display if they stay the
    /// same.
    self_test: u8,
    /// The tearing signal is enabled.
    tearing: bool,
    partial: bool,
    idle: bool,
    inverted: bool,
    address_mode: u8,
    pixel_format: u8,
    /// First and last column, then first and last row.
    window: [[u16; 2]; 2],
    cursor: (u16, u16),
    id: [u8; 3],
    command: u8,
    params: Vec<u8>,
    /// Commands without behaviour here, for reports.
    pub unknown: Vec<u8>,
}

impl Panel {
    pub fn new(width: usize, height: usize, margin: (usize, usize), id: [u8; 3]) -> Self {
        Panel {
            width,
            height,
            margin,
            pixels: vec![0; width * height],
            changes: 0,
            sleeping: true,
            on: false,
            self_test: 0,
            tearing: false,
            partial: false,
            idle: false,
            inverted: false,
            address_mode: 0,
            pixel_format: 6,
            window: [[0, (width + 2 * margin.0) as u16 - 1], [0, (height + 2 * margin.1) as u16 - 1]],
            cursor: (0, 0),
            id,
            command: 0,
            params: Vec::new(),
            unknown: Vec::new(),
        }
    }

    /// Reset keeps frame memory, as real controllers do.
    pub fn reset(&mut self) {
        let fresh = Panel::new(self.width, self.height, self.margin, self.id);
        let old = std::mem::replace(self, fresh);
        (self.pixels, self.changes, self.unknown) = (old.pixels, old.changes, old.unknown);
    }

    fn command(&mut self, c: u8) {
        self.command = c;
        self.params.clear();
        match c {
            0x01 => self.reset(),
            0x10 => self.sleeping = true,
            0x11 => {
                self.self_test ^= 0xc0;
                self.sleeping = false;
            }
            0x12 => self.partial = true,
            0x13 => self.partial = false,
            0x20 => self.inverted = false,
            0x21 => self.inverted = true,
            0x28 => self.on = false,
            0x29 => self.on = true,
            0x2c => self.cursor = (self.window[0][0], self.window[1][0]),
            0x34 => self.tearing = false,
            0x35 => self.tearing = true,
            0x38 => self.idle = false,
            0x39 => self.idle = true,
            // Windows, partial area, address mode, pixel format, tearing output and reads.
            0x00 | 0x2a | 0x2b | 0x30 | 0x36 | 0x3a | 0x09..=0x0f | 0x04 | 0xda..=0xdc => {}
            _ if !self.unknown.contains(&c) => self.unknown.push(c),
            _ => {}
        }
    }

    fn data(&mut self, b: u8) {
        self.params.push(b);
        let p = &self.params;
        match self.command {
            0x2a | 0x2b if p.len() == 4 => {
                let word = |i: usize| (p[i] as u16) << 8 | p[i + 1] as u16;
                self.window[(self.command - 0x2a) as usize] = [word(0), word(2)];
            }
            0x36 if p.len() == 1 => self.address_mode = b,
            0x3a if p.len() == 1 => self.pixel_format = b & 7,
            0x2c => {
                let color = match (self.pixel_format, &p[..]) {
                    (5, &[a, b]) => {
                        let v = (a as u32) << 8 | b as u32;
                        let (r, g, b) = (v >> 11, v >> 5 & 63, v & 31);
                        (r << 3 | r >> 2) << 16 | (g << 2 | g >> 4) << 8 | b << 3 | b >> 2
                    }
                    (6 | 7, &[r, g, b]) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
                    _ => return,
                };
                self.params.clear();
                self.pixel(color);
            }
            _ => {}
        }
    }

    fn pixel(&mut self, color: u32) {
        let (x, y) = self.cursor;
        let (mut px, mut py) = (x as usize, y as usize);
        if self.address_mode & 0x20 != 0 {
            (px, py) = (py, px);
        }
        let mode = self.address_mode ^ MOUNTING;
        if mode & 0x40 != 0 {
            px = (self.width + 2 * self.margin.0 - 1).wrapping_sub(px);
        }
        if mode & 0x80 != 0 {
            py = (self.height + 2 * self.margin.1 - 1).wrapping_sub(py);
        }
        (px, py) = (px.wrapping_sub(self.margin.0), py.wrapping_sub(self.margin.1));
        if px < self.width && py < self.height {
            self.pixels[py * self.width + px] = color;
            self.changes += 1;
        }
        let [columns, rows] = self.window;
        self.cursor = if x < columns[1] {
            (x + 1, y)
        } else if y < rows[1] {
            (columns[0], y + 1)
        } else {
            (columns[0], rows[0])
        };
    }

    fn reply(&self) -> Vec<u8> {
        let on = |v: bool, bit: u32| (v as u32) << bit;
        match self.command {
            0x04 => self.id.to_vec(),
            0x09 => (on(!self.sleeping, 31)
                | (self.address_mode as u32 >> 2) << 25
                | (self.pixel_format as u32) << 20
                | on(self.idle, 19)
                | on(self.partial, 18)
                | on(!self.sleeping, 17)
                | on(!self.partial, 16)
                | on(self.inverted, 13)
                | on(self.on, 10))
            .to_be_bytes()
            .to_vec(),
            0x0a => vec![(on(!self.sleeping, 7) | on(self.idle, 6) | on(self.partial, 5) | on(!self.sleeping, 4) | on(!self.partial, 3) | on(self.on, 2)) as u8],
            0x0b => vec![self.address_mode],
            0x0c => vec![self.pixel_format],
            0x0f => vec![self.self_test],
            0xda..=0xdc => vec![self.id[(self.command - 0xda) as usize]],
            _ => vec![0],
        }
    }

    /// What a viewer sees; black while the panel is off or asleep.
    pub fn visible(&self) -> bool {
        self.on && !self.sleeping
    }
}

/// The bus controller: a FIFO in front of an 8-bit 8080 bus.
pub struct Lcd {
    /// Main 240x320, outer 128x160 in the middle of 132x162.
    pub panels: [Panel; 2],
    /// Which panels are chip-selected; driven by GenIO.
    pub selected: [bool; 2],
    /// Bytes left in the running transfer.
    left: u32,
    data: bool,
    /// Next change of the tearing signals, and whether the panels are in vertical blanking.
    pub due: Option<u64>,
    blanking: bool,
    /// Bus reads still to answer, first byte last.
    replies: Vec<u8>,
}

const TRANSFER_DATA: u32 = 1 << 18;
const TRANSFER_KIND: u32 = 0x0ff0_0000;
const KIND_WRITE: u32 = 0x0550_0000;

impl Default for Lcd {
    fn default() -> Self {
        Lcd {
            // First ID byte 0x38 is one the firmware lists for both displays; its records for it
            // accept any second and (for the main panel) third byte.
            panels: [Panel::new(240, 320, (0, 0), [0x38, 0x80, 0x00]), Panel::new(128, 160, (2, 1), [0x38, 0x80, 0x59])],
            selected: [false; 2],
            left: 0,
            data: false,
            due: None,
            blanking: false,
            replies: Vec::new(),
        }
    }
}

impl Lcd {
    /// Start or advance the panels' refresh timing, which matters only while a tearing signal is on.
    pub fn refresh(&mut self, now: u64) {
        if !self.panels.iter().any(|p| p.tearing) {
            (self.due, self.blanking) = (None, false);
        } else if self.due.is_none_or(|due| now >= due) {
            self.blanking = self.due.is_some() && !self.blanking;
            self.due = Some(now + if self.blanking { BLANKING } else { FRAME - BLANKING });
        }
    }

    /// Tearing signals: high during vertical blanking.
    pub fn tearing(&self) -> [bool; 2] {
        [0, 1].map(|i| self.blanking && self.panels[i].tearing && !self.panels[i].sleeping)
    }

    pub fn read(&mut self, offset: u32) -> Option<u32> {
        match offset {
            // Idle and FIFO empty: transfers finish at once.
            0x08 => Some(0xc),
            0x10 => Some(self.replies.pop().unwrap_or(0) as u32),
            _ => None,
        }
    }

    pub fn write(&mut self, offset: u32, v: u32) -> bool {
        match offset {
            0x04 => {
                self.left = (v & 0x3_ffff) + 1;
                self.data = v & TRANSFER_DATA != 0;
                self.replies.clear();
                if v & TRANSFER_KIND != KIND_WRITE {
                    self.left = 0;
                    if let Some(i) = self.selected.iter().position(|&s| s) {
                        self.replies = self.panels[i].reply();
                    }
                    // The bus returns one dummy byte first.
                    self.replies.reverse();
                    self.replies.push(0);
                }
            }
            0x08 if v & 2 != 0 => self.left = 0,
            0x08 => {}
            0x10 => {
                for b in v.to_le_bytes() {
                    if self.left == 0 {
                        break;
                    }
                    self.left -= 1;
                    self.send(b);
                }
            }
            // A 32-entry bit permutation for bulk transfers. The firmware always loads the same
            // byte swap, and its frame buffers hold R, G, B in memory order, so the swap must only
            // undo the controller's own word order.
            0x14 => {}
            _ => return false,
        }
        true
    }

    fn send(&mut self, b: u8) {
        for (panel, _) in self.panels.iter_mut().zip(self.selected).filter(|(_, s)| *s) {
            if self.data {
                panel.data(b);
            } else {
                panel.command(b);
            }
        }
    }
}

crate::state::state!(Panel {
    pixels, changes, sleeping, on, self_test, tearing, partial, idle, inverted, address_mode, pixel_format, window,
    cursor, id, command, params
} skip { width, height, margin, unknown });
crate::state::state!(Lcd { panels, selected, left, data, due, blanking, replies });

#[cfg(test)]
mod tests {
    use super::*;

    fn command(lcd: &mut Lcd, c: u8, params: &[u8]) {
        lcd.write(4, KIND_WRITE);
        lcd.write(0x10, c as u32);
        if !params.is_empty() {
            lcd.write(4, KIND_WRITE | TRANSFER_DATA | (params.len() as u32 - 1));
            for w in params.chunks(4) {
                let mut b = [0; 4];
                b[..w.len()].copy_from_slice(w);
                lcd.write(0x10, u32::from_le_bytes(b));
            }
        }
    }

    #[test]
    fn draws_into_a_window_on_the_selected_panel() {
        let mut lcd = Lcd { selected: [true, false], ..Default::default() };
        command(&mut lcd, 0x3a, &[7]);
        // Undo the mounting, so that the window maps straight onto the picture.
        command(&mut lcd, 0x36, &[MOUNTING]);
        command(&mut lcd, 0x2a, &[0, 10, 0, 11]);
        command(&mut lcd, 0x2b, &[0, 5, 0, 6]);
        command(&mut lcd, 0x2c, &[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        let p = &lcd.panels[0];
        assert_eq!(p.pixels[5 * 240 + 10..][..2], [0x010203, 0x040506]);
        assert_eq!(p.pixels[6 * 240 + 10], 0x070809);
        assert_eq!(lcd.panels[1].changes, 0);
    }

    #[test]
    fn answers_identification() {
        let mut lcd = Lcd { selected: [false, true], ..Default::default() };
        command(&mut lcd, 0xdc, &[]);
        lcd.write(4, 0x0bb4_0000);
        assert_eq!([lcd.read(0x10), lcd.read(0x10)], [Some(0), Some(0x59)]);
    }

    #[test]
    fn self_test_bits_invert_on_every_sleep_out() {
        let mut p = Panel::new(4, 4, (0, 0), [0; 3]);
        let wake = |p: &mut Panel| {
            p.command(0x11);
            p.command(0x0f);
            p.reply()
        };
        assert_eq!([wake(&mut p), wake(&mut p), wake(&mut p)], [[0xc0], [0], [0xc0]]);
    }
}
