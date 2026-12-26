//! Phones that come, go and ask for service (GSM 04.08, sections 4 and 9.2).

use super::{cell::AREA, Gsm};
use crate::soc::timer::CPU_HZ;
use crate::text;

/// Messages about mobility.
pub const MOBILITY: u8 = 0x05;
const DETACH: u8 = 0x01;
const UPDATED: u8 = 0x02;
const UPDATE: u8 = 0x08;
const IDENTITY_REQUEST: u8 = 0x18;
const IDENTITY: u8 = 0x19;
const ACCEPT: u8 = 0x21;
const REJECT: u8 = 0x22;
const SERVICE: u8 = 0x24;
const RESUME: u8 = 0x28;
const INFORMATION: u8 = 0x32;
/// The network's name, whole and short.
const NAMES: [u8; 2] = [0x45, 0x43];
/// The card's number, the kind of identity we want to know.
const CARD: u8 = 1;
/// How long the phone gets to say what it wants.
const MOMENT: u64 = 5 * CPU_HZ;
/// Why there is no service: "call cannot be identified", after a lost call.
const NO_SUCH_CALL: u8 = 38;

/// The network tells its name.
fn information(kind: u8, name: &str) -> Vec<u8> {
    let (coding, coded) = match text::narrow(name) {
        // How many bits of the last byte are left over.
        Some((packed, count)) => (0x80 | (packed.len() * 8 - count * 7) as u8, packed),
        None => (0x90, name.encode_utf16().flat_map(u16::to_be_bytes).collect()),
    };
    [&[MOBILITY, INFORMATION, kind, coded.len() as u8 + 1, coding][..], &coded].concat()
}

impl Gsm {
    pub(super) fn mobility(&mut self, message: &[u8], now: u64) {
        let identity = |at: usize| message.get(at + 1..at + 1 + *message.get(at)? as usize).filter(|i| !i.is_empty());
        match message[1] & 0x3f {
            UPDATE => {
                let Some(who) = identity(9) else { return };
                if who[0] & 7 == CARD {
                    self.phone = who.to_vec();
                    self.register();
                } else {
                    self.say(vec![MOBILITY, IDENTITY_REQUEST, CARD]);
                    self.hold(now + MOMENT);
                }
            }
            IDENTITY => {
                let Some(who) = identity(2).filter(|i| i[0] & 7 == CARD) else { return };
                self.phone = who.to_vec();
                self.register();
            }
            DETACH => self.registered = false,
            SERVICE => {
                self.say(vec![MOBILITY, ACCEPT]);
                // What for comes next.
                self.hold(now + MOMENT);
            }
            RESUME => self.say(vec![MOBILITY, REJECT, NO_SUCH_CALL]),
            _ => {}
        }
    }

    /// The phone is ours, whatever area it was in before. Its card's number stays its only identity.
    fn register(&mut self) {
        self.registered = true;
        self.told.clear();
        self.say([&[MOBILITY, UPDATED][..], &AREA, &[0x17, self.phone.len() as u8], &self.phone].concat());
        self.introduce();
    }

    /// Tell the phone our name, if it does not know it.
    pub(super) fn introduce(&mut self) {
        if self.registered && self.told != self.name {
            for kind in NAMES {
                self.say(information(kind, &self.name));
            }
            self.told = self.name.clone();
        }
    }
}
