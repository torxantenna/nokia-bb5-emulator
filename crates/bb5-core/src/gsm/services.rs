//! Services beside calls, which phones ask for with codes such as *#21# (GSM 04.80). There are none.

use super::Gsm;

/// Messages about services, and their kinds. The upper half of the first byte is as for calls.
pub const SERVICES: u8 = 0x0b;
const THEIRS: u8 = 0x80;
const ASK: u8 = 0x3b;
const END: u8 = 0x2a;
/// What is asked or answered, and in it: the number of the question, an error, its code.
const FACILITY: u8 = 0x1c;
const NUMBER: u8 = 0x02;
const ERROR: u8 = 0xa3;
const NOT_SUPPORTED: u8 = 21;

impl Gsm {
    pub(super) fn services(&mut self, message: &[u8], now: u64) {
        let about = message[0] ^ THEIRS;
        if message[1] & 0x3f == ASK {
            // After the names and lengths of the whole and of the question.
            let number = match message.get(6..9) {
                Some(&[NUMBER, 1, number]) => number,
                _ => 0,
            };
            self.say(vec![about, END, FACILITY, 8, ERROR, 6, NUMBER, 1, number, NUMBER, 1, NOT_SUPPORTED]);
        }
        self.hold(now);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Phone, CARD};
    use super::*;

    #[test]
    fn are_refused() {
        let mut p = Phone::new();
        let hello = [&[5, 0x24, 0x78, 3, 0x33, 0x19, 0xa2, 8][..], &CARD].concat();
        p.open(&hello);
        // As the phone asks after *#21#.
        let ask = [0x0b, 0x7b, 0x1c, 13, 0xa1, 11, 2, 1, 7, 2, 1, 14, 0x30, 3, 4, 1, 0x21, 0x7f, 1, 0];
        let answers = p.say(&ask);
        assert!(answers.contains(&vec![0x8b, 0x2a, 0x1c, 8, 0xa3, 6, 2, 1, 7, 2, 1, 21]), "{answers:?}");
    }
}
