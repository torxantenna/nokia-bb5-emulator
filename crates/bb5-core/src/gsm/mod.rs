//! A small mobile network of our own: one cell for one phone, and what stands behind it. It speaks the
//! public GSM standards in blocks of 23 bytes, and knows nothing of Nokia's way to pass them on, which
//! is the business of `soc::dsp::radio`. Nothing here reaches a real network.

mod bits;
pub mod calls;
pub mod cell;
mod link;
mod mobility;
pub mod outside;
pub mod packet;
mod services;
mod texts;

use crate::soc::timer::CPU_HZ;
use crate::state::state;
use link::{Link, News};

/// What is sent at a time on every channel but the ones for speech.
pub type Block = [u8; 23];

/// Where a block goes: on the small channel for signalling, on a speech channel in place of speech, or
/// in the slow part that every channel has on the side.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    Small,
    Fast,
    Slow,
}

/// Bytes of a message that fit in a frame. The slow part has a head of its own.
const ROOM: usize = 20;
const SLOW_ROOM: usize = 18;
/// That head: how strongly the phone sends, and how much earlier, for a phone close by.
const HEAD: [u8; 2] = [5, 0];
const CLOSE: [u8; 3] = [cell::RADIO, 0x0d, 0];
const PAGED: u8 = 0x27;
/// Frames from when the phone asks for a channel until it can listen to the answer.
const TURN: u64 = 8;
/// The number in a request for the packet channel, but for its last three bits.
const PACKETS: u8 = 0x78;
/// How long the phone is called, and how long until it is called again.
const PAGE: u64 = CPU_HZ;
const PAGE_AGAIN: u64 = 4 * CPU_HZ;
/// After so long without a word from the phone, it is gone.
const SILENCE: u64 = 10 * CPU_HZ;

/// A phone with a channel of its own.
#[derive(Default)]
struct Connection {
    main: Link,
    /// For texts.
    short: Link,
    speech: bool,
    /// Which reminder is next.
    turn: bool,
    /// When the phone was last heard.
    heard: u64,
    /// The channel stays until then even if there is nothing to say.
    until: u64,
    closing: bool,
}
state!(Connection { main, short, speech, turn, heard, until, closing });

#[derive(Default)]
pub struct Gsm {
    name: String,
    /// The number of the phone's card, in the network's form.
    phone: Vec<u8>,
    registered: bool,
    /// The name the phone knows.
    told: String,
    /// The phone asked for a channel with this number in this frame.
    asked: Option<(u8, u64)>,
    /// When the phone was last called.
    paged: Option<u64>,
    /// It listens to the cell.
    listening: bool,
    connection: Option<Connection>,
    call: Option<calls::Call>,
    pub texts: texts::Texts,
    pub packet: packet::Packet,
    /// When the phone got leave to send packets.
    let_send: Option<u64>,
    /// The time of the last thing that happened.
    now: u64,
    /// Log messages to standard error.
    pub verbose: bool,
}
state!(Gsm { name, phone, registered, told, asked, paged, listening, connection, call, texts, packet, let_send, now } skip { verbose });

impl Gsm {
    pub fn new(name: &str) -> Gsm {
        Gsm { name: name.into(), ..Default::default() }
    }

    /// The same network for a phone that starts again. What waits for it still does.
    pub fn restarted(&mut self) -> Gsm {
        Gsm { verbose: self.verbose, packet: self.packet.restarted(), texts: self.texts.restarted(), ..Gsm::new(&self.name) }
    }

    pub fn rename(&mut self, name: &str) {
        self.name = name.into();
    }

    /// The phone can be called.
    pub fn reachable(&self) -> bool {
        self.registered && (self.listening || self.connection.is_some())
    }

    /// The network has something for the phone.
    fn wanted(&self) -> bool {
        self.told != self.name || self.calling() || self.texts_wait()
    }

    /// A block for all phones that are not busy, in this frame.
    pub fn common(&mut self, frame: u64, now: u64) -> Block {
        (self.now, self.listening) = (now, true);
        // Our phone listens here, so it has left its channel.
        self.gone();
        if let Some((asked, at)) = self.asked.take_if(|(_, at)| *at + TURN < frame) {
            if asked & 0xf8 == PACKETS {
                self.packet.grant();
                self.let_send = Some(now);
                return cell::packet_grant(asked, at);
            }
            return cell::grant(asked, at);
        }
        // To send comes first; the phone then takes what waits for it.
        let sending = self.let_send.is_some_and(|since| now < since + PAGE);
        if let Some(name) = self.packet.waiting().filter(|_| self.asked.is_none() && !sending && !(self.wanted() && self.may_page(now))) {
            return cell::packet_call(name);
        }
        if !self.registered || !self.wanted() || self.asked.is_some() {
            self.paged = None;
            return cell::page(&[]);
        }
        let since = *self.paged.get_or_insert(now);
        if now >= since + PAGE_AGAIN {
            self.paged = Some(now);
        }
        cell::page(if now >= since + PAGE { &[] } else { &self.phone })
    }

    /// It is time to call the phone.
    fn may_page(&self, now: u64) -> bool {
        self.registered && self.paged.is_none_or(|since| now < since + PAGE || now >= since + PAGE_AGAIN)
    }

    /// The next 20 ms on the packet channel.
    pub fn packets(&mut self, now: u64) -> packet::Period {
        self.now = now;
        self.packet.period()
    }

    /// The phone listens to the packet channel, or not any more.
    pub fn on_packets(&mut self, here: bool, now: u64) {
        self.now = now;
        if here {
            (self.let_send, self.asked) = (None, None);
        }
        self.packet.tuned(here);
    }

    /// A data block from the phone.
    pub fn packet_data(&mut self, block: &[u8], now: u64) {
        self.now = now;
        self.packet.data(block, now);
        self.show_packets();
    }

    fn show_packets(&mut self) {
        for (from_phone, message) in std::mem::take(&mut self.packet.said) {
            self.show(from_phone, &message);
        }
        for request in std::mem::take(&mut self.packet.net.web.said) {
            if self.verbose {
                eprintln!("  {:8.3} s web {request}", self.now as f64 / CPU_HZ as f64);
            }
        }
    }

    /// A phone asks for a channel.
    pub fn access(&mut self, number: u8, frame: u64) {
        self.gone();
        // The phone asks again before there was time to answer; the first time counts.
        self.asked.get_or_insert((number, frame));
    }

    /// The phone has left its channel, and with it any call it knew of.
    fn gone(&mut self) {
        if self.connection.take().is_some() {
            if !self.calling() {
                self.call = None;
            }
            self.text_failed(self.now);
        }
    }

    /// Do what the phone was called for, now that it has a channel.
    fn begin(&mut self) {
        if self.registered && self.connection.as_ref().is_some_and(|c| !c.closing) {
            self.paged = None;
            self.introduce();
            self.call_phone();
            self.send_text();
        }
    }

    pub fn call(&self) -> Option<&calls::Call> {
        self.call.as_ref()
    }

    /// When something happens by itself, whatever the phone does.
    pub fn due(&self) -> Option<u64> {
        self.call_due().into_iter().chain(self.texts_due()).chain(self.packet.due()).min()
    }

    pub fn step(&mut self, now: u64) {
        self.now = now;
        self.call_step(now);
        self.texts_step(now);
        self.packet.step(now);
        self.show_packets();
    }

    /// The phone hears nothing any more, nor is it heard.
    pub fn lost(&mut self) {
        self.gone();
        self.call = None;
        (self.asked, self.paged, self.listening) = (None, None, false);
        self.packet.tuned(false);
    }

    fn show(&self, from_phone: bool, message: &[u8]) {
        if self.verbose {
            let bytes: Vec<String> = message.iter().map(|b| format!("{b:02x}")).collect();
            eprintln!("  {:8.3} s network {} {}", self.now as f64 / CPU_HZ as f64, if from_phone { "<" } else { ">" }, bytes.join(" "));
        }
    }

    fn say(&mut self, message: Vec<u8>) {
        self.show(false, &message);
        if let Some(c) = &mut self.connection {
            c.main.send(message);
        }
    }

    fn say_short(&mut self, message: Vec<u8>) {
        self.show(false, &message);
        if let Some(c) = &mut self.connection {
            c.short.send(message);
        }
    }

    /// Keep the channel until then.
    fn hold(&mut self, until: u64) {
        if let Some(c) = &mut self.connection {
            c.until = until;
        }
    }

    /// The next block on the phone's own channel. In place of speech, there need not be any.
    pub fn down(&mut self, way: Way, now: u64) -> Option<Block> {
        self.now = now;
        self.close(now);
        let nothing = (way == Way::Small).then(|| cell::filled(&link::idle()));
        let Some(c) = &mut self.connection else { return nothing };
        if way != Way::Slow {
            let short = if way == Way::Small { c.short.next(now, ROOM) } else { None };
            return short.or_else(|| c.main.next(now, ROOM)).map(|f| cell::filled(&f)).or(nothing);
        }
        let text = if c.speech { c.short.next(now, SLOW_ROOM) } else { None };
        let frame = text.unwrap_or_else(|| {
            c.turn = !c.turn;
            link::unnumbered(&cell::reminder(c.turn))
        });
        Some(cell::filled(&[&HEAD, &frame[..]].concat()))
    }

    /// Take back the channel if it has done its work, or if the phone is gone.
    fn close(&mut self, now: u64) {
        let Some(c) = &mut self.connection else { return };
        if c.main.lost || now >= c.heard + SILENCE {
            self.gone();
        } else if c.short.lost {
            c.short = Link::new(3);
            self.text_failed(now);
        } else if self.call.is_none() && !self.texts.on_its_way() && !c.closing && now >= c.until && c.main.quiet() && c.short.quiet() {
            c.closing = true;
            self.say(CLOSE.to_vec());
        }
    }

    /// A block from the phone.
    pub fn up(&mut self, way: Way, block: &[u8], now: u64) {
        self.now = now;
        let (frame, room) = match way {
            Way::Slow => (block.get(HEAD.len()..).unwrap_or_default(), SLOW_ROOM),
            _ => (block, ROOM),
        };
        let Some(&address) = frame.first() else { return };
        let number = address >> 2 & 7;
        if number == 0 && way != Way::Slow {
            // A phone on a new channel begins by opening the link.
            self.asked = None;
            let c = self.connection.get_or_insert_with(|| Connection { main: Link::new(0), short: Link::new(3), ..Default::default() });
            c.heard = now;
            if c.speech != (way == Way::Fast) {
                (c.speech, c.short) = (way == Way::Fast, Link::new(3));
            }
            match c.main.receive(frame, room) {
                News::Opened(message) | News::Message(message) => self.hear(&message, now),
                News::Closed => self.connection.as_mut().unwrap().closing = true,
                News::Nothing => {}
            }
        } else if let Some(c) = &mut self.connection {
            c.heard = now;
            if number == 3 {
                if let News::Message(message) = c.short.receive(frame, room) {
                    self.hear(&message, now);
                }
            }
        }
    }

    /// A message from the phone.
    fn hear(&mut self, message: &[u8], now: u64) {
        self.show(true, message);
        let &[about, kind, ..] = message else { return };
        match (about & 0x0f, kind) {
            (mobility::MOBILITY, _) => self.mobility(message, now),
            (cell::RADIO, PAGED) => self.begin(),
            (cell::RADIO, _) => self.moved(kind, now),
            (services::SERVICES, _) => self.services(message, now),
            (texts::TEXTS, _) => self.texts(message, now),
            (calls::CALLS, _) => self.calls(message, now),
            _ => {}
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::link::phone::End;
    use super::*;

    /// The number 001010123456789 of a card, as phones give it.
    pub const CARD: [u8; 8] = [0x09, 0x10, 0x10, 0x10, 0x32, 0x54, 0x76, 0x98];

    /// A phone on a channel of its own.
    pub struct Phone {
        pub net: Gsm,
        pub main: End,
        pub way: Way,
        pub now: u64,
    }

    impl Phone {
        pub fn new() -> Phone {
            Phone { net: Gsm::new("Emulator"), main: End::new(0), way: Way::Small, now: 0 }
        }

        /// Send a message; the network's answers.
        pub fn say(&mut self, message: &[u8]) -> Vec<Vec<u8>> {
            self.main.send(message, ROOM);
            self.talk(8)
        }

        /// Move to a channel for speech.
        pub fn move_over(&mut self) -> Vec<Vec<u8>> {
            self.way = Way::Fast;
            self.main.open(&[]);
            self.say(&[6, 0x29, 0])
        }

        /// Ask for a channel, and open it with a message.
        pub fn open(&mut self, message: &[u8]) {
            self.way = Way::Small;
            self.net.access(0x5a, 100);
            assert_eq!(self.net.common(104, self.now), cell::page(&[]));
            assert_eq!(self.net.common(110, self.now)[..9], [0x2d, 6, 0x3f, 0, 0x20, 0x20, 20, 0x5a, 6]);
            self.main.open(message);
        }

        /// Let time pass; what the network has said.
        pub fn talk(&mut self, blocks: usize) -> Vec<Vec<u8>> {
            for _ in 0..blocks {
                if let Some(f) = self.main.out.pop_front() {
                    self.net.up(self.way, &cell::filled(&f), self.now);
                }
                if let Some(block) = self.net.down(self.way, self.now) {
                    if block[0] >> 2 == 0 {
                        self.main.take(&block);
                    }
                }
                self.now += CPU_HZ / 4;
                self.net.step(self.now);
            }
            std::mem::take(&mut self.main.got)
        }

        pub fn register(&mut self) {
            self.open(&[&[5, 8, 0x70, 0, 0xf1, 0x10, 0, 9, 0x33, 8][..], &CARD].concat());
            let said = self.talk(20);
            assert_eq!((said[0][..7].to_vec(), &said[0][9..]), (vec![5, 2, 0, 0xf1, 0x10, 0, 1], &CARD[..]));
            assert_eq!(said[1][..3], [5, 0x32, 0x45]);
            assert_eq!((said.len(), &said[3][..]), (4, &CLOSE[..]));
            self.main.close();
            self.talk(2);
        }
    }

    #[test]
    fn a_phone_registers_and_leaves() {
        let mut p = Phone::new();
        p.register();
        assert!(p.net.registered);
        assert_eq!(p.net.common(200, p.now), cell::page(&[]));
        assert!(p.net.connection.is_none());
        // Switched off.
        p.open(&[&[5, 1, 0x33, 8][..], &CARD].concat());
        assert_eq!(p.talk(4), [CLOSE]);
        assert!(!p.net.registered);
        // Known by another number, it is asked for the one of its card.
        p.open(&[5, 8, 0x70, 0, 0xf1, 0x10, 0, 9, 0x33, 5, 0xf4, 1, 2, 3, 4]);
        assert_eq!(p.talk(4), [[5, 0x18, 1]]);
        p.main.send(&[&[5, 0x19, 8][..], &CARD].concat(), ROOM);
        assert_eq!(p.talk(20).len(), 4);
        assert!(p.net.registered);
    }

    #[test]
    fn a_new_name_is_told_by_calling_the_phone() {
        let mut p = Phone::new();
        p.net.rename("Other");
        assert_eq!(p.net.common(200, p.now), cell::page(&[]), "not known yet");
        p.register();
        p.net.rename("Another");
        let page = p.net.common(200, p.now);
        assert_eq!((page[0], &page[1..5], &page[5..13]), (0x31, &[6, 0x21, 0, 8][..], &CARD[..]));
        assert_eq!(p.net.common(300, p.now + 2 * CPU_HZ), cell::page(&[]));
        p.net.common(300, p.now + 5 * CPU_HZ);
        assert_eq!(p.net.common(310, p.now + 5 * CPU_HZ), page);
        p.open(&[&[6, 0x27, 0, 3, 0x33, 0x19, 0xa2, 8][..], &CARD].concat());
        let said = p.talk(20);
        assert_eq!((said.len(), &said[2][..]), (3, &CLOSE[..]));
        p.main.close();
        p.talk(2);
        assert_eq!(p.net.common(400, p.now), cell::page(&[]));
    }

    #[test]
    fn a_silent_phone_loses_its_channel() {
        let mut p = Phone::new();
        p.open(&[5, 0x24, 1, 3, 0x33, 0x19, 0xa2, 8]);
        assert_eq!(p.talk(4), [[5, 0x21]]);
        // Saved in between.
        use crate::state::{read, State};
        let mut saved = Vec::new();
        p.net.save(&mut saved);
        p.net = read(&mut &saved[..]).unwrap();
        assert!(p.net.connection.is_some());
        for i in 0..80 {
            p.net.down(Way::Small, i * CPU_HZ / 4);
        }
        assert!(p.net.connection.is_none());
    }

    #[test]
    fn broken_messages_are_harmless() {
        let whole = [&[5, 8, 0x70, 0, 0xf1, 0x10, 0, 9, 0x33, 8][..], &CARD].concat();
        for about in 0..16 {
            for kind in 0..=255 {
                for length in [0, 1, 2, 3, 9, 11, 14, 18] {
                    let mut p = Phone::new();
                    let message = [&[about, kind], &whole[2..]].concat();
                    p.main.open(&message[..length]);
                    p.talk(2);
                }
            }
        }
        let mut net = Gsm::new("");
        for way in [Way::Small, Way::Fast, Way::Slow] {
            for length in 0..23 {
                net.up(way, &[0xff; 23][..length], 0);
            }
            net.down(way, 0);
        }
    }
}
