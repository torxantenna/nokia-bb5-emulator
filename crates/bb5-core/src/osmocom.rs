//! The way to Osmocom's `osmo-bts-virtual`, a base station without a radio. It takes and gives blocks in
//! UDP packets with a GSMTAP head, all on this computer: nothing is transmitted.

use crate::gsm::outside::{Outside, Packet, Part};
use crate::Machine;
use std::io::{Error, Result};
use std::net::{Ipv4Addr, UdpSocket};
use std::os::fd::FromRawFd;
use std::time::{Duration, Instant};

/// What the base station sends goes to every phone in this group, and phones send to it alone.
const GROUP: Ipv4Addr = Ipv4Addr::new(239, 193, 23, 1);
const GROUP_PORT: u16 = 4730;
const STATION: (Ipv4Addr, u16) = (Ipv4Addr::LOCALHOST, 4729);
/// The head: version 2, 4 words long, about GSM's air. In the channel, the bit for packets from a phone.
const START: [u8; 3] = [2, 4, 1];
const HEAD: usize = 16;
const FROM_PHONE: u16 = 0x4000;
const CHANNEL: u16 = 0x3fff;
/// Kinds of channel in it; signalling with 4 or 8 phones to a timeslot; the bit for the slow part.
const BROADCAST: u8 = 1;
const REQUEST: u8 = 3;
const FOUR: u8 = 7;
const EIGHT: u8 = 8;
const SPEECH: u8 = 9;
const SLOW: u8 = 0x80;
/// Without a packet for so long, there is no network.
const SILENCE: Duration = Duration::from_secs(1);

pub struct Osmocom {
    down: UdpSocket,
    up: UdpSocket,
    heard: Option<Instant>,
}

impl Osmocom {
    pub fn open() -> Result<Osmocom> {
        let down = shared()?;
        down.join_multicast_v4(&GROUP, &Ipv4Addr::LOCALHOST)?;
        down.set_nonblocking(true)?;
        let up = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        up.set_nonblocking(true)?;
        Ok(Osmocom { down, up, heard: None })
    }

    /// Carry over what the network and the phone have for each other. Returns for how many cycles the
    /// phone may run until it is as far as the network, if it follows one.
    pub fn exchange(&mut self, m: &mut Machine) -> Option<u64> {
        let mut packets = Vec::new();
        let mut bytes = [0; 256];
        while let Ok(length) = self.down.recv(&mut bytes) {
            packets.extend(read(&bytes[..length]));
        }
        if !packets.is_empty() {
            self.heard = Some(Instant::now());
        }
        let quiet = self.heard.map(|heard| heard.elapsed());
        let silent = quiet.is_none_or(|quiet| quiet > SILENCE);
        let (leash, sent) = m.soc.with_outside(|o| {
            packets.into_iter().for_each(|p| o.heard(p));
            // 26 frames take 120 ms.
            o.passed(quiet.unwrap_or_default().as_micros() as u64 * 26 / 120_000);
            if silent && o.alive() {
                o.gone();
            }
            o.sent()
        });
        for packet in sent {
            // Without a base station nobody takes it, which is how it is with radio.
            let _ = self.up.send_to(&write(&packet), STATION);
        }
        leash
    }

    /// Wait a little for the network.
    pub fn wait(&self) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A socket at the group's port, which every phone on this computer opens.
fn shared() -> Result<UdpSocket> {
    let check = |done: libc::c_int| if done < 0 { Err(Error::last_os_error()) } else { Ok(done) };
    let on: libc::c_int = 1;
    let mut at: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    at.sin_family = libc::AF_INET as _;
    at.sin_port = GROUP_PORT.to_be();
    at.sin_addr.s_addr = u32::from_ne_bytes(GROUP.octets());
    // SAFETY: the socket is ours alone, and closed by the `UdpSocket` whatever happens next. The pointers
    // are to values that live through the calls, with their sizes.
    unsafe {
        let raw = check(libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0))?;
        let socket = UdpSocket::from_raw_fd(raw);
        check(libc::setsockopt(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, (&raw const on).cast(), size_of_val(&on) as _))?;
        check(libc::bind(raw, (&raw const at).cast(), size_of_val(&at) as _))?;
        Ok(socket)
    }
}

/// A packet from the network, if it is one.
fn read(bytes: &[u8]) -> Option<Packet> {
    let (head, data) = bytes.split_at_checked(HEAD)?;
    let channel = u16::from_be_bytes([head[4], head[5]]);
    if head[..3] != START || channel & FROM_PHONE != 0 || data.is_empty() {
        return None;
    }
    let part = match head[12] {
        BROADCAST => Part::Broadcast,
        // Any of those for all phones.
        2 | 4 | 5 => Part::Common,
        FOUR | EIGHT => Part::Small,
        SPEECH => Part::Speech,
        kind if kind == FOUR | SLOW || kind == EIGHT | SLOW => Part::SmallSlow,
        kind if kind == SPEECH | SLOW => Part::SpeechSlow,
        _ => return None,
    };
    let frame = u32::from_be_bytes([head[8], head[9], head[10], head[11]]);
    Some(Packet { frame: frame.into(), channel: channel & CHANNEL, slot: head[3], sub: head[14], part, data: data.to_vec() })
}

fn write(p: &Packet) -> Vec<u8> {
    // Timeslot 0 has room for 4 phones beside what the cell says to all.
    let small = if p.slot == 0 { FOUR } else { EIGHT };
    let kind = match p.part {
        Part::Broadcast | Part::Common => BROADCAST,
        Part::Request => REQUEST,
        Part::Small => small,
        Part::SmallSlow => small | SLOW,
        Part::Speech => SPEECH,
        Part::SpeechSlow => SPEECH | SLOW,
    };
    let [high, low] = (p.channel | FROM_PHONE).to_be_bytes();
    [&START[..], &[p.slot, high, low, 0, 0], &(p.frame as u32).to_be_bytes(), &[kind, 0, p.sub, 0], &p.data].concat()
}

/// Turn a phone to Osmocom's network, whether there is one yet or not.
pub fn attach(m: &mut Machine) {
    m.soc.dsp.outside = Some(Outside::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets() {
        for (part, slot) in [(Part::Small, 0), (Part::SmallSlow, 0), (Part::Small, 2), (Part::Speech, 3), (Part::SpeechSlow, 3)] {
            let p = Packet { frame: 2_000_000, channel: 20, slot, sub: 1, part, data: vec![7; 23] };
            let mut bytes = write(&p);
            assert_eq!(read(&bytes), None, "from another phone");
            bytes[4] = 0;
            assert_eq!(read(&bytes), Some(p));
        }
        for length in 0..60 {
            assert_eq!(read(&vec![0xff; length]), None);
        }
        assert_eq!(read(&[START.as_slice(), &[0; 13]].concat()), None);
    }
}
