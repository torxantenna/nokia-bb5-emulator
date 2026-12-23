//! The phone's keys, with names and a layout that all front ends share.

use crate::soc::{gpio, KEYS};
use crate::Machine;

/// What a key is wired to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Keypad matrix number, or `KEYS - 1` for the key on its own line.
    Matrix(usize),
    /// The end key, which is also the power key.
    Power,
    /// Pressing it opens or closes the phone.
    Fold,
}

impl Key {
    pub fn parse(s: &str) -> Option<Key> {
        let named = CONTROLS.iter().find(|c| c.name == s).map(|c| c.key);
        named.or_else(|| s.strip_prefix('#')?.parse().ok().filter(|&n| n < KEYS).map(Key::Matrix))
    }

    pub fn set(self, m: &mut Machine, down: bool) {
        match self {
            Key::Matrix(n) => m.soc.set_key(n, down),
            Key::Power => {
                if down && m.soc.cbus.off {
                    m.power_on();
                }
                m.soc.set_power_key(down);
            }
            Key::Fold if down => {
                let open = m.soc.gpio.input(gpio::FOLD);
                m.soc.set_pin(gpio::FOLD, !open);
            }
            Key::Fold => {}
        }
    }
}

pub struct Control {
    pub name: &'static str,
    /// Text on the key cap.
    pub label: &'static str,
    pub key: Key,
    /// Left, top, width and height below the main display, in its pixels.
    pub place: [u16; 4],
}

/// Height of the keypad area; it is as wide as the main display.
pub const HEIGHT: u16 = 268;

const fn control(name: &'static str, label: &'static str, key: Key, place: [u16; 4]) -> Control {
    Control { name, label, key, place }
}
use Key::*;

/// Matrix keys 15 and 20 also exist; the firmware ignored them wherever they were tried.
pub const CONTROLS: &[Control] = &[
    control("left-soft", "-", Matrix(6), [4, 4, 72, 26]),
    control("up", "UP", Matrix(1), [84, 4, 72, 26]),
    control("right-soft", "-", Matrix(9), [164, 4, 72, 26]),
    control("left", "LEFT", Matrix(3), [44, 34, 36, 26]),
    control("select", "OK", Matrix(2), [84, 34, 72, 26]),
    control("right", "RIGHT", Matrix(4), [160, 34, 36, 26]),
    control("browser", "WEB", Matrix(8), [4, 34, 36, 26]),
    control("browser-2", "WEB2", Matrix(25), [200, 34, 36, 26]),
    control("send", "SEND", Matrix(7), [4, 64, 72, 26]),
    control("down", "DOWN", Matrix(0), [84, 64, 72, 26]),
    control("end", "END", Power, [164, 64, 72, 26]),
    control("1", "1", Matrix(11), [4, 98, 72, 28]),
    control("2", "2 ABC", Matrix(16), [84, 98, 72, 28]),
    control("3", "3 DEF", Matrix(21), [164, 98, 72, 28]),
    control("4", "4 GHI", Matrix(12), [4, 130, 72, 28]),
    control("5", "5 JKL", Matrix(17), [84, 130, 72, 28]),
    control("6", "6 MNO", Matrix(22), [164, 130, 72, 28]),
    control("7", "7 PQRS", Matrix(13), [4, 162, 72, 28]),
    control("8", "8 TUV", Matrix(18), [84, 162, 72, 28]),
    control("9", "9 WXYZ", Matrix(23), [164, 162, 72, 28]),
    control("star", "* +", Matrix(14), [4, 194, 72, 28]),
    control("0", "0", Matrix(19), [84, 194, 72, 28]),
    control("hash", "#", Matrix(24), [164, 194, 72, 28]),
    control("volume-down", "VOL -", Matrix(10), [4, 236, 72, 26]),
    control("fold", "FOLD", Fold, [84, 236, 72, 26]),
    control("volume-up", "VOL +", Matrix(5), [164, 236, 72, 26]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_their_own_name_wiring_and_place() {
        for (i, a) in CONTROLS.iter().enumerate() {
            let [x, y, w, h] = a.place;
            assert!(x + w <= 240 && y + h <= HEIGHT);
            for b in &CONTROLS[i + 1..] {
                let [bx, by, bw, bh] = b.place;
                assert!(a.name != b.name && a.key != b.key);
                assert!(x + w <= bx || bx + bw <= x || y + h <= by || by + bh <= y, "{} and {}", a.name, b.name);
            }
        }
        assert_eq!(Key::parse("#15"), Some(Matrix(15)));
        assert_eq!(Key::parse("hash"), Some(Matrix(24)));
        assert_eq!(Key::parse("#26"), None);
    }
}
