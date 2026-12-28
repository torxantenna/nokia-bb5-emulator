//! What the phone finds behind packet data: one computer that answers for every name and speaks HTTP, as
//! the gateways of mobile networks did. Nothing here reaches a real network by itself.

pub mod files;
pub mod ip;
pub mod web;

use crate::soc::timer::CPU_HZ;
use crate::state::state;
use ip::{Kind, Packet, Segment, ACK, END, OPEN, PUSH, RESET};
use std::collections::{BTreeMap, VecDeque};
use web::Web;

/// This computer.
pub const ADDRESS: [u8; 4] = [10, 0, 0, 1];
/// Where it is asked for names and pages.
const NAMES: u16 = 53;
const PAGES: u16 = 80;
/// The most data in a packet, so that it fits in one frame, and on the way at a time.
const SIZE: usize = 456;
const AHEAD: usize = 16 << 10;
/// What the phone may send before we take it.
const WINDOW: u16 = 0x4000;
/// Until something is sent again, at first, and how often.
const AGAIN: u64 = 6 * CPU_HZ;
const TRIES: u32 = 6;
/// Connections at a time.
const LINKS: usize = 24;

/// The phone's end of a connection: its address and port.
type End = ([u8; 4], u16);

#[derive(Default)]
struct Link {
    /// Older ones make room.
    age: u64,
    /// The phone knows that it is open.
    open: bool,
    /// The number of the next byte from the phone.
    next: u32,
    input: Vec<u8>,
    /// The phone sends no more.
    ended: bool,
    /// Data the phone has not confirmed; the first has this number, and so many were sent.
    base: u32,
    out: VecDeque<u8>,
    sent: usize,
    /// We send no more after that, said so, and the phone knows.
    closing: bool,
    closed: bool,
    gone: bool,
    /// What the phone can take, in a packet and at all.
    size: usize,
    room: usize,
    /// When to send again what is not confirmed.
    again: Option<u64>,
    tries: u32,
    /// The request whose answer has yet to come.
    waiting: Option<u64>,
}
state!(Link { age, open, next, input, ended, base, out, sent, closing, closed, gone, size, room, again, tries, waiting });

#[derive(Default)]
pub struct Net {
    links: BTreeMap<End, Link>,
    count: u64,
    pub web: Web,
}
state!(Net { links, count, web });

impl Net {
    pub fn restarted(&mut self) -> Net {
        Net { web: self.web.restarted(), ..Default::default() }
    }

    /// A packet from the phone, and what comes back.
    pub fn receive(&mut self, packet: &[u8], now: u64) -> Vec<Vec<u8>> {
        let Some(p) = Packet::read(packet) else { return Vec::new() };
        match p.kind {
            Kind::Datagram { from, to: NAMES, data } => web::name(data).map(|answer| ip::datagram(ADDRESS, NAMES, p.from, from, &answer)).into_iter().collect(),
            Kind::Segment(s) if s.to == PAGES => self.segment(p.from, &s, now),
            Kind::Segment(s) => refuse(p.to, p.from, &s).into_iter().collect(),
            _ => Vec::new(),
        }
    }

    fn segment(&mut self, from: [u8; 4], s: &Segment, now: u64) -> Vec<Vec<u8>> {
        let end = (from, s.from);
        if s.flags & RESET != 0 {
            self.links.remove(&end);
            return Vec::new();
        }
        if s.flags & OPEN != 0 {
            // The phone asks again when our answer took long. It holds on to the first one that arrives.
            // A new connection has a number far from the old one's.
            if let Some(link) = self.links.get(&end).filter(|l| (1..1 << 20).contains(&l.next.wrapping_sub(s.number))) {
                return vec![if link.open { link.packet(end, ACK, link.end(), &[], None) } else { link.greeting(end) }];
            }
            self.count += 1;
            if self.links.len() >= LINKS {
                let oldest = self.links.iter().min_by_key(|(_, l)| l.age).map(|(end, _)| *end);
                oldest.and_then(|end| self.links.remove(&end));
            }
            // Numbers begin somewhere else each time.
            let base = (now / 400) as u32;
            let link = Link { age: self.count, next: s.number.wrapping_add(1), base, size: s.size.unwrap_or(536).clamp(1, SIZE), room: s.room, again: Some(now + AGAIN), ..Default::default() };
            let answer = link.greeting(end);
            self.links.insert(end, link);
            return vec![answer];
        }
        let Some(link) = self.links.get_mut(&end) else { return refuse(ADDRESS, from, s).into_iter().collect() };
        if !link.open && s.flags & ACK != 0 && s.confirms != link.base {
            // It means a connection that we do not know.
            self.links.remove(&end);
            return refuse(ADDRESS, from, s).into_iter().collect();
        }
        if s.flags & ACK != 0 {
            link.confirmed(s, now);
        }
        // Take what is new of the data.
        let known = link.next.wrapping_sub(s.number) as usize;
        let mut answer = !s.data.is_empty() || s.flags & END != 0;
        if let Some(new) = s.data.get(known..).filter(|_| !link.ended) {
            link.input.extend(new);
            link.next = link.next.wrapping_add(new.len() as u32);
            if s.flags & END != 0 {
                link.ended = true;
                link.next = link.next.wrapping_add(1);
            }
        }
        self.talk(end);
        let Some(link) = self.links.get_mut(&end) else { return Vec::new() };
        let mut out = link.send(end, now);
        answer &= out.is_empty();
        if answer {
            out.push(link.packet(end, ACK, link.end(), &[], None));
        }
        if link.gone && link.ended {
            self.links.remove(&end);
        }
        out
    }

    /// Read requests, and answer those that we can.
    fn talk(&mut self, end: End) {
        while let Some(link) = self.links.get_mut(&end).filter(|l| l.waiting.is_none() && !l.closing) {
            match self.web.read(&mut link.input) {
                web::Read::More if link.ended => link.closing = true,
                web::Read::More => {}
                web::Read::Asked(id) => {
                    link.waiting = Some(id);
                    self.collect();
                    continue;
                }
            }
            return;
        }
    }

    /// Put answers that are ready on their way.
    fn collect(&mut self) {
        for (id, bytes, last) in self.web.ready() {
            if let Some(link) = self.links.values_mut().find(|l| l.waiting == Some(id)) {
                link.waiting = None;
                link.out.extend(bytes);
                link.closing |= last;
            }
        }
    }

    /// When something is to be sent by itself.
    pub fn due(&self) -> Option<u64> {
        self.links.values().filter_map(|l| l.again).min()
    }

    /// Send what is ready or was not confirmed. While packets still wait for the radio, nothing is sent again.
    pub fn step(&mut self, busy: bool, now: u64) -> Vec<Vec<u8>> {
        self.collect();
        let ends: Vec<End> = self.links.keys().copied().collect();
        let mut out = Vec::new();
        for end in ends {
            self.talk(end);
            let Some(link) = self.links.get_mut(&end) else { continue };
            if link.again.is_some_and(|at| at <= now) {
                if busy {
                    link.again = Some(now + AGAIN);
                } else if link.tries >= TRIES {
                    self.links.remove(&end);
                    continue;
                } else {
                    link.tries += 1;
                    link.again = Some(now + (AGAIN << link.tries.min(3)));
                    if !link.open {
                        out.push(link.greeting(end));
                        continue;
                    }
                    (link.sent, link.closed) = (0, false);
                }
            }
            out.extend(link.send(end, now));
        }
        out
    }

    /// The phone goes on after it was saved: nobody works on what it waited for.
    pub fn resumed(&mut self) {
        let waiting: Vec<u64> = self.links.values().filter_map(|l| l.waiting).collect();
        waiting.into_iter().for_each(|id| self.web.fail(id, "The phone was put aside while it waited for this page. Please try again."));
    }
}

/// Close the door to whatever else the phone tries.
fn refuse(us: [u8; 4], phone: [u8; 4], s: &Segment) -> Option<Vec<u8>> {
    let next = s.number.wrapping_add(s.data.len() as u32 + (s.flags & (OPEN | END) != 0) as u32);
    (s.flags & RESET == 0).then(|| ip::segment(us, phone, &Segment { from: s.to, to: s.from, number: s.confirms, confirms: next, flags: RESET | ACK, room: 0, size: None, data: &[] }))
}

impl Link {
    fn packet(&self, (address, port): End, flags: u8, number: u32, data: &[u8], size: Option<usize>) -> Vec<u8> {
        ip::segment(ADDRESS, address, &Segment { from: PAGES, to: port, number, confirms: self.next, flags, room: WINDOW.into(), size, data })
    }

    fn greeting(&self, end: End) -> Vec<u8> {
        self.packet(end, OPEN | ACK, self.base.wrapping_sub(1), &[], Some(SIZE))
    }

    /// The number after everything sent.
    fn end(&self) -> u32 {
        self.base.wrapping_add(self.sent as u32 + (self.closed && !self.gone) as u32)
    }

    fn confirmed(&mut self, s: &Segment, now: u64) {
        self.room = s.room;
        let new = s.confirms.wrapping_sub(self.base) as usize;
        if self.gone || new > self.out.len() + self.closed as usize {
            return;
        }
        let first = !std::mem::replace(&mut self.open, true);
        if new > 0 || first {
            let data = new.min(self.out.len());
            self.out.drain(..data);
            self.sent = self.sent.saturating_sub(data);
            self.base = self.base.wrapping_add(new as u32);
            self.gone = new > data;
            self.tries = 0;
            let all = self.out.is_empty() && (!self.closed || self.gone);
            self.again = (!all).then_some(now + AGAIN);
        }
    }

    fn send(&mut self, end: End, now: u64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if !self.open || self.gone {
            return out;
        }
        let may = self.out.len().min(self.room.min(AHEAD));
        while self.sent < may {
            let data: Vec<u8> = self.out.range(self.sent..may.min(self.sent + self.size)).copied().collect();
            let last = self.sent + data.len() == self.out.len();
            let mut flags = ACK | if last { PUSH } else { 0 };
            if last && self.closing {
                flags |= END;
            }
            out.push(self.packet(end, flags, self.base.wrapping_add(self.sent as u32), &data, None));
            self.sent += data.len();
            self.closed |= flags & END != 0;
        }
        if self.closing && !self.closed && self.out.is_empty() {
            out.push(self.packet(end, ACK | END, self.base, &[], None));
            self.closed = true;
        }
        // Also if the phone has no room, to notice when it has again.
        if !out.is_empty() || self.again.is_none() && !self.out.is_empty() {
            self.again = Some(now + AGAIN);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use files::Basket;

    const PHONE: End = ([10, 0, 0, 5], 1026);

    /// The phone's end, which loses packets in both directions as if by chance, and gets them out of order.
    struct Far {
        net: Net,
        now: u64,
        chance: u32,
        loses: u32,
        next: u32,
        number: u32,
        early: BTreeMap<u32, Vec<u8>>,
        got: Vec<u8>,
        ended: bool,
        /// Sent and perhaps not arrived.
        said: Vec<u8>,
        said_at: u32,
    }

    impl Far {
        fn new(loses: u32) -> Far {
            let mut net = Net::default();
            let large: Vec<u8> = (0..50_000u32).map(|i| (i * i >> 5) as u8).collect();
            net.web.files = Some(Box::new(Basket([("large.bin".into(), large.into()), ("small.txt".into(), b"small"[..].into())].into())));
            Far { net, now: 0, chance: 1, loses, next: 0, number: 100, early: BTreeMap::new(), got: vec![], ended: false, said: vec![], said_at: 0 }
        }

        fn lost(&mut self) -> bool {
            self.chance = self.chance.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            self.loses > 0 && (self.chance >> 16) % self.loses == 0
        }

        fn send(&mut self, flags: u8, number: u32, data: &[u8]) {
            if self.lost() {
                return;
            }
            let packet = ip::segment(PHONE.0, ADDRESS, &Segment { from: PHONE.1, to: PAGES, number, confirms: self.next, flags, room: 5000, size: Some(1360), data });
            let mut back = self.net.receive(&packet, self.now);
            back.reverse();
            back.iter().for_each(|p| self.take(p));
        }

        fn take(&mut self, packet: &[u8]) {
            if self.lost() {
                return;
            }
            let Kind::Segment(s) = Packet::read(packet).unwrap().kind else { panic!() };
            assert_eq!(s.flags & RESET, 0);
            if s.flags & OPEN != 0 {
                self.next = s.number.wrapping_add(1);
            } else if !s.data.is_empty() || s.flags & END != 0 {
                self.early.insert(s.number, [&[s.flags & END], s.data].concat());
            }
            while let Some(at) = self.early.keys().find(|n| n.wrapping_sub(self.next) as i32 <= 0).copied() {
                let data = self.early.remove(&at).unwrap();
                let known = self.next.wrapping_sub(at) as usize;
                if known < data.len() - 1 || known == data.len() - 1 && data[0] == END && !self.ended {
                    self.got.extend(&data[1 + known..]);
                    self.next = at.wrapping_add(data.len() as u32 - 1 + data[0] as u32);
                    self.ended = data[0] == END;
                }
            }
        }

        /// Ask for this file, and pass the time until its last byte came.
        fn fetch(&mut self, name: &str, how: &str) -> Vec<u8> {
            self.got.clear();
            self.said = format!("GET http://files/{name} HTTP/1.1\r\nConnection: {how}\r\n\r\n").into_bytes();
            self.said_at = self.number;
            self.number += self.said.len() as u32;
            for _ in 0..3000 {
                self.now += CPU_HZ / 10;
                // It cannot tell what arrived, so it repeats all until there is an answer.
                if self.next == 0 {
                    self.send(OPEN, self.said_at - 1, &[]);
                } else if self.got.is_empty() {
                    let said = self.said.clone();
                    self.send(ACK, self.said_at, &said);
                } else {
                    self.send(ACK, self.number, &[]);
                }
                let packets = self.net.step(false, self.now);
                packets.iter().for_each(|p| self.take(p));
                let end = self.got.windows(4).position(|w| w == b"\r\n\r\n").map(|at| at + 4);
                let head = String::from_utf8_lossy(&self.got[..end.unwrap_or(0)]).into_owned();
                let length: Option<usize> = head.split("Content-Length: ").nth(1).and_then(|l| l.split('\r').next()?.parse().ok());
                if let Some(body) = end.zip(length).and_then(|(end, length)| self.got.get(end..end + length)) {
                    let body = body.to_vec();
                    self.send(ACK, self.number, &[]);
                    return body;
                }
            }
            panic!("{name} did not come, {} bytes did", self.got.len());
        }
    }

    #[test]
    fn files_arrive_whole() {
        for loses in [0, 10, 4] {
            let mut far = Far::new(loses);
            // Several on one connection.
            assert_eq!(far.fetch("small.txt", "Keep-Alive"), b"small");
            assert_eq!(far.fetch("large.bin", "Keep-Alive").len(), 50_000);
            let large = far.fetch("large.bin", "close");
            assert!((0..50_000u32).all(|i| large[i as usize] == (i * i >> 5) as u8), "one of {loses} lost");
            for _ in 0..2000 {
                far.now += CPU_HZ / 10;
                let packets = far.net.step(false, far.now);
                packets.iter().for_each(|p| far.take(p));
                far.send(ACK | if far.ended { END } else { 0 }, far.number, &[]);
                if far.net.links.is_empty() {
                    break;
                }
            }
            assert!(far.ended && far.net.links.is_empty() && far.net.due().is_none(), "one of {loses} lost");
        }
    }

    #[test]
    fn asking_twice_opens_one_connection() {
        let mut net = Net::default();
        let mut say = |flags, number, confirms, data: &[u8], now| {
            let packets = net.receive(&ip::segment(PHONE.0, ADDRESS, &Segment { from: PHONE.1, to: PAGES, number, confirms, flags, room: 5000, size: None, data }), now);
            packets.iter().map(|p| match Packet::read(p).unwrap().kind {
                Kind::Segment(s) => (s.flags, s.number, s.confirms),
                _ => panic!(),
            }).collect::<Vec<_>>()
        };
        let first = say(OPEN, 100, 0, &[], 0);
        assert_eq!((first[0].0, first[0].2), (OPEN | ACK, 101));
        // Our answer took long.
        assert_eq!(say(OPEN, 100, 0, &[], 3 * CPU_HZ), first);
        let base = first[0].1.wrapping_add(1);
        assert_eq!(say(ACK, 101, base, b"GET", 4 * CPU_HZ), [(ACK, base, 104)]);
        assert_eq!(say(OPEN, 100, 0, &[], 5 * CPU_HZ), [(ACK, base, 104)]);
        // Something else from the same door is a new one, which must be opened with our number.
        let other = say(OPEN, 900, 0, &[], 6 * CPU_HZ);
        assert_eq!((other[0].0, other[0].2), (OPEN | ACK, 901));
        assert_eq!(say(ACK, 901, other[0].1.wrapping_add(7), b"GET", 7 * CPU_HZ)[0].0, RESET | ACK);
        assert_eq!(net.links.len(), 0);
    }

    #[test]
    fn a_phone_that_is_gone_is_given_up() {
        let mut far = Far::new(0);
        far.fetch("small.txt", "Keep-Alive");
        far.net.web.online = true;
        far.said = b"GET http://example.com/ HTTP/1.1\r\n\r\n".to_vec();
        let said = far.said.clone();
        far.send(ACK, far.number, &said);
        assert_eq!((far.net.web.asked.len(), far.net.due()), (1, None));
        far.net.resumed();
        assert!(!far.net.step(false, far.now).is_empty());
        let mut count = 0;
        while let Some(due) = far.net.due() {
            far.net.step(false, due);
            count += 1;
            assert!(count < 20);
        }
        assert!(far.net.links.is_empty());
    }

    #[test]
    fn other_doors_are_closed() {
        let mut net = Net::default();
        let call = |to, flags| ip::segment(PHONE.0, [1, 2, 3, 4], &Segment { from: 9, to, number: 5, confirms: 0, flags, room: 0, size: None, data: &[] });
        let answer = net.receive(&call(443, OPEN), 0);
        let Kind::Segment(s) = Packet::read(&answer[0]).unwrap().kind else { panic!() };
        assert_eq!((s.flags, s.confirms, s.to), (RESET | ACK, 6, 9));
        assert!(net.receive(&call(443, RESET), 0).is_empty());
        assert_eq!(net.receive(&call(80, ACK), 0).len(), 1);
        for _ in 0..100 {
            net.receive(&call(80, OPEN), 0);
        }
        assert_eq!(net.links.len(), 1);
    }
}
