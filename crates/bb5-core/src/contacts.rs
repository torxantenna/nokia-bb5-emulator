//! The contacts on a SIM card, and contacts files (vCard 2.1, 3.0 and 4.0).

use crate::sim::{swapped, Sim, ADN, NAME, TELECOM};

/// Second parts of numbers over 20 digits.
const EXTENSIONS: u16 = 0x6f4a;
const DIGITS: usize = 20;
const NONE: u8 = 0xff;
const INTERNATIONAL: u8 = 0x91;
const OTHER_NUMBER: u8 = 0x81;

#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    /// Place on the card, from zero.
    pub place: usize,
    pub name: String,
    pub number: String,
}

/// Why a contact cannot be stored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    Full,
    /// Neither digits nor anything else a phone could dial.
    NotANumber,
    TooLong,
    NoNumber,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::Full => "the SIM card is full",
            Refusal::NotANumber => "its number has characters that cannot be dialled",
            Refusal::TooLong => "its number has more than 20 digits",
            Refusal::NoNumber => "it has no phone number",
        })
    }
}

/// The GSM alphabet, in order. 0x1b, here a tab, leads to the characters of `ESCAPED`.
const ALPHABET: &str = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞ\tÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà";
const ESCAPED: [(char, u8); 9] =
    [('^', 0x14), ('{', 0x28), ('}', 0x29), ('\\', 0x2f), ('[', 0x3c), ('~', 0x3d), (']', 0x3e), ('|', 0x40), ('€', 0x65)];

fn to_gsm(c: char) -> Option<Vec<u8>> {
    if let Some((_, code)) = ESCAPED.iter().find(|(e, _)| *e == c) {
        return Some(vec![0x1b, *code]);
    }
    ALPHABET.chars().position(|a| a == c).map(|code| vec![code as u8])
}

fn from_gsm(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut bytes = bytes.iter();
    while let Some(&b) = bytes.next() {
        let c = match b {
            0x1b => bytes.next().and_then(|b| ESCAPED.iter().find(|(_, code)| code == b)).map(|(c, _)| *c),
            _ => ALPHABET.chars().nth(b as usize),
        };
        out.push(c.unwrap_or(' '));
    }
    out
}

/// A name as the card stores it, cut to what fits, and how much of it that is.
fn encode_name(name: &str) -> ([u8; NAME], String) {
    let clean: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let clean = clean.trim();
    let mut out = [NONE; NAME];
    let mut kept = String::new();
    let mut put = |head: &[u8], codes: &dyn Fn(char) -> Vec<u8>| {
        out[..head.len()].copy_from_slice(head);
        let mut at = head.len();
        for c in clean.chars() {
            let code = codes(c);
            if at + code.len() > NAME {
                break;
            }
            out[at..at + code.len()].copy_from_slice(&code);
            at += code.len();
            kept.push(c);
        }
    };
    if clean.chars().all(|c| to_gsm(c).is_some()) {
        put(&[], &|c| to_gsm(c).unwrap());
        return (out, kept);
    }
    // One byte for a character if all outside the GSM alphabet are from the same half page of Unicode,
    // such as Cyrillic; otherwise two.
    let page = clean.chars().find(|c| to_gsm(*c).is_none()).map_or(0, |c| c as u32 >> 7);
    let near = |c: char| c as u32 >> 7 == page && page < 0x100;
    if clean.chars().all(|c| near(c) || to_gsm(c).is_some()) {
        let code = |c| if near(c) { vec![0x80 | (c as u32 & 0x7f) as u8] } else { to_gsm(c).unwrap() };
        put(&[0x81, 0, page as u8], &code);
        // The number of bytes that follow.
        out[1] = kept.chars().map(|c| code(c).len()).sum::<usize>() as u8;
        return (out, kept);
    }
    put(&[0x80], &|c| {
        let mut units = [0; 2];
        c.encode_utf16(&mut units).iter().flat_map(|u| u.to_be_bytes()).collect()
    });
    (out, kept)
}

fn decode_name(bytes: &[u8]) -> String {
    let wide = |base: u32, codes: &[u8]| {
        let mut out = String::new();
        let mut rest = codes;
        while let [b, more @ ..] = rest {
            rest = more;
            match b {
                0x80.. => out.push(char::from_u32(base + (*b as u32 & 0x7f)).unwrap_or(' ')),
                0x1b if !more.is_empty() => {
                    out += &from_gsm(&codes[codes.len() - more.len() - 1..][..2]);
                    rest = &more[1..];
                }
                _ => out += &from_gsm(&[*b]),
            }
        }
        out
    };
    match bytes {
        [0x80, codes @ ..] => {
            let units: Vec<u16> = codes.chunks_exact(2).map(|u| u16::from_be_bytes([u[0], u[1]])).take_while(|u| *u != 0xffff).collect();
            String::from_utf16_lossy(&units)
        }
        [0x81, n, base, codes @ ..] => wide((*base as u32) << 7, &codes[..codes.len().min(*n as usize)]),
        [0x82, n, high, low, codes @ ..] => wide((*high as u32) << 8 | *low as u32, &codes[..codes.len().min(*n as usize)]),
        _ => from_gsm(bytes.split(|b| *b == NONE).next().unwrap()),
    }
}

/// Without the marks people put between digits: the digits, and whether a plus came first.
fn clean_number(number: &str) -> Result<(String, bool), Refusal> {
    let mut digits = String::new();
    let mut plus = false;
    for c in number.chars() {
        match c {
            '0'..='9' | '*' | '#' => digits.push(c),
            '+' if digits.is_empty() && !plus => plus = true,
            'p' | 'P' | 'w' | 'W' | ',' | ';' if !digits.is_empty() => digits.push('p'),
            '-' | '.' | '/' | '(' | ')' | '\u{2010}'..='\u{2015}' => {}
            c if c.is_whitespace() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}') => {}
            _ => return Err(Refusal::NotANumber),
        }
    }
    match digits.len() {
        0 if plus => Err(Refusal::NotANumber),
        0 => Err(Refusal::NoNumber),
        1..=DIGITS => Ok((digits, plus)),
        _ => Err(Refusal::TooLong),
    }
}

fn digits(bytes: &[u8]) -> String {
    let nibbles = bytes.iter().flat_map(|b| [b & 15, b >> 4]);
    nibbles.take_while(|n| *n != 15).map(|n| b"0123456789*#p??"[n as usize] as char).collect()
}

impl Sim {
    fn contact(&self, place: usize, record: &[u8]) -> Option<Contact> {
        let (name, number) = record.split_at(record.len().checked_sub(14)?);
        let name = decode_name(name);
        // The length counts the type and the bytes of digits.
        let [length, kind, bytes @ .., _, extension] = number else { return None };
        let mut out = String::new();
        if (2..=11).contains(length) {
            if kind & 0x70 == 0x10 {
                out.push('+');
            }
            out += &digits(&bytes[..*length as usize - 1]);
            let more = (*extension as usize).checked_sub(1).and_then(|n| self.records(TELECOM, EXTENSIONS).nth(n));
            if let Some([2, length, rest @ ..]) = more.filter(|_| *extension != NONE) {
                out += &digits(&rest[..(*length as usize).min(10)]);
            }
        }
        (!name.is_empty() || !out.is_empty()).then_some(Contact { place, name, number: out })
    }

    pub fn contacts(&self) -> Vec<Contact> {
        self.records(TELECOM, ADN).enumerate().filter_map(|(i, r)| self.contact(i, r)).collect()
    }

    /// Add a contact in the first free place. Returns it as stored: its name may have been too long.
    pub fn add_contact(&mut self, name: &str, number: &str) -> Result<Contact, Refusal> {
        let (digits, plus) = clean_number(number)?;
        let free = self.records(TELECOM, ADN).enumerate().find(|(i, r)| self.contact(*i, r).is_none());
        let place = free.map(|(i, _)| i).ok_or(Refusal::Full)?;
        let (stored, name) = encode_name(name);
        let packed = swapped(&digits);
        let mut record = stored.to_vec();
        record.extend([packed.len() as u8 + 1, if plus { INTERNATIONAL } else { OTHER_NUMBER }]);
        record.extend(packed);
        record.resize(NAME + 14, NONE);
        self.set_record(TELECOM, ADN, place, &record);
        Ok(Contact { place, name, number: format!("{}{digits}", if plus { "+" } else { "" }) })
    }

    /// Returns whether there was one.
    pub fn remove_contact(&mut self, place: usize) -> bool {
        let Some(record) = self.records(TELECOM, ADN).nth(place).filter(|r| self.contact(place, r).is_some()) else { return false };
        let (size, extension) = (record.len(), record[record.len() - 1]);
        self.set_record(TELECOM, ADN, place, &vec![NONE; size]);
        if (1..NONE).contains(&extension) {
            self.set_record(TELECOM, EXTENSIONS, extension as usize - 1, &[&[0][..], &[NONE; 12]].concat());
        }
        true
    }

    /// Add everyone in a contacts file. A SIM card has one number to a name, so someone with several
    /// gets several entries.
    pub fn import(&mut self, file: &[u8]) -> Import {
        let mut report = Import::default();
        for (name, numbers) in read_vcards(file) {
            let shown = if name.is_empty() { "a contact without a name".to_string() } else { name.clone() };
            if numbers.is_empty() {
                report.left_out.push((shown.clone(), Refusal::NoNumber));
            }
            for number in numbers {
                let name = if name.is_empty() { &number } else { &name };
                let same = clean_number(&number).is_ok_and(|(digits, plus)| {
                    let (digits, kept) = (format!("{}{digits}", if plus { "+" } else { "" }), encode_name(name).1);
                    self.contacts().iter().any(|c| c.name == kept && c.number == digits)
                });
                if same {
                    report.known += 1;
                    continue;
                }
                match self.add_contact(name, &number) {
                    Ok(stored) => {
                        report.added += 1;
                        if stored.name != name.trim() {
                            report.shortened.push((name.clone(), stored.name));
                        }
                    }
                    Err(why) => report.left_out.push((shown.clone(), why)),
                }
            }
        }
        report
    }

    /// All contacts as a contacts file.
    pub fn export(&self) -> String {
        let escape = |text: &str| text.replace('\\', "\\\\").replace(',', "\\,").replace(';', "\\;");
        self.contacts()
            .iter()
            .map(|c| {
                let name = escape(&c.name);
                format!("BEGIN:VCARD\r\nVERSION:3.0\r\nN:;{name};;;\r\nFN:{name}\r\nTEL:{}\r\nEND:VCARD\r\n", c.number)
            })
            .collect()
    }
}

/// What became of a contacts file.
#[derive(Default, Debug, PartialEq)]
pub struct Import {
    pub added: usize,
    /// On the card before.
    pub known: usize,
    /// Names that did not fit, and what is left of them.
    pub shortened: Vec<(String, String)>,
    pub left_out: Vec<(String, Refusal)>,
}

impl std::fmt::Display for Import {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let entries = |n: usize| format!("{n} contact{}", if n == 1 { "" } else { "s" });
        if *self == Self::default() {
            return write!(f, "There are no contacts in this file.");
        }
        write!(f, "{} added.", entries(self.added))?;
        if self.known > 0 {
            write!(f, " {} already on the SIM card.", entries(self.known))?;
        }
        for (long, short) in &self.shortened {
            write!(f, "\nThe name {long} is stored as {short}.")?;
        }
        for (name, why) in &self.left_out {
            write!(f, "\nNot added: {name}, because {why}.")?;
        }
        Ok(())
    }
}

fn text(bytes: &[u8]) -> String {
    let wide = |bytes: &[u8], join: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&bytes.chunks_exact(2).map(|u| join([u[0], u[1]])).collect::<Vec<_>>())
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => text(rest),
        // Old files that do not say so are mostly Latin-1.
        _ => String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| bytes.iter().map(|b| *b as char).collect()),
    }
}

fn quoted_printable(value: &str) -> String {
    let mut out = Vec::new();
    let mut rest = value.as_bytes();
    while let [b, more @ ..] = rest {
        rest = more;
        let code = match (b, more) {
            (b'=', [a, b, ..]) => std::str::from_utf8(&[*a, *b]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()),
            _ => None,
        };
        out.push(code.unwrap_or(*b));
        if code.is_some() {
            rest = &more[2..];
        }
    }
    text(&out)
}

/// Split at a separator that is not escaped, and take the escapes away.
fn fields(value: &str, separator: char) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.last_mut().unwrap().push(' '),
                Some(c) => out.last_mut().unwrap().push(c),
                None => {}
            },
            c if c == separator => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

/// Names and numbers of everyone in a contacts file.
fn read_vcards(file: &[u8]) -> Vec<(String, Vec<String>)> {
    let file = text(file);
    // Put folded lines together again.
    let mut lines: Vec<String> = Vec::new();
    let mut soft = false;
    for line in file.lines() {
        match lines.last_mut() {
            Some(last) if soft => {
                last.pop();
                *last += line;
            }
            Some(last) if line.starts_with([' ', '\t']) => *last += &line[1..],
            _ => lines.push(line.to_string()),
        }
        let head = lines.last().unwrap().split(':').next().unwrap().to_ascii_uppercase();
        soft = line.ends_with('=') && head.contains("QUOTED-PRINTABLE");
    }
    let mut out = Vec::new();
    let (mut full, mut parts, mut numbers) = (String::new(), String::new(), Vec::new());
    for line in lines {
        let Some((head, value)) = line.split_once(':') else { continue };
        let head = head.to_ascii_uppercase();
        let property = head.split(';').next().unwrap();
        let property = property.rsplit('.').next().unwrap();
        let value = if head.contains("QUOTED-PRINTABLE") { quoted_printable(value) } else { value.to_string() };
        match property {
            "BEGIN" => (full, parts, numbers) = Default::default(),
            // Something to show, whether or not the separators are escaped as they should be.
            "FN" => full = fields(&value, '\0').concat().trim().to_string(),
            "N" => {
                let parts_of = fields(&value, ';');
                let part = |i: usize| parts_of.get(i).map_or("", |s| s.trim());
                parts = [part(1), part(2), part(0)].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" ");
            }
            "TEL" => {
                let number = fields(&value, '\0').concat();
                let number = number.trim();
                let number = number.strip_prefix("tel:").unwrap_or(number);
                if !number.is_empty() {
                    numbers.push(number.to_string());
                }
            }
            "END" => {
                let name = if full.is_empty() { &parts } else { &full };
                out.push((name.clone(), std::mem::take(&mut numbers)));
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::CONTACTS;

    #[test]
    fn the_alphabet_has_128_characters() {
        assert_eq!(ALPHABET.chars().count(), 128);
        assert_eq!((to_gsm('A'), to_gsm('a'), to_gsm('à'), to_gsm(' ')), (Some(vec![65]), Some(vec![97]), Some(vec![127]), Some(vec![32])));
    }

    #[test]
    fn names_of_all_kinds_come_back() {
        for (name, kept) in [
            ("Ann", "Ann"),
            ("Peña @[€]", "Peña @[€]"),
            ("José Ñandú @[€]", "José Ñandú @["),
            ("Eighteen letters!!", "Eighteen letters!!"),
            ("Nineteen characters", "Nineteen character"),
            ("Анна [дома] Ивано", "Анна [дома] И"),
            ("日本語の名前は長い", "日本語の名前は長"),
            ("a😀bcd efg", "a😀bcd e"),
            ("tab\there", "tab here"),
        ] {
            let (bytes, said) = encode_name(name);
            assert_eq!((decode_name(&bytes).as_str(), said.as_str()), (kept, kept));
        }
        assert_eq!(decode_name(&[0x82, 3, 0x05, 0x30, 0x2d, 0x82, 0xd3, 0x2d, 0xff]), "-\u{532}\u{583}");
    }

    #[test]
    fn contacts_are_added_and_removed() {
        let mut sim = Sim::new();
        assert!(sim.contacts().is_empty() && !sim.remove_contact(0));
        sim.add_contact("Ann", "+1 (555) 010-0123").unwrap();
        let bob = sim.add_contact("Bob", "*100#").unwrap();
        assert_eq!((bob.place, bob.number.as_str()), (1, "*100#"));
        let record = sim.records(TELECOM, ADN).next().unwrap();
        assert_eq!(record[NAME..], [7, 0x91, 0x51, 0x55, 0x10, 0x00, 0x21, 0xf3, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(sim.contacts()[0].number, "+15550100123");
        assert!(sim.remove_contact(0));
        assert_eq!(sim.contacts(), [bob]);
        assert_eq!(sim.add_contact("Eve", "5550100,12").unwrap().number, "5550100p12");
        for (number, why) in [("", Refusal::NoNumber), ("call me", Refusal::NotANumber), ("123456789012345678901", Refusal::TooLong)] {
            assert_eq!(sim.add_contact("X", number), Err(why));
        }
        while sim.contacts().len() < CONTACTS {
            sim.add_contact("", "1").unwrap();
        }
        assert_eq!(sim.add_contact("X", "1"), Err(Refusal::Full));
    }

    #[test]
    fn long_numbers_from_the_phone_are_read_whole() {
        let mut sim = Sim::new();
        sim.add_contact("Long", "12345678901234567890").unwrap();
        let mut record = sim.records(TELECOM, ADN).next().unwrap().to_vec();
        record[NAME + 13] = 2;
        sim.set_record(TELECOM, ADN, 0, &record);
        sim.set_record(TELECOM, EXTENSIONS, 1, &[2, 2, 0x21, 0xf3, 255, 255, 255, 255, 255, 255, 255, 255, 255]);
        assert_eq!(sim.contacts()[0].number, "12345678901234567890123");
        sim.remove_contact(0);
        assert_eq!(sim.records(TELECOM, EXTENSIONS).nth(1).unwrap()[..2], [0, 255]);
    }

    #[test]
    fn contacts_files_go_in_and_out() {
        let file = "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Doe;Jane;;;\r\nitem1.TEL;type=CELL:+1 555 010 0123\r\nTEL:555 0100\r\nPHOTO;ENCODING=b:AAAA\r\n BBBB\r\nEND:VCARD\r\n\
            BEGIN:VCARD\nVERSION:2.1\nFN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Jos=C3=A9 =\n=C3=91and=C3=BA\nTEL;CELL:5550101\nEND:VCARD\n\
            BEGIN:VCARD\nVERSION:4.0\nFN:Smith\\, Alexander the\n  Great\nTEL;VALUE=uri:tel:+1-555-0102\nEND:VCARD\n\
            BEGIN:VCARD\nFN:No Number\nEND:VCARD\n";
        let mut sim = Sim::new();
        let report = sim.import(file.as_bytes());
        assert_eq!(report.added, 4);
        assert_eq!(report.shortened, [("Smith, Alexander the Great".into(), "Smith, Alexander t".into())]);
        assert_eq!(report.left_out, [("No Number".into(), Refusal::NoNumber)]);
        let all: Vec<_> = sim.contacts().into_iter().map(|c| (c.name, c.number)).collect();
        assert_eq!(all[0], ("Jane Doe".into(), "+15550100123".into()));
        assert_eq!(all[1], ("Jane Doe".into(), "5550100".into()));
        assert_eq!(all[2].0, "José Ñandú");
        sim.add_contact("Semi; colon \\ slash", "1").unwrap();
        let mut other = Sim::new();
        assert_eq!(other.import(sim.export().as_bytes()).added, 5);
        assert_eq!(other.contacts(), sim.contacts());
        assert_eq!(other.import(sim.export().as_bytes()), Import { known: 5, ..Default::default() });
        // Latin-1, unmarked.
        other.import(b"BEGIN:VCARD\nFN:Andr\xe9\nTEL:12\nEND:VCARD");
        assert_eq!(other.contacts().pop().unwrap().name, "André");
        assert_eq!(other.import(b"nothing").to_string(), "There are no contacts in this file.");
    }
}
