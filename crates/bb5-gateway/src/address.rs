//! Which addresses the gateway may connect to: those on the internet, and nothing at home. Otherwise a page
//! could have the phone open the settings of the user's router, or programs that serve this computer only.

use std::fmt::Debug;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;
use ureq::Error;

pub const REFUSED: &str = "This address is on your computer or your home network, where the phone may not go.";

fn public4(a: Ipv4Addr) -> bool {
    let [a, b, c, _] = a.octets();
    !matches!(
        (a, b, c),
        (0 | 10 | 127, ..) | (100, 64..=127, _) | (169, 254, _) | (172, 16..=31, _) | (192, 168, _) | (192, 0, 0 | 2) | (198, 18 | 19, _) | (198, 51, 100) | (203, 0, 113) | (224.., ..)
    )
}

fn public6(a: Ipv6Addr) -> bool {
    let last = |s: &[u16]| Ipv4Addr::from((s[6] as u32) << 16 | s[7] as u32);
    match a.segments() {
        // An older address in the new form, or behind a translator.
        s @ ([0, 0, 0, 0, 0, 0xffff, ..] | [0x64, 0xff9b, 0, 0, 0, 0, ..]) => public4(last(&s)),
        // For special uses, examples, and tunnels, which lead to an older address.
        [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..] => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

/// This computer's own addresses towards the internet. Nothing is sent to find them out.
fn own() -> Vec<IpAddr> {
    let towards = |from: &str, to: &str| {
        let socket = UdpSocket::bind(from).ok()?;
        socket.connect(to).ok()?;
        socket.local_addr().ok().map(|a| a.ip())
    };
    // Any address outside does; these are of the root name servers.
    [towards("0.0.0.0:0", "198.41.0.4:53"), towards("[::]:0", "[2001:503:ba3e::2:30]:53")].into_iter().flatten().collect()
}

/// Whether two addresses are likely in one home, whose devices share the beginning of new addresses.
fn together(a: IpAddr, b: IpAddr) -> bool {
    match (a, b) {
        (IpAddr::V6(a), IpAddr::V6(b)) => u128::from(a) >> 72 == u128::from(b) >> 72,
        _ => a == b,
    }
}

fn allowed(ip: IpAddr, own: &[IpAddr]) -> bool {
    let public = match ip {
        IpAddr::V4(a) => public4(a),
        IpAddr::V6(a) => public6(a),
    };
    public && !own.iter().any(|o| together(ip, *o))
}

/// Looks names up, and lets only allowed addresses through. As these are the ones connected to, a name
/// cannot lead elsewhere between the check and the connection.
#[derive(Debug, Default)]
pub struct Outside {
    pub names: DefaultResolver,
    /// The proxy that the user's computer is set up with, by name and port. It may be anywhere. `fetch` lets
    /// the phone ask it only for what is outside.
    pub proxy: Option<(String, u16)>,
    /// A server that a test runs on this computer.
    #[cfg(test)]
    pub test: Option<SocketAddr>,
}

impl Resolver for Outside {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, Error> {
        #[cfg(test)]
        if let Some(at) = self.test.filter(|_| uri.host().is_some_and(|h| h.ends_with(".test"))) {
            let mut found = self.empty();
            found.push(at);
            return Ok(found);
        }
        let all = self.names.resolve(uri, config, timeout)?;
        if self.proxy.as_ref().is_some_and(|(host, port)| uri.host() == Some(host) && uri.port_u16() == Some(*port)) {
            return Ok(all);
        }
        let own = own();
        let mut found = self.empty();
        all.iter().filter(|a| allowed(a.ip(), &own)).for_each(|a| found.push(*a));
        if found.is_empty() {
            return Err(refused());
        }
        Ok(found)
    }
}

pub fn refused() -> Error {
    Error::Io(io::Error::new(io::ErrorKind::PermissionDenied, REFUSED))
}

/// Whether a proxy, which looks names up by itself, may be asked for this. What we cannot look up is left to it.
pub fn may_ask_proxy(host: &str, addresses: impl Iterator<Item = SocketAddr>) -> bool {
    let own = own();
    may_name(host) && addresses.into_iter().all(|a| allowed(a.ip(), &own))
}

/// Names that never mean anything on the internet.
pub fn may_name(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let home = ["localhost", "local", "internal", "lan", "home", "intranet", "arpa", "localdomain", "private", "corp"];
    host.starts_with('[') || host.rsplit_once('.').is_some_and(|(_, last)| !home.contains(&last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_at_home() {
        let mine: [IpAddr; 2] = ["93.184.216.99".parse().unwrap(), "2a02:1234:5678:9a00::5".parse().unwrap()];
        for good in ["93.184.216.34", "1.1.1.1", "172.15.0.1", "172.32.0.1", "100.128.0.1", "2606:2800:220:1::1", "::ffff:1.1.1.1", "64:ff9b::101:101", "2a02:1234:5678:9b00::1"] {
            assert!(allowed(good.parse().unwrap(), &mine), "{good}");
        }
        for bad in [
            "127.0.0.1", "0.0.0.0", "10.1.2.3", "192.168.1.1", "172.16.0.1", "172.31.255.255", "169.254.169.254", "100.64.0.1", "224.0.0.1", "255.255.255.255", "198.18.0.1", "93.184.216.99", "::", "::1",
            "fe80::1", "fd00::1", "ff02::1", "::ffff:127.0.0.1", "::ffff:192.168.1.1", "::7f00:1", "64:ff9b::a00:1", "2002:7f00:1::", "2001::1", "2001:db8::1", "2a02:1234:5678:9a01::1",
        ] {
            assert!(!allowed(bad.parse().unwrap(), &mine), "{bad}");
        }
    }

    #[test]
    fn names_at_home() {
        for good in ["example.com", "EXAMPLE.com.", "1.1.1.1", "[2606:2800:220:1::1]"] {
            assert!(may_name(good), "{good}");
        }
        for bad in ["localhost", "router", "a.localhost", "printer.local", "x.LAN.", "metadata.google.internal", ""] {
            assert!(!may_name(bad), "{bad}");
        }
    }
}
