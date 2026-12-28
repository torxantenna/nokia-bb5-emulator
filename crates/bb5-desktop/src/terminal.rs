//! What is typed in the terminal the emulator was started from, and what it says there.

use bb5_core::frontend::local_time;
use bb5_core::mms::Attachment;
use bb5_core::network::{Fate, Network, Text};
use std::io::{BufRead, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

const HELP: &str = "Type here to text the phone:
  text 5551234 Words      from a number
  text \"My Bank\" Words    from a name of up to 11 characters; quotes are for spaces
  picture 5551234 photo.jpg Words    the same with a picture; the words can be left out
  save 5551234 photo.jpg   write the picture that the phone last sent to this number into a new file
Texts from the phone appear here too. No text or picture ever leaves the emulator.";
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
    /// The same, with a picture between.
    Picture(&'a str, &'a str, &'a str),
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
        "picture" => first(rest).map(|(file, words)| Command::Picture(who, file, words)),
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
        Command::Text(from, words) => network.text(from, words, local_time()).map_err(String::from),
        Command::Picture(from, file, words) => {
            bb5_photo::for_message(file.as_ref()).and_then(|picture| Ok(network.picture(from, words, picture, local_time())?))
        }
        Command::Save(who, file) => return save(who, file, network).unwrap_or_else(|e| e),
    };
    match sent {
        Ok(()) if !network.settings().on => "It waits until the phone has a network.".into(),
        Ok(()) => "On its way.".into(),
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
            if *sent && *id > self.last {
                said.push(format!("{} to {who}: {words}", if files.is_empty() { "Text" } else { "Picture message" }).trim_end().into());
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
                said.push(format!("The phone {} the {} from {who}.", if *fate == Fate::Lost { "did not take" } else { "has" }, if files.is_empty() { "text" } else { "picture" }));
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
        assert_eq!(parse("picture 555 a.jpg"), Some(Command::Picture("555", "a.jpg", "")));
        assert_eq!(parse("save 555 \"a b.jpg\""), Some(Command::Save("555", "a b.jpg")));
        for wrong in ["picture 555", "save 555", "save 555 a b", "picture", "text", "text 555", "texts 555 a", "text \"My Bank Hello", "hello", "text 555 "] {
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
        send(&mut n, "b.jpg");
        let (said, _) = teller.tell(&mut n, Some(&folder));
        assert!(said.len() == 3 && said[2].starts_with("Saved as ") && said[2].ends_with("b (2).jpg."), "{said:?}");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
