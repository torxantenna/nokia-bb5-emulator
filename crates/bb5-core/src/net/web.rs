//! Requests for pages, and the pages of our own: where the phone begins, files, and what went wrong.

use super::files::{kind, Files};
use crate::mms;
use crate::state::state;

/// The most a request may be, with what it carries.
const LONGEST: usize = 1 << 20;
const LONGEST_HEAD: usize = 16 << 10;
/// Names of our own. Everything that the firmware asks for by itself is under the third, whose pages are gone.
const HOME: &str = "emulator";
const FILES: &str = "files";
const GONE: &str = "cingular.com";

/// Words that end a page.
pub const NO_INTERNET: &str = "This address is on the internet, which is switched off for this phone. In the desktop version, Ctrl+W switches it on. The start page and your own files always work.";

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Request {
    pub id: u64,
    pub method: String,
    /// Whole, beginning with `http://`.
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The phone wants to go on using the connection.
    pub stay: bool,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, value)| &value[..])
    }

    /// The phone's browser asks for a page to show, rather than for a picture, or a program for something.
    pub fn wants_page(&self) -> bool {
        self.header("Accept").is_some_and(|a| a.contains("text/html"))
    }

    /// The site without its port, what comes after it without the question, and the question.
    pub fn parts(&self) -> (String, &str, &str) {
        let rest = self.url.strip_prefix("http://").unwrap_or(&self.url);
        let (site, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        let (path, question) = path.split_once('?').unwrap_or((path, ""));
        let name = site.rsplit_once(':').map_or(site, |(name, _)| name);
        (name.to_ascii_lowercase(), if path.is_empty() { "/" } else { path }, question)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// It explains to a person what went wrong. The phone's browser shows only pages without an error code.
    explains: bool,
}

impl Answer {
    pub fn new(status: u16, kind: &str, body: Vec<u8>) -> Answer {
        Answer { status, headers: vec![("Content-Type".into(), kind.into())], body, explains: false }
    }

    /// A page of our own, from its title and what it says, in XHTML.
    pub fn page(status: u16, title: &str, says: &str) -> Answer {
        Answer::document(status, title, &format!("<h2>{}</h2>{says}", escape(title)))
    }

    /// The same without showing the title, which only names the page.
    pub fn document(status: u16, title: &str, says: &str) -> Answer {
        let page = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html PUBLIC \"-//WAPFORUM//DTD XHTML Mobile 1.0//EN\" \"http://www.wapforum.org/DTD/xhtml-mobile10.dtd\">\n\
             <html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>{}</title></head><body>{says}</body></html>",
            escape(title)
        );
        Answer::new(status, "application/xhtml+xml; charset=UTF-8", page.into_bytes())
    }

    fn sorry(status: u16, title: &str, words: &str) -> Answer {
        let page = Answer::page(status, title, &format!("<p>{}</p><p><a href=\"http://{HOME}/\">Start page</a></p>", escape(words)));
        Answer { explains: true, ..page }
    }

    fn moved(to: &str) -> Answer {
        let mut answer = Answer::sorry(302, "Elsewhere", to);
        answer.explains = false;
        answer.headers.push(("Location".into(), to.into()));
        answer
    }

    fn bytes(&self, request: &Request) -> Vec<u8> {
        // Pictures, programs and tunnels need the code.
        let page = request.method != "CONNECT" && request.wants_page();
        let status = if self.explains && page { 200 } else { self.status };
        let mut head = format!("HTTP/1.1 {status} {}\r\n", if status < 400 { "OK" } else { "Error" });
        let stay = if request.stay { "Keep-Alive" } else { "close" };
        let ours = [("Content-Length", &self.body.len().to_string()[..]), ("Connection", stay), ("Proxy-Connection", stay)];
        for (name, value) in self.headers.iter().map(|(n, v)| (&n[..], &v[..])).chain(ours) {
            head += &format!("{name}: {}\r\n", value.replace(['\r', '\n'], " "));
        }
        head += "\r\n";
        [head.as_bytes(), if request.method == "HEAD" { &[] } else { &self.body }].concat()
    }
}

/// Words as they may stand in a page.
pub fn escape(words: &str) -> String {
    words.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Letters from an address, or from a form.
pub fn decode(text: &str, form: bool) -> String {
    let (mut out, mut rest) = (Vec::new(), text.as_bytes());
    while let [first, after @ ..] = rest {
        let hex = |i: usize| after.get(i).and_then(|b| (*b as char).to_digit(16));
        (out, rest) = match (first, hex(0), hex(1)) {
            (b'%', Some(a), Some(b)) => ([out, vec![(a << 4 | b) as u8]].concat(), &after[2..]),
            (b'+', ..) if form => ([out, vec![b' ']].concat(), after),
            _ => ([out, vec![*first]].concat(), after),
        };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(path: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~/".contains(&b);
    path.bytes().map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub enum Read {
    /// It is not all there yet.
    More,
    /// A request with this number; its answer comes out of `Web::ready`.
    Asked(u64),
}

#[derive(Default)]
pub struct Web {
    count: u64,
    /// Requests that are not answered yet.
    open: Vec<Request>,
    done: Vec<(u64, Vec<u8>, bool)>,
    /// The server for picture messages.
    pub messages: mms::Server,
    /// Requests for whoever knows the internet, if anybody does.
    pub asked: Vec<Request>,
    pub online: bool,
    pub files: Option<Box<dyn Files + Send>>,
    /// Requests and how they were answered, for the log.
    pub said: Vec<String>,
}
state!(Web { count, open, done, messages } skip { asked, online, files, said });
state!(Request { id, method, url, headers, body, stay });

impl crate::state::State for (u64, Vec<u8>, bool) {
    fn save(&self, out: &mut Vec<u8>) {
        self.0.save(out);
        self.1.save(out);
        self.2.save(out);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), crate::state::Error> {
        self.0.load(from)?;
        self.1.load(from)?;
        self.2.load(from)
    }
}

impl Web {
    pub fn restarted(&mut self) -> Web {
        // The count goes on, as answers to earlier requests may still come.
        Web { count: self.count, online: self.online, files: self.files.take(), messages: self.messages.restarted(), ..Default::default() }
    }

    /// Take a request from what the phone sent, if there is a whole one.
    pub fn read(&mut self, input: &mut Vec<u8>) -> Read {
        let head = input.windows(4).position(|w| w == b"\r\n\r\n");
        let Some(end) = head.filter(|end| *end <= LONGEST_HEAD) else {
            if input.len() <= LONGEST_HEAD {
                return Read::More;
            }
            input.clear();
            return self.refuse(400, "The phone asked for more than fits.");
        };
        let head = String::from_utf8_lossy(&input[..end]).into_owned();
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or("").split(' ');
        let (method, target) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string());
        let headers = lines.filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim().to_string(), v.trim().to_string())).collect();
        let mut request = Request { method, headers, ..Default::default() };
        let length = request.header("Content-Length").map_or(Some(0), |l| l.parse().ok()).filter(|l| *l <= LONGEST && request.header("Transfer-Encoding").is_none());
        let Some(length) = length else {
            input.clear();
            return self.refuse(413, "The phone sent more than fits.");
        };
        if input.len() < end + 4 + length {
            return Read::More;
        }
        request.body = input[end + 4..end + 4 + length].to_vec();
        input.drain(..end + 4 + length);
        let asks = |name| request.header(name).map(str::to_ascii_lowercase);
        request.stay = asks("Proxy-Connection").or(asks("Connection")).is_none_or(|c| c != "close");
        request.url = match target.strip_prefix('/') {
            // Programs that believe they speak with the site itself.
            Some(path) => format!("http://{}/{path}", request.header("Host").unwrap_or(HOME)),
            None => target,
        };
        self.count += 1;
        request.id = self.count;
        let id = request.id;
        let own = self.own(&request);
        if own.is_none() {
            self.asked.push(request.clone());
        }
        self.open.push(request);
        if let Some(answer) = own {
            self.answer(id, answer);
        }
        Read::Asked(id)
    }

    fn refuse(&mut self, status: u16, words: &str) -> Read {
        self.count += 1;
        self.open.push(Request { id: self.count, ..Default::default() });
        self.answer(self.count, Answer::sorry(status, "Sorry", words));
        Read::Asked(self.count)
    }

    /// The answer to a request. One that nobody waits for any more is forgotten.
    pub fn answer(&mut self, id: u64, answer: Answer) {
        if let Some(at) = self.open.iter().position(|r| r.id == id) {
            let request = self.open.remove(at);
            self.said.push(format!("{} {}: {}, {} bytes", request.method, request.url, answer.status, answer.body.len()));
            self.done.push((id, answer.bytes(&request), !request.stay));
        }
    }

    pub fn fail(&mut self, id: u64, words: &str) {
        self.answer(id, Answer::sorry(504, "Sorry", words));
    }

    /// Answers for the phone: the request's number, all of it, and whether nothing follows.
    pub fn ready(&mut self) -> Vec<(u64, Vec<u8>, bool)> {
        std::mem::take(&mut self.done)
    }

    /// What we can answer ourselves.
    fn own(&mut self, request: &Request) -> Option<Answer> {
        let (site, path, question) = request.parts();
        if request.method == "CONNECT" {
            return Some(Answer::sorry(403, "Secure page", "The phone's own encryption is too old for today's sites. Try the address without https."));
        }
        if site == FILES {
            return Some(self.file(&decode(path, false)));
        }
        if site == mms::SERVER {
            return Some(match &request.method[..] {
                "POST" => Answer::new(200, mms::KIND, self.messages.hear(&request.body)),
                _ => self.messages.fetch(path).map_or_else(|| Answer::new(404, "text/plain", Vec::new()), |m| Answer::new(200, mms::KIND, m)),
            });
        }
        if site == HOME || site == GONE || site.ends_with(&format!(".{GONE}")) {
            return Some(match path {
                "/go" if site == HOME => go(question),
                "/" => self.home(),
                _ if site != HOME => self.home(),
                _ => Answer::sorry(404, "Not found", "There is no such page."),
            });
        }
        (!self.online).then(|| Answer::sorry(403, "No internet", NO_INTERNET))
    }

    fn home(&self) -> Answer {
        let files = if self.files.is_some() {
            format!("<p><a href=\"http://{FILES}/\">Your files</a></p>")
        } else {
            "<p>You can share files of yours with this phone. They appear here.</p>".into()
        };
        let internet = if self.online { "" } else { "<p>Real websites are switched off.</p>" };
        let form = "<form action=\"http://emulator/go\" method=\"get\"><p>Address:<br/><input type=\"text\" name=\"to\" value=\"\"/><br/><input type=\"submit\" value=\"Open\"/></p></form>";
        Answer::page(200, "Emulator", &format!("<p>The start page of this emulated phone.</p>{files}{form}{internet}"))
    }

    fn file(&self, path: &str) -> Answer {
        let path = &path[1..];
        let none = || Answer::sorry(404, "Not found", "There is no such file.");
        let Some(files) = &self.files else { return none() };
        let odd = |part: &str| part == "." || part == ".." || part.contains(['\\', ':', '\0']);
        if path.split('/').any(odd) || path.contains("//") || path.starts_with('/') {
            return none();
        }
        if !path.is_empty() && !path.ends_with('/') {
            return match files.read(path) {
                Some(data) => Answer::new(200, kind(path), data),
                None if files.list(&format!("{path}/")).is_some() => Answer::moved(&format!("http://{FILES}/{}/", encode(path))),
                None => none(),
            };
        }
        if let Some(page) = files.read(&format!("{path}index.html")) {
            return Answer::new(200, kind("index.html"), page);
        }
        let Some(names) = files.list(path) else { return none() };
        let lines: String = names.iter().map(|n| format!("<a href=\"{}\">{}</a><br/>", encode(n), escape(n))).collect();
        let lines = if lines.is_empty() { "There are none.".into() } else { lines };
        Answer::page(200, "Your files", &format!("<p>{lines}</p><p><a href=\"http://{HOME}/\">Start page</a></p>"))
    }
}

/// From the address box to the address.
fn go(question: &str) -> Answer {
    let to = question.split('&').find_map(|f| f.strip_prefix("to=")).map(|to| decode(to, true)).unwrap_or_default();
    let to = to.trim();
    let rest = to.strip_prefix("http://").or(to.strip_prefix("https://")).unwrap_or(to);
    if rest.is_empty() || rest.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Answer::sorry(400, "Which address?", "Type the address of a page, such as example.com.");
    }
    Answer::moved(&format!("http://{rest}{}", if rest.contains('/') { "" } else { "/" }))
}

/// The answer to a question for a name: whatever it is, it is us (RFC 1035).
pub fn name(question: &[u8]) -> Option<Vec<u8>> {
    let [a, b, flags, _, 0, 1, ..] = *question else { return None };
    if flags & 0xf8 != 0 {
        return None;
    }
    let mut at = 12;
    while let Some(&length @ 1..=63) = question.get(at) {
        at += length as usize + 1;
    }
    let asked = question.get(12..at + 5)?;
    // Only for addresses of the usual kind.
    let known = asked[asked.len() - 5..] == [0, 0, 1, 0, 1];
    let mut answer = [&[a, b, 0x80 | flags, 0x80, 0, 1, 0, known as u8, 0, 0, 0, 0], asked].concat();
    if known {
        answer.extend([&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0x0e, 0x10, 0, 4], &super::ADDRESS[..]].concat());
    }
    Some(answer)
}

#[cfg(test)]
mod tests {
    use super::super::files::Basket;
    use super::*;

    /// Ask as the phone does; the answer's status and all of it.
    fn ask(web: &mut Web, url: &str) -> (u16, String) {
        let mut input = format!("GET {url} HTTP/1.1\r\nHost: x\r\nProxy-Connection: Keep-Alive\r\n\r\n").into_bytes();
        assert!(matches!(web.read(&mut input), Read::Asked(_)) && input.is_empty());
        let (_, bytes, last) = web.ready().pop().expect("an answer");
        assert!(!last);
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (text[9..12].parse().unwrap(), text)
    }

    #[test]
    fn our_own_pages() {
        let mut web = Web::default();
        for url in ["http://emulator/", "http://wireless.cingular.com", "http://cingularvideo.cingular.com/?source=hk"] {
            let (status, text) = ask(&mut web, url);
            assert!(status == 200 && text.contains("Address:"), "{url}: {text}");
        }
        assert_eq!(ask(&mut web, "http://emulator/x").0, 404);
        assert_eq!(ask(&mut web, "http://notcingular.com/").0, 403);
        assert!(ask(&mut web, "http://emulator/go?to=+https%3A%2F%2FExample.com+").1.contains("Location: http://Example.com/\r\n"));
        assert_eq!(ask(&mut web, "http://emulator/go?to=a%0d%0ab").0, 400);
        assert_eq!(ask(&mut web, "http://files/").0, 404);
        // The browser asks for pages like this.
        for (method, status) in [("GET", "200"), ("CONNECT", "403")] {
            let mut input = format!("{method} example.com:443 HTTP/1.1\r\nAccept: text/vnd.wap.wml, text/html, */*\r\n\r\n").into_bytes();
            web.read(&mut input);
            assert_eq!(&web.ready().pop().unwrap().1[9..12], status.as_bytes());
        }
    }

    #[test]
    fn files_and_nothing_else() {
        let files = [("a b&.txt", "one"), ("site/index.html", "two"), ("secret/../x", "no")];
        let mut web = Web { files: Some(Box::new(Basket(files.map(|(n, d)| (n.into(), d.as_bytes().into())).into()))), ..Default::default() };
        assert!(ask(&mut web, "http://files/").1.contains("<a href=\"a%20b%26.txt\">a b&amp;.txt</a>"));
        assert!(ask(&mut web, "http://FILES:80/a%20b%26.txt").1.ends_with("\r\n\r\none"));
        assert!(ask(&mut web, "http://files/site").1.contains("Location: http://files/site/\r\n"));
        assert!(ask(&mut web, "http://files/site/").1.ends_with("two"));
        for path in ["secret/../x", "secret/%2e%2e/x", "%2e%2e", "a%5cb", "/etc", "c:", "nothing", "%"] {
            assert_eq!(ask(&mut web, &format!("http://files/{path}")).0, 404, "{path}");
        }
    }

    #[test]
    fn requests_in_pieces_and_with_contents() {
        let mut web = Web { online: true, ..Default::default() };
        let whole = b"POST /find HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\ncontent-length: 5\r\n\r\nq=abcGET";
        let mut input = Vec::new();
        for b in &whole[..whole.len() - 4] {
            input.push(*b);
            assert!(matches!(web.read(&mut input), Read::More));
        }
        input.extend(&whole[whole.len() - 4..]);
        assert!(matches!(web.read(&mut input), Read::Asked(1)));
        assert_eq!(input, b"GET");
        let request = web.asked.pop().unwrap();
        assert_eq!((&request.url[..], &request.body[..], request.parts().1), ("http://example.com/find", &b"q=abc"[..], "/find"));
        assert!(web.ready().is_empty());
        web.answer(1, Answer { headers: vec![("X".into(), "a\r\nb".into())], ..Answer::new(200, "text/plain", b"yes".to_vec()) });
        web.answer(1, Answer::new(200, "", vec![]));
        let (id, bytes, last) = web.ready().pop().unwrap();
        assert_eq!((id, last, String::from_utf8(bytes).unwrap().contains("X: a  b\r\n")), (1, true, true));
        for bad in [&[b'x'; LONGEST_HEAD + 1][..], b"GET / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n", b"\r\n\r\n", b"GET\r\n:\r\n\r\n", b"POST / x\r\nTransfer-Encoding: chunked\r\n\r\n"] {
            Web::default().read(&mut bad.to_vec());
        }
    }

    #[test]
    fn every_name_is_ours() {
        let question = b"\0\x01\x01\0\0\x01\0\0\0\0\0\0\x08emulator\0\0\x01\0\x01";
        let answer = name(question).unwrap();
        assert_eq!((answer.len(), &answer[..12], &answer[answer.len() - 4..]), (question.len() + 16, &[0, 1, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0][..], &[10, 0, 0, 1][..]));
        for length in 0..question.len() {
            assert_eq!(name(&question[..length]), None);
        }
        assert_eq!(name(&[0xff; 40]), None);
    }
}
