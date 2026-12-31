//! What is typed in the terminal the emulator was started from, and what it says there.

use bb5_core::frontend::local_time;
use bb5_core::mms::Attachment;
use bb5_core::network::{fetching, Fate, Network, Text};
use std::io::{BufRead, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

const HELP: &str = "Type here to text the phone:
  text 5551234 Words      from a number
  text \"My Bank\" Words    from a name of up to 11 characters; quotes are for spaces
  mail anna@example.com \"Holiday plans\" Words    email, with its subject; \"\" for none
  picture 5551234 photo.jpg Words    the same with a picture; the words can be left out
  tune 5551234 song.mp3 Words        the same with a tune: MIDI, MP3, AMR, AAC, M4A or WAV
  card 5551234 photo.jpg song.mp3 Words    the same with both
In these, an email address can stand for the number.
  save 5551234 photo.jpg   write the picture that the phone last sent to this number into a new file
Texts and email from the phone appear here too. No text, email, picture or tune ever leaves the emulator.";
pub const OSMOCOM: &str = "The network is Osmocom's: call or text from another phone on it.";

/// Lines typed in the terminal. Without one, there are none.
pub fn listen() -> Receiver<String> {
    // Reading in the background would stop the whole program.
    #[cfg(unix)]
    // SAFETY: only sets a signal to be ignored.
    unsafe {
        libc::signal(libc::SIGTTIN, libc::SIG_IGN);
    }
    let (to, lines) = channel();
    std::thread::spawn(move || loop {
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) => return,
            Ok(_) if to.send(line).is_err() => return,
            Ok(_) => {}
            // Not text, or in the background, which may change.
            Err(_) => std::thread::sleep(std::time::Duration::from_secs(1)),
        }
    });
    lines
}

#[derive(PartialEq, Debug)]
enum Command<'a> {
    /// Who a text is from, and its words.
    Text(&'a str, &'a str),
    /// The sender's address, the subject and the words of email.
    Mail(&'a str, &'a str, &'a str),
    /// A text with a picture between.
    Picture(&'a str, &'a str, &'a str),
    Tune(&'a str, &'a str, &'a str),
    /// With a picture and a tune.
    Card(&'a str, &'a str, &'a str, &'a str),
    /// To whom the phone sent a picture, and the file to write.
    Save(&'a str, &'a str),
}

/// The first word, or what is in quotes, and the rest.
fn first(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    let (first, rest) = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => line.split_once(char::is_whitespace).unwrap_or((line, "")),
    };
    (!line.is_empty()).then_some((first, rest.trim()))
}

fn parse(line: &str) -> Option<Command<'_>> {
    let (command, rest) = first(line)?;
    let (who, rest) = first(rest)?;
    match command {
        "text" => Some(Command::Text(who, rest)).filter(|_| !rest.is_empty()),
        "mail" => first(rest).map(|(subject, words)| Command::Mail(who, subject, words)),
        "picture" => first(rest).map(|(file, words)| Command::Picture(who, file, words)),
        "tune" => first(rest).map(|(file, words)| Command::Tune(who, file, words)),
        "card" => first(rest).and_then(|(picture, rest)| first(rest).map(|(tune, words)| Command::Card(who, picture, tune, words))),
        "save" => first(rest).filter(|f| f.1.is_empty()).map(|(file, _)| Command::Save(who, file)),
        _ => None,
    }
}

/// Write the files of the last picture message to this number; those after the first get numbers.
fn save(who: &str, file: &str, network: &Network) -> Result<String, String> {
    let to = |t: &&Text| t.sent && !t.files.is_empty() && (t.who == who || t.who.split(", ").any(|w| w == who));
    let text = network.texts().iter().rev().find(to).ok_or(format!("The phone has sent no picture to {who}."))?;
    let files: Vec<&Attachment> = text.files.iter().filter(|f| !f.data.is_empty()).collect();
    if files.is_empty() {
        return Err("That picture is no longer kept, as newer ones needed the room.".into());
    }
    let mut said = Vec::new();
    for (i, Attachment { data, .. }) in files.into_iter().enumerate() {
        let mut path = PathBuf::from(file);
        if i > 0 {
            let end = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            path.set_file_name(format!("{stem} ({}){end}", i + 1));
        }
        match bb5_photo::write_new(&path, data) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(format!("{} exists already.", path.display())),
            Err(e) => return Err(format!("{}: {e}", path.display())),
            Ok(()) => said.push(format!("Saved as {}.", path.display())),
        }
    }
    Ok(said.join("\n"))
}

/// Send the phone files. Returns how long it takes to fetch them.
fn enclose(network: &mut Network, from: &str, picture: Option<&str>, tune: Option<&str>, words: &str) -> Result<String, String> {
    let mut files = Vec::new();
    if let Some(picture) = picture {
        files.push((String::new(), bb5_photo::for_message(picture.as_ref())?));
    }
    if let Some(tune) = tune {
        files.push(bb5_photo::tune_for_message(tune.as_ref())?);
    }
    let seconds = fetching(files.iter().map(|f| f.1.len()).sum()) + 8;
    network.message(from, words, files, local_time())?;
    Ok(if seconds < 90 { format!(" The phone needs about {} seconds to fetch it.", seconds.div_ceil(10) * 10) } else { format!(" The phone needs about {} minutes to fetch it.", (seconds + 30) / 60) })
}

/// Do what a line says. Returns what to answer.
pub fn act(line: &str, network: Option<&mut Network>, osmocom: bool) -> String {
    if line.trim().is_empty() {
        return String::new();
    }
    if osmocom {
        return OSMOCOM.into();
    }
    let Some(command) = parse(line) else { return HELP.into() };
    let Some(network) = network else { return "There is no phone yet.".into() };
    let sent = match command {
        Command::Text(from, words) => network.text(from, words, local_time()).map(|_| String::new()).map_err(String::from),
        Command::Mail(from, subject, words) => network.mail(from, subject, words, Vec::new(), local_time()).map(|_| String::new()).map_err(String::from),
        Command::Picture(from, file, words) => enclose(network, from, Some(file), None, words),
        Command::Tune(from, file, words) => enclose(network, from, None, Some(file), words),
        Command::Card(from, picture, tune, words) => enclose(network, from, Some(picture), Some(tune), words),
        Command::Save(who, file) => return save(who, file, network).unwrap_or_else(|e| e),
    };
    match sent {
        Ok(_) if !network.settings().on => "It waits until the phone has a network.".into(),
        Ok(long) => format!("On its way.{long}"),
        Err(e) => e,
    }
}

/// Tells of texts, each once.
#[derive(Default)]
pub struct Teller {
    /// The last text told of, and those still on their way to the phone.
    last: u32,
    waiting: Vec<u32>,
    seen: Option<u32>,
}

impl Teller {
    /// A phone just opened: what it had before is not news.
    pub fn new(network: &Network) -> Teller {
        let waiting = network.texts().iter().filter(|t| t.fate == Fate::Waiting).map(|t| t.id).collect();
        Teller { last: network.texts().back().map_or(0, |t| t.id), waiting, seen: Some(network.news) }
    }

    /// Lines to say, and whom the phone has sent a text. Its pictures go into the folder, if there is one.
    pub fn tell(&mut self, network: &mut Network, pictures: Option<&Path>) -> (Vec<String>, Option<String>) {
        if self.seen.replace(network.news) == Some(network.news) {
            return Default::default();
        }
        network.set_time(local_time());
        let (mut said, mut to) = (Vec::new(), None);
        for text in network.texts() {
            let Text { id, sent, who, words, fate, files, .. } = text;
            let mail = who.contains('@');
            if *sent && *id > self.last {
                said.push(format!("{} to {who}: {words}", if !files.is_empty() { "Picture message" } else if mail { "Email" } else { "Text" }).trim_end().into());
                match pictures {
                    _ if files.is_empty() => {}
                    Some(folder) => said.extend(match bb5_photo::store(folder, text) {
                        Ok(paths) => paths.iter().map(|p| format!("Saved as {}.", p.display())).collect(),
                        Err(e) => vec![format!("Not saved: {e}")],
                    }),
                    None => {
                        let to = who.split(", ").next().unwrap_or(who);
                        said.push(format!("With {}. To save it, type: save {to} FILE", files.iter().map(|f| &f.name[..]).collect::<Vec<_>>().join(", ")));
                    }
                }
                to = Some(who.clone());
            } else if *fate == Fate::Waiting && *id > self.last {
                self.waiting.push(*id);
            } else if *fate != Fate::Waiting && self.waiting.contains(id) {
                self.waiting.retain(|w| w != id);
                said.push(format!("The phone {} the {} from {who}.", if *fate == Fate::Lost { "did not take" } else { "has" }, if mail { "email" } else if files.is_empty() { "text" } else { "message" }));
            }
        }
        self.last = network.texts().back().map_or(self.last, |t| t.id.max(self.last));
        (said, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        assert_eq!(parse("text 5551234 Hello  you \n"), Some(Command::Text("5551234", "Hello  you")));
        assert_eq!(parse(" text \"My Bank\" Hello"), Some(Command::Text("My Bank", "Hello")));
        assert_eq!(parse("picture 555 \"a b.jpg\" Hello you"), Some(Command::Picture("555", "a b.jpg", "Hello you")));
        assert_eq!(parse("mail a@b \"My plans\" Hello you"), Some(Command::Mail("a@b", "My plans", "Hello you")));
        assert_eq!(parse("mail a@b \"\" Hello"), Some(Command::Mail("a@b", "", "Hello")));
        assert_eq!(parse("picture 555 a.jpg"), Some(Command::Picture("555", "a.jpg", "")));
        assert_eq!(parse("tune 555 a.mid Hello you"), Some(Command::Tune("555", "a.mid", "Hello you")));
        assert_eq!(parse("card 555 a.jpg \"b c.mid\" Hello"), Some(Command::Card("555", "a.jpg", "b c.mid", "Hello")));
        assert_eq!(parse("save 555 \"a b.jpg\""), Some(Command::Save("555", "a b.jpg")));
        for wrong in ["mail a@b", "picture 555", "tune 555", "card 555 a.jpg", "save 555", "save 555 a b", "picture", "text", "text 555", "texts 555 a", "text \"My Bank Hello", "hello", "text 555 "] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn tells_each_text_once() {
        let mut n = Network::default();
        assert_eq!(act("text 555 Before", Some(&mut n), false), "On its way.");
        let mut teller = Teller::new(&n);
        assert_eq!(act("text 555 Hello", Some(&mut n), true), OSMOCOM);
        assert_eq!(teller.tell(&mut n, None), (vec![], None));
        assert_eq!(act("help", Some(&mut n), false), HELP);
        assert_eq!(act("text 556 Hello", None, false), "There is no phone yet.");
        assert_eq!(act("text \"\" Hello", Some(&mut n), false), "A text needs a number or a name it comes from.");
        assert_eq!(act("text 556 Hello", Some(&mut n), false), "On its way.");
        assert_eq!(teller.tell(&mut n, None), (vec![], None));
        assert_eq!(teller.waiting, [1, 2]);
        assert!(act("mail 556 a b", Some(&mut n), false).starts_with("This is not an email address"));
        assert_eq!(act("mail a@b Plans Hello", Some(&mut n), false), "On its way.");
        teller.tell(&mut n, None);
        n.gsm.texts.settled = vec![(3, true)];
        n.gsm.texts.arrived = vec![[&[1, 1, 3, 0x81, 0x55, 0xf5, 0x32, 4, 8][..], b"a@b (R)x"].concat()];
        n.collect();
        let said = teller.tell(&mut n, None);
        assert_eq!(said, (vec!["The phone has the email from a@b.".into(), "Email to a@b: R\nx".into()], Some("a@b".into())));
    }

    #[test]
    fn pictures_from_the_phone() {
        let folder = std::env::temp_dir().join(format!("bb5-terminal-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let mut n = Network::default();
        let mut teller = Teller::new(&n);
        let send = |n: &mut Network, name: &str| {
            let file = Attachment { name: name.into(), kind: "image/jpeg".into(), data: name.into() };
            let message = bb5_core::mms::Message { to: vec!["555".into(), "556".into()], attachments: vec![file; 2], ..Default::default() };
            n.gsm.packet.net.web.messages.arrived.push(message);
            n.collect();
        };
        send(&mut n, "a.jpg");
        let (said, to) = teller.tell(&mut n, None);
        assert_eq!((said, to), (vec!["Picture message to 555, 556:".into(), "With a.jpg, a.jpg. To save it, type: save 555 FILE".into()], Some("555, 556".into())));
        let path = folder.join("my own.jpg");
        let line = format!("save 556 \"{}\"", path.display());
        assert_eq!(act(&line, Some(&mut n), false).lines().count(), 2);
        assert_eq!(std::fs::read(folder.join("my own (2).jpg")).unwrap(), b"a.jpg");
        assert!(act(&line, Some(&mut n), false).ends_with("exists already."));
        assert!(act("save 5 x", Some(&mut n), false).starts_with("The phone has sent no picture"));
        assert!(act("picture 555 /no/such.jpg", Some(&mut n), false).starts_with("/no/such.jpg: "));
        let tune = folder.join("a.mid");
        std::fs::write(&tune, b"MThd").unwrap();
        assert_eq!(act(&format!("tune 555 {} Hello", tune.display()), Some(&mut n), false), "On its way. The phone needs about 10 seconds to fetch it.");
        assert!(act(&format!("picture 555 {}", tune.display()), Some(&mut n), false).contains("is not a picture"));
        assert!(act(&format!("tune 555 \"{}\"", path.display()), Some(&mut n), false).contains("is not a tune"));
        std::fs::remove_file(tune).unwrap();
        send(&mut n, "b.jpg");
        let (said, _) = teller.tell(&mut n, Some(&folder));
        assert!(said.len() == 3 && said[2].starts_with("Saved as ") && said[2].ends_with("b (2).jpg."), "{said:?}");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
