//! The mobile network as whoever uses the emulator sees it: its settings, the one call there can be, and
//! the conversation in texts. The network itself is in `gsm`, and nothing here reaches a real one.

use crate::gsm::{calls, Gsm};
use crate::mms::{self, Attachment, Message};
use crate::state::state;
use crate::text::{self, Part};
use std::collections::VecDeque;

/// Texts in the conversation, and on their way to the phone.
const KEPT: usize = 100;
const WAITING: usize = 20;
/// The largest picture for the phone, the most in one message, and the most of files in the conversation.
const PICTURE: usize = 300 << 10;
const MESSAGE: usize = 600 << 10;
/// What a message has besides its files and words, at most.
const AROUND: usize = 1 << 10;
const FILES: usize = 8 << 20;
/// The longest words with files.
const WORDS: usize = 1000;
/// The longest words of email.
const LETTER: usize = 10_000;
/// The longest name of a tune, without its end.
const TUNE: usize = 40;
/// Longest number and network name.
const DIGITS: usize = 20;
const NAME: usize = 20;

/// How many seconds the phone takes to fetch so many bytes, about.
pub fn fetching(size: usize) -> usize {
    size / 1950 + 2
}

/// The name of a tune in a message, which the phone offers when it saves it: letters that need no signs of their own.
fn tune_name(name: &str, end: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let stem: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || "-_".contains(c) { c } else { '_' }).take(TUNE).collect();
    let stem = stem.trim_matches('_');
    format!("{}.{end}", if stem.is_empty() { "tune" } else { stem })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug, Default)]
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

impl Settings {
    /// NAME, NAME:STRENGTH or none, as command lines give it.
    pub fn parse(text: &str) -> Option<Settings> {
        if text == "none" {
            return Some(Settings { on: false, ..Settings::default() });
        }
        let (name, strength) = text.rsplit_once(':').unwrap_or((text, "100"));
        let strength = strength.parse().ok().filter(|&s| s <= 100)?;
        Some(Settings { on: true, strength, name: name.into() })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Fate {
    /// On its way to the phone.
    #[default]
    Waiting = 0,
    Delivered = 1,
    /// The phone did not take it.
    Lost = 2,
}

/// A text of the conversation.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Text {
    pub id: u32,
    /// From the phone, rather than to it.
    pub sent: bool,
    /// The number, or name, at the other end.
    pub who: String,
    pub words: String,
    /// Seconds from 1970-01-01 in local time; 0 until `set_time` for one from the phone.
    pub time: i64,
    pub fate: Fate,
    /// Pictures and other files, if it is a picture message.
    pub files: Vec<Attachment>,
}
state!(Text { id, sent, who, words, time, fate, files });

pub struct Network {
    settings: Settings,
    pub gsm: Gsm,
    texts: VecDeque<Text>,
    /// Goes up with every text.
    last: u32,
    /// Parts from the phone of which others are missing.
    arrived: VecDeque<Part>,
    /// Goes up when the conversation changes.
    pub news: u32,
}
state!(Network { settings, gsm, texts, last, arrived, news });

impl Default for Network {
    fn default() -> Self {
        let settings = Settings::default();
        Network { gsm: Gsm::new(&settings.name), settings, texts: VecDeque::new(), last: 0, arrived: VecDeque::new(), news: 0 }
    }
}

/// What can be in a telephone number, without spaces and the like.
fn digits(number: &str) -> String {
    let plus = number.trim_start().starts_with('+');
    let digits = number.chars().filter(|c| c.is_ascii_digit() || matches!(c, '*' | '#')).take(DIGITS);
    plus.then_some('+').into_iter().chain(digits).collect()
}

/// Words without control characters, which would only confuse whoever shows them.
/// Words with their subject above them.
fn below(subject: &str, words: &str) -> String {
    [subject, words].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Files for a message, with the kinds they have: a picture, a tune, or both in this order.
fn sorted(files: Vec<(String, Vec<u8>)>) -> Result<Vec<Attachment>, &'static str> {
    let (mut pictures, mut tunes) = (Vec::new(), Vec::new());
    for (name, data) in files {
        if let Some(kind) = mms::picture(&data) {
            if data.len() > PICTURE {
                return Err("The picture is too large for the phone.");
            }
            let name = format!("picture.{}", if kind == "image/jpeg" { "jpg" } else { &kind[6..] });
            pictures.push(Attachment { name, kind: kind.into(), data });
        } else if let Some((kind, end)) = mms::tune(&data) {
            tunes.push(Attachment { name: tune_name(&name, end), kind: kind.into(), data });
        } else {
            return Err("Only pictures (JPEG, PNG, GIF) and tunes (MIDI, MP3, AMR, AAC, M4A, WAV) can go to the phone.");
        }
    }
    if pictures.len() > 1 || tunes.len() > 1 {
        return Err("A message has one picture, one tune, or one of each.");
    }
    pictures.append(&mut tunes);
    Ok(pictures)
}

fn clean(words: &str) -> String {
    words.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|&c| c == '\n' || !c.is_control()).collect()
}

impl Network {
    /// After the phone has started again: the settings and texts stay, a call does not.
    pub fn restarted(&mut self) -> Network {
        Network { settings: self.settings.clone(), gsm: self.gsm.restarted(), texts: self.texts.clone(), last: self.last, news: self.news, ..Default::default() }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn stage(&self) -> Stage {
        self.gsm.call().map_or(Stage::None, |c| c.stage)
    }

    /// The phone was called, rather than calling.
    pub fn incoming(&self) -> bool {
        self.gsm.call().is_some_and(|c| c.incoming)
    }

    /// The number at the other end of the call; empty if withheld.
    pub fn number(&self) -> &str {
        self.gsm.call().map_or("", |c| &c.number)
    }

    pub fn set(&mut self, mut settings: Settings) {
        settings.strength = settings.strength.min(100);
        settings.name = settings.name.trim().chars().filter(|c| !c.is_control() && c.len_utf16() == 1).take(NAME).collect();
        self.gsm.rename(&settings.name);
        if !settings.on {
            self.gsm.lost();
        }
        self.settings = settings;
    }

    /// How well the cell is heard, in dBm, if there is one: from what the phone only just
    /// keeps to a little more than it takes for all bars.
    pub fn level(&self) -> Option<i8> {
        self.settings.on.then(|| (self.settings.strength as i32 * 26 / 100 - 103) as i8)
    }

    /// The conversation, oldest first.
    pub fn texts(&self) -> &VecDeque<Text> {
        &self.texts
    }

    /// Send a text to the phone; it goes out when the phone has a network. `time` is in seconds from
    /// 1970-01-01 in local time.
    pub fn text(&mut self, from: &str, words: &str, time: i64) -> Result<(), &'static str> {
        if from.contains('@') {
            return self.mail(from, "", words, Vec::new(), time);
        }
        if self.texts.iter().filter(|t| t.fate == Fate::Waiting).count() >= WAITING {
            return Err("Too many texts are waiting for the phone.");
        }
        let words = clean(words);
        let id = self.last + 1;
        let parts = text::deliver(from, &words, time, id as u8)?;
        parts.into_iter().for_each(|p| self.gsm.text(id, p));
        self.keep(Text { who: clean(from.trim()), words, time, ..Text::default() });
        Ok(())
    }

    /// Send the phone a multimedia message, like a text. The files, with their names, are a picture (JPEG, PNG or GIF),
    /// a tune (MIDI, MP3, AMR, AAC, M4A or WAV), or one of each.
    pub fn message(&mut self, from: &str, words: &str, files: Vec<(String, Vec<u8>)>, time: i64) -> Result<(), &'static str> {
        if from.contains('@') {
            return self.mail(from, "", words, files, time);
        }
        if self.texts.iter().filter(|t| t.fate == Fate::Waiting).count() >= WAITING {
            return Err("Too many texts are waiting for the phone.");
        }
        let files = sorted(files)?;
        if files.is_empty() {
            return Err("A message has one picture, one tune, or one of each.");
        }
        let words = clean(words);
        let words = words.trim();
        if words.chars().count() > WORDS {
            return Err("The words are too many for a message with files.");
        }
        // Whether the sender is good shows before anything is kept.
        text::push(from, &[0], time, 0)?;
        self.post(from, from, "", words, &files, time)?;
        self.keep(Text { who: clean(from.trim()), words: words.into(), time, files, ..Text::default() });
        Ok(())
    }

    /// Give the server a message for the phone, and tell the phone in a text from `teller`.
    fn post(&mut self, teller: &str, from: &str, subject: &str, words: &str, files: &[Attachment], time: i64) -> Result<(), &'static str> {
        if files.iter().map(|f| f.data.len()).sum::<usize>() + words.len() + AROUND > MESSAGE {
            return Err("Too large: a message to the phone has room for 600 KB. Larger files can go on its memory card.");
        }
        let id = self.last + 1;
        let told = self.gsm.packet.net.web.messages.post(id, from, subject, words, files, time);
        text::push(teller, &told, time, id as u8)?.into_iter().for_each(|p| self.gsm.text(id, p));
        Ok(())
    }

    /// Send the phone email, perhaps with files as for `message`. It goes as a text if it can, and else as a
    /// multimedia message.
    pub fn mail(&mut self, from: &str, subject: &str, words: &str, files: Vec<(String, Vec<u8>)>, time: i64) -> Result<(), &'static str> {
        if self.texts.iter().filter(|t| t.fate == Fate::Waiting).count() >= WAITING {
            return Err("Too many texts are waiting for the phone.");
        }
        let from = from.trim();
        text::address(from)?;
        let subject = text::subject(subject)?;
        let files = sorted(files)?;
        let words = clean(words);
        let words = words.trim();
        if subject.is_empty() && words.is_empty() && files.is_empty() {
            return Err("The email is empty.");
        }
        if words.chars().count() > LETTER {
            return Err("The email is too long: there is room for 10,000 characters.");
        }
        let id = self.last + 1;
        match text::mail(from, &subject, words, time, id as u8).filter(|_| files.is_empty()) {
            Some(parts) => parts.into_iter().for_each(|p| self.gsm.text(id, p)),
            None => self.post(text::CENTRE, from, &subject, words, &files, time)?,
        }
        self.keep(Text { who: from.into(), words: below(&subject, words), time, files, ..Text::default() });
        Ok(())
    }

    /// Forget the conversation, except for texts still on their way.
    pub fn clear_texts(&mut self) {
        self.texts.retain(|t| t.fate == Fate::Waiting);
        self.news += 1;
    }

    /// Texts from the phone since the last call came at this time.
    pub fn set_time(&mut self, time: i64) {
        self.texts.iter_mut().filter(|t| t.time == 0).for_each(|t| t.time = time);
    }

    fn keep(&mut self, text: Text) {
        self.last += 1;
        self.news += 1;
        self.texts.push_back(Text { id: self.last, ..text });
        if self.texts.len() > KEPT {
            let oldest = self.texts.iter().position(|t| t.fate != Fate::Waiting);
            oldest.and_then(|i| self.texts.remove(i));
        }
        // The newest files stay.
        let mut room = FILES;
        for file in self.texts.iter_mut().rev().flat_map(|t| &mut t.files) {
            if file.data.len() > room {
                file.data = Vec::new();
            }
            room -= file.data.len();
        }
    }

    fn settle(&mut self, id: u32, fate: Fate) {
        self.texts.iter_mut().filter(|t| t.id == id).for_each(|t| t.fate = fate);
        self.news += 1;
    }

    /// Take what the network has for the conversation.
    pub fn collect(&mut self) {
        let (arrived, settled) = (std::mem::take(&mut self.gsm.texts.arrived), std::mem::take(&mut self.gsm.texts.settled));
        for (id, taken) in settled {
            let messages = &mut self.gsm.packet.net.web.messages;
            // The phone knows of a picture message; it does not have it yet.
            if taken && messages.waits(id) {
                continue;
            }
            messages.forget(id);
            self.settle(id, if taken { Fate::Delivered } else { Fate::Lost });
        }
        let messages = &mut self.gsm.packet.net.web.messages;
        let (arrived_too, settled) = (std::mem::take(&mut messages.arrived), std::mem::take(&mut messages.settled));
        settled.into_iter().for_each(|(id, has)| self.settle(id, if has { Fate::Delivered } else { Fate::Lost }));
        for Message { to, subject, words, attachments } in arrived_too {
            self.keep(Text { sent: true, who: clean(&to.join(", ")), words: clean(&below(&subject, &words)), fate: Fate::Delivered, files: attachments, ..Text::default() });
        }
        arrived.iter().filter_map(|a| text::submitted(a)).for_each(|part| self.join(part));
    }

    fn join(&mut self, part: Part) {
        let same = |p: &Part| (&p.to, p.reference, p.count) == (&part.to, part.reference, part.count);
        self.arrived.retain(|p| !(same(p) && p.index == part.index));
        self.arrived.push_back(part.clone());
        if self.arrived.iter().filter(|p| same(p)).count() < part.count as usize {
            if self.arrived.len() > u8::MAX as usize {
                self.arrived.pop_front();
            }
            return;
        }
        let (mut all, others): (Vec<Part>, Vec<Part>) = self.arrived.drain(..).partition(|p| same(p));
        self.arrived = others.into();
        all.sort_by_key(|p| p.index);
        let words: Vec<u16> = all.into_iter().flat_map(|p| p.words).collect();
        let words = String::from_utf16_lossy(&words);
        let (who, words) = if part.to == text::TO_CENTRE {
            let (to, subject, words) = text::mailed(&words);
            (clean(to), below(subject, words))
        } else {
            (part.to, words)
        };
        self.keep(Text { sent: true, who, words: clean(&words), fate: Fate::Delivered, ..Text::default() });
    }

    /// Call the phone. Nothing happens without a network, or during another call.
    pub fn ring(&mut self, number: &str, now: u64) {
        if self.settings.on {
            self.gsm.ring(&digits(number), now);
        }
    }

    /// The other end takes the phone's call.
    pub fn answer(&mut self) {
        self.gsm.answer();
    }

    /// The other end is busy with somebody else.
    pub fn busy(&mut self, now: u64) {
        if !self.incoming() && self.stage() < Stage::Answered {
            self.gsm.end(calls::BUSY, now);
        }
    }

    /// The other end hangs up, or stops calling.
    pub fn hang_up(&mut self, now: u64) {
        self.gsm.end(calls::HUNG_UP, now);
    }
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
impl crate::state::State for Fate {
    fn save(&self, out: &mut Vec<u8>) {
        out.push(*self as u8);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), crate::state::Error> {
        let number: u8 = crate::state::read(from)?;
        *self = [Fate::Waiting, Fate::Delivered, Fate::Lost].into_iter().find(|f| *f as u8 == number).ok_or(crate::state::Error::Damaged)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{read, State};

    #[test]
    fn settings_are_kept_in_bounds() {
        let mut n = Network::default();
        n.set(Settings { strength: 200, name: "  \u{1f600}A name that is far too long\n ".into(), on: true });
        assert_eq!((n.settings().strength, &n.settings().name[..]), (100, "A name that is far t"));
        assert_eq!(n.level(), Some(-77));
        n.ring("+1 (555) 987-6", 0);
        assert_eq!((n.stage(), n.incoming(), n.number()), (Stage::Coming, true, "+15559876"));
        // Saved in between.
        let mut saved = Vec::new();
        n.save(&mut saved);
        let mut n: Network = read(&mut &saved[..]).unwrap();
        assert_eq!((n.stage(), n.number()), (Stage::Coming, "+15559876"));
        n.busy(0);
        assert_eq!(n.stage(), Stage::Coming, "only for calls from the phone");
        n.set(Settings { on: false, ..Default::default() });
        assert_eq!((n.stage(), n.level()), (Stage::None, None));
        n.ring("1", 0);
        assert_eq!(n.stage(), Stage::None);
    }

    #[test]
    fn settings_from_a_command_line() {
        let of = |text| Settings::parse(text).map(|s| (s.on, s.strength, s.name));
        assert_eq!(of("Two words:40"), Some((true, 40, "Two words".into())));
        assert_eq!(of("Name"), Some((true, 100, "Name".into())));
        assert_eq!(of("none").map(|s| s.0), Some(false));
        assert_eq!(of("Name:101"), None);
    }

    #[test]
    fn pictures_in_the_conversation() {
        let mut n = Network::default();
        let jpeg = |size| [&b"\xff\xd8\xff"[..], &vec![1; size]].concat();
        let of = |data: Vec<u8>| vec![(String::new(), data)];
        n.message("555", "Look", of(jpeg(10)), 5).unwrap();
        for (from, picture) in [("", jpeg(1)), ("555", b"text".to_vec()), ("555", jpeg(PICTURE))] {
            assert!(n.message(from, "", of(picture), 5).is_err());
        }
        assert_eq!(n.texts().len(), 1);
        // The phone knows of it, and has it later.
        n.gsm.texts.settled = vec![(1, true)];
        n.collect();
        assert_eq!(n.texts()[0].fate, Fate::Waiting);
        let mut saved = Vec::new();
        n.save(&mut saved);
        let mut n: Network = read(&mut &saved[..]).unwrap();
        let mut n = n.restarted();
        n.gsm.packet.net.web.messages.hear(b"\x8c\x85\x98m1\0\x8d\x92");
        n.collect();
        assert_eq!((n.texts()[0].fate, n.texts()[0].files[0].data.len()), (Fate::Delivered, 13));
        // One that the phone does not even hear of.
        n.message("555", "", of(jpeg(10)), 5).unwrap();
        n.gsm.texts.settled = vec![(2, false)];
        n.collect();
        assert!(n.texts()[1].fate == Fate::Lost && !n.gsm.packet.net.web.messages.waits(2));
        // Large ones from the phone: there is room for eight.
        for _ in 0..10 {
            let file = Attachment { name: "a".into(), kind: "video/3gpp".into(), data: vec![0; 1 << 20] };
            n.gsm.packet.net.web.messages.arrived.push(Message { to: vec!["1".into(), "2".into()], subject: "S".into(), words: "W".into(), attachments: vec![file] });
        }
        n.collect();
        let sizes: Vec<usize> = n.texts().iter().map(|t| t.files[0].data.len() >> 20).collect();
        assert_eq!(sizes, [0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1]);
        assert_eq!((&n.texts()[5].who[..], &n.texts()[5].words[..], n.texts()[5].sent), ("1, 2", "S\nW", true));
    }

    #[test]
    fn tunes_in_the_conversation() {
        let mut n = Network::default();
        let file = |name: &str, start: &[u8], size| (name.to_string(), [start, &vec![0; size]].concat());
        let (picture, tune) = (file("p", b"\xff\xd8\xff", 9), file("../My s\u{f6}ng.wav", b"MThd", 9));
        n.message("555", "", vec![tune.clone(), picture.clone()], 0).unwrap();
        let names: Vec<&str> = n.texts()[0].files.iter().map(|f| &f.name[..]).collect();
        assert_eq!(names, ["picture.jpg", "My_s_ng.mid"]);
        let mut refused = |files| n.message("555", "", files, 0).unwrap_err();
        for files in [vec![], vec![tune.clone(), tune.clone()], vec![picture.clone(), picture.clone()], vec![picture.clone(), tune, picture]] {
            assert!(refused(files).starts_with("A message has"));
        }
        assert!(refused(vec![file("a", b"ID3", 599 << 10)]).starts_with("Too large"));
        assert!(refused(vec![file("a", b"\0\0\0\x18ftyp3gp4", 9)]).starts_with("Only"));
        n.message("555", "", vec![file("\u{f6}", b"ID3", 598 << 10)], 0).unwrap();
        assert_eq!(n.texts()[1].files[0].name, "tune.mp3");
    }

    #[test]
    fn mail_in_the_conversation() {
        let mut n = Network::default();
        let picture = || vec![(String::new(), b"\xff\xd8\xff".to_vec())];
        let waits = |n: &Network, id| n.gsm.packet.net.web.messages.waits(id);
        n.mail(" anna@example.com ", "Plans (July)", "Hello\n", vec![], 5).unwrap();
        n.mail("anna@example.com", "Plans", &"a".repeat(2000), vec![], 5).unwrap();
        n.mail("anna@example.com", "", &"a".repeat(LETTER), vec![], 5).unwrap();
        n.message("anna@example.com", "", picture(), 5).unwrap();
        n.text("anna@example.com", "Hi", 5).unwrap();
        assert_eq!((&n.texts()[0].who[..], &n.texts()[0].words[..]), ("anna@example.com", "Plans [July]\nHello"));
        assert_eq!([1, 2, 3, 4, 5].map(|id| waits(&n, id)), [false, true, true, true, false]);
        for (from, subject, words, files) in [
            ("anna@", "", "x".to_string(), vec![]),
            ("5551234", "", "x".into(), vec![]),
            ("a@b", " ", " ".into(), vec![]),
            ("a@b", &"a".repeat(101)[..], "x".into(), vec![]),
            ("a@b", "", "a".repeat(LETTER + 1), vec![]),
            ("a@b", "", "x".into(), vec![(String::new(), b"text".to_vec())]),
        ] {
            assert!(n.mail(from, subject, &words, files, 5).is_err());
        }
        assert_eq!(n.texts().len(), 5);
        // From the phone, to whatever number it has for the centre.
        let text = "you@files.com (Hi)Two\nlines";
        n.gsm.texts.arrived = vec![[&[1, 1, 3, 0x81, 0x55, 0xf5, 0x32, 4, text.len() as u8], text.as_bytes()].concat()];
        n.collect();
        let text = n.texts().back().unwrap();
        assert_eq!((text.sent, &text.who[..], &text.words[..]), (true, "you@files.com", "Hi\nTwo\nlines"));
    }

    #[test]
    fn the_conversation() {
        let mut n = Network::default();
        let long = "Two parts. ".repeat(20);
        n.text("Weather", &long, 5).unwrap();
        n.text("5551234", "Short", 6).unwrap();
        let fates = |n: &Network| n.texts().iter().map(|t| t.fate).collect::<Vec<_>>();
        n.gsm.texts.settled = vec![(2, false), (1, true)];
        n.collect();
        assert_eq!(fates(&n), [Fate::Delivered, Fate::Lost]);
        // From the phone, in two parts, the last first.
        let part = |index, letter| vec![0x41, 1, 3, 0x81, 0x55, 0xf5, 0, 0, 8, 5, 0, 3, 9, 2, index, letter];
        n.gsm.texts.arrived = vec![part(2, b'b'), part(2, b'b'), vec![], part(1, b'a')];
        n.collect();
        let text = n.texts().back().unwrap();
        assert_eq!((text.sent, &text.who[..], text.words.len(), text.time), (true, "555", 2, 0));
        n.set_time(7);
        assert_eq!(n.texts().back().unwrap().time, 7);
        n.text("1", "x", 0).unwrap();
        let mut n = n.restarted();
        assert_eq!(n.texts().len(), 4);
        n.clear_texts();
        assert_eq!(n.texts().len(), 1);
        for _ in 1..WAITING {
            n.text("1", "x", 0).unwrap();
        }
        assert!(n.text("1", "x", 0).is_err());
        assert_eq!(clean("a\r\nb\u{1b}[1m\u{1f}"), "a\nb[1m");
    }
}
