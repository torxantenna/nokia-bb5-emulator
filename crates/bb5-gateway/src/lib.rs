//! The way to real websites, for the desktop version and `bb5 run`. The phone asks for pages as it asked
//! its operator's gateway; this fetches them, in threads of its own, and makes them fit the phone.
//!
//! It listens on no port, so nothing but the phone in the emulator can use it. Pages are kept in memory
//! only, the last few, for the way to their next part.

mod address;
mod fetch;
mod simple;

use bb5_core::net::web::{Answer, Request, Web};
use bb5_photo::{fit, Room};
use fetch::{plainly, Fetcher, Got};
use simple::Page;
use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// The phone asks for three things at a time; more is for those that take long.
const WORKERS: usize = 5;
/// Pages have elements inside elements.
const STACK: usize = 64 << 20;
/// Pages kept for their next parts.
const KEPT: usize = 8;
/// The site of those, which is ours.
const PARTS: &str = "gateway";
/// The most the phone gets of anything that is not a page or a picture.
const LARGEST_FILE: usize = 2 << 20;
/// The browser's page is this wide, but for its scroll bar; higher ones cannot be seen whole anyway.
const PICTURE: Room = Room { wide: 220, high: 640, gif: 8 << 10, qualities: &[60], bytes: usize::MAX };
/// Pages that were made for phones like this one name one of these.
const FOR_PHONES: [&str; 3] = ["//WAPFORUM//DTD", "XHTML Mobile", "XHTML Basic"];
/// Larger ones are cut even so.
const LARGEST_FOR_PHONES: usize = 30_000;

pub struct Gateway {
    asks: Sender<Request>,
    answers: Receiver<(u64, Answer)>,
    /// Requests without an answer yet.
    open: usize,
}

impl Default for Gateway {
    fn default() -> Self {
        Gateway::with(Fetcher::default())
    }
}

impl Gateway {
    fn with(fetcher: Fetcher) -> Gateway {
        let (asks, asked) = channel::<Request>();
        let (answering, answers) = channel();
        let (asked, desk) = (Arc::new(Mutex::new(asked)), Arc::new(Desk { fetcher, kept: Mutex::default() }));
        for _ in 0..WORKERS {
            let (asked, answering, desk) = (asked.clone(), answering.clone(), desk.clone());
            let work = move || loop {
                let Ok(request) = asked.lock().unwrap().recv() else { return };
                if answering.send((request.id, desk.answer(&request))).is_err() {
                    return;
                }
            };
            std::thread::Builder::new().name("gateway".into()).stack_size(STACK).spawn(work).expect("a thread");
        }
        Gateway { asks, answers, open: 0 }
    }

    /// Take what the phone asks for. Returns the answers that have come, by the requests' numbers, for
    /// `Web::answer`.
    pub fn exchange(&mut self, web: &mut Web) -> Vec<(u64, Answer)> {
        for request in std::mem::take(&mut web.asked) {
            self.open += 1;
            let _ = self.asks.send(request);
        }
        let come: Vec<_> = self.answers.try_iter().collect();
        self.open -= come.len();
        come
    }

    /// Wait for an answer, if there is one to come, while the phone stands still.
    pub fn wait(&mut self) -> Option<(u64, Answer)> {
        let end = Instant::now() + Duration::from_secs(60);
        let come = (self.open > 0).then(|| self.answers.recv_timeout(end - Instant::now()).ok()).flatten();
        self.open -= come.is_some() as usize;
        come
    }
}

struct Desk {
    fetcher: Fetcher,
    /// Pages in parts, by their numbers.
    kept: Mutex<VecDeque<(u64, Arc<Page>)>>,
}

impl Desk {
    fn answer(&self, request: &Request) -> Answer {
        if request.parts().0 == PARTS {
            return self.part(request.parts().1);
        }
        match self.fetcher.fetch(request) {
            Ok(got) => self.adapt(request, got),
            Err(words) if request.wants_page() => sorry(&words),
            Err(words) => Answer::new(502, "text/plain", words.into_bytes()),
        }
    }

    /// What a site said, as the phone can use it.
    fn adapt(&self, request: &Request, mut got: Got) -> Answer {
        let kind = got.header("Content-Type").unwrap_or("").to_string();
        let plain = kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        let picture = request.header("Accept").is_some_and(|a| a.starts_with("image/"));
        let mut answer = if let Some(to) = got.moved() {
            let mut answer = Answer::new(got.status, "text/plain", Vec::new());
            answer.headers.push(("Location".into(), plainly(&to).into()));
            answer
        } else if picture || request.wants_page() && plain.starts_with("image/") {
            match fit(&got.body, &PICTURE) {
                Some((kind, data)) if got.status < 400 => Answer::new(200, kind, data),
                _ if picture => Answer::new(404, "text/plain", Vec::new()),
                _ => sorry("This picture is of a kind that cannot be shown."),
            }
        } else if request.wants_page() {
            self.page(&got, &kind, &plain)
        } else {
            // A program knows what it asked for.
            let mut answer = Answer::new(got.status, &kind, std::mem::take(&mut got.body));
            for name in ["Content-Range", "ETag", "Last-Modified"] {
                answer.headers.extend(got.header(name).map(|v| (name.to_string(), v.to_string())));
            }
            answer
        };
        answer.headers.extend(got.cookies().map(|c| ("Set-Cookie".into(), c)));
        answer
    }

    fn page(&self, got: &Got, kind: &str, plain: &str) -> Answer {
        let start = String::from_utf8_lossy(&got.body[..got.body.len().min(1024)]).trim_start().to_ascii_lowercase();
        let html = plain.contains("html") || plain.is_empty() && start.starts_with('<');
        // The phone does not show pages that come with an error.
        let said = if got.status >= 400 { format!("<p>(The site says: error {}.)</p>", got.status) } else { String::new() };
        let phone = plain.contains("vnd.wap") || FOR_PHONES.iter().any(|f| start.contains(&f.to_ascii_lowercase()));
        if phone && got.body.len() <= LARGEST_FOR_PHONES && got.status < 400 {
            // As it is, but for links to secure pages, which the phone cannot open.
            let body = replace(&got.body, b"https://", b"http://");
            return Answer::new(200, kind, body);
        }
        if html {
            return self.keep(simple::html(&decode(&got.body, kind), &got.url), &said);
        }
        if plain.starts_with("text/") || plain.ends_with("json") || plain.ends_with("xml") || plain.is_empty() {
            return self.keep(simple::text(&decode(&got.body, kind), &got.url), &said);
        }
        if got.status >= 400 {
            return sorry(&format!("The site says: error {}.", got.status));
        }
        if got.body.len() > LARGEST_FILE {
            return sorry(&format!("This file has {} MB, too much for the phone.", got.body.len() >> 20));
        }
        Answer::new(200, kind, got.body.clone())
    }

    /// The first part of a page, and the others for later.
    fn keep(&self, page: Page, said: &str) -> Answer {
        let page = Arc::new(page);
        let mut kept = self.kept.lock().unwrap();
        // Not used before, also not by an earlier run whose pages the phone remembers.
        let now = SystemTime::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_millis() as u64);
        let number = kept.back().map_or(now, |k| now.max(k.0 + 1));
        if page.parts.len() > 1 {
            kept.push_back((number, page.clone()));
            if kept.len() > KEPT {
                kept.pop_front();
            }
        }
        show(&page, number, 0, said)
    }

    fn part(&self, path: &str) -> Answer {
        let mut numbers = path.split('/').skip(1).map(str::parse::<u64>);
        let (Some(Ok(number)), Some(Ok(part)), None) = (numbers.next(), numbers.next(), numbers.next()) else { return sorry("There is no such page.") };
        let kept = self.kept.lock().unwrap();
        let Some((_, page)) = kept.iter().find(|k| k.0 == number && part < k.1.parts.len() as u64) else {
            return sorry("This page was opened too long ago. Please open it again.");
        };
        show(page, number, part as usize, "")
    }
}

fn show(page: &Page, number: u64, part: usize, said: &str) -> Answer {
    let count = page.parts.len();
    let link = |to: usize, says: &str| format!("<a href=\"http://{PARTS}/{number}/{to}\">{says}</a> ");
    let next = if part + 1 < count { link(part + 1, "Next") } else { String::new() };
    let back = if part > 0 { link(part - 1, "Back") } else { String::new() };
    let ways = if count > 1 { format!("<p>{next}{back}({} of {count})</p>", part + 1) } else { String::new() };
    let body = if page.parts.concat().is_empty() { "<p>(There is nothing here that the phone can show.)</p>" } else { &page.parts[part] };
    // The page's own first heading most often says the same as its title.
    let headed = part > 0 || body.starts_with("<h");
    let make = if headed { Answer::document } else { Answer::page };
    make(200, &page.title, &format!("{said}{body}{ways}"))
}

fn sorry(words: &str) -> Answer {
    let words = bb5_core::net::web::escape(words);
    Answer::page(200, "Sorry", &format!("<p>{words}</p><p><a href=\"http://emulator/\">Start page</a></p>"))
}

fn replace(data: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let (mut out, mut rest) = (Vec::with_capacity(data.len()), data);
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(from) {
            out.extend(to);
            rest = after;
        } else {
            out.push(rest[0]);
            rest = &rest[1..];
        }
    }
    out
}

/// A page's letters, by what it or the site says about them.
fn decode(data: &[u8], kind: &str) -> String {
    let after = |text: &str| -> Option<String> {
        let text = text.to_ascii_lowercase();
        let rest = text.split_once("charset")?.1.trim_start().strip_prefix('=')?.trim_start_matches([' ', '"', '\'']).to_string();
        Some(rest.split(|c: char| !(c.is_ascii_alphanumeric() || "-_:.".contains(c))).next()?.to_string())
    };
    let start = String::from_utf8_lossy(&data[..data.len().min(2048)]);
    let named = after(kind).or_else(|| after(&start)).and_then(|n| encoding_rs::Encoding::for_label(n.as_bytes()));
    let guess = if std::str::from_utf8(data).is_ok() { encoding_rs::UTF_8 } else { encoding_rs::WINDOWS_1252 };
    // Marks at the beginning of the page itself go before all of that.
    named.unwrap_or(guess).decode(data).0.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fetch::tests::{request, serve};

    const PHONE: &str = "text/vnd.wap.wml, application/xhtml+xml, text/html, */*";

    fn body(answer: &Answer) -> String {
        String::from_utf8_lossy(&answer.body).into_owned()
    }

    #[test]
    fn pages_for_the_phone() {
        let (fetcher, _) = serve(&[
            ("/", "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=iso-8859-1", b"<title>T</title><p>caf\xe9 <a href='https://b.test/'>b</a>"),
            ("/old", "HTTP/1.1 200 OK\r\nContent-Type: text/html", b"<!DOCTYPE html PUBLIC \"-//WAPFORUM//DTD XHTML Mobile 1.0//EN\"><a href=\"https://b.test/\">b</a>"),
            ("/moved", "HTTP/1.1 302 No\r\nLocation: https://b.test/x\r\nSet-Cookie: a=1", b""),
            ("/data", "HTTP/1.1 418 No\r\nContent-Type: application/x-thing", b"\x00https://"),
            ("/a.svg", "HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml", b"<svg/>"),
        ]);
        let desk = Desk { fetcher, kept: Mutex::default() };
        let ask = |path: &str, accept: &str| desk.answer(&request("GET", &format!("http://a.test{path}"), &[("Accept", accept)], b""));
        let page = ask("/", PHONE);
        assert!(page.status == 200 && body(&page).contains("<p>caf\u{e9} <a href=\"http://b.test/\">b</a></p>"), "{}", body(&page));
        assert!(body(&ask("/old", PHONE)).ends_with("<a href=\"http://b.test/\">b</a>"));
        let moved = ask("/moved", PHONE);
        assert!(moved.status == 302 && moved.headers.contains(&("Location".into(), "http://b.test/x".into())) && moved.headers.contains(&("Set-Cookie".into(), "a=1".into())));
        let missing = ask("/none", PHONE);
        assert!(missing.status == 200 && body(&missing).contains("error 404") && body(&missing).contains("<p>none</p>"));
        // Programs get what the site says, pictures only what can be shown.
        let data = ask("/data", "*/*");
        assert_eq!((data.status, &data.body[..]), (418, &b"\x00https://"[..]));
        assert_eq!(ask("/a.svg", "image/*").status, 404);
        assert!(body(&ask("/a.svg", PHONE)).contains("cannot be shown"));
        assert!(body(&desk.answer(&request("GET", "http://router/", &[("Accept", PHONE)], b""))).contains("no site called router"));
    }

    #[test]
    fn parts_of_a_page() {
        let (fetcher, _) = serve(&[]);
        let desk = Desk { fetcher, kept: Mutex::default() };
        let page = || Page { title: "T".into(), parts: ["one", "two", "three"].map(String::from).into() };
        let first = body(&desk.keep(page(), ""));
        let next = first.split("href=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        assert!(first.contains("one") && first.contains("(1 of 3)"));
        let second = body(&desk.answer(&request("GET", &next, &[], b"")));
        assert!(second.contains("two") && second.contains(">Next<") && second.contains(">Back<"));
        for wrong in ["/", "/1/1", "/x/y", "/1/2/3", "/99999999999999999999/1"] {
            assert!(body(&desk.answer(&request("GET", &format!("http://gateway{wrong}"), &[], b""))).contains("Sorry"));
        }
        (0..KEPT).for_each(|_| drop(desk.keep(page(), "")));
        assert!(body(&desk.answer(&request("GET", &next, &[], b""))).contains("too long ago"));
    }

    #[test]
    fn requests_from_the_phone_are_answered() {
        let (fetcher, _) = serve(&[("/", "HTTP/1.1 200 OK\r\nContent-Type: text/html", b"hello")]);
        let mut gateway = Gateway::with(fetcher);
        let mut web = Web::default();
        web.online = true;
        web.read(&mut b"GET http://a.test/ HTTP/1.1\r\nAccept: text/html\r\n\r\n".to_vec());
        assert!(gateway.exchange(&mut web).is_empty() && web.asked.is_empty());
        let (id, answer) = gateway.wait().unwrap();
        web.answer(id, answer);
        assert!(String::from_utf8_lossy(&web.ready()[0].1).contains("<p>hello</p>"));
        assert!(gateway.wait().is_none());
    }

    #[test]
    fn letters() {
        assert_eq!(decode(b"\xd0\xbf", "text/html"), "\u{43f}");
        assert_eq!(decode(b"<meta charset=\"koi8-r\">\xd0", ""), "<meta charset=\"koi8-r\">\u{43f}");
        assert_eq!(decode(b"\xe9", "text/html; charset=nonsense"), "\u{e9}");
        assert_eq!(decode(b"\xef\xbb\xbfa", "text/html; charset=latin1"), "a");
    }
}
