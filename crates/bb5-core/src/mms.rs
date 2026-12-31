//! Picture messages (MMS), as phones and the operator's message server speak of them over HTTP: the
//! format of OMA MMS Encapsulation 1.2, and as much of WSP as it needs. And that server, for our network.

use crate::state::state;
use std::collections::BTreeMap;

/// The server's name, which the firmware knows.
pub const SERVER: &str = "mmsc.cingular.com";
pub const KIND: &str = "application/vnd.wap.mms-message";
/// The most parts of a message that are looked at.
const PARTS: usize = 50;
/// The longest name of a file.
const NAME: usize = 60;

/// Fields, and values of the first one: what a message is for.
const FOR: u8 = 0x8c;
const SEND: u8 = 0x80;
const TAKEN: u8 = 0x81;
const NOTIFY: u8 = 0x82;
const RESPONSE: u8 = 0x83;
const MESSAGE: u8 = 0x84;
const CONFIRMED: u8 = 0x85;
const BLIND_COPY: u8 = 0x81;
const COPY: u8 = 0x82;
const PLACE: u8 = 0x83;
const CONTENT: u8 = 0x84;
const DATE: u8 = 0x85;
const EXPIRES: u8 = 0x88;
const FROM: u8 = 0x89;
const CLASS: u8 = 0x8a;
const NUMBER: u8 = 0x8b;
const VERSION: u8 = 0x8d;
const SIZE: u8 = 0x8e;
const RESULT: u8 = 0x92;
const STATUS: u8 = 0x95;
const SUBJECT: u8 = 0x96;
const TO: u8 = 0x97;
const TRANSACTION: u8 = 0x98;
/// What becomes of a message, by the phone: it has it, or does not want it.
const RETRIEVED: u8 = 0x81;
const REJECTED: u8 = 0x82;
const VERSION_1_2: u8 = 0x92;
const PERSONAL: u8 = 0x80;
/// Kinds of content that have a number.
const KINDS: [(u8, &str); 9] = [
    (0x02, "text/html"),
    (0x03, "text/plain"),
    (0x06, "text/x-vcalendar"),
    (0x07, "text/x-vcard"),
    (0x1d, "image/gif"),
    (0x1e, "image/jpeg"),
    (0x20, "image/png"),
    (0x23, "multipart/mixed"),
    (0x33, "multipart/related"),
];
const UTF_8: u8 = 0xea;
const LAYOUT: &str = "application/smil";

/// A file in a message.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Attachment {
    pub name: String,
    pub kind: String,
    /// Empty once there was no more room for it.
    pub data: Vec<u8>,
}
state!(Attachment { name, kind, data });

/// The kind of a picture that phones and browsers can show, by how it begins.
pub fn picture(data: &[u8]) -> Option<&'static str> {
    [(&b"\xff\xd8\xff"[..], "image/jpeg"), (b"\x89PNG\r\n\x1a\n", "image/png"), (b"GIF8", "image/gif")].into_iter().find(|(start, _)| data.starts_with(start)).map(|(_, kind)| kind)
}

/// The kind of a tune or sound that the phone plays, by how it begins, and how names of such files end.
pub fn tune(data: &[u8]) -> Option<(&'static str, &'static str)> {
    let at = |place: usize, what: &[u8]| data.get(place..).is_some_and(|d| d.starts_with(what));
    let bits = |mask: u8, is: u8| data.len() > 2 && data[0] == 0xff && data[1] & mask == is;
    if at(0, b"MThd") {
        Some(("audio/midi", "mid"))
    } else if at(0, b"#!AMR\n") {
        Some(("audio/amr", "amr"))
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        Some(("audio/x-wav", "wav"))
    } else if at(0, b"ID3") || bits(0xe6, 0xe2) {
        Some(("audio/mpeg", "mp3"))
    } else if bits(0xf6, 0xf0) {
        Some(("audio/aac", "aac"))
    } else if at(4, b"ftyp") {
        // Such files hold sound, video or both: each track says what it is.
        let tracks: Vec<&[u8]> = data.windows(16).filter(|w| w.starts_with(b"hdlr")).map(|w| &w[12..]).collect();
        (tracks.contains(&&b"soun"[..]) && !tracks.contains(&&b"vide"[..])).then_some(("audio/mp4", "m4a"))
    } else {
        None
    }
}

/// What the phone says to the server.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Said {
    /// A message for these, and the name of this exchange.
    Send(Vec<u8>, Message),
    /// What became of the message with this name: whether it has it.
    Settled(Vec<u8>, bool),
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Message {
    pub to: Vec<String>,
    pub subject: String,
    pub words: String,
    pub attachments: Vec<Attachment>,
}
state!(Message { to, subject, words, attachments });

// Writing.

/// A number in as many bytes of seven bits as it takes.
fn seven(n: usize) -> Vec<u8> {
    let mut out = vec![n as u8 & 0x7f];
    let mut rest = n >> 7;
    while rest > 0 {
        out.insert(0, rest as u8 | 0x80);
        rest >>= 7;
    }
    out
}

/// A number with its length.
fn long(n: u32) -> Vec<u8> {
    let bytes = n.to_be_bytes();
    let from = bytes.iter().position(|b| *b != 0).unwrap_or(3);
    [&[4 - from as u8], &bytes[from..]].concat()
}

fn with_length(value: &[u8]) -> Vec<u8> {
    let length = if value.len() < 31 { vec![value.len() as u8] } else { [vec![31], seven(value.len())].concat() };
    [&length, value].concat()
}

fn ended(text: &str) -> Vec<u8> {
    [text.as_bytes(), &[0]].concat()
}

/// Words that may have letters of any kind.
fn words(text: &str) -> Vec<u8> {
    if text.is_ascii() { ended(text) } else { with_length(&[&[UTF_8], &ended(text)[..]].concat()) }
}

/// An address in the server's form. `from` is a number, or a name or email address in its place.
fn sender(from: &str) -> Vec<u8> {
    let address = if from.chars().any(|c| c.is_alphabetic() || c == '@') { from.trim().to_string() } else { from.chars().filter(|c| !c.is_whitespace() && !"()-".contains(*c)).collect::<String>() + "/TYPE=PLMN" };
    [&[FROM], &with_length(&[&[0x80], &words(&address)[..]].concat())[..]].concat()
}

/// The field for a subject, if there is one.
fn about(subject: &str) -> Vec<u8> {
    if subject.is_empty() { Vec::new() } else { [vec![SUBJECT], words(subject)].concat() }
}

/// Tell the phone of a message for it: the contents of a text to its program for messages.
fn notification(name: &str, from: &str, subject: &str, size: usize) -> Vec<u8> {
    let place = format!("http://{SERVER}/{name}");
    // Pushed, with a head of three bytes: this kind of message, for the program with number 4.
    let head = [1, 6, 3, 0xbe, 0xaf, 0x84];
    // It stays for a week from now on.
    let expires = with_length(&[&[0x81], &long(7 * 86_400)[..]].concat());
    [&head[..], &[FOR, NOTIFY, TRANSACTION], &ended(name), &[VERSION, VERSION_1_2], &sender(from), &about(subject), &[CLASS, PERSONAL, SIZE], &long(size as u32), &[EXPIRES], &expires, &[PLACE], &ended(&place)].concat()
}

fn part(kind: &[u8], name: &str, data: &[u8]) -> Vec<u8> {
    let head = [kind, &[0x8e], &ended(name), &[0xc0, 0x22], &ended(&format!("<{name}>"))].concat();
    [seven(head.len()), seven(data.len()), head, data.to_vec()].concat()
}

/// A message for the phone: words, a picture, a tune, whatever there is of them, and how to show them on its screen.
fn message(name: &str, from: &str, subject: &str, text: &str, files: &[Attachment], time: i64) -> Vec<u8> {
    let (high, region, shown) = if text.is_empty() {
        (260, "", "")
    } else if files.is_empty() {
        (0, "<region id=\"Text\" left=\"0\" top=\"0\" width=\"240\" height=\"260\" fit=\"scroll\"/>", "<text src=\"words.txt\" region=\"Text\"/>")
    } else {
        (200, "<region id=\"Text\" left=\"0\" top=\"200\" width=\"240\" height=\"60\" fit=\"scroll\"/>", "<text src=\"words.txt\" region=\"Text\"/>")
    };
    let sounds = |f: &Attachment| f.kind.starts_with("audio/");
    let media: Vec<String> = files
        .iter()
        .map(|f| if sounds(f) { format!("<audio src=\"{}\"/>", f.name) } else { format!("<img src=\"{}\" region=\"Image\"/>", f.name) })
        .collect();
    // A tune sets the time itself.
    let lasts = if files.iter().any(sounds) { "" } else { " dur=\"8s\"" };
    let image = if files.is_empty() { String::new() } else { format!("<region id=\"Image\" left=\"0\" top=\"0\" width=\"240\" height=\"{high}\" fit=\"meet\"/>") };
    let layout = format!(
        "<smil><head><layout><root-layout width=\"240\" height=\"260\"/>{image}{region}</layout></head>\
         <body><par{lasts}>{}{shown}</par></body></smil>",
        media.concat()
    );
    let mut parts = vec![part(&ended(LAYOUT), "layout.smil", layout.as_bytes())];
    for file in files {
        let kind = KINDS.iter().find(|k| k.1 == file.kind).map_or(ended(&file.kind), |k| vec![k.0 | 0x80]);
        parts.push(part(&kind, &file.name, &file.data));
    }
    if !text.is_empty() {
        parts.push(part(&[3, 0x83, 0x81, UTF_8], "words.txt", text.as_bytes()));
    }
    let content = with_length(&[&[0xb3, 0x89], &ended(LAYOUT)[..], &[0x8a], &ended("<layout.smil>")].concat());
    let head = [&[FOR, MESSAGE, TRANSACTION], &ended(name)[..], &[VERSION, VERSION_1_2, DATE], &long(time.clamp(0, u32::MAX as i64) as u32), &sender(from), &about(subject), &[CLASS, PERSONAL, CONTENT], &content].concat();
    [head, seven(parts.len()), parts.concat()].concat()
}

/// The server has taken the phone's message, and calls it that.
fn taken(transaction: &[u8], name: &str) -> Vec<u8> {
    [&[FOR, TAKEN, TRANSACTION], transaction, &[0, VERSION, VERSION_1_2, RESULT, 0x80, NUMBER], &ended(name)].concat()
}

// Reading. Whatever the phone sends, it is read as far as it makes sense.

#[derive(Clone, Copy)]
enum Value<'a> {
    Short(u8),
    Text(&'a [u8]),
    Long(&'a [u8]),
}

fn take<'a>(from: &mut &'a [u8], length: usize) -> Option<&'a [u8]> {
    let (first, rest) = from.split_at_checked(length)?;
    *from = rest;
    Some(first)
}

fn read_seven(from: &mut &[u8]) -> Option<usize> {
    let mut n = 0;
    for _ in 0..4 {
        let b = take(from, 1)?[0];
        n = n << 7 | (b & 0x7f) as usize;
        if b & 0x80 == 0 {
            return Some(n);
        }
    }
    None
}

fn read_text<'a>(from: &mut &'a [u8]) -> Option<&'a [u8]> {
    let end = from.iter().position(|b| *b == 0)?;
    let text = take(from, end + 1)?;
    // A sign that says that what follows is text.
    Some(text[..end].strip_prefix(&[0x7f]).or(text[..end].strip_prefix(b"\"")).unwrap_or(&text[..end]))
}

fn value<'a>(from: &mut &'a [u8]) -> Option<Value<'a>> {
    Some(match *from.first()? {
        n @ 0..=30 => {
            take(from, 1)?;
            Value::Long(take(from, n as usize)?)
        }
        31 => {
            take(from, 1)?;
            let length = read_seven(from)?;
            Value::Long(take(from, length)?)
        }
        32..=127 => Value::Text(read_text(from)?),
        n => {
            take(from, 1)?;
            Value::Short(n)
        }
    })
}

/// The number of an alphabet, short or long.
fn number(v: Value) -> u32 {
    match v {
        Value::Short(n) => (n & 0x7f) as u32,
        Value::Long(n) => n.iter().fold(0, |sum: u32, b| sum << 8 | *b as u32),
        Value::Text(_) => 0,
    }
}

/// Letters in one of the alphabets that have a number (IANA's), or else in UTF-8.
fn letters(data: &[u8], alphabet: u32) -> String {
    match alphabet {
        4 => data.iter().map(|b| *b as char).collect(),
        1000 | 1015 => String::from_utf16_lossy(&data.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

fn read_words(v: Value) -> String {
    match v {
        Value::Text(text) => letters(text, 0),
        Value::Long(mut inside) => {
            let alphabet = value(&mut inside).map_or(0, number);
            let text = if matches!(alphabet, 1000 | 1015) { inside.strip_suffix(&[0, 0]).unwrap_or(inside) } else { read_text(&mut inside).unwrap_or_default() };
            letters(text, alphabet)
        }
        Value::Short(_) => String::new(),
    }
}

/// What a content is, the alphabet if it is told, and its name if it has one.
fn read_kind(v: Value) -> (String, u32, Option<String>) {
    let named = |v: Value| match v {
        Value::Short(n) => KINDS.iter().find(|k| k.0 == n & 0x7f).map_or("application/octet-stream", |k| k.1).to_string(),
        Value::Text(text) => letters(text, 0).to_ascii_lowercase(),
        Value::Long(_) => String::new(),
    };
    let Value::Long(mut inside) = v else { return (named(v), 0, None) };
    let kind = value(&mut inside).map_or(String::new(), named);
    let (mut alphabet, mut name) = (0, None);
    while let (Some(key), Some(v)) = (value(&mut inside), value(&mut inside)) {
        match (key, v) {
            (Value::Short(0x81), v) => alphabet = number(v),
            (Value::Short(0x85 | 0x86 | 0x97 | 0x98), Value::Text(text)) => name = Some(letters(text, 0)),
            _ => {}
        }
    }
    (kind, alphabet, name)
}

/// A name that is good for a file anywhere, and stays in its folder.
pub fn plain(name: &str) -> String {
    let name: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).take(NAME).collect();
    let name = name.trim().trim_start_matches('.').trim_end_matches('.');
    if name.is_empty() { "file".into() } else { name.into() }
}

/// What is in a message with several parts.
fn read_parts(mut from: &[u8], out: &mut Message) -> Option<()> {
    let count = read_seven(&mut from)?;
    for _ in 0..count.min(PARTS) {
        let (head, data) = (read_seven(&mut from)?, read_seven(&mut from)?);
        let (mut head, data) = (take(&mut from, head)?, take(&mut from, data)?);
        let (kind, alphabet, mut name) = read_kind(value(&mut head)?);
        while !head.is_empty() {
            // Fields have a number or a name.
            let (Some(field), Some(v)) = (value(&mut head), value(&mut head)) else { break };
            if let (Value::Short(0x8e), Value::Text(place)) = (field, v) {
                name = Some(letters(place, 0));
            }
        }
        out.part(kind, alphabet, name, data);
    }
    Some(())
}

impl Message {
    fn part(&mut self, kind: String, alphabet: u32, name: Option<String>, data: &[u8]) {
        if kind == "text/plain" {
            let text = letters(data, alphabet);
            if !self.words.is_empty() && !text.is_empty() {
                self.words.push('\n');
            }
            self.words += &text;
        } else if kind != LAYOUT {
            let kind = kind.chars().filter(|c| !c.is_control()).collect();
            self.attachments.push(Attachment { name: plain(&name.unwrap_or_default()), kind, data: data.to_vec() });
        }
    }
}

/// Read what the phone says.
pub fn read(mut from: &[u8]) -> Option<Said> {
    let (mut what, mut status, mut transaction, mut message) = (0, 0, Vec::new(), Message::default());
    while !from.is_empty() {
        let field = value(&mut from)?;
        let v = value(&mut from)?;
        match (field, v) {
            (Value::Short(FOR), Value::Short(n)) => what = n,
            (Value::Short(STATUS), Value::Short(n)) => status = n,
            (Value::Short(TRANSACTION), Value::Text(name)) => transaction = name.to_vec(),
            (Value::Short(SUBJECT), v) => message.subject = read_words(v),
            (Value::Short(TO | COPY | BLIND_COPY), v) => {
                let address = read_words(v);
                message.to.push(address.split("/TYPE=").next().unwrap_or("").to_string());
            }
            (Value::Short(CONTENT), v) => {
                let (kind, alphabet, name) = read_kind(v);
                if kind.contains("multipart") {
                    // As much as there is.
                    let _ = read_parts(from, &mut message);
                } else {
                    message.part(kind, alphabet, name, from);
                }
                break;
            }
            _ => {}
        }
    }
    match (what, status) {
        (SEND, _) => Some(Said::Send(transaction, message)),
        (CONFIRMED, _) | (RESPONSE, RETRIEVED) => Some(Said::Settled(transaction, true)),
        (RESPONSE, REJECTED) => Some(Said::Settled(transaction, false)),
        _ => None,
    }
}

/// The operator's server: it keeps messages until the phone has them.
#[derive(Default)]
pub struct Server {
    /// For the phone, by the numbers of their texts.
    waiting: BTreeMap<u32, Vec<u8>>,
    count: u32,
    /// From the phone, and what became of those for it.
    pub arrived: Vec<Message>,
    pub settled: Vec<(u32, bool)>,
}
state!(Server { waiting, count, arrived, settled });

impl Server {
    /// After the phone has started again.
    pub fn restarted(&mut self) -> Server {
        std::mem::take(self)
    }

    /// Take a message for the phone. Returns what a text has to tell it.
    pub fn post(&mut self, number: u32, from: &str, subject: &str, text: &str, files: &[Attachment], time: i64) -> Vec<u8> {
        let name = format!("m{number}");
        let message = message(&name, from, subject, text, files, time);
        let notification = notification(&name, from, subject, message.len());
        self.waiting.insert(number, message);
        notification
    }

    pub fn waits(&self, number: u32) -> bool {
        self.waiting.contains_key(&number)
    }

    pub fn forget(&mut self, number: u32) {
        self.waiting.remove(&number);
    }

    /// The phone asks for a message.
    pub fn fetch(&self, path: &str) -> Option<Vec<u8>> {
        self.waiting.get(&path.strip_prefix("/m")?.parse().ok()?).cloned()
    }

    /// The phone says something. Returns the answer, or nothing if it makes no sense.
    pub fn hear(&mut self, body: &[u8]) -> Vec<u8> {
        match read(body) {
            Some(Said::Send(transaction, message)) => {
                self.count += 1;
                self.arrived.push(message);
                taken(&transaction, &format!("p{}", self.count))
            }
            Some(Said::Settled(name, has)) => {
                let number = std::str::from_utf8(&name).ok().and_then(|n| n.strip_prefix('m')?.parse().ok());
                if let Some(number) = number.filter(|n| self.waiting.remove(n).is_some()) {
                    self.settled.push((number, has));
                }
                Vec::new()
            }
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture_of(data: &[u8]) -> Attachment {
        Attachment { name: "a.jpg".into(), kind: "image/jpeg".into(), data: data.to_vec() }
    }

    /// As the phone sent one, with another picture in it.
    fn from_the_phone() -> Vec<u8> {
        let smil = b"<smil>\r\n<body></body>\r\n</smil>\r\n";
        let head = b"\x8c\x80\x9801\0\x8d\x92\x89\x01\x81\x97\x13\xea5551234/TYPE=PLMN\0\x88\x05\x81\x03\x09:\x80\x84\x1c\xb3\x89application/smil\0\x8a<TTuSW>\0\x03";
        let first = b"\x1f!application/smil\0\x8601smil\0\x8501smil\0\x8e01smil\0\xc0\"<TTuSW>\0";
        let second = b"(\x03\x1b\x83\x81\xea\x86Text01.txt\0\x85Text01.txt\0\x8eText01.txt\0H\xc3\xa4";
        let third = b"\x1d\x9e\x86Image000.jpg\0\x85Image000.jpg\0\x8eImage000.jpg\0";
        // The lengths of the first and third heads and contents.
        let (one, three) = ([first.len() as u8, smil.len() as u8], [44, 4]);
        [&head[..], &one, first, smil, second, &three, third, b"\xff\xd8\xff\xd9"].concat()
    }

    #[test]
    fn a_message_from_the_phone() {
        let mut server = Server::default();
        let answer = server.hear(&from_the_phone());
        assert_eq!(answer, b"\x8c\x81\x9801\0\x8d\x92\x92\x80\x8bp1\0");
        let m = &server.arrived[0];
        assert_eq!((&m.to[..], &m.words[..]), (&["5551234".to_string()][..], "H\u{e4}"));
        assert_eq!(m.attachments, [Attachment { name: "Image000.jpg".into(), kind: "image/jpeg".into(), data: b"\xff\xd8\xff\xd9".to_vec() }]);
    }

    #[test]
    fn kinds_of_tunes() {
        let track = |kind: &[u8]| [&b"\0\0\0\x20hdlr\0\0\0\0\0\0\0\0"[..], kind, &[0; 12]].concat();
        let film = |tracks: &[Vec<u8>]| [&b"\0\0\0\x18ftypM4A \0\0\0\0"[..], &tracks.concat()].concat();
        let (sound, video) = (track(b"soun"), track(b"vide"));
        for (data, end) in [
            (b"MThd\0\0\0\x06".to_vec(), "mid"),
            (b"#!AMR\n\x3c".to_vec(), "amr"),
            (b"RIFF\x24\0\0\0WAVEfmt ".to_vec(), "wav"),
            (b"ID3\x04".to_vec(), "mp3"),
            (b"\xff\xfb\x90".to_vec(), "mp3"),
            (b"\xff\xf3\x90".to_vec(), "mp3"),
            (b"\xff\xf1\x50".to_vec(), "aac"),
            (film(&[sound.clone()]), "m4a"),
        ] {
            assert_eq!(tune(&data).map(|t| t.1), Some(end), "{data:x?}");
            assert_eq!(picture(&data), None);
        }
        for data in [film(&[video.clone()]), film(&[sound, video]), film(&[]), b"\xff\xd8\xff".to_vec(), b"OggS".to_vec(), b"RIFF\0\0\0\0AVI ".to_vec(), b"\xff\xfb".to_vec(), vec![]] {
            assert_eq!(tune(&data), None, "{data:x?}");
        }
    }

    #[test]
    fn layouts() {
        let tune = Attachment { name: "b.mid".into(), kind: "audio/midi".into(), data: b"MThd".to_vec() };
        let layout = |files: &[Attachment]| {
            let whole = String::from_utf8_lossy(&message("m1", "1", "", "", files, 0)).into_owned();
            let (from, to) = (whole.find("<body>").unwrap() + 6, whole.find("</body>").unwrap());
            whole[from..to].to_string()
        };
        assert_eq!(layout(&[picture_of(b"x")]), "<par dur=\"8s\"><img src=\"a.jpg\" region=\"Image\"/></par>");
        assert_eq!(layout(&[tune.clone()]), "<par><audio src=\"b.mid\"/></par>");
        assert_eq!(layout(&[picture_of(b"x"), tune]), "<par><img src=\"a.jpg\" region=\"Image\"/><audio src=\"b.mid\"/></par>");
    }

    #[test]
    fn a_message_for_the_phone() {
        let mut server = Server::default();
        let large = vec![7; 70_000];
        let told = server.post(12, "+1 (555) 123", "", "Hé", &[picture_of(&large)], 1_798_500_000);
        assert!(told.windows(33).any(|w| w == b"\x83http://mmsc.cingular.com/m12\0".as_slice()) || told.ends_with(b"\x83http://mmsc.cingular.com/m12\0"));
        assert!(told.windows(17).any(|w| w == b"+1555123/TYPE=PLMN".get(..17).unwrap()));
        let whole = server.fetch("/m12").unwrap();
        // Read it as if the phone had sent it.
        let mut turned = whole.clone();
        turned[1] = SEND;
        let Some(Said::Send(name, m)) = read(&turned) else { panic!() };
        assert_eq!((&name[..], &m.words[..], &m.attachments[..]), (&b"m12"[..], "Hé", &[picture_of(&large)][..]));
        for wrong in ["/", "/m13", "/x", "/m", "m12", "/m12/"] {
            assert_eq!(server.fetch(wrong), None);
        }
        // The phone wants it later, has it, and says so twice.
        assert_eq!(server.hear(b"\x8c\x83\x98m12\0\x8d\x92\x95\x83"), b"");
        assert!(server.settled.is_empty() && server.waits(12));
        for _ in 0..2 {
            server.hear(b"\x8c\x85\x98m12\0\x8d\x92");
        }
        assert!(server.settled == [(12, true)] && !server.waits(12));
        server.post(13, "Weather", "", "", &[picture_of(b"x")], 0);
        server.hear(b"\x8c\x83\x98m13\0\x8d\x92\x95\x82");
        assert_eq!(server.settled[1], (13, false));
    }

    #[test]
    fn mail_for_the_phone() {
        let mut server = Server::default();
        let told = server.post(1, "1@2", "Grüße", "Long", &[], 0);
        let has = |all: &[u8], what: &[u8]| all.windows(what.len()).any(|w| w == what);
        let mut whole = server.fetch("/m1").unwrap();
        for all in [&told, &whole] {
            assert!(has(all, b"\x89\x05\x801@2\0") && has(all, &about("Grüße")));
        }
        whole[1] = SEND;
        let Some(Said::Send(_, m)) = read(&whole) else { panic!() };
        assert_eq!((&m.subject[..], &m.words[..], m.attachments.len()), ("Grüße", "Long", 0));
        assert!(!has(&whole, b"region=\"Image\"") && !has(&server.post(2, "1", "", "x", &[], 0), &[SUBJECT]));
    }

    #[test]
    fn broken_messages_are_harmless() {
        let whole = from_the_phone();
        for i in 0..whole.len() {
            read(&whole[..i]);
            for v in 0..=255 {
                let mut changed = whole.clone();
                changed[i] = v;
                read(&changed);
            }
        }
        // Many parts of nothing.
        let Some(Said::Send(_, m)) = read(&[&[FOR, SEND, CONTENT, 0xa3, 0xff, 0x7f][..], &[1, 0, 0x9e].repeat(5000)].concat()) else { panic!() };
        assert_eq!(m.attachments.len(), PARTS);
    }

    #[test]
    fn names_and_letters() {
        for (name, good) in [("a b.jpg", "a b.jpg"), ("../../x", "_.._x"), ("C:\\x\n", "C__x_"), ("..", "file"), ("", "file"), ("./.x", "_.x")] {
            assert_eq!(plain(name), good);
        }
        assert_eq!(read_words(Value::Long(b"\x84\xe9\0")), "é");
        assert_eq!(read_words(Value::Long(b"\x02\x03\xe8\x04\x3f\0\0")), "\u{43f}");
        assert_eq!([seven(127), seven(128), seven(300_000)], [vec![0x7f], vec![0x81, 0], vec![0x92, 0xa7, 0x60]]);
        assert_eq!((long(0), long(256)), (vec![1, 0], vec![2, 1, 0]));
        assert_eq!((picture(b"GIF89a"), picture(b"<svg")), (Some("image/gif"), None));
    }
}
