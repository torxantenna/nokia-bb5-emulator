//! Text messages as a mobile network carries them (GSM 03.40 and 03.38): from words to the messages
//! for a phone, and from a phone's messages back to words.

/// The network's seven-bit alphabet, and what follows an escape.
const ALPHABET: &str = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞ\u{1b}ÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà";
const ESCAPED: [(u8, char); 9] =
    [(0x14, '^'), (0x28, '{'), (0x29, '}'), (0x2f, '\\'), (0x3c, '['), (0x3d, '~'), (0x3e, ']'), (0x40, '|'), (0x65, '€')];
const ESCAPE: u8 = 0x1b;

/// First byte of a message to a phone: nothing more is waiting; and that it begins with a header.
const DELIVER: u8 = 0x04;
const HEADED: u8 = 0x40;
/// First byte of a message from a phone, in its low two bits.
const SUBMIT: u8 = 0x01;
/// Kinds of address: anything, international, and words instead of a number.
const PLAIN: u8 = 0x81;
const INTERNATIONAL: u8 = 0x91;
const WORDS: u8 = 0xd0;
/// Alphabets: seven bits, and sixteen.
const NARROW: u8 = 0x00;
const WIDE: u8 = 0x08;
/// Bytes for a program in the phone, and the header that names the one for pushed messages (2948).
const BYTES: u8 = 0x04;
const PUSHED: [u8; 6] = [5, 4, 0x0b, 0x84, 0x23, 0xf0];
/// All that fits into a message, with its header.
const ROOM: usize = 140;
/// How much fits: seven-bit characters and sixteen-bit ones, alone and as a part.
const NARROW_ROOM: [usize; 2] = [160, 153];
const WIDE_ROOM: [usize; 2] = [70, 67];
/// A header for a part takes as much as seven seven-bit characters.
const HEADER: usize = 6;
const HEADER_SEPTETS: usize = 7;
/// Longest text we send, in parts.
pub const PARTS: usize = 10;
/// Longest number, and longest name in its place.
const DIGITS: usize = 20;
const NAME: usize = 11;

/// A character in the seven-bit alphabet.
fn septets(c: char) -> Option<Vec<u8>> {
    if let Some((code, _)) = ESCAPED.iter().find(|e| e.1 == c) {
        return Some(vec![ESCAPE, *code]);
    }
    ALPHABET.chars().position(|a| a == c && c != ESCAPE as char).map(|code| vec![code as u8])
}

fn letters(septets: &[u8]) -> Vec<u16> {
    let mut out = String::new();
    let mut rest = septets.iter();
    while let Some(&s) = rest.next() {
        out.push(if s != ESCAPE {
            ALPHABET.chars().nth(s as usize & 0x7f).unwrap()
        } else {
            let Some(&s) = rest.next() else { break };
            ESCAPED.iter().find(|e| e.0 == s).map_or(' ', |e| e.1)
        });
    }
    out.encode_utf16().collect()
}

/// Seven-bit characters packed into bytes, after the room of `skip` such characters.
fn pack(septets: &[u8], skip: usize) -> Vec<u8> {
    let mut out = vec![0; ((skip + septets.len()) * 7).div_ceil(8)];
    for (i, s) in septets.iter().enumerate() {
        let at = (skip + i) * 7;
        let bits = (*s as u16) << (at % 8);
        out[at / 8] |= bits as u8;
        if bits > 0xff {
            out[at / 8 + 1] |= (bits >> 8) as u8;
        }
    }
    out
}

fn unpack(bytes: &[u8], count: usize) -> Vec<u8> {
    let b = |i: usize| bytes.get(i).copied().unwrap_or(0) as u16;
    let count = count.min(bytes.len() * 8 / 7);
    (0..count).map(|i| ((b(i * 7 / 8) | b(i * 7 / 8 + 1) << 8) >> (i * 7 % 8)) as u8 & 0x7f).collect()
}

/// Words in the seven-bit alphabet, if it has all their characters, and how many places they take.
pub fn narrow(words: &str) -> Option<(Vec<u8>, usize)> {
    let codes = words.chars().map(septets).collect::<Option<Vec<_>>>()?.concat();
    Some((pack(&codes, 0), codes.len()))
}

/// Two digits in a byte, the first one low.
pub fn swapped(digits: &str) -> Vec<u8> {
    let codes: Vec<u8> = digits.chars().filter_map(|c| "0123456789*#".find(c)).map(|i| i as u8).collect();
    codes.chunks(2).map(|c| c[0] | c.get(1).unwrap_or(&0xf) << 4).collect()
}

/// A number of this kind as it is written, from two digits in a byte.
pub fn number(kind: u8, digits: &[u8]) -> String {
    let plus = (kind & 0x70 == 0x10).then_some('+');
    // An odd number of digits ends with a filler.
    let codes = digits.iter().flat_map(|b| [b & 0xf, b >> 4]).filter(|c| *c != 0xf);
    plus.into_iter().chain(codes.map(|c| b"0123456789*#abc"[c as usize] as char)).collect()
}

/// Who a text is from, in the network's form.
fn sender(from: &str) -> Result<Vec<u8>, &'static str> {
    let from = from.trim();
    if from.chars().any(char::is_alphabetic) {
        let (packed, length) = narrow(from).ok_or("A name to send from can have Latin letters, digits and common signs only.")?;
        if length > NAME {
            return Err("A sender's name has 11 characters at most.");
        }
        // The length counts half bytes in use.
        return Ok([&[(length * 7).div_ceil(4) as u8, WORDS], &packed[..]].concat());
    }
    let digits: String = from.chars().filter(|c| c.is_ascii_digit() || matches!(c, '*' | '#')).collect();
    match digits.len() {
        0 => Err("A text needs a number or a name it comes from."),
        1..=DIGITS => {
            let kind = if from.starts_with('+') { INTERNATIONAL } else { PLAIN };
            Ok([&[digits.len() as u8, kind], &swapped(&digits)[..]].concat())
        }
        _ => Err("The number is too long."),
    }
}

/// Year, month and day from days since 1970-01-01.
pub(crate) fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (month <= 2) as i64, month, doy - (153 * mp + 2) / 5 + 1)
}

/// The time a text was sent, from seconds since 1970-01-01 in local time.
fn stamp(time: i64) -> [u8; 7] {
    let (year, month, day) = date(time.div_euclid(86_400));
    let s = time.rem_euclid(86_400);
    // Without a time zone: the phone shows the time as it is.
    [year % 100, month, day, s / 3600, s / 60 % 60, s % 60, 0].map(|n| (n / 10 | n % 10 << 4) as u8)
}

/// The messages that bring a text to a phone. `reference` tells the parts of long texts apart.
pub fn deliver(from: &str, words: &str, time: i64, reference: u8) -> Result<Vec<Vec<u8>>, &'static str> {
    let from = sender(from)?;
    if words.is_empty() {
        return Err("The text is empty.");
    }
    // What must not be torn apart, in bytes or in seven-bit characters.
    let narrow: Option<Vec<Vec<u8>>> = words.chars().map(septets).collect();
    let is_narrow = narrow.is_some();
    let units = narrow.unwrap_or_else(|| {
        words.chars().map(|c| c.encode_utf16(&mut [0; 2]).iter().flat_map(|u| u.to_be_bytes()).collect()).collect()
    });
    let room = if is_narrow { NARROW_ROOM } else { WIDE_ROOM.map(|r| r * 2) };
    let whole = units.iter().map(Vec::len).sum::<usize>() <= room[0];
    let mut parts: Vec<Vec<u8>> = vec![Vec::new()];
    for unit in units {
        if !whole && parts.last().unwrap().len() + unit.len() > room[1] {
            parts.push(Vec::new());
        }
        parts.last_mut().unwrap().extend(unit);
    }
    if parts.len() > PARTS {
        return Err("The text is too long.");
    }
    let count = parts.len() as u8;
    Ok(parts.iter().enumerate().map(|(i, part)| {
        let header = [5, 0, 3, reference, count, i as u8 + 1];
        let (length, data) = match (is_narrow, whole) {
            (true, true) => (part.len(), pack(part, 0)),
            (true, false) => {
                let mut data = pack(part, HEADER_SEPTETS);
                data[..HEADER].copy_from_slice(&header);
                (part.len() + HEADER_SEPTETS, data)
            }
            (false, true) => (part.len(), part.clone()),
            (false, false) => (part.len() + HEADER, [&header, &part[..]].concat()),
        };
        let kind = if whole { DELIVER } else { DELIVER | HEADED };
        let alphabet = if is_narrow { NARROW } else { WIDE };
        [&[kind], &from[..], &[0, alphabet], &stamp(time), &[length as u8], &data].concat()
    }).collect())
}

/// The messages that bring bytes to the phone's program for pushed messages.
pub fn push(from: &str, data: &[u8], time: i64, reference: u8) -> Result<Vec<Vec<u8>>, &'static str> {
    let from = sender(from)?;
    let whole = data.len() < ROOM - PUSHED.len();
    let parts: Vec<&[u8]> = data.chunks(ROOM - PUSHED.len() - HEADER).collect();
    let parts = if whole { vec![data] } else { parts };
    let count = parts.len() as u8;
    Ok(parts.iter().enumerate().map(|(i, part)| {
        let numbered = [0, 3, reference, count, i as u8 + 1];
        let header = [&PUSHED[..], if whole { &[] } else { &numbered }].concat();
        let length = 1 + header.len() + part.len();
        [&[DELIVER | HEADED], &from[..], &[0, BYTES], &stamp(time), &[length as u8, header.len() as u8], &header, part].concat()
    }).collect())
}

/// A message a phone sends: all of a text, or a part of it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Part {
    pub to: String,
    /// UTF-16, since a character may be torn between parts.
    pub words: Vec<u16>,
    pub reference: u16,
    pub count: u8,
    /// From 1.
    pub index: u8,
}

crate::state::state!(Part { to, words, reference, count, index });

pub fn submitted(message: &[u8]) -> Option<Part> {
    let [first, _, digits, kind, ref rest @ ..] = *message else { return None };
    if first & 3 != SUBMIT {
        return None;
    }
    let (address, rest) = rest.split_at_checked(digits.div_ceil(2) as usize)?;
    let to = number(kind, address);
    // How long the network may keep trying takes 0, 1 or 7 bytes.
    let validity = [0, 7, 1, 7][(first >> 3 & 3) as usize];
    let ([_, alphabet], rest) = rest.split_first_chunk::<2>()?;
    let (&length, data) = rest.get(validity..)?.split_first()?;
    // The header: parts are numbered with a reference of one byte or two.
    let mut part = Part { to, count: 1, index: 1, ..Part::default() };
    let mut header = 0;
    if first & HEADED != 0 {
        header = 1 + *data.first()? as usize;
        let mut rest = data.get(1..header)?;
        while let [kind, size, ..] = *rest {
            let body = rest.get(2..2 + size as usize)?;
            match (kind, body) {
                (0, &[reference, count, index]) => (part.reference, part.count, part.index) = (reference as u16, count, index),
                (8, &[high, low, count, index]) => (part.reference, part.count, part.index) = (u16::from_be_bytes([high, low]), count, index),
                _ => {}
            }
            rest = &rest[2 + size as usize..];
        }
    }
    if part.index == 0 || part.index > part.count {
        return None;
    }
    let bytes = || data.get(header..(length as usize).min(data.len())).unwrap_or_default();
    part.words = match alphabet & 0x0c {
        0x00 => letters(unpack(data, length as usize).get((header * 8).div_ceil(7)..)?),
        0x08 => bytes().chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect(),
        _ => bytes().iter().map(|b| *b as u16).collect(),
    };
    Some(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turn a message to a phone into the same one from it.
    fn back(m: &[u8]) -> Part {
        let address = 2 + (m[1] as usize).div_ceil(2);
        let rest = 1 + address;
        let whole = [&[m[0] & HEADED | SUBMIT, 0], &m[1..rest + 2], &m[rest + 9..]].concat();
        submitted(&whole).unwrap()
    }

    fn joined(messages: &[Vec<u8>]) -> String {
        String::from_utf16(&messages.iter().flat_map(|m| back(m).words).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn as_seen_to_work() {
        let time = crate::frontend::parse_time("2026-12-25 14:30").unwrap();
        let hex: String = deliver("+15550009876", "Hello from the emulator", time, 1).unwrap()[0].iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "040b915155009078f600006221524103000017c8329bfd0699e5ef36888e2e83caed3a3b4c7fcb01");
        // From the phone: "Hg" to 5551234.
        let sent = [0x11, 1, 7, 0x81, 0x55, 0x15, 0x32, 0xf4, 0, 0, 0xff, 2, 0xc8, 0x33];
        assert_eq!(submitted(&sent), Some(Part { to: "5551234".into(), words: "Hg".encode_utf16().collect(), reference: 0, count: 1, index: 1 }));
    }

    #[test]
    fn there_and_back() {
        let all: String = ALPHABET.chars().filter(|c| *c != ESCAPE as char).chain(ESCAPED.map(|e| e.1)).collect();
        assert_eq!(ALPHABET.chars().count(), 128);
        for words in ["a", "1234567", "12345678", &all[..], "Привет ☺", "x\u{1f600}y", "two\nlines"] {
            for repeat in [1, 3, 9] {
                let words = words.repeat(repeat);
                assert_eq!(joined(&deliver("+12", &words, 0, 7).unwrap()), words);
            }
        }
    }

    #[test]
    fn how_much_fits() {
        let parts = |words: &str| deliver("1", words, 0, 9).map(|p| p.len());
        assert_eq!([160, 161, 306, 307, 1530].map(|n| parts(&"a".repeat(n)).unwrap()), [1, 2, 2, 3, 10]);
        assert_eq!([70, 71, 134, 135, 670].map(|n| parts(&"я".repeat(n)).unwrap()), [1, 2, 2, 3, 10]);
        assert!(parts(&"a".repeat(1531)).is_err() && parts(&"я".repeat(671)).is_err() && parts("").is_err());
        // Nothing is torn: characters that take two places, at the end of a part.
        for (words, first) in [("a".repeat(152) + "€€€€€€", 152), ("я".repeat(66) + "\u{1f600}\u{1f600}\u{1f600}", 66)] {
            let messages = deliver("1", &words, 0, 9).unwrap();
            assert_eq!((messages.len(), back(&messages[0]).words.len()), (2, first));
            assert_eq!(joined(&messages), words);
            let last = back(&messages[1]);
            assert_eq!((last.reference, last.count, last.index), (9, 2, 2));
        }
    }

    #[test]
    fn bytes_for_a_program() {
        for (length, count) in [(1, 1), (133, 1), (134, 2), (256, 2), (257, 3)] {
            let data: Vec<u8> = (0..length).map(|i| i as u8).collect();
            let messages = push("+1555", &data, 0, 3).unwrap();
            assert_eq!(messages.len(), count, "{length}");
            assert!(messages.iter().all(|m| m.len() <= 15 + ROOM));
            let bytes: Vec<u8> = messages.iter().flat_map(|m| back(m).words).map(|w| w as u8).collect();
            assert_eq!(bytes, data);
            assert_eq!(back(&messages[count - 1]).index as usize, count);
        }
    }

    #[test]
    fn who_it_is_from() {
        let from = |from| sender(from).map(|a| a[..2].to_vec());
        assert_eq!(from("+1 (555) 123"), Ok(vec![7, INTERNATIONAL]));
        assert_eq!(from("*100#"), Ok(vec![5, PLAIN]));
        assert_eq!(from("Weather"), Ok(vec![13, WORDS]));
        for wrong in ["", "+", "Погода", "Twelve chars", "123456789012345678901"] {
            assert!(from(wrong).is_err(), "{wrong}");
        }
        assert_eq!(back(&deliver("+1555", "x", 0, 0).unwrap()[0]).to, "+1555");
    }

    #[test]
    fn dates() {
        for (days, expected) in [(0, (1970, 1, 1)), (11_016, (2000, 2, 29)), (20_812, (2026, 12, 25)), (-1, (1969, 12, 31))] {
            assert_eq!(date(days), expected);
            assert_eq!(crate::frontend::days_from_civil(expected.0, expected.1, expected.2), days);
        }
    }

    #[test]
    fn damaged_messages_are_harmless() {
        let whole = [&[0x51, 1, 7, 0x81, 0x55, 0x15, 0x32, 0xf4, 0, 0, 0xff, 12, 5, 0, 3, 1, 2, 1][..], &[0xc8; 6]].concat();
        assert!(submitted(&whole).is_some());
        for i in 0..whole.len() {
            submitted(&whole[..i]);
            for v in 0..=255 {
                let mut changed = whole.clone();
                changed[i] = v;
                submitted(&changed);
            }
        }
    }
}
