//! A made-up SIM card: its files, and the protocol it speaks (ISO 7816-3 with T=0, GSM 11.11).
//!
//! Its identity belongs to the test network 001 01, which no real one uses, and its numbers follow
//! the pattern 123456789. It holds no keys; the answer to a network's challenge is a constant.

use crate::state::{self, Error, State};
use crate::text;

/// Codes a new SIM has.
pub const PIN: &str = "0000";
pub const PUK: &str = "12345678";

/// Places for contacts, and the characters a name can have.
pub const CONTACTS: usize = 250;
pub const NAME: usize = 18;
/// A phone book entry after its name: length, type, ten bytes of digits, two unused references.
const NUMBER: usize = 14;

pub const MF: u16 = 0x3f00;
pub const GSM: u16 = 0x7f20;
pub const TELECOM: u16 = 0x7f10;
pub const ADN: u16 = 0x6f3a;
const FOLDERS: [u16; 2] = [GSM, TELECOM];

const TRIES: u8 = 3;
const UNBLOCK_TRIES: u8 = 10;

/// Who may read or change a file.
const ALWAYS: u8 = 0;
const PIN1: u8 = 1;
const PIN2: u8 = 2;
const MAKER: u8 = 4;

/// Kinds of file, as the card itself numbers them.
const PLAIN: u8 = 0;
const RECORDS: u8 = 1;
const RING: u8 = 3;

/// Service provider name: whether to show the network's name too, and the name, here none.
const SPN: u16 = 0x6f46;
const NO_NAME: [u8; 17] = {
    let mut n = [0xff; 17];
    n[0] = 1;
    n
};

/// How to send messages (GSM 11.11, 10.5.6).
const SMSP: u16 = 0x6f42;

/// A record of it: through the made-up message centre +1 555 010 0000, kept for a day, as plain text, or as email to
/// the number of the centre for it.
fn settings(name: &str, mail: Option<&str>) -> Vec<u8> {
    let mut out = vec![0xff; 40];
    out[..name.len()].copy_from_slice(name.as_bytes());
    // What the record has: a bit is 0 for each of receiver, message centre, protocol, alphabet and time.
    out[12] = 0xe1;
    if let Some(number) = mail {
        out[12] = 0xe0;
        let digits = swapped(number);
        out[13..15].copy_from_slice(&[number.len() as u8, 0x81]);
        out[15..15 + digits.len()].copy_from_slice(&digits);
    }
    out[25..33].copy_from_slice(&[&[7, 0x91], &swapped("15550100000")[..]].concat());
    out[37..].copy_from_slice(&[if mail.is_some() { text::MAIL } else { 0 }, 0, 167]);
    out
}

#[derive(Clone, Default, PartialEq)]
pub struct File {
    pub folder: u16,
    pub id: u16,
    kind: u8,
    /// Who may read it, and who may change it.
    access: [u8; 2],
    /// Length of a record; zero for a plain file.
    record: usize,
    pub data: Vec<u8>,
}

/// One of the two PINs.
#[derive(Clone, Default, PartialEq)]
struct Code {
    pin: [u8; 8],
    puk: [u8; 8],
    tries: u8,
    unblock_tries: u8,
}

/// The card's contents.
#[derive(Clone, PartialEq)]
pub struct Sim {
    files: Vec<File>,
    codes: [Code; 2],
    /// The phone need not ask for the first PIN.
    pin_off: bool,
}

state::state!(File { folder, id, kind, access, record, data });
state::state!(Code { pin, puk, tries, unblock_tries });
state::state!(Sim { files, codes, pin_off });

const MAGIC: &[u8; 8] = b"BB5SIM01";

/// Digits as cards store them, two to a byte with the first one low.
pub(crate) fn swapped(digits: &str) -> Vec<u8> {
    let nibble = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        b'*' => 10,
        b'#' => 11,
        b'p' => 12,
        _ => 15,
    };
    digits.as_bytes().chunks(2).map(|p| nibble(p[0]) | p.get(1).map_or(15, |&c| nibble(c)) << 4).collect()
}

fn code(digits: &str) -> [u8; 8] {
    let mut out = [0xff; 8];
    out[..digits.len()].copy_from_slice(digits.as_bytes());
    out
}

impl Default for Sim {
    fn default() -> Self {
        Self::new()
    }
}

impl Sim {
    /// A new card with no contacts or messages.
    pub fn new() -> Self {
        Self::with_subscriber(123_456_789)
    }

    /// The same for another subscriber, by the last ten digits of the number. A network tells phones
    /// apart by it.
    pub fn with_subscriber(number: u64) -> Self {
        let number = number % 10_000_000_000;
        let fresh = || Code { pin: code(PIN), puk: code(PUK), tries: TRIES, unblock_tries: UNBLOCK_TRIES };
        let mut sim = Sim { files: Vec::new(), codes: [fresh(), fresh()], pin_off: true };
        let mut plain = |folder, id, read, update, data: &[u8]| {
            sim.files.push(File { folder, id, kind: PLAIN, access: [read, update], record: 0, data: data.to_vec() });
        };
        // Card number: 89 for telephones, then a pattern, or the subscriber.
        let card = if number == 123_456_789 { "89001011234567890123".into() } else { format!("89001010{number:010}00") };
        plain(MF, 0x2fe2, ALWAYS, MAKER, &swapped(&card));
        plain(MF, 0x2f05, ALWAYS, PIN1, b"en");
        // Language, by GSM 03.38: English.
        plain(GSM, 0x6f05, ALWAYS, PIN1, &[1, 0xff, 0xff, 0xff]);
        // The subscriber, in the network 001 01 for tests.
        plain(GSM, 0x6f07, PIN1, MAKER, &[[8].as_slice(), &swapped(&format!("900101{number:010}"))].concat());
        plain(GSM, 0x6f20, PIN1, PIN1, &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 7]);
        plain(GSM, 0x6f30, PIN1, PIN1, &[0xff; 48]);
        // Search for the home network every 30 minutes.
        plain(GSM, 0x6f31, PIN1, MAKER, &[5]);
        plain(GSM, 0x6f38, PIN1, MAKER, &services());
        plain(GSM, 0x6f45, PIN1, PIN1, &[0xff; 8]);
        // No name for the network's owner: the phone would show it instead of the network's own.
        plain(GSM, SPN, ALWAYS, MAKER, &NO_NAME);
        plain(GSM, 0x6f74, PIN1, PIN1, &[0xff; 16]);
        plain(GSM, 0x6f78, PIN1, MAKER, &[0, 1]);
        plain(GSM, 0x6f7b, PIN1, PIN1, &[0xff; 12]);
        // Location never updated.
        plain(GSM, 0x6f7e, PIN1, PIN1, &[0xff, 0xff, 0xff, 0xff, 0x00, 0xf1, 0x10, 0xff, 0xfe, 0xff, 1]);
        // Normal operation, and a network code of two digits.
        plain(GSM, 0x6fad, ALWAYS, MAKER, &[0, 0, 0, 2]);
        plain(GSM, 0x6fae, ALWAYS, MAKER, &[2]);
        plain(GSM, 0x6fb7, ALWAYS, MAKER, &[0x11, 0xf2, 0xff, 0x19, 0xf1, 0xff]);
        // Message settings kept by the phone.
        plain(TELECOM, 0x6f43, PIN1, PIN1, &[0xff; 2]);
        let mut records = |id, kind, update, record, count| {
            sim.files.push(File { folder: TELECOM, id, kind, access: [PIN1, update], record, data: vec![0xff; record * count] });
        };
        records(ADN, RECORDS, PIN1, NAME + NUMBER, CONTACTS);
        // Fixed dialling numbers.
        records(0x6f3b, RECORDS, PIN2, NAME + NUMBER, 10);
        // Messages, their numbering and their delivery reports.
        records(0x6f3c, RECORDS, PIN1, 176, 20);
        records(SMSP, RECORDS, PIN1, 28 + 12, 2);
        records(0x6f47, RECORDS, PIN1, 30, 5);
        // Own numbers.
        records(0x6f40, RECORDS, PIN1, NAME + NUMBER, 2);
        // Last numbers dialled.
        records(0x6f44, RING, PIN1, NAME + NUMBER, 10);
        // The rest of long numbers.
        records(0x6f4a, RECORDS, PIN1, 13, 5);
        records(0x6f4b, RECORDS, PIN2, 13, 5);
        // How to send messages: through the made-up centre +1 555 010 0000, as plain text, kept for a day.
        sim.set_record(TELECOM, SMSP, 0, &settings("Test network", None));
        sim.set_record(TELECOM, SMSP, 1, &settings("Email", Some(text::CENTRE)));
        let messages = sim.file_mut(TELECOM, 0x6f3c).unwrap();
        messages.data.iter_mut().step_by(176).for_each(|status| *status = 0);
        for (id, kind) in [(0x6f4a, 0), (0x6f4b, 0), (0x6f47, 0)] {
            let file = sim.file_mut(TELECOM, id).unwrap();
            let record = file.record;
            file.data.iter_mut().step_by(record).for_each(|first| *first = kind);
        }
        sim
    }

    /// Everything in the card, to keep in a file.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        let mut plain = Vec::new();
        self.save(&mut plain);
        state::hash(state::HASH_START, &plain).save(&mut out);
        out.extend(plain);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut from = bytes.strip_prefix(MAGIC).ok_or(Error::Format)?;
        let sum: u64 = state::read(&mut from)?;
        if state::hash(state::HASH_START, from) != sum {
            return Err(Error::Damaged);
        }
        let mut sim: Sim = state::read(&mut from)?;
        if !from.is_empty() || sim.files.iter().any(|f| f.kind != PLAIN && (f.record == 0 || f.data.len() % f.record != 0)) {
            return Err(Error::Damaged);
        }
        // The name that our cards used to have.
        if let Some(name) = sim.file_mut(GSM, SPN).filter(|f| f.data.starts_with(b"\x01Test SIM\xff")) {
            name.data = NO_NAME.to_vec();
        }
        // The email centre that they did not have. Cards of ours only, and only where there is nothing yet.
        let ways: Vec<&[u8]> = sim.records(TELECOM, SMSP).collect();
        if ways == [&settings("Test network", None)[..], &[0xff; 40]] {
            sim.set_record(TELECOM, SMSP, 1, &settings("Email", Some(text::CENTRE)));
        }
        Ok(sim)
    }

    /// Stands for the contents; never zero.
    pub fn fingerprint(&self) -> u64 {
        let mut plain = Vec::new();
        self.save(&mut plain);
        state::hash(state::HASH_START, &plain).max(1)
    }

    pub fn file(&self, folder: u16, id: u16) -> Option<&File> {
        self.files.iter().find(|f| f.folder == folder && f.id == id)
    }

    fn file_mut(&mut self, folder: u16, id: u16) -> Option<&mut File> {
        self.files.iter_mut().find(|f| f.folder == folder && f.id == id)
    }

    /// The records of a file.
    pub fn records(&self, folder: u16, id: u16) -> impl Iterator<Item = &[u8]> {
        self.file(folder, id).into_iter().flat_map(|f| f.data.chunks_exact(f.record.max(1)))
    }

    /// Replace a record, counted from zero.
    pub fn set_record(&mut self, folder: u16, id: u16, number: usize, record: &[u8]) {
        if let Some(place) = self.file_mut(folder, id).and_then(|f| f.data.chunks_exact_mut(f.record.max(1)).nth(number)) {
            place.copy_from_slice(record);
        }
    }
}

/// Table of the services this card has, two bits each: present and switched on.
fn services() -> [u8; 7] {
    let mut table = [0; 7];
    // PIN can be switched off, contacts, fixed dialling, messages, preferred networks, own numbers,
    // long numbers (contacts, fixed dialling), message settings, last numbers, name of the operator.
    for service in [1, 2, 3, 4, 7, 9, 10, 11, 12, 13, 17] {
        table[(service - 1) / 4] |= 3 << ((service - 1) % 4 * 2);
    }
    table
}

const DONE: u16 = 0x9000;
const NOTHING_SELECTED: u16 = 0x9400;
const OUT_OF_RANGE: u16 = 0x9402;
const NOT_FOUND: u16 = 0x9404;
const WRONG_KIND: u16 = 0x9408;
const NOT_INITIALISED: u16 = 0x9802;
const REFUSED: u16 = 0x9804;
const CONTRADICTION: u16 = 0x9808;
const BLOCKED: u16 = 0x9840;
const WRONG_LENGTH: u16 = 0x6700;
const WRONG_PARAMETER: u16 = 0x6b00;
const UNKNOWN_COMMAND: u16 = 0x6d00;
const UNKNOWN_CLASS: u16 = 0x6e00;

/// First bytes after a reset: T=0, speeds up to 64 clocks a bit, and "SIM" as free text.
const ANSWER_TO_RESET: [u8; 6] = [0x3b, 0x13, 0x94, b'S', b'I', b'M'];

/// What the card remembers while it has power.
#[derive(Clone, Default)]
pub struct Session {
    /// Bytes of the command so far.
    input: Vec<u8>,
    /// Nothing has come since the reset, so the phone may choose a speed.
    fresh: bool,
    folder: u16,
    file: Option<u16>,
    /// Current record, from one; zero for none.
    record: usize,
    /// Waits for GET RESPONSE.
    response: Vec<u8>,
    /// The PINs that have been given.
    given: [bool; 2],
}
state::state!(Session { input, fresh, folder, file, record, response, given });

/// Whether a command comes with data for the card.
fn takes_data(ins: u8) -> bool {
    matches!(ins, 0xa4 | 0xd6 | 0xdc | 0xa2 | 0x32 | 0x20 | 0x24 | 0x26 | 0x28 | 0x2c | 0x88 | 0x10 | 0xc2 | 0x14)
}

type Reply = Result<(Vec<u8>, u16), u16>;

impl Session {
    /// Reset the card. Returns the first bytes it sends.
    pub fn reset(&mut self) -> Vec<u8> {
        *self = Session { fresh: true, folder: MF, ..Default::default() };
        ANSWER_TO_RESET.to_vec()
    }

    /// A byte from the phone. Returns what the card sends back.
    pub fn byte(&mut self, sim: &mut Sim, byte: u8) -> Vec<u8> {
        self.input.push(byte);
        if self.fresh && self.input[0] == 0xff {
            return self.choose_speed();
        }
        self.fresh = false;
        if self.input.len() < 5 {
            return Vec::new();
        }
        let (ins, length) = (self.input[1], self.input[4] as usize);
        let sends = takes_data(ins) && self.input[0] == 0xa0 && length > 0;
        if sends && self.input.len() == 5 {
            // Go on with all of the data.
            return vec![ins];
        }
        if sends && self.input.len() < 5 + length {
            return Vec::new();
        }
        let input = std::mem::take(&mut self.input);
        let (data, status) = self.command(sim, &input).unwrap_or_else(|status| (Vec::new(), status));
        let mut out = Vec::new();
        if !data.is_empty() {
            out.push(ins);
            out.extend(data);
        }
        out.extend(status.to_be_bytes());
        out
    }

    /// Protocol and speed: the card agrees to what it offers.
    fn choose_speed(&mut self) -> Vec<u8> {
        let Some(&form) = self.input.get(1) else { return Vec::new() };
        if self.input.len() < 3 + (form >> 4 & 7).count_ones() as usize {
            return Vec::new();
        }
        self.fresh = false;
        let request = std::mem::take(&mut self.input);
        if request.iter().fold(0, |sum, b| sum ^ b) == 0 { request } else { Vec::new() }
    }

    fn allowed(&self, sim: &Sim, access: u8) -> Result<(), u16> {
        let yes = match access {
            ALWAYS => true,
            PIN1 => sim.pin_off || self.given[0],
            PIN2 => self.given[1],
            _ => false,
        };
        if yes { Ok(()) } else { Err(REFUSED) }
    }

    fn command(&mut self, sim: &mut Sim, input: &[u8]) -> Reply {
        let (header, data) = input.split_at(5);
        let [class, ins, p1, p2, p3] = header.try_into().unwrap();
        if class != 0xa0 {
            return Err(UNKNOWN_CLASS);
        }
        let response = std::mem::take(&mut self.response);
        // To send, zero means 256.
        let length = if p3 == 0 { 256 } else { p3 as usize };
        let offset = (p1 as usize) << 8 | p2 as usize;
        match ins {
            0xa4 => {
                let [high, low] = data.try_into().map_err(|_| WRONG_LENGTH | 2)?;
                self.select(sim, u16::from_be_bytes([high, low]))
            }
            0xf2 => {
                let mut status = self.describe_folder(sim);
                status.resize(length, 0);
                Ok((status, DONE))
            }
            0xc0 if length <= response.len() => Ok((response[..length].to_vec(), DONE)),
            0xc0 => Err(WRONG_LENGTH | response.len() as u16),
            0xb0 | 0xd6 => {
                let id = self.file.ok_or(NOTHING_SELECTED)?;
                let file = sim.file(self.folder, id).ok_or(NOTHING_SELECTED)?;
                if file.kind != PLAIN {
                    return Err(WRONG_KIND);
                }
                self.allowed(sim, file.access[(ins == 0xd6) as usize])?;
                let size = if ins == 0xd6 { data.len() } else { length };
                let place = offset..offset + size;
                if place.end > file.data.len() {
                    return Err(if offset >= file.data.len() { WRONG_PARAMETER } else { WRONG_LENGTH });
                }
                if ins == 0xb0 {
                    return Ok((file.data[place].to_vec(), DONE));
                }
                sim.file_mut(self.folder, id).unwrap().data[place].copy_from_slice(data);
                Ok((Vec::new(), DONE))
            }
            0xb2 | 0xdc => self.record(sim, ins == 0xdc, p1, p2, length, data),
            0xa2 => self.seek(sim, p2, data),
            0x20 | 0x24 | 0x26 | 0x28 | 0x2c => self.pin(sim, ins, p2, data),
            // The network's challenge.
            0x88 if data.len() == 16 => {
                self.response = vec![0; 12];
                Ok((Vec::new(), 0x9f0c))
            }
            // Sleep, once a command.
            0xfa => Ok((Vec::new(), DONE)),
            0x88 => Err(WRONG_LENGTH | 16),
            _ => Err(UNKNOWN_COMMAND),
        }
    }

    fn select(&mut self, sim: &Sim, id: u16) -> Reply {
        let folder = match id {
            MF => Some(MF),
            _ if FOLDERS.contains(&id) => Some(id),
            _ => None,
        };
        if let Some(folder) = folder {
            (self.folder, self.file, self.record) = (folder, None, 0);
            self.response = self.describe_folder(sim);
        } else {
            let file = sim.file(self.folder, id).ok_or(NOT_FOUND)?;
            (self.file, self.record) = (Some(id), 0);
            let size = (file.data.len() as u16).to_be_bytes();
            let [high, low] = id.to_be_bytes();
            let access = file.access[0] << 4 | file.access[1];
            self.response = vec![0, 0, size[0], size[1], high, low, 4, 0, access, 0xff, 0x44, 1, 2, file.kind, file.record as u8];
        }
        Ok((Vec::new(), 0x9f00 | self.response.len() as u16))
    }

    fn describe_folder(&self, sim: &Sim) -> Vec<u8> {
        let [high, low] = self.folder.to_be_bytes();
        let files = sim.files.iter().filter(|f| f.folder == self.folder).count() as u8;
        let folders = if self.folder == MF { FOLDERS.len() as u8 } else { 0 };
        // The clock may stop, 1.8 and 3 V will do, and whether the PIN is off.
        let traits = 0x31 | (sim.pin_off as u8) << 7;
        let [a, b] = &sim.codes;
        vec![
            0, 0, 0, 0, high, low, if self.folder == MF { 1 } else { 2 }, 0, 0, 0, 0, 0, 10,
            traits, folders, files, 4, 0,
            0x80 | a.tries, 0x80 | a.unblock_tries, 0x80 | b.tries, 0x80 | b.unblock_tries, 0,
        ]
    }

    fn record(&mut self, sim: &mut Sim, update: bool, number: u8, mode: u8, length: usize, data: &[u8]) -> Reply {
        let id = self.file.ok_or(NOTHING_SELECTED)?;
        let file = sim.file(self.folder, id).ok_or(NOTHING_SELECTED)?;
        if file.kind == PLAIN {
            return Err(WRONG_KIND);
        }
        self.allowed(sim, file.access[update as usize])?;
        let (kind, size, count) = (file.kind, file.record, file.data.len() / file.record);
        if (if update { data.len() } else { length }) != size {
            return Err(WRONG_LENGTH | size as u16);
        }
        // The record becomes the current one, unless it was named by its number.
        let at = match mode {
            2 | 3 if number == 0 => {
                let ring = kind == RING;
                let at = match (mode, self.record) {
                    (2, 0) => 1,
                    (2, r) if r < count => r + 1,
                    (2, _) if ring => 1,
                    (3, 0) => count,
                    (3, r) if r > 1 => r - 1,
                    (3, _) if ring => count,
                    _ => return Err(OUT_OF_RANGE),
                };
                self.record = at;
                at
            }
            4 if number == 0 && self.record > 0 => self.record,
            4 if (1..=count).contains(&(number as usize)) => number as usize,
            4 => return Err(OUT_OF_RANGE),
            _ => return Err(WRONG_PARAMETER),
        };
        if !update {
            return Ok((file.data[(at - 1) * size..at * size].to_vec(), DONE));
        }
        let place = &mut sim.file_mut(self.folder, id).unwrap().data;
        if kind == RING {
            // Only the oldest can be replaced, and becomes the first.
            if mode != 3 {
                return Err(WRONG_PARAMETER);
            }
            place.rotate_right(size);
            place[..size].copy_from_slice(data);
            self.record = 1;
        } else {
            place[(at - 1) * size..at * size].copy_from_slice(data);
        }
        Ok((Vec::new(), DONE))
    }

    /// Find a record that begins with a pattern.
    fn seek(&mut self, sim: &Sim, how: u8, pattern: &[u8]) -> Reply {
        let file = self.file.and_then(|id| sim.file(self.folder, id)).ok_or(NOTHING_SELECTED)?;
        if file.kind != RECORDS {
            return Err(WRONG_KIND);
        }
        self.allowed(sim, file.access[0])?;
        let count = file.data.len() / file.record;
        let matches = |&at: &usize| file.data[(at - 1) * file.record..at * file.record].starts_with(pattern);
        let found = match how & 15 {
            0 => (1..=count).find(matches),
            1 => (1..=count).rev().find(matches),
            2 => (self.record + 1..=count).find(matches),
            3 => (1..if self.record == 0 { count + 1 } else { self.record }).rev().find(matches),
            _ => return Err(WRONG_PARAMETER),
        };
        self.record = found.ok_or(NOT_FOUND)?;
        if how >> 4 == 1 {
            self.response = vec![self.record as u8];
            return Ok((Vec::new(), 0x9f01));
        }
        Ok((Vec::new(), DONE))
    }

    fn pin(&mut self, sim: &mut Sim, ins: u8, which: u8, data: &[u8]) -> Reply {
        let unblock = ins == 0x2c;
        // Unblocking counts them from 0, the rest from 1.
        let which = match which {
            0 | 1 if unblock && which == 0 || !unblock && which == 1 => 0,
            2 => 1,
            _ => return Err(NOT_INITIALISED),
        };
        if data.len() != if matches!(ins, 0x24 | 0x2c) { 16 } else { 8 } {
            return Err(WRONG_LENGTH | if matches!(ins, 0x24 | 0x2c) { 16 } else { 8 });
        }
        let off = which == 0 && sim.pin_off;
        if matches!(ins, 0x20 | 0x24 | 0x26) && off || ins == 0x28 && !off || which == 1 && matches!(ins, 0x26 | 0x28) {
            return Err(CONTRADICTION);
        }
        let code = &mut sim.codes[which];
        let (tries, right) = if unblock { (&mut code.unblock_tries, code.puk) } else { (&mut code.tries, code.pin) };
        if *tries == 0 {
            return Err(BLOCKED);
        }
        if data[..8] != right {
            *tries -= 1;
            let left = *tries;
            if !unblock || left == 0 {
                self.given[which] &= left > 0;
            }
            return Err(if left == 0 { BLOCKED } else { REFUSED });
        }
        *tries = if unblock { UNBLOCK_TRIES } else { TRIES };
        if matches!(ins, 0x24 | 0x2c) {
            code.pin = data[8..].try_into().unwrap();
            code.tries = TRIES;
        }
        match ins {
            0x26 => sim.pin_off = true,
            0x28 => sim.pin_off = false,
            // A forgotten PIN is asked for again from now on.
            0x2c if which == 0 => sim.pin_off = false,
            _ => {}
        }
        self.given[which] = true;
        Ok((Vec::new(), DONE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Reader(Sim, Session);

    impl Reader {
        fn new() -> Self {
            let mut session = Session::default();
            assert_eq!(session.reset(), ANSWER_TO_RESET);
            Reader(Sim::new(), session)
        }

        /// Send a command as a phone does. Returns the data and the status.
        fn send(&mut self, header: [u8; 5], data: &[u8]) -> (Vec<u8>, u16) {
            let mut out = Vec::new();
            for b in header {
                assert!(out.is_empty(), "the card interrupted");
                out = self.1.byte(&mut self.0, b);
            }
            if out == [header[1]] {
                for &b in data {
                    out = self.1.byte(&mut self.0, b);
                }
            } else if out.len() > 2 {
                assert_eq!(out.remove(0), header[1]);
            }
            let status = out.split_off(out.len() - 2);
            (out, u16::from_be_bytes([status[0], status[1]]))
        }

        fn select(&mut self, id: u16) -> u16 {
            self.send([0xa0, 0xa4, 0, 0, 2], &id.to_be_bytes()).1
        }
    }

    fn wide(digits: &str) -> Vec<u8> {
        code(digits).to_vec()
    }

    #[test]
    fn subscribers() {
        let subscriber = |sim: &Sim| sim.files.iter().find(|f| f.id == 0x6f07).unwrap().data.clone();
        assert_eq!(subscriber(&Sim::with_subscriber(9_876_543_210)), [8, 9, 0x10, 0x10, 0x89, 0x67, 0x45, 0x23, 0x01]);
        assert_eq!(subscriber(&Sim::with_subscriber(5)).len(), 9);
        assert!(Sim::with_subscriber(1).fingerprint() != Sim::new().fingerprint());
    }

    #[test]
    fn files_are_found_read_and_written() {
        let mut r = Reader::new();
        assert_eq!(r.select(0x6f07), NOT_FOUND);
        assert_eq!(r.select(GSM), 0x9f17);
        assert_eq!(r.select(0x6f07), 0x9f0f);
        let (about, _) = r.send([0xa0, 0xc0, 0, 0, 15], &[]);
        assert_eq!(about[2..7], [0, 9, 0x6f, 0x07, 4]);
        assert_eq!(r.send([0xa0, 0xb0, 0, 0, 9], &[]), (vec![8, 9, 0x10, 0x10, 0x10, 0x32, 0x54, 0x76, 0x98], DONE));
        assert_eq!(r.send([0xa0, 0xd6, 0, 0, 1], &[1]).1, REFUSED);
        assert_eq!(r.send([0xa0, 0xb0, 0, 0, 10], &[]).1, WRONG_LENGTH);
        assert_eq!(r.select(TELECOM), 0x9f17);
        assert_eq!(r.select(ADN), 0x9f0f);
        let entry = [7; NAME + NUMBER];
        assert_eq!(r.send([0xa0, 0xdc, 3, 4, 32], &entry).1, DONE);
        assert_eq!(r.send([0xa0, 0xb2, 3, 4, 32], &[]), (entry.to_vec(), DONE));
        assert_eq!(r.send([0xa0, 0xa2, 0, 0x10, 2], &[7, 7]).1, 0x9f01);
        assert_eq!(r.send([0xa0, 0xc0, 0, 0, 1], &[]), (vec![3], DONE));
        assert_eq!(r.send([0xa0, 0xb2, 251, 4, 32], &[]).1, OUT_OF_RANGE);
        assert_eq!(r.send([0xa0, 0xb2, 1, 4, 31], &[]).1, WRONG_LENGTH | 32);
        assert_eq!(r.send([0x00, 0xa4, 0, 4, 2], &[0x3f, 0]).1, UNKNOWN_CLASS);
    }

    #[test]
    fn the_newest_number_comes_first_in_a_ring() {
        let mut r = Reader::new();
        r.select(TELECOM);
        r.select(0x6f44);
        for n in 1..=11 {
            assert_eq!(r.send([0xa0, 0xdc, 0, 3, 32], &[n; 32]).1, DONE);
        }
        assert_eq!(r.send([0xa0, 0xb2, 1, 4, 32], &[]).0, [11; 32]);
        assert_eq!(r.send([0xa0, 0xb2, 10, 4, 32], &[]).0, [2; 32]);
    }

    #[test]
    fn a_wrong_pin_blocks_the_card_until_the_puk() {
        let mut r = Reader::new();
        assert_eq!(r.send([0xa0, 0x20, 0, 1, 8], &wide(PIN)).1, CONTRADICTION);
        assert_eq!(r.send([0xa0, 0x28, 0, 1, 8], &wide(PIN)).1, DONE);
        r.1.reset();
        r.select(GSM);
        r.select(0x6f07);
        assert_eq!(r.send([0xa0, 0xb0, 0, 0, 9], &[]).1, REFUSED);
        assert_eq!(r.send([0xa0, 0x20, 0, 1, 8], &wide("1111")).1, REFUSED);
        assert_eq!(r.send([0xa0, 0x20, 0, 1, 8], &wide(PIN)).1, DONE);
        assert_eq!(r.send([0xa0, 0xb0, 0, 0, 9], &[]).1, DONE);
        for status in [REFUSED, REFUSED, BLOCKED, BLOCKED] {
            assert_eq!(r.send([0xa0, 0x20, 0, 1, 8], &wide("1111")).1, status);
        }
        assert_eq!(r.send([0xa0, 0x20, 0, 1, 8], &wide(PIN)).1, BLOCKED);
        assert_eq!(r.send([0xa0, 0xf2, 0, 0, 23], &[]).0[18], 0x80);
        let unblock = |puk| [wide(puk), wide("4321")].concat();
        assert_eq!(r.send([0xa0, 0x2c, 0, 0, 16], &unblock("11111111")).1, REFUSED);
        assert_eq!(r.send([0xa0, 0x2c, 0, 0, 16], &unblock(PUK)).1, DONE);
        assert_eq!(r.send([0xa0, 0x20, 0, 1, 8], &wide("4321")).1, DONE);
        assert_eq!(r.send([0xa0, 0x26, 0, 1, 8], &wide("4321")).1, DONE);
        assert!(r.0.pin_off);
    }

    #[test]
    fn speed_is_agreed_only_after_a_reset() {
        let mut r = Reader::new();
        let mut out = Vec::new();
        for b in [0xff, 0x10, 0x94, 0x7b] {
            assert!(out.is_empty());
            out = r.1.byte(&mut r.0, b);
        }
        assert_eq!(out, [0xff, 0x10, 0x94, 0x7b]);
        assert_eq!(r.select(GSM), 0x9f17);
    }

    #[test]
    fn a_card_file_round_trips_and_notices_damage() {
        let mut sim = Sim::new();
        sim.set_record(TELECOM, ADN, 5, &[1; 32]);
        let bytes = sim.to_bytes();
        let back = Sim::from_bytes(&bytes).unwrap();
        assert!(back.records(TELECOM, ADN).nth(5) == Some(&[1; 32]) && back.fingerprint() == sim.fingerprint());
        assert!(back.fingerprint() != Sim::new().fingerprint());
        let mut bad = bytes.clone();
        bad[400] ^= 1;
        assert!(Sim::from_bytes(&bad) == Err(Error::Damaged) && Sim::from_bytes(b"other").is_err());
        assert!(Sim::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn older_cards_lose_only_the_name_we_gave_them() {
        let mut old = Sim::new();
        old.set_record(TELECOM, ADN, 5, &[1; 32]);
        let now = old.fingerprint();
        old.file_mut(GSM, SPN).unwrap().data[1..9].copy_from_slice(b"Test SIM");
        assert!(old.fingerprint() != now && Sim::from_bytes(&old.to_bytes()).unwrap().fingerprint() == now);
        // Email centres are for our cards without any.
        old.set_record(TELECOM, SMSP, 1, &[0xff; 40]);
        assert!(Sim::from_bytes(&old.to_bytes()).unwrap().fingerprint() == now);
        for (record, other) in [(1, [1; 40]), (0, [0xff; 40])] {
            let mut own = old.clone();
            own.set_record(TELECOM, SMSP, record, &other);
            let back = Sim::from_bytes(&own.to_bytes()).unwrap();
            assert!(back.records(TELECOM, SMSP).eq(own.records(TELECOM, SMSP)));
        }
        old.set_record(TELECOM, SMSP, 1, &settings("Email", Some(text::CENTRE)));
        old.file_mut(GSM, SPN).unwrap().data[1..9].copy_from_slice(b"Someones");
        assert!(Sim::from_bytes(&old.to_bytes()).unwrap().fingerprint() == old.fingerprint());
    }
}
