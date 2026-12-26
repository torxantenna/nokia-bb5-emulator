//! A pretend mobile network. There is no radio: the firmware's parts talk through Phonet messages, and
//! this takes the place of its network server and, for calls, of its call server. Nothing here reaches
//! a real network. See `docs/network-study.md` for the messages.
//!
//! `Hle::route` sends the phone's questions here, across the link to the DSP, and passes the answers on.

use crate::soc::timer::CPU_HZ;
use crate::state::state;

/// Phonet resources, and the objects that serve them.
pub const CALLS: u8 = 0x01;
pub const NETWORK: u8 = 0x0a;
pub const CALL_SERVER: u8 = 0x7c;
pub const NETWORK_SERVER: u8 = 0x7e;
/// The DSP's address, from which the stand-in sends.
pub const DEVICE: u8 = 0x7c;
/// Receiver, as device and object, of an announcement. No part of the phone has this address.
pub const EVERYONE: [u8; 2] = [0x03, 0xff];

/// Network messages.
const STATUS_GET: u8 = 0x00;
const STATUS_ANSWER: u8 = 0x01;
const STATUS_NEWS: u8 = 0x02;
const STRENGTH_GET: u8 = 0x0b;
const STRENGTH_ANSWER: u8 = 0x0c;
const STRENGTH_NEWS: u8 = 0x1e;
/// Registered at home; looking for a network, which is all the firmware's own server ever says here.
const HOME: u8 = 0;
const SEARCHING: u8 = 4;

/// Call messages.
const CREATE: u8 = 0x01;
const COMING_NEWS: u8 = 0x03;
const ALERT_NEWS: u8 = 0x05;
const ANSWER: u8 = 0x07;
const RELEASE: u8 = 0x09;
const RELEASE_NEWS: u8 = 0x0b;
const TERMINATED_NEWS: u8 = 0x0c;
const STATE_GET: u8 = 0x0d;
const STATE_NEWS: u8 = 0x0f;
const SERVER_NEWS: u8 = 0x10;
const CONTROL: u8 = 0x11;
const TONE_SEND: u8 = 0x17;
const TONE_STOP: u8 = 0x19;
/// Blocks in call messages.
const FROM: u8 = 0x01;
const TO: u8 = 0x03;
const MODE: [u8; 4] = [0x07, 4, 1, 0];
const CAUSE: u8 = 0x08;
const STATE: u8 = 0x0a;
const STATE_INFO: u8 = 0x0b;
const ABOUT: u8 = 0x0e;
const TIMES: [u8; 8] = [0x17, 8, 6, 0, 0, 0, 0, 0];
const FULL_INFO: u8 = 0x1d;
/// The one call there can be, and "whichever there are" in questions.
const ID: u8 = 1;
const ANY: u8 = 0xf0;
const ACTIVE_ONE: u8 = 0x80;
/// Causes: who says so, and what.
const BY_USER: [u8; 2] = [1, 3];
const NO_CALL: [u8; 2] = [2, 1];
const BAD_REQUEST: [u8; 2] = [2, 5];
const NOT_ALLOWED: [u8; 2] = [2, 0x11];
const HUNG_UP: [u8; 2] = [3, 0x10];
const BUSY: [u8; 2] = [3, 0x11];

/// Longest number and network name.
const DIGITS: usize = 20;
const NAME: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Stage {
    #[default]
    None = 0,
    Created = 1,
    Coming = 2,
    Proceeding = 3,
    /// Ringing at the other end.
    RingingThere = 4,
    /// The phone rings.
    RingingHere = 5,
    Answered = 7,
    Connected = 8,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Settings {
    pub on: bool,
    /// Signal strength in percent.
    pub strength: u8,
    pub name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { on: true, strength: 100, name: "Emulator".into() }
    }
}
state!(Settings { on, strength, name });

/// A message for the phone, as it goes over the link to the DSP.
pub type Message = Vec<u8>;

#[derive(Default)]
pub struct Network {
    settings: Settings,
    stage: Stage,
    /// The phone was called, rather than calling.
    incoming: bool,
    /// The other side's number, in the phone's own form: kind, three more bytes, digits in UTF-16.
    /// Empty if withheld.
    address: Vec<u8>,
    /// What the phone says about the other side, with the name from its address book; to be repeated
    /// to its other parts. Empty if it says nothing.
    about: Vec<u8>,
    /// When the call moves on by itself.
    progress: Option<u64>,
    /// Lost for a moment, until then.
    found: Option<u64>,
    /// Log messages to standard error.
    pub verbose: bool,
}

fn message(to: [u8; 2], from: [u8; 2], transaction: u8, id: u8, contents: &[u8]) -> Message {
    let [high, low] = (4 + contents.len() as u16).to_be_bytes();
    let mut m = vec![0x12, to[0], DEVICE, from[0], high, low, to[1], from[1], transaction, id];
    m.extend(contents);
    m
}

fn news(resource: u8, id: u8, contents: &[u8]) -> Message {
    let server = if resource == CALLS { CALL_SERVER } else { NETWORK_SERVER };
    message(EVERYONE, [resource, server], 0, id, contents)
}

fn call_news(id: u8, contents: &[u8]) -> Message {
    news(CALLS, id, contents)
}

/// A block of a message: kind, length, contents, filled up to a multiple of four bytes.
fn block(kind: u8, contents: &[u8]) -> Vec<u8> {
    let mut b = [&[kind, 0], contents].concat();
    b.resize(b.len().next_multiple_of(4), 0);
    b[1] = b.len() as u8;
    b
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

/// What can be in a telephone number, without spaces and the like.
fn digits(number: &str) -> String {
    let plus = number.trim_start().starts_with('+');
    let digits = number.chars().filter(|c| c.is_ascii_digit() || matches!(c, '*' | '#')).take(DIGITS);
    plus.then_some('+').into_iter().chain(digits).collect()
}

fn address(number: &str) -> Vec<u8> {
    let number = digits(number);
    let (kind, number) = number.strip_prefix('+').map_or((0x01, &number[..]), |n| (0x11, n));
    if number.is_empty() {
        return Vec::new();
    }
    [&[kind, 0x10, 0, number.len() as u8], &wide(number)[..]].concat()
}

impl Network {
    /// After the phone has started again: the settings stay, a call does not.
    pub fn restarted(&self) -> Network {
        Network { settings: self.settings.clone(), verbose: self.verbose, ..Default::default() }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn incoming(&self) -> bool {
        self.incoming
    }

    /// The number at the other end of the call; empty if withheld.
    pub fn number(&self) -> String {
        let Some((head, wide)) = self.address.split_first_chunk::<4>() else { return String::new() };
        let text = char::decode_utf16(wide.chunks_exact(2).take(head[3] as usize).map(|c| u16::from_be_bytes([c[0], c[1]])));
        let plus = (head[0] & 0x70 == 0x10).then_some('+');
        plus.into_iter().chain(text.map(|c| c.unwrap_or('?'))).collect()
    }

    /// Whether the phone's questions of this kind come here instead of to its own server.
    pub fn serves(&self, resource: u8, id: u8) -> bool {
        self.settings.on
            && match resource {
                NETWORK => matches!(id, STATUS_GET | STRENGTH_GET),
                CALLS => matches!(id, CREATE | ANSWER | RELEASE | STATE_GET | CONTROL | TONE_SEND | TONE_STOP),
                _ => false,
            }
    }

    /// Whether these announcements by the phone's own server would contradict ours.
    pub fn silences(&self, resource: u8, id: u8) -> bool {
        self.settings.on
            && match resource {
                NETWORK => matches!(id, STATUS_NEWS | STRENGTH_NEWS),
                CALLS => matches!(id, STATE_NEWS | SERVER_NEWS),
                _ => false,
            }
    }

    pub fn set(&mut self, mut settings: Settings, now: u64) -> Vec<Message> {
        settings.strength = settings.strength.min(100);
        settings.name = settings.name.trim().chars().filter(|c| !c.is_control() && c.len_utf16() == 1).take(NAME).collect();
        if settings == self.settings {
            return Vec::new();
        }
        let mut out = if settings.on { Vec::new() } else { self.end(HUNG_UP) };
        if self.settings.on && settings.on && settings.name != self.settings.name {
            // The phone looks at the name only when it finds a network.
            self.found = Some(now + 3 * CPU_HZ);
        }
        self.settings = settings;
        out.push(news(NETWORK, STATUS_NEWS, &self.status()));
        out.push(news(NETWORK, STRENGTH_NEWS, &self.strength()));
        out
    }

    fn status(&self) -> Vec<u8> {
        let on = self.settings.on && self.found.is_none();
        let name = wide(if on { &self.settings.name } else { "" });
        let length = name.len() as u8 / 2;
        let state = if on { HOME } else { SEARCHING };
        let mut blocks = vec![block(0x00, &[&[state, 2, 0, 0, 0, length], &name[..]].concat())];
        // Area 1, cell 1, network 001 01, the one the SIM card is for.
        let mut gsm = vec![0, 1, 0, 0, 0, 1, 0x00, 0xf1, 0x10, 2, 2];
        gsm.resize(22, 0);
        blocks.push(block(0x09, &gsm));
        if length > 0 {
            blocks.extend([3, 2].map(|kind| block(0xe3, &[&[kind, 0, 0, length], &name[..]].concat())));
        }
        [&[0, blocks.len() as u8][..], &blocks.concat()].concat()
    }

    /// Percent, then the level in dBm below zero.
    fn strength(&self) -> [u8; 2] {
        let percent = if self.settings.on { self.settings.strength } else { 0 };
        [percent, 113 - (percent as u32 * 62 / 100) as u8]
    }

    pub fn show(&self, now: u64, from_phone: bool, m: &[u8]) {
        if self.verbose {
            let bytes: Vec<String> = m[3..].iter().map(|b| format!("{b:02x}")).collect();
            eprintln!("  {:8.3} s network {} {}", now as f64 / CPU_HZ as f64, if from_phone { "<" } else { ">" }, bytes.join(" "));
        }
    }

    /// Answer a message from the phone: `m` as it comes over the link.
    pub fn receive(&mut self, m: &[u8], now: u64) -> Vec<Message> {
        let &[_, _, device, resource, _, _, _, object, transaction, id, ref contents @ ..] = m else { return Vec::new() };
        // The announcements of the phone's own servers end here.
        if [CALL_SERVER, NETWORK_SERVER].contains(&object) || !self.serves(resource, id) {
            return Vec::new();
        }
        let server = if resource == CALLS { CALL_SERVER } else { NETWORK_SERVER };
        let answer = |id, contents: &[u8]| message([device, object], [resource, server], transaction, id, contents);
        let which = contents.first().copied().unwrap_or(0);
        if resource == NETWORK {
            return vec![match id {
                STATUS_GET => answer(STATUS_ANSWER, &self.status()),
                _ => answer(STRENGTH_ANSWER, &[&[0, 1][..], &block(0x04, &self.strength()[..1])].concat()),
            }];
        }
        let refuse = |cause: [u8; 2]| vec![answer(id + 1, &[&[which, 1][..], &block(CAUSE, &cause)].concat())];
        match id {
            CREATE if self.stage != Stage::None => refuse(NOT_ALLOWED),
            CREATE => {
                let Some(number) = find(contents, TO) else { return refuse(BAD_REQUEST) };
                (self.address, self.incoming) = (number.to_vec(), false);
                self.about = find(contents, ABOUT).unwrap_or_default().to_vec();
                self.progress = Some(now + CPU_HZ / 2);
                let mut out = vec![call_news(SERVER_NEWS, &[1, 0]), answer(CREATE + 1, &[ID, 0, 0, 0, 0, 0])];
                out.extend(self.enter(Stage::Created));
                out
            }
            STATE_GET => {
                let there = match which {
                    ACTIVE_ONE => self.stage == Stage::Connected,
                    _ => self.stage != Stage::None && [ANY, ID].contains(&which),
                };
                if !there {
                    return vec![answer(STATE_GET + 1, &[&[which, 1][..], &block(CAUSE, &NO_CALL), &[0; 8]].concat())];
                }
                let state = |about| [ID, self.stage as u8, 0, 1, 0, about as u8];
                let full = |about| block(FULL_INFO, &[&state(about)[..], &self.address].concat());
                // The question may name how much it wants to know.
                let blocks = match contents.get(2..5) {
                    Some([0x1c, 4, 3]) if !self.about.is_empty() => vec![full(true), block(ABOUT, &self.about)],
                    Some([0x1c, 4, 1..=3]) => vec![full(false)],
                    _ => vec![block(STATE_INFO, &state(false))],
                };
                vec![answer(STATE_GET + 1, &[&[which, blocks.len() as u8][..], &blocks.concat()].concat())]
            }
            _ if self.stage == Stage::None => refuse(NO_CALL),
            ANSWER if self.stage == Stage::RingingHere => {
                let mut out = vec![answer(ANSWER + 1, &[ID, 0])];
                out.extend(self.enter(Stage::Answered));
                out.extend(self.enter(Stage::Connected));
                out
            }
            RELEASE => {
                let mut out = vec![answer(RELEASE + 1, &[&[ID, 1][..], &block(CAUSE, &BY_USER)].concat())];
                out.extend(self.end(BY_USER));
                out
            }
            TONE_SEND => vec![answer(TONE_SEND + 1, &[which, 0])],
            TONE_STOP if self.stage == Stage::Connected => vec![answer(TONE_STOP + 1, &[which, 0])],
            TONE_STOP => refuse(BAD_REQUEST),
            _ => refuse(NOT_ALLOWED),
        }
    }

    pub fn due(&self) -> Option<u64> {
        self.progress.into_iter().chain(self.found).min()
    }

    /// Something was due: an outgoing call gets on its way, then rings at the other end; for an
    /// incoming one the phone rings.
    pub fn step(&mut self, now: u64) -> Vec<Message> {
        if self.found.is_some_and(|at| at <= now) {
            self.found = None;
            return vec![news(NETWORK, STATUS_NEWS, &self.status())];
        }
        self.progress = None;
        match self.stage {
            Stage::Created => {
                self.progress = Some(now + CPU_HZ);
                self.enter(Stage::Proceeding)
            }
            Stage::Proceeding => self.enter(Stage::RingingThere),
            Stage::Coming => {
                let mut out = vec![call_news(ALERT_NEWS, &[ID, 0])];
                out.extend(self.enter(Stage::RingingHere));
                out
            }
            _ => Vec::new(),
        }
    }

    fn enter(&mut self, stage: Stage) -> Vec<Message> {
        self.stage = stage;
        let mut blocks = vec![block(STATE, &[stage as u8, 0]), MODE.to_vec()];
        if !self.about.is_empty() {
            blocks.push(block(ABOUT, &self.about));
        }
        if !self.address.is_empty() {
            blocks.push(block(if self.incoming { FROM } else { TO }, &self.address));
        }
        vec![call_news(STATE_NEWS, &[&[ID, blocks.len() as u8][..], &blocks.concat()].concat())]
    }

    fn end(&mut self, cause: [u8; 2]) -> Vec<Message> {
        if self.stage == Stage::None {
            return Vec::new();
        }
        (self.stage, self.progress) = (Stage::None, None);
        let cause = block(CAUSE, &cause);
        let mut out = Vec::new();
        if cause[2..4] != BY_USER {
            out.push(call_news(RELEASE_NEWS, &[&[ID, 2][..], &cause, &MODE].concat()));
        }
        out.push(call_news(TERMINATED_NEWS, &[&[ID, 3][..], &cause, &MODE, &TIMES].concat()));
        out.push(call_news(STATE_NEWS, &[&[ID, 3][..], &block(STATE, &[Stage::None as u8, 0]), &MODE, &cause].concat()));
        out.push(call_news(SERVER_NEWS, &[0, 0]));
        out
    }

    /// Call the phone. Nothing happens without a network, or during another call.
    pub fn ring(&mut self, number: &str, now: u64) -> Vec<Message> {
        if !self.settings.on || self.stage != Stage::None {
            return Vec::new();
        }
        (self.address, self.incoming) = (address(number), true);
        self.about.clear();
        let mut from = MODE.to_vec();
        if !self.address.is_empty() {
            from.extend(block(FROM, &self.address));
        }
        let count = if self.address.is_empty() { 1 } else { 2 };
        let mut out = vec![call_news(SERVER_NEWS, &[1, 0]), call_news(COMING_NEWS, &[&[ID, count][..], &from].concat())];
        out.extend(self.enter(Stage::Coming));
        // Time for the phone to look the number up in its address book.
        self.progress = Some(now + CPU_HZ / 2);
        out
    }

    /// The other end takes the phone's call.
    pub fn answer(&mut self) -> Vec<Message> {
        if self.incoming || !matches!(self.stage, Stage::Created | Stage::Proceeding | Stage::RingingThere) {
            return Vec::new();
        }
        self.progress = None;
        self.enter(Stage::Connected)
    }

    /// The other end is busy with somebody else.
    pub fn busy(&mut self) -> Vec<Message> {
        if self.incoming || self.stage == Stage::Connected { Vec::new() } else { self.end(BUSY) }
    }

    /// The other end hangs up, or stops calling.
    pub fn hang_up(&mut self) -> Vec<Message> {
        self.end(HUNG_UP)
    }
}

/// Contents of the first block of a kind in a call message.
fn find(contents: &[u8], kind: u8) -> Option<&[u8]> {
    let mut rest = contents.get(2..)?;
    while let [k, length, ..] = *rest {
        let whole = rest.get(..length as usize).filter(|b| b.len() >= 4)?;
        if k == kind {
            return Some(&whole[2..]);
        }
        rest = &rest[length as usize..];
    }
    None
}

impl crate::state::State for Stage {
    fn save(&self, out: &mut Vec<u8>) {
        out.push(*self as u8);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), crate::state::Error> {
        use Stage::*;
        let number: u8 = crate::state::read(from)?;
        let all = [None, Created, Coming, Proceeding, RingingThere, RingingHere, Answered, Connected];
        *self = all.into_iter().find(|s| *s as u8 == number).ok_or(crate::state::Error::Damaged)?;
        Ok(())
    }
}
state!(Network { settings, stage, incoming, address, about, progress, found } skip { verbose });

#[cfg(test)]
mod tests {
    use super::*;

    /// A question from object 0x24 of the phone, which counts as device 1.
    fn ask(n: &mut Network, resource: u8, id: u8, contents: &[u8]) -> Vec<Message> {
        n.receive(&[&[0, DEVICE, 1, resource, 0, 0, 0, 0x24, 9, id][..], contents].concat(), 0)
    }

    /// Numbers of messages, and whether they go to everyone.
    fn ids(messages: &[Message]) -> Vec<(u8, bool)> {
        messages.iter().map(|m| (m[9], [m[1], m[6]] == EVERYONE)).collect()
    }

    fn dial(n: &mut Network) -> Vec<Message> {
        ask(n, CALLS, CREATE, &[&[0, 2][..], &MODE, &block(TO, &address("555"))].concat())
    }

    #[test]
    fn says_what_network_there_is() {
        let mut n = Network::default();
        let status = &ask(&mut n, NETWORK, STATUS_GET, &[])[0];
        assert_eq!(status[..10], [0x12, 1, 0x7c, NETWORK, 0, status.len() as u8 - 6, 0x24, NETWORK_SERVER, 9, STATUS_ANSWER]);
        // Every block has a length that is a multiple of four, and together they fill the message.
        let mut at = 12;
        for _ in 0..status[11] {
            assert_eq!(status[at + 1] % 4, 0);
            at += status[at + 1] as usize;
        }
        assert_eq!((at, status[14]), (status.len(), HOME));
        assert_eq!(ask(&mut n, NETWORK, STRENGTH_GET, &[])[0][10..], [0, 1, 4, 4, 100, 0]);

        // A new name shows after a moment without network.
        let named = |name: &str| Settings { name: name.into(), ..Default::default() };
        assert_eq!(ids(&n.set(named("Other"), 0)), [(STATUS_NEWS, true), (STRENGTH_NEWS, true)]);
        assert_eq!(ask(&mut n, NETWORK, STATUS_GET, &[])[0][14], SEARCHING);
        assert_eq!(n.step(n.due().unwrap())[0][14], HOME);
        assert!(n.due().is_none() && n.set(named("Other"), 0).is_empty());
        n.set(Settings { strength: 200, ..named("  \u{1f600}A name that is far too long\n ") }, 0);
        assert_eq!((n.settings().strength, &n.settings().name[..]), (100, "A name that is far t"));

        n.set(Settings { on: false, ..named("Other") }, 0);
        assert!(!n.serves(NETWORK, STATUS_GET) && !n.silences(NETWORK, STATUS_NEWS));
        assert!(ask(&mut n, NETWORK, STATUS_GET, &[]).is_empty() && n.ring("555", 0).is_empty());
    }

    #[test]
    fn a_call_from_the_phone() {
        let mut n = Network::default();
        assert_eq!(ids(&dial(&mut n)), [(SERVER_NEWS, true), (CREATE + 1, false), (STATE_NEWS, true)]);
        assert_eq!((n.stage(), n.incoming(), n.number()), (Stage::Created, false, "555".into()));
        // One call at a time.
        let refused = &dial(&mut n)[0];
        assert_eq!((refused[9], &refused[12..16]), (CREATE + 1, &[CAUSE, 4, 2, 0x11][..]));
        assert!(n.ring("1", 0).is_empty());
        n.step(0);
        n.step(0);
        assert_eq!((n.stage(), n.due()), (Stage::RingingThere, None));
        assert_eq!(ask(&mut n, CALLS, STATE_GET, &[ACTIVE_ONE, 0])[0][12..14], [CAUSE, 4]);
        n.answer();
        assert_eq!(ask(&mut n, CALLS, STATE_GET, &[ACTIVE_ONE, 0])[0][12..16], [STATE_INFO, 8, ID, Stage::Connected as u8]);
        assert!(n.answer().is_empty() && n.busy().is_empty());
        assert_eq!(ask(&mut n, CALLS, TONE_SEND, &[ID, 0])[0][9], TONE_SEND + 1);
        assert_eq!(ids(&ask(&mut n, CALLS, RELEASE, &[ID, 0])), [(RELEASE + 1, false), (TERMINATED_NEWS, true), (STATE_NEWS, true), (SERVER_NEWS, true)]);
        assert_eq!(n.stage(), Stage::None);
        assert!(n.hang_up().is_empty());

        dial(&mut n);
        let busy = n.busy();
        assert_eq!((busy[0][9], &busy[0][12..16]), (RELEASE_NEWS, &[CAUSE, 4, 3, 0x11][..]));
        // Switching the network off ends a call.
        dial(&mut n);
        assert_eq!(n.set(Settings { on: false, ..Default::default() }, 0).len(), 6);
        assert_eq!((n.stage(), n.due()), (Stage::None, None));
    }

    #[test]
    fn a_call_to_the_phone() {
        let mut n = Network::default();
        assert_eq!(ids(&n.ring("+1 (555) 987-6", 0)), [(SERVER_NEWS, true), (COMING_NEWS, true), (STATE_NEWS, true)]);
        assert_eq!((n.number(), n.address[0]), ("+15559876".into(), 0x11));
        assert_eq!(ids(&n.step(0)), [(ALERT_NEWS, true), (STATE_NEWS, true)]);

        // Saved while it rings.
        use crate::state::State;
        let mut saved = Vec::new();
        n.save(&mut saved);
        let mut n: Network = crate::state::read(&mut &saved[..]).unwrap();
        assert_eq!((n.stage(), n.incoming(), n.number()), (Stage::RingingHere, true, "+15559876".into()));

        assert_eq!(ids(&ask(&mut n, CALLS, ANSWER, &[ID, 0, 0, 0, 0, 0])), [(ANSWER + 1, false), (STATE_NEWS, true), (STATE_NEWS, true)]);
        assert_eq!(n.stage(), Stage::Connected);
        assert_eq!(n.hang_up().len(), 4);
        // Without a number.
        assert_eq!((n.ring("", 0)[1][11], n.number()), (1, String::new()));
    }

    #[test]
    fn broken_messages_are_harmless() {
        let whole = [&[0, 2][..], &MODE, &block(TO, &address("555"))].concat();
        for id in 0..=255 {
            for length in 0..whole.len() {
                let mut n = Network::default();
                n.ring("1", 0);
                ask(&mut n, CALLS, id, &whole[..length]);
                n.hang_up();
                ask(&mut n, CALLS, id, &whole[..length]);
                n.receive(&whole[..length], 0);
            }
        }
        assert_eq!(find(&[0, 1, TO, 0, 0, 0], TO), None);
    }
}
