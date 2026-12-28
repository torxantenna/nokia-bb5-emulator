//! Packets of the internet's basic protocols, read and written (RFC 791, 768 and 793).

const VERSION: u8 = 4;
const DATAGRAM: u8 = 17;
const STREAM: u8 = 6;
const HOPS: u8 = 64;
/// Part of a longer packet.
const PIECE: u16 = 0x3fff;

/// Flags of a segment: the end of a stream, its beginning, none such, pass it on at once, `confirms` counts.
pub const END: u8 = 0x01;
pub const OPEN: u8 = 0x02;
pub const RESET: u8 = 0x04;
pub const PUSH: u8 = 0x08;
pub const ACK: u8 = 0x10;
/// How large segments may be.
const SIZE: [u8; 2] = [2, 4];

#[derive(Debug, PartialEq)]
pub struct Packet<'a> {
    pub from: [u8; 4],
    pub to: [u8; 4],
    pub kind: Kind<'a>,
}

#[derive(Debug, PartialEq)]
pub enum Kind<'a> {
    Datagram { from: u16, to: u16, data: &'a [u8] },
    Segment(Segment<'a>),
    Other,
}

/// A piece of a stream.
#[derive(Debug, PartialEq)]
pub struct Segment<'a> {
    pub from: u16,
    pub to: u16,
    pub number: u32,
    pub confirms: u32,
    pub flags: u8,
    pub room: usize,
    pub size: Option<usize>,
    pub data: &'a [u8],
}

fn sum(parts: &[&[u8]]) -> u16 {
    let bytes = parts.iter().flat_map(|p| p.iter());
    let mut sum: u32 = bytes.enumerate().map(|(i, b)| (*b as u32) << if i % 2 == 0 { 8 } else { 0 }).fold(0, |a, b| (a + b) % 0xffff);
    if sum == 0 && parts.iter().any(|p| p.iter().any(|b| *b != 0)) {
        sum = 0xffff;
    }
    !(sum as u16)
}

impl Packet<'_> {
    pub fn read(bytes: &[u8]) -> Option<Packet<'_>> {
        let first = *bytes.first()?;
        let head = bytes.get(..(first & 0x0f) as usize * 4).filter(|h| h.len() >= 20)?;
        let body = bytes.get(head.len()..u16::from_be_bytes([head[2], head[3]]) as usize)?;
        let piece = u16::from_be_bytes([head[6], head[7]]) & PIECE != 0;
        if first >> 4 != VERSION || sum(&[head]) != 0 || piece {
            return None;
        }
        let word = |i: usize| Some(u16::from_be_bytes([*body.get(i)?, *body.get(i + 1)?]));
        let long = |i: usize| Some((word(i)? as u32) << 16 | word(i + 2)? as u32);
        let good = || sum(&[&head[12..20], &[0, head[9]], &(body.len() as u16).to_be_bytes(), body]) == 0;
        let kind = match head[9] {
            DATAGRAM => {
                let data = body.get(8..word(4)? as usize)?;
                if word(6)? != 0 && !good() {
                    return None;
                }
                Kind::Datagram { from: word(0)?, to: word(2)?, data }
            }
            STREAM => {
                let start = (body.get(12)? >> 4) as usize * 4;
                let options = body.get(20..start)?;
                if !good() {
                    return None;
                }
                Kind::Segment(Segment {
                    from: word(0)?,
                    to: word(2)?,
                    number: long(4)?,
                    confirms: long(8)?,
                    flags: body[13],
                    room: word(14)?.into(),
                    size: size(options),
                    data: &body[start..],
                })
            }
            _ => Kind::Other,
        };
        Some(Packet { from: head[12..16].try_into().unwrap(), to: head[16..20].try_into().unwrap(), kind })
    }
}

fn size(mut options: &[u8]) -> Option<usize> {
    loop {
        options = match *options {
            [1, ref rest @ ..] => rest,
            [a, b, high, low, ..] if [a, b] == SIZE => return Some(u16::from_be_bytes([high, low]).into()),
            [kind, length, ..] if kind > 1 && length > 1 => options.get(length.into()..)?,
            _ => return None,
        }
    }
}

fn packet(kind: u8, from: [u8; 4], to: [u8; 4], mut body: Vec<u8>, sum_at: usize) -> Vec<u8> {
    let check = sum(&[&from, &to, &[0, kind], &(body.len() as u16).to_be_bytes(), &body]);
    body[sum_at..sum_at + 2].copy_from_slice(&check.to_be_bytes());
    let [high, low] = (20 + body.len() as u16).to_be_bytes();
    let mut head = [&[VERSION << 4 | 5, 0, high, low, 0, 0, 0, 0, HOPS, kind, 0, 0], &from[..], &to].concat();
    let check = sum(&[&head]);
    head[10..12].copy_from_slice(&check.to_be_bytes());
    head.extend(body);
    head
}

pub fn datagram(from: [u8; 4], port: u16, to: [u8; 4], to_port: u16, data: &[u8]) -> Vec<u8> {
    let length = 8 + data.len() as u16;
    let body = [&port.to_be_bytes()[..], &to_port.to_be_bytes(), &length.to_be_bytes(), &[0, 0], data].concat();
    packet(DATAGRAM, from, to, body, 6)
}

pub fn segment(from: [u8; 4], to: [u8; 4], s: &Segment) -> Vec<u8> {
    let size = s.size.map_or(vec![], |size| [&SIZE[..], &(size as u16).to_be_bytes()].concat());
    let words = 5 + size.len() as u8 / 4;
    let body = [
        &s.from.to_be_bytes()[..],
        &s.to.to_be_bytes(),
        &s.number.to_be_bytes(),
        &s.confirms.to_be_bytes(),
        &[words << 4, s.flags],
        &(s.room as u16).to_be_bytes(),
        &[0; 4],
        &size,
        s.data,
    ];
    packet(STREAM, from, to, body.concat(), 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phone's first packets in the study: a question for a name, and a call.
    const NAME: &str = "450000430000000 0fe11a8a70a0000020a00000104010035002f19050000010000010000000000000877 6972656c6573730863696e67756c617203636f6d0000010001";
    const CALL: &str = "4500003800010000fe06a8bc0a0000020a000001040200505355cfc60000000 09002ffffc1a200000204055 0080a00005f5f0000000004 02";

    pub fn bytes(hex: &str) -> Vec<u8> {
        let digits: Vec<u8> = hex.chars().filter_map(|c| c.to_digit(16)).map(|d| d as u8).collect();
        digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect()
    }

    #[test]
    fn packets_as_the_phone_sent_them() {
        let packet = bytes(NAME);
        let Kind::Datagram { from: 1025, to: 53, data } = Packet::read(&packet).unwrap().kind else { panic!() };
        assert_eq!((data.len(), datagram([10, 0, 0, 2], 1025, [10, 0, 0, 1], 53, data)[20..].to_vec()), (39, packet[20..].to_vec()));
        let packet = bytes(CALL);
        let Kind::Segment(s) = Packet::read(&packet).unwrap().kind else { panic!() };
        assert_eq!((s.to, s.number, s.flags, s.room, s.size, s.data.len()), (80, 0x5355_cfc6, OPEN, 0xffff, Some(1360), 0));
        for i in 0..packet.len() {
            let mut bad = packet.clone();
            bad[i] ^= 4;
            assert_ne!(Packet::read(&bad), Packet::read(&packet), "byte {i}");
            Packet::read(&packet[..i]);
        }
    }

    #[test]
    fn segments_come_back() {
        for (size, data) in [(None, &b"odd"[..]), (Some(456), b""), (None, &[0xff; 456])] {
            let s = Segment { from: 80, to: 1026, number: u32::MAX, confirms: 7, flags: ACK, room: 0x4000, size, data };
            let packet = segment([1, 2, 3, 4], [5, 6, 7, 8], &s);
            assert_eq!(Packet::read(&packet).unwrap(), Packet { from: [1, 2, 3, 4], to: [5, 6, 7, 8], kind: Kind::Segment(s) });
        }
    }
}
