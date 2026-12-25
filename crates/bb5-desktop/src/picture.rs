//! Draws the window: main display with the keypad below it, outer display and messages beside it.

use bb5_core::controls::{self, CONTROLS};
use bb5_core::frontend::Looks;
use bb5_core::Machine;

const MARGIN: usize = 12;
const MAIN: (usize, usize) = (240, 320);
const OUTER: (usize, usize) = (128, 160);
const KEYS_TOP: usize = MARGIN + MAIN.1 + 8;
const SIDE: usize = MARGIN + MAIN.0 + MARGIN;
pub const WIDTH: usize = SIDE + OUTER.0 + MARGIN;
pub const HEIGHT: usize = KEYS_TOP + controls::HEIGHT as usize + MARGIN;

const BODY: u32 = 0x1b1c1f;
const CAP: u32 = 0x3a3d43;
/// A key with the keypad lit.
const LIT: u32 = 0x4c5f8f;
const DOWN: u32 = 0x6d7bd0;
const TEXT: u32 = 0xf0f1f2;

/// Displays, looks, which way the phone is shaking, message and pressed keys.
type Shown = (Option<[(u64, bool); 2]>, Option<Looks>, bool, String, Vec<&'static str>);
/// How far the phone moves each way as it shakes.
const SHAKE: usize = 2;

pub struct Picture {
    pixels: Vec<u32>,
    /// What `pixels` shows.
    shown: Option<Shown>,
}

impl Default for Picture {
    fn default() -> Self {
        Picture { pixels: vec![BODY; WIDTH * HEIGHT], shown: None }
    }
}

/// Scale and offsets that fit the picture in a window.
fn fit((w, h): (u32, u32)) -> (f64, f64, f64) {
    let scale = (w as f64 / WIDTH as f64).min(h as f64 / HEIGHT as f64).max(0.01);
    (scale, (w as f64 - WIDTH as f64 * scale) / 2.0, (h as f64 - HEIGHT as f64 * scale) / 2.0)
}

/// The key at a place in the window.
pub fn hit((x, y): (f64, f64), window: (u32, u32)) -> Option<&'static str> {
    let (scale, left, top) = fit(window);
    let x = (x - left) / scale - MARGIN as f64;
    let y = (y - top) / scale - KEYS_TOP as f64;
    let inside = |c: &&controls::Control| {
        let [cx, cy, w, h] = c.place.map(f64::from);
        (cx..cx + w).contains(&x) && (cy..cy + h).contains(&y)
    };
    CONTROLS.iter().find(inside).map(|c| c.name)
}

impl Picture {
    /// Draw again if anything has changed, and say so. A phone that vibrates is drawn to one side or the
    /// other, by `left`.
    pub fn update(&mut self, machine: Option<&Machine>, message: &str, pressed: Vec<&'static str>, left: bool) -> bool {
        let displays = machine.map(|m| [0, 1].map(|i| (m.soc.lcd.panels[i].changes, m.soc.lcd.panels[i].visible())));
        let looks = machine.map(Looks::of);
        let shaking = looks.is_some_and(|l| l.vibrating);
        let now = (displays, looks, shaking && left, message.to_string(), pressed);
        if self.shown.as_ref() == Some(&now) {
            return false;
        }
        self.pixels.fill(BODY);
        self.display(machine, 0, (MARGIN, MARGIN), MAIN);
        self.display(machine, 1, (SIDE, MARGIN), OUTER);
        let cap = if looks.is_some_and(|l| l.keypad) { LIT } else { CAP };
        for c in CONTROLS {
            let [x, y, w, h] = c.place.map(usize::from);
            let (x, y) = (MARGIN + x, KEYS_TOP + y);
            self.fill(x, y, w, h, if now.4.contains(&c.name) { DOWN } else { cap });
            self.text(x + (w - 8 * c.label.len().min(w / 8)) / 2, y + (h - 8) / 2, c.label);
        }
        if shaking {
            // The phone is the left part of the picture, with a margin on both sides.
            for row in self.pixels.chunks_exact_mut(WIDTH) {
                let phone = &mut row[..SIDE - SHAKE];
                if left { phone.rotate_left(SHAKE) } else { phone.rotate_right(SHAKE) }
            }
        }
        let mut line = String::new();
        let mut y = MARGIN + OUTER.1 + 16;
        // A word that is too long, such as a path, goes over several lines.
        let words = message.split_whitespace().flat_map(|w| {
            let letters: Vec<char> = w.chars().collect();
            letters.chunks(OUTER.0 / 8).map(String::from_iter).collect::<Vec<_>>()
        });
        for word in words.chain([String::new()]) {
            if word.is_empty() || line.chars().count() + word.chars().count() + 1 > OUTER.0 / 8 {
                if !line.is_empty() {
                    self.text(SIDE, y, &line);
                    y += 12;
                    line.clear();
                }
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&word);
        }
        if let Some(looks) = looks {
            self.text(SIDE, HEIGHT - MARGIN - 20, &format!("Battery {} %", looks.battery));
            self.text(SIDE, HEIGHT - MARGIN - 8, if looks.charger { "Charger in" } else { "" });
        }
        self.shown = Some(now);
        true
    }

    fn display(&mut self, machine: Option<&Machine>, index: usize, (x, y): (usize, usize), (w, h): (usize, usize)) {
        self.fill(x, y, w, h, 0);
        if let Some(panel) = machine.map(|m| &m.soc.lcd.panels[index]).filter(|p| p.visible()) {
            let light = machine.map_or(100, |m| Looks::of(m).screen) as u32;
            let shade = |p: u32| [16, 8, 0].map(|at| (p >> at & 255) * light / 100 << at).iter().sum();
            for (row, line) in panel.pixels.chunks_exact(w).enumerate() {
                for (to, &p) in self.pixels[(y + row) * WIDTH + x..][..w].iter_mut().zip(line) {
                    *to = shade(p);
                }
            }
        }
    }

    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, color: u32) {
        for row in y..y + h {
            self.pixels[row * WIDTH + x..][..w].fill(color);
        }
    }

    fn text(&mut self, x: usize, y: usize, text: &str) {
        for (i, c) in text.chars().enumerate() {
            for (row, bits) in font8x8::legacy::BASIC_LEGACY.get(c as usize).into_iter().flatten().enumerate() {
                for bit in (0..8).filter(|bit| bits >> bit & 1 != 0) {
                    let (x, y) = (x + i * 8 + bit, y + row);
                    if x < WIDTH && y < HEIGHT {
                        self.pixels[y * WIDTH + x] = TEXT;
                    }
                }
            }
        }
    }

    /// Scale into a window's buffer.
    pub fn show(&self, buffer: &mut [u32], window: (u32, u32)) {
        let (scale, left, top) = fit(window);
        // The picture's coordinate for each window coordinate: whole part and 8-bit fraction. Blending
        // is squeezed to the edges between pixels, so that they stay sharp at any scale.
        let map = |n: u32, offset: f64, size: usize| -> Vec<Option<(usize, u32)>> {
            let place = |i: u32| {
                let at = (i as f64 + 0.5 - offset) / scale;
                (0.0..size as f64).contains(&at).then(|| {
                    let at = (at - 0.5).max(0.0);
                    let sharp = (((at.fract() - 0.5) * scale.max(1.0) + 0.5).clamp(0.0, 1.0) * 256.0) as u32;
                    (at as usize, if at as usize + 1 < size { sharp } else { 0 })
                })
            };
            (0..n).map(place).collect()
        };
        let mix = |a: u32, b: u32, f: u32| {
            let part = |mask: u32| (((a & mask) as u64 * (256 - f) as u64 + (b & mask) as u64 * f as u64) >> 8) as u32 & mask;
            part(0xff00ff) | part(0x00ff00)
        };
        let columns = map(window.0, left, WIDTH);
        for (line, row) in buffer.chunks_exact_mut(window.0 as usize).zip(map(window.1, top, HEIGHT)) {
            let Some((y, fy)) = row else {
                line.fill(BODY);
                continue;
            };
            for (out, column) in line.iter_mut().zip(&columns) {
                *out = column.map_or(BODY, |(x, fx)| {
                    let at = |dx: usize, dy: usize| self.pixels[(y + dy) * WIDTH + x + dx];
                    let across = |dy| if fx == 0 { at(0, dy) } else { mix(at(0, dy), at(1, dy), fx) };
                    if fy == 0 { across(0) } else { mix(across(0), across(1), fy) }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_found_where_they_are_drawn() {
        let window = (WIDTH as u32 * 2 + 100, HEIGHT as u32 * 2);
        for c in CONTROLS {
            let [x, y, w, h] = c.place.map(f64::from);
            let middle = (50.0 + (MARGIN as f64 + x + w / 2.0) * 2.0, (KEYS_TOP as f64 + y + h / 2.0) * 2.0);
            assert_eq!(hit(middle, window), Some(c.name));
        }
        assert_eq!(hit((60.0, 60.0), window), None);
    }

    #[test]
    fn whole_scales_are_exact() {
        let mut picture = Picture::default();
        picture.update(None, "Hello", vec!["5"], false);
        let (w, h) = (WIDTH * 2, HEIGHT * 2);
        let mut buffer = vec![0; w * h];
        picture.show(&mut buffer, (w as u32, h as u32));
        for y in 0..h {
            for x in 0..w {
                assert_eq!(buffer[y * w + x], picture.pixels[y / 2 * WIDTH + x / 2], "{x} {y}");
            }
        }
    }
}
