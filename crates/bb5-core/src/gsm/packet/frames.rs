//! What goes into the radio blocks: messages and pieces of IP packets, with a number and a checksum
//! (GSM 04.64, "LLC", and 04.65, "SNDCP"). Nothing is confirmed here; the blocks take care of that.

use crate::state::state;
use std::collections::BTreeMap;

/// The service for messages between phone and network, and the most a frame takes on those for data.
pub const MESSAGES: u8 = 1;
const ROOM: usize = 500;
/// Frames to the phone that begin something, unlike answers.
const COMMAND: u8 = 0x40;
/// Frames that only carry something, with the checksum over all of it.
const CARRIES: u8 = 0xc0;
const WHOLE: u8 = 0x01;
/// Without that, it covers this much after the head.
const COVERED: usize = 4;
const HEAD: usize = 3;
/// Frames about the link: its settings, a request for confirmed frames, which we refuse, and that.
const ABOUT: u8 = 0xe0;
const REPLY: u8 = 0x10;
const SETTINGS: u8 = 0x0b;
const CONFIRMED: u8 = 0x07;
const REFUSED: u8 = 0x01;

/// The head of a piece of a packet: the first, more to come, not confirmed.
const FIRST: u8 = 0x40;
const MORE: u8 = 0x10;
const PLAIN: u8 = 0x20;
/// No packet is longer.
const LONGEST: usize = 1600;

#[derive(Default)]
pub struct Frames {
    /// The next number, for each service.
    numbers: BTreeMap<u8, u16>,
    /// The next packet's number, and packets from the phone of which there is a part, by connection.
    packets: u16,
    parts: BTreeMap<u8, Vec<u8>>,
}
state!(Frames { numbers, packets, parts });

#[derive(Debug, PartialEq)]
pub enum Heard {
    Nothing,
    Message(Vec<u8>),
    /// A packet, on this connection.
    Packet(u8, Vec<u8>),
    /// The answer to a frame about the link.
    Answer(Vec<u8>),
}

fn checksum(data: &[u8]) -> [u8; 3] {
    let mut sum = 0xff_ffff_u32;
    for byte in data {
        sum ^= *byte as u32;
        for _ in 0..8 {
            sum = sum >> 1 ^ if sum & 1 == 1 { 0xad_85dd } else { 0 };
        }
    }
    let [a, b, c, _] = (!sum).to_le_bytes();
    [a, b, c]
}

fn sealed(mut frame: Vec<u8>) -> Vec<u8> {
    let sum = checksum(&frame);
    frame.extend(sum);
    frame
}

impl Frames {
    pub fn carry(&mut self, service: u8, contents: &[u8]) -> Vec<u8> {
        let number = self.numbers.entry(service).or_default();
        let [high, low] = (*number << 2 | WHOLE as u16).to_be_bytes();
        *number = (*number + 1) % 512;
        sealed([&[COMMAND | service, CARRIES | high, low], contents].concat())
    }

    /// The frames for an IP packet.
    pub fn pack(&mut self, service: u8, connection: u8, packet: &[u8]) -> Vec<Vec<u8>> {
        let number = self.packets.to_be_bytes();
        self.packets = (self.packets + 1) % 0x1000;
        let count = packet.chunks(ROOM - 4).count();
        let pieces = packet.chunks(ROOM - 4).enumerate().map(|(i, piece)| {
            let more = if i + 1 < count { MORE } else { 0 };
            let number = [(i as u8) << 4 | number[0], number[1]];
            // Only the first says that nothing is compressed.
            let head = if i == 0 { vec![PLAIN | FIRST | more | connection, 0] } else { vec![PLAIN | more | connection] };
            [&head[..], &number, piece].concat()
        });
        let pieces: Vec<Vec<u8>> = pieces.collect();
        pieces.iter().map(|p| self.carry(service, p)).collect()
    }

    pub fn receive(&mut self, frame: &[u8]) -> Heard {
        let Some((body, sum)) = frame.split_last_chunk::<3>() else { return Heard::Nothing };
        let &[address, kind, ref rest @ ..] = body else { return Heard::Nothing };
        let service = address & 0x0f;
        if kind & 0xe0 == CARRIES {
            let Some((&low, contents)) = rest.split_first() else { return Heard::Nothing };
            let covered = if low & WHOLE != 0 { body } else { &body[..body.len().min(HEAD + COVERED)] };
            if checksum(covered) != *sum {
                return Heard::Nothing;
            }
            return if service == MESSAGES { Heard::Message(contents.to_vec()) } else { self.piece(contents) };
        }
        if checksum(body) != *sum || kind & 0xe0 != ABOUT {
            return Heard::Nothing;
        }
        match kind & 0x0f {
            // All it asks for is fine.
            SETTINGS if address & COMMAND == 0 => Heard::Answer(sealed([&[service, ABOUT | REPLY | SETTINGS], rest].concat())),
            CONFIRMED => Heard::Answer(sealed(vec![service, ABOUT | REPLY | REFUSED])),
            _ => Heard::Nothing,
        }
    }

    fn piece(&mut self, piece: &[u8]) -> Heard {
        let Some(&head) = piece.first() else { return Heard::Nothing };
        let connection = head & 0x0f;
        let Some(data) = piece.get(if head & FIRST != 0 { 4 } else { 3 }..) else { return Heard::Nothing };
        let packet = self.parts.entry(connection).or_default();
        if head & FIRST != 0 {
            packet.clear();
        }
        packet.extend(data);
        if head & MORE == 0 {
            return self.parts.remove(&connection).map_or(Heard::Nothing, |p| Heard::Packet(connection, p));
        }
        packet.truncate(LONGEST);
        Heard::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_as_the_phone_sent_it() {
        let frame = [0x01, 0xc0, 0x05, 0x08, 0x03, 0x8d, 0x8a, 0x47];
        assert_eq!(Frames::default().receive(&frame), Heard::Message(vec![8, 3]));
        for i in 0..frame.len() {
            let mut frame = frame;
            frame[i] ^= 1;
            assert_eq!(Frames::default().receive(&frame), Heard::Nothing);
        }
    }

    #[test]
    fn packets_in_pieces() {
        let (mut net, mut phone) = (Frames::default(), Frames::default());
        for size in [1, 496, 497, 1500] {
            let packet: Vec<u8> = (0..size).map(|b| (b * 3) as u8).collect();
            let frames = net.pack(3, 5, &packet);
            assert!(frames.iter().all(|f| f.len() <= ROOM + HEAD + 3));
            let heard: Vec<Heard> = frames.iter().map(|f| phone.receive(f)).filter(|h| *h != Heard::Nothing).collect();
            assert_eq!(heard, [Heard::Packet(5, packet)]);
        }
        // Numbers go round.
        (0..600).for_each(|_| drop(net.carry(3, &[])));
        assert_eq!(net.numbers[&3], (1 + 1 + 2 + 4 + 600) % 512);
    }

    #[test]
    fn questions_about_the_link() {
        let mut net = Frames::default();
        assert_eq!(net.receive(&sealed(vec![3, 0xfb, 1, 2])), Heard::Answer(sealed(vec![3, 0xfb, 1, 2])));
        assert_eq!(net.receive(&sealed(vec![3, 0xf7])), Heard::Answer(sealed(vec![3, 0xf1])));
    }

    #[test]
    fn broken_frames_are_harmless() {
        for kind in 0..=255 {
            for length in 0..8 {
                Frames::default().receive(&sealed([&[3, kind][..], &[0xff; 6]].concat()[..length].to_vec()));
                Frames::default().receive(&vec![kind; length]);
            }
        }
    }
}
