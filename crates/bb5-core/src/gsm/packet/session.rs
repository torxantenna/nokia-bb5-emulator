//! Phones that come for packet data and ask for connections (GSM 04.08, sections 9.4 and 9.5).

use crate::gsm::cell::AREA;
use crate::net::ADDRESS as GATEWAY;
use crate::state::state;
use std::collections::BTreeMap;

/// Messages about the phone, and those about its connections.
const PHONE: u8 = 0x08;
const CONNECTIONS: u8 = 0x0a;
const ATTACH: u8 = 0x01;
const ATTACHED: u8 = 0x02;
const DETACH: u8 = 0x05;
const DETACHED: u8 = 0x06;
const UPDATE: u8 = 0x08;
const UPDATED: u8 = 0x09;
const OPEN: u8 = 0x41;
const OPENED: u8 = 0x42;
const NOT_OPENED: u8 = 0x43;
const CLOSE: u8 = 0x46;
const CLOSED: u8 = 0x47;
const OPEN_ANOTHER: u8 = 0x4d;
const NO_OTHER: u8 = 0x4f;

/// The part of the area for packet data.
const PART: u8 = 0;
/// The phone need not report from time to time, and we find it at any time, without calling it first.
const NEVER: u8 = 0xe0;
const ALWAYS_READY: [u8; 2] = [0x17, NEVER];
/// What the phone is called from now on: not in any other network, as there is one phone.
const NAME: [u8; 4] = [0xc0, 0x12, 0x34, 0x56];
/// The service: as good as it gets without confirmed frames, and up to 256 kbit/s.
const SERVICE: [u8; 4] = [3, 0x1b, 0x92, 0x1f];
/// Reasons to refuse a connection: its kind, and that it would be a second one to the same place.
const KIND_UNKNOWN: u8 = 28;
const NOT_SUPPORTED: u8 = 32;

/// The phone's address on a connection, whose number is from 5 to 15.
pub fn address(connection: u8) -> [u8; 4] {
    [10, 0, 0, connection]
}

#[derive(Default)]
pub struct Session {
    pub attached: bool,
    /// Connections, and the service of the frames that each uses.
    pub connections: BTreeMap<u8, u8>,
}
state!(Session { attached, connections });

/// The options that go with a connection, where each has two bytes of name: those with this one.
fn option(options: &[u8], wanted: u16) -> Option<&[u8]> {
    let mut rest = options;
    while let &[a, b, length, ref after @ ..] = rest {
        let (value, next) = after.split_at_checked(length.into())?;
        if u16::from_be_bytes([a, b]) == wanted {
            return Some(value);
        }
        rest = next;
    }
    None
}

impl Session {
    /// What the network says to a message.
    pub fn hear(&mut self, message: &[u8]) -> Option<Vec<u8>> {
        let &[about, kind, ref rest @ ..] = message else { return None };
        match (about & 0x0f, kind) {
            (PHONE, ATTACH) => {
                *self = Session { attached: true, ..Default::default() };
                Some([&[PHONE, ATTACHED, 1, NEVER, 4], &AREA[..], &[PART], &ALWAYS_READY, &[0x18, 5, 0xf4], &NAME].concat())
            }
            (PHONE, UPDATE) => {
                self.attached = true;
                Some([&[PHONE, UPDATED, 0, NEVER], &AREA[..], &[PART], &ALWAYS_READY].concat())
            }
            (PHONE, DETACH) => {
                *self = Session::default();
                // A phone that is being switched off does not wait for an answer.
                rest.first().filter(|why| *why & 8 == 0).map(|_| vec![PHONE, DETACHED, 0])
            }
            (CONNECTIONS, OPEN) => Some(self.open(about ^ 0x80, rest).unwrap_or_else(|| vec![about ^ 0x80, NOT_OPENED, KIND_UNKNOWN])),
            (CONNECTIONS, OPEN_ANOTHER) => Some(vec![about ^ 0x80, NO_OTHER, NOT_SUPPORTED]),
            (CONNECTIONS, CLOSE) => {
                // It does not say which; the phone has one at a time, and asks for others anew.
                self.connections.clear();
                Some(vec![about ^ 0x80, CLOSED])
            }
            _ => None,
        }
    }

    fn open(&mut self, about: u8, request: &[u8]) -> Option<Vec<u8>> {
        let &[number, service, ref rest @ ..] = request else { return None };
        let (number, service) = (number & 0x0f, service & 0x0f);
        let field = |from: &[u8]| Some(from.split_at_checked(*from.first()? as usize + 1)?.0.len());
        let kind = rest.get(field(rest)?..)?;
        // For IP only.
        if number < 5 || !matches!(service, 3 | 5 | 9 | 11) || !matches!(kind, [_, 1, 0x21, ..]) {
            return None;
        }
        self.connections.insert(number, service);
        let mut answer = [&[about, OPENED, service], &SERVICE[..], &[4, 0x2b, 6, 1, 0x21], &address(number)].concat();
        // The phone may ask for addresses the way modems do; so it is told, with its request's number.
        let mut others = kind.get(field(kind)?..)?;
        while let &[name, length, ref after @ ..] = others {
            let (value, next) = after.split_at_checked(length.into())?;
            if let Some(&[1, id, ..]) = option(value.get(1..).unwrap_or_default(), 0x8021).filter(|_| name == 0x27) {
                answer.extend([0x27, 20, 0x80, 0x80, 0x21, 16, 3, id, 0, 16]);
                answer.extend([&[0x81, 6], &GATEWAY[..], &[0x83, 6], &GATEWAY].concat());
            }
            others = next;
        }
        Some(answer)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// As the phone sends them.
    pub const ATTACH: &[u8] = &[
        0x08, 0x01, 0x02, 0xe5, 0xc0, 0x71, 0x07, 0x04, 0x08, 0x09, 0x10, 0x10, 0x10, 0x32, 0x54, 0x76, 0x98, 0x00, 0x00, 0x00, 0xff, 0xfe, 0xff,
    ];
    pub const OPEN: &[u8] = &[
        0x0a, 0x41, 0x05, 0x03, 0x03, 0x00, 0x00, 0x1f, 0x02, 0x01, 0x21, 0x28, 0x0d, 3, b'w', b'a', b'p', 8, b'c', b'i', b'n', b'g', b'u', b'l', b'a', b'r', 0x27,
        0x1c, 0x80, 0xc2, 0x23, 5, 1, 0, 0, 5, 0, 0x80, 0x21, 0x10, 0x01, 0x07, 0x00, 0x10, 0x81, 0x06, 0, 0, 0, 0, 0x83, 0x06, 0, 0, 0, 0,
    ];

    #[test]
    fn a_phone_comes_opens_a_connection_and_goes() {
        let mut s = Session::default();
        let answer = s.hear(ATTACH).unwrap();
        assert_eq!((s.attached, &answer[..3], &answer[5..11]), (true, &[8, 2, 1][..], &[0, 0xf1, 0x10, 0, 1, 0][..]));
        let answer = s.hear(OPEN).unwrap();
        assert_eq!(answer[..15], [0x8a, 0x42, 3, 3, 0x1b, 0x92, 0x1f, 4, 0x2b, 6, 1, 0x21, 10, 0, 0]);
        assert_eq!(answer[16..26], [0x27, 20, 0x80, 0x80, 0x21, 16, 3, 7, 0, 16]);
        assert_eq!(s.connections, [(5, 3)].into());
        assert_eq!(s.hear(&[0x0a, 0x46, 0x24]).unwrap(), [0x8a, 0x47]);
        assert!(s.connections.is_empty());
        assert_eq!(s.hear(&[8, 5, 1]).unwrap(), [8, 6, 0]);
        s.hear(ATTACH);
        assert_eq!((s.hear(&[8, 5, 9]), s.attached), (None, false));
    }

    #[test]
    fn requests_cut_off_or_for_something_else_are_refused() {
        for length in 2..OPEN.len() {
            let answer = Session::default().hear(&OPEN[..length]).unwrap();
            assert!(matches!(answer[1], OPENED | NOT_OPENED));
            assert!(length > 10 || answer[1] == NOT_OPENED);
        }
        for kind in 0..=255 {
            for fill in [0, 0xff] {
                Session::default().hear(&[&[PHONE, kind][..], &[fill; 30]].concat());
                Session::default().hear(&[&[CONNECTIONS, kind][..], &[fill; 30]].concat());
            }
        }
    }
}
