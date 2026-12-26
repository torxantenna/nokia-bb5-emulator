//! What is typed in the terminal the emulator was started from, and what it says there.

use bb5_core::frontend::local_time;
use bb5_core::network::{Fate, Network, Text};
use std::io::BufRead;
use std::sync::mpsc::{channel, Receiver};

const HELP: &str = "Type here to text the phone:
  text 5551234 Words      from a number
  text \"My Bank\" Words    from a name of up to 11 characters; quotes are for spaces
Texts from the phone appear here too. No text ever leaves the emulator.";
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

/// Who a text is from, and its words.
fn parse(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim().strip_prefix("text")?.strip_prefix(char::is_whitespace)?.trim_start();
    let (from, words) = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => rest.split_once(char::is_whitespace)?,
    };
    Some((from, words.trim())).filter(|t| !t.1.is_empty())
}

/// Do what a line says. Returns what to answer.
pub fn act(line: &str, network: Option<&mut Network>, osmocom: bool) -> String {
    if line.trim().is_empty() {
        return String::new();
    }
    if osmocom {
        return OSMOCOM.into();
    }
    let Some((from, words)) = parse(line) else { return HELP.into() };
    let Some(network) = network else { return "There is no phone yet.".into() };
    match network.text(from, words, local_time()) {
        Ok(()) if !network.settings().on => "The text waits until the phone has a network.".into(),
        Ok(()) => "On its way.".into(),
        Err(e) => e.into(),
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

    /// Lines to say, and whom the phone has sent a text.
    pub fn tell(&mut self, network: &mut Network) -> (Vec<String>, Option<String>) {
        if self.seen.replace(network.news) == Some(network.news) {
            return Default::default();
        }
        network.set_time(local_time());
        let (mut said, mut to) = (Vec::new(), None);
        for Text { id, sent, who, words, fate, .. } in network.texts() {
            if *sent && *id > self.last {
                said.push(format!("Text to {who}: {words}"));
                to = Some(who.clone());
            } else if *fate == Fate::Waiting && *id > self.last {
                self.waiting.push(*id);
            } else if *fate != Fate::Waiting && self.waiting.contains(id) {
                self.waiting.retain(|w| w != id);
                said.push(format!("The phone {} the text from {who}.", if *fate == Fate::Lost { "did not take" } else { "has" }));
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
        assert_eq!(parse("text 5551234 Hello  you \n"), Some(("5551234", "Hello  you")));
        assert_eq!(parse(" text \"My Bank\" Hello"), Some(("My Bank", "Hello")));
        for wrong in ["text", "text 555", "texts 555 a", "text \"My Bank Hello", "hello", "text 555 "] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn tells_each_text_once() {
        let mut n = Network::default();
        assert_eq!(act("text 555 Before", Some(&mut n), false), "On its way.");
        let mut teller = Teller::new(&n);
        assert_eq!(act("text 555 Hello", Some(&mut n), true), OSMOCOM);
        assert_eq!(teller.tell(&mut n), (vec![], None));
        assert_eq!(act("help", Some(&mut n), false), HELP);
        assert_eq!(act("text 556 Hello", None, false), "There is no phone yet.");
        assert_eq!(act("text \"\" Hello", Some(&mut n), false), "A text needs a number or a name it comes from.");
        assert_eq!(act("text 556 Hello", Some(&mut n), false), "On its way.");
        assert_eq!(teller.tell(&mut n), (vec![], None));
        assert_eq!(teller.waiting, [1, 2]);
    }
}
