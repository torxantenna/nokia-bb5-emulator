//! Fetching from the internet: securely if the site can, within limits, and only from addresses outside.

use crate::address::{self, Outside, REFUSED};
use bb5_core::net::web::Request;
use std::collections::HashMap;
use std::net::ToSocketAddrs;
use std::sync::Mutex;
use std::time::Duration;
use ureq::http::{Method, Request as Asked};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::unversioned::transport::DefaultConnector;
use ureq::{Agent, Error, Proxy};
use url::Url;

/// What sites are told about the program that asks. Nothing in it is about the user.
const PROGRAM: &str = "Mozilla/5.0 (compatible; bb5-gateway)";
const LARGEST: u64 = 6 << 20;
const PATIENCE: Duration = Duration::from_secs(25);
const PATIENCE_TO_CONNECT: Duration = Duration::from_secs(8);
/// What the phone says that a site gets to know. Not among them: the page before, the kind of phone.
const PASSED: [&str; 6] = ["Accept-Language", "Authorization", "Content-Type", "If-Modified-Since", "Range", "SOAPAction"];
/// The phone believes that it speaks plainly with a site. Cookies for secure connections get this before
/// their name, so that they come back marked and never go out otherwise.
const SECURE: &str = "bb5-secure-";
const CERTIFICATE: &str = "The site could not prove who it is: its certificate is not valid. The page was not opened.";

pub struct Got {
    /// Where it came from in the end.
    pub url: Url,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Got {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, value)| &value[..])
    }

    /// The address that it sends the phone on to, if it does.
    pub fn moved(&self) -> Option<Url> {
        self.header("Location").filter(|_| matches!(self.status, 301 | 302 | 303 | 307 | 308)).and_then(|to| self.url.join(to).ok())
    }

    /// Cookies in words the phone understands.
    pub fn cookies(&self) -> impl Iterator<Item = String> + '_ {
        self.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("Set-Cookie")).map(|(_, cookie)| {
            let mut parts = cookie.split(';').map(str::trim);
            let first = parts.next().unwrap_or("");
            let known = ["domain", "path", "expires", "max-age"];
            let name = |part: &str| part.split('=').next().unwrap_or("").trim().to_ascii_lowercase();
            let secure = parts.clone().any(|p| name(p) == "secure");
            let kept: String = parts.filter(|p| known.contains(&&name(p)[..])).map(|p| format!("; {p}")).collect();
            format!("{}{first}{kept}", if secure { SECURE } else { "" })
        })
    }
}

/// The phone's cookies as the site gave them.
fn cookies(all: &str, secure: bool) -> String {
    let each = all.split(';').map(str::trim).filter_map(|c| match c.strip_prefix(SECURE) {
        Some(name) => secure.then_some(name),
        None => Some(c),
    });
    // The phone may tell where a cookie belongs, for which there is no use any more.
    each.filter(|c| !c.starts_with('$')).collect::<Vec<_>>().join("; ")
}

pub struct Fetcher {
    agent: Agent,
    proxy: bool,
    /// Whether a site, by its name and port, can be reached securely.
    secure: Mutex<HashMap<String, bool>>,
}

impl Default for Fetcher {
    fn default() -> Self {
        Fetcher::with(Outside::default(), Proxy::try_from_env())
    }
}

impl Fetcher {
    fn with(mut names: Outside, proxy: Option<Proxy>) -> Fetcher {
        names.proxy = proxy.as_ref().map(|p| (p.host().to_string(), p.port()));
        let config = Agent::config_builder()
            .user_agent(PROGRAM)
            .http_status_as_error(false)
            // The phone follows them, so that it knows where it is.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_global(Some(PATIENCE))
            .timeout_connect(Some(PATIENCE_TO_CONNECT))
            .allow_non_standard_methods(false)
            .proxy(proxy.clone())
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .build();
        Fetcher { agent: Agent::with_parts(config, DefaultConnector::default(), names), proxy: proxy.is_some(), secure: Mutex::default() }
    }

    /// The error is for the user.
    pub fn fetch(&self, request: &Request) -> Result<Got, String> {
        let url = Url::parse(&request.url).ok().filter(|u| u.scheme() == "http" && u.has_host()).ok_or("This is not the address of a page.")?;
        let host = url.host_str().unwrap_or_default().to_string();
        if !address::may_name(&host) {
            return Err(if host.contains('.') { REFUSED.into() } else { format!("There is no site called {host}. Addresses end with .com or the like.") });
        }
        let port = url.port().unwrap_or(80);
        if self.proxy && !address::may_ask_proxy(&host, (host.trim_matches(['[', ']']), port).to_socket_addrs().into_iter().flatten()) {
            return Err(REFUSED.into());
        }
        let site = format!("{host}:{port}");
        let mut known = self.secure.lock().unwrap().get(&site).copied();
        for _ in 0..3 {
            let got = match self.ask(request, &url, known.unwrap_or(true)) {
                Ok(got) => got,
                Err(e) if known.is_none() && may_try_plainly(&e) && matches!(&request.method[..], "GET" | "HEAD") => match self.ask(request, &url, false) {
                    Ok(got) => got,
                    // The first one says more, as most sites are secure ones.
                    Err(_) => return Err(words(&e, &host)),
                },
                Err(e) => return Err(words(&e, &host)),
            };
            let secure = got.url.scheme() == "https";
            // To the phone, the other way to reach the same page is the same address.
            let other = got.moved().filter(|to| to.scheme() != got.url.scheme() && plainly(to) == plainly(&got.url));
            let next = if other.is_some() { !secure } else { secure };
            self.secure.lock().unwrap().insert(site.clone(), next);
            if other.is_none() || !matches!(&request.method[..], "GET" | "HEAD") {
                return Ok(got);
            }
            known = Some(next);
        }
        Err("The site sends the phone back and forth.".into())
    }

    fn ask(&self, request: &Request, url: &Url, secure: bool) -> Result<Got, Error> {
        let mut url = url.clone();
        if secure {
            let _ = url.set_scheme("https");
        }
        url.set_fragment(None);
        let method = Method::from_bytes(request.method.as_bytes()).map_err(|e| Error::Http(e.into()))?;
        let mut asked = Asked::builder().method(&method).uri(url.as_str());
        // The gateway reads pages and pictures itself; it gives the phone what it can show.
        asked = asked.header("Accept", if request.wants_page() { "text/html, application/xhtml+xml, */*;q=0.8" } else { request.header("Accept").unwrap_or("*/*") });
        for (name, value) in PASSED.iter().filter_map(|n| Some((n, request.header(n)?))) {
            asked = asked.header(*name, value);
        }
        let all: Vec<&str> = request.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("Cookie")).map(|(_, c)| &c[..]).collect();
        let all = cookies(&all.join("; "), secure);
        if !all.is_empty() {
            asked = asked.header("Cookie", all);
        }
        let response = if request.body.is_empty() && method != Method::POST {
            self.agent.run(asked.body(()).map_err(Error::Http)?)
        } else {
            self.agent.run(asked.body(&request.body[..]).map_err(Error::Http)?)
        }?;
        let (head, mut body) = response.into_parts();
        let headers = head.headers.iter().map(|(n, v)| (n.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
        let body = if method == Method::HEAD { Vec::new() } else { body.with_config().limit(LARGEST).read_to_vec()? };
        Ok(Got { url, status: head.status.as_u16(), headers, body })
    }
}

/// As the phone is to see an address: it cannot open secure ones, and so asks us.
pub fn plainly(url: &Url) -> Url {
    let mut url = url.clone();
    if url.scheme() == "https" {
        let _ = url.set_scheme("http");
    }
    url
}

fn is_certificate(e: &Error) -> bool {
    e.to_string().contains("invalid peer certificate")
}

/// Whether a site may have no secure way at all. One whose certificate is wrong has one.
fn may_try_plainly(e: &Error) -> bool {
    let refused = matches!(e, Error::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied);
    !refused && !is_certificate(e) && !matches!(e, Error::HostNotFound | Error::BodyExceedsLimit(_) | Error::Http(_) | Error::BadUri(_))
}

fn words(e: &Error, host: &str) -> String {
    match e {
        _ if is_certificate(e) => CERTIFICATE.into(),
        Error::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => e.to_string(),
        Error::Timeout(_) => format!("{host} does not answer."),
        Error::HostNotFound => format!("There is no site called {host}, or this computer is offline."),
        Error::BodyExceedsLimit(_) => format!("This is larger than {} MB, too much for the phone.", LARGEST >> 20),
        _ => format!("{host} cannot be reached: {e}."),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A server on this computer that gives fixed answers by path, without a secure way, and what it was asked.
    pub fn serve(pages: &'static [(&'static str, &'static str, &'static [u8])]) -> (Fetcher, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let test = listener.local_addr().unwrap();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let log = heard.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let (mut head, mut line) = (String::new(), String::new());
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    head += &std::mem::take(&mut line);
                }
                // Anything else is an attempt to speak securely.
                if !head.contains(" HTTP/1.1") {
                    continue;
                }
                let length = head.to_lowercase().split("content-length: ").nth(1).map_or(0, |l| l.split('\r').next().unwrap().parse().unwrap());
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let path = head.split(' ').nth(1).unwrap().to_string();
                log.lock().unwrap().push(head + &String::from_utf8_lossy(&body));
                let (_, headers, body) = pages.iter().find(|p| p.0 == path).copied().unwrap_or(("", "HTTP/1.1 404 No\r\nContent-Type: text/plain", b"none"));
                let mut stream = reader.into_inner();
                let _ = write!(stream, "{headers}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len());
                let _ = stream.write_all(body);
            }
        });
        (Fetcher::with(Outside { test: Some(test), ..Default::default() }, None), heard)
    }

    pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Request {
        let headers = headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        Request { method: method.into(), url: url.into(), headers, body: body.into(), ..Default::default() }
    }

    #[test]
    fn what_a_site_gets_to_know() {
        let (fetcher, heard) = serve(&[("/a?b", "HTTP/1.1 200 OK\r\nSet-Cookie: a=1; Path=/; HttpOnly; Secure\r\nSet-Cookie: b=2; SameSite=Lax", b"hello")]);
        let phone = [("User-Agent", "Nokia6555b/2.0"), ("x-wap-profile", "x"), ("Referer", "http://secret/"), ("Accept-Language", "en"), ("Cookie", "$Version=1; bb5-secure-s=1; c=3")];
        let got = fetcher.fetch(&request("GET", "http://a.test/a?b#c", &phone, b"")).unwrap();
        assert_eq!((got.status, &got.body[..], got.url.as_str()), (200, &b"hello"[..], "http://a.test/a?b"));
        assert_eq!(got.cookies().collect::<Vec<_>>(), ["bb5-secure-a=1; Path=/", "b=2"]);
        let heard = heard.lock().unwrap()[0].to_lowercase();
        assert!(heard.contains("accept-language: en\r\n") && heard.contains("cookie: c=3\r\n") && heard.contains("user-agent: mozilla/5.0 (compatible; bb5-gateway)\r\n"), "{heard}");
        for never in ["nokia", "wap", "referer", "secret", "s=1"] {
            assert!(!heard.contains(never), "{never} in {heard}");
        }
    }

    #[test]
    fn what_is_typed_goes_plainly_only_to_sites_known_to_be_plain() {
        let (fetcher, heard) = serve(&[("/", "HTTP/1.1 200 OK", b"form")]);
        let form = request("POST", "http://a.test/", &[("Content-Type", "application/x-www-form-urlencoded")], b"q=1");
        assert!(fetcher.fetch(&form).is_err());
        assert!(heard.lock().unwrap().is_empty());
        fetcher.fetch(&request("GET", "http://a.test/", &[], b"")).unwrap();
        fetcher.fetch(&form).unwrap();
        assert!(heard.lock().unwrap()[1].ends_with("\r\n\r\nq=1") || heard.lock().unwrap()[1].ends_with("q=1"));
    }

    #[test]
    fn nothing_at_home() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let fetcher = Fetcher::with(Outside::default(), None);
        for host in ["127.0.0.1", "127.1", "2130706433", "0x7f.0.0.1", "0.0.0.0", "[::1]", "[::ffff:127.0.0.1]", "localhost", "a.localhost", "192.168.1.1"] {
            assert!(fetcher.fetch(&request("GET", &format!("http://{host}:{port}/"), &[], b"")).is_err(), "{host}");
        }
        assert_eq!(fetcher.fetch(&request("GET", &format!("http://127.0.0.1:{port}/"), &[], b"")).err().unwrap(), REFUSED);
        assert!(listener.accept().is_err(), "a connection was made");
        for bad in ["file:///etc/passwd", "https://example.com/", "", "http://", "gopher://a.b/", "x"] {
            assert!(fetcher.fetch(&request("GET", bad, &[], b"")).is_err(), "{bad}");
        }
        // The same if a proxy does the fetching.
        let proxied = Fetcher::with(Outside::default(), Proxy::new(&format!("http://127.0.0.1:{port}")).ok());
        for host in ["127.0.0.1", "10.0.0.1", "[::1]", "x.local", "router"] {
            assert!(proxied.fetch(&request("GET", &format!("http://{host}/"), &[], b"")).is_err(), "{host}");
        }
        assert!(listener.accept().is_err(), "the proxy was asked");
    }
}
