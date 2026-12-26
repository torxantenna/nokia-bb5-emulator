//! Behavioural replacements for code we do not have, and every deliberate departure from the
//! firmware's own logic. Each use is counted so reports can show what was faked.

use crate::cpu::{Bus, Cpu};
use crate::network;
use crate::soc::Soc;

/// The boot ROM's one known entry. NOLO uses it to verify images; MCUSW, with the MMU on, uses it
/// to run a secure service named by a 16-byte identifier. The ROM itself is missing.
pub const ROM_ENTRY: u32 = 0xffff_0808;
/// First three words of every secure service identifier; the fourth holds the service number.
const SERVICE_ID: [u32; 3] = [0x96bd_0fab, 0x71c2_2aaf, 0xaf64_62d2];
/// Signed image check; MCUSW runs it over the DSP code before starting the DSP.
const SERVICE_VERIFY_IMAGE: u32 = 0x14;
/// Runs one of the protected applications in flash.
const SERVICE_RUN: u32 = 0x12;
/// The table of protected applications: 32-byte entries, offset first, name at 0x14.
const APPLICATIONS: u32 = 0x49700;
/// Commands of the application PA_CRYPT: undo and make a sealed copy that only this phone can read.
const CRYPT_OPEN: u8 = 0x0b;
const CRYPT_SEAL: u8 = 0x0c;
/// Bytes a sealed copy has in front of the data. A real one is made with a key inside the chip; ours
/// has a check value, the length and zeros, and a fixed key, so it protects nothing.
const SEAL: u32 = 0x20;
const SEAL_KEY: (u64, u64) = (0x656d_756c_6174_6f72, 0x6e6f_7420_7365_6372);
const SUCCESS: u32 = 1;
const FAILURE: u32 = 0;

/// The firmware's functions that pass Phonet messages from one of its parts to another.
#[derive(Default, Debug, Clone, Copy)]
pub struct Router {
    /// Sends the message at r0 to its receiver. Every message comes through here.
    send: u32,
    /// Sends the message at r0 to all who asked for such announcements, except object r1.
    publish: u32,
}

/// The beginnings of these functions, as Thumb code; `None` where versions of the firmware differ.
const SEND: [Option<u16>; 26] = {
    const fn s(v: u16) -> Option<u16> { Some(v) }
    [s(0xb5f8), s(0x0004), None, None, s(0x0a01), s(0x0200), s(0x4301), s(0x9100), None, s(0x2002), None, s(0x466a), None, None,
     s(0x7860), None, s(0x7832), s(0x0881), s(0x0089), s(0x4291), None, s(0x79a1), s(0x0780), s(0x0d80), s(0x1808), None]
};
const PUBLISH: [Option<u16>; 11] = {
    const fn s(v: u16) -> Option<u16> { Some(v) }
    [s(0xb5f3), s(0x0006), s(0x2000), s(0xb087), s(0x9006), s(0x9005), s(0x9004), s(0x2052), None, None, s(0x78f4)]
};
/// Sender's device in our announcements while the firmware copies them, to tell them from its own. It
/// stands for the phone itself, like 0, with numbers of objects that do not exist.
const OURS: u8 = 3;
/// The main program is at this address, and its code at this offset in flash.
const PROGRAM: (u32, usize) = (0xf000_0000, 0x4_0000);

impl Router {
    /// Look for the functions in the firmware. Without them there is no network.
    pub fn find(flash: &[u8]) -> Option<Router> {
        let half = |at: usize| u16::from_le_bytes([flash[at], flash[at + 1]]);
        let find = |code: &[Option<u16>]| {
            let last = flash.len().saturating_sub(code.len() * 2);
            let mut found = (PROGRAM.1..last).step_by(2).filter(|&at| code.iter().enumerate().all(|(i, c)| c.is_none_or(|c| c == half(at + 2 * i))));
            let at = found.next()?;
            found.next().is_none().then_some(PROGRAM.0 + (at - PROGRAM.1) as u32)
        };
        Some(Router { send: find(&SEND)?, publish: find(&PUBLISH)? })
    }

    /// Where to call `Hle::route`; no address if nothing was found.
    pub fn entry(router: &Option<Router>) -> u32 {
        router.map_or(u32::MAX, |r| r.send)
    }
}

#[derive(Default, Debug)]
pub struct Hle {
    pub used: std::collections::BTreeMap<&'static str, u64>,
    pub unknown_rom_calls: std::collections::BTreeMap<u32, u64>,
    /// Secure services requested, by number: calls and the last caller.
    pub services: std::collections::BTreeMap<u32, (u64, u32)>,
    /// Protected applications requested, by name and command: calls and the last result.
    pub applications: std::collections::BTreeMap<(String, u8), (u64, u32)>,
}

impl Hle {
    fn note(&mut self, name: &'static str) {
        *self.used.entry(name).or_default() += 1;
    }

    /// Handle a jump into the missing boot ROM. Returns false when nothing is known about the entry.
    pub fn rom_call(&mut self, cpu: &mut Cpu, soc: &mut Soc) -> bool {
        if cpu.pc != ROM_ENTRY {
            *self.unknown_rom_calls.entry(cpu.pc).or_default() += 1;
            return false;
        }
        let id: [u32; 4] = std::array::from_fn(|i| soc.fetch32(cpu.r[0] + 4 * i as u32));
        cpu.r[0] = if !cpu.mmu.enabled() {
            self.note("boot ROM: image verification reported success");
            SUCCESS
        } else if id[..3] == SERVICE_ID {
            self.service(id[3] >> 16, cpu, soc)
        } else {
            return false;
        };
        cpu.jump(cpu.r[14]);
        true
    }

    /// The firmware is about to pass on the message at r0. Those between its other parts and its network,
    /// call and text servers go over the link to the DSP, where `network` answers in the servers' place.
    /// What comes back is made to look as though the servers had sent it.
    pub fn route(&mut self, router: Router, cpu: &mut Cpu, soc: &mut Soc) {
        // Without a SIM card there is no network either.
        if soc.simif.sim.is_none() {
            return;
        }
        let at = cpu.r[0];
        let mut head = [0; 15];
        for (i, b) in head.iter_mut().enumerate() {
            let va = at + i as u32;
            *b = cpu.peek32(soc, va).unwrap_or(0).to_le_bytes()[va as usize & 3];
        }
        let [_, to, from, resource, _, _, receiver, sender, _, id, _, _, _, _, kind] = head;
        if ![network::CALLS, network::NETWORK, network::TEXTS].contains(&resource) {
            return;
        }
        if resource == network::TEXTS && id == network::REGISTER && to == 0 {
            soc.dsp.network.registered([from, sender], kind, soc.cycles);
        }
        let server = soc.dsp.network.server(resource, [to, receiver], id);
        let there = network::DEVICE;
        if from == there {
            self.note("network: a message from our stand-in delivered as the phone's own");
            cpu.poke8(soc, at, 0);
            cpu.poke8(soc, at + 7, server);
            let everyone = [to, receiver] == network::EVERYONE;
            cpu.poke8(soc, at + 2, if everyone { OURS } else { 0 });
            if everyone {
                cpu.r[1] = 0;
                cpu.jump(router.publish | 1);
            }
        } else if from == OURS && sender == server {
            // A copy of an announcement, on its way to one of those who asked for it.
            cpu.poke8(soc, at + 2, 0);
        } else if (receiver == server || receiver == 0) && to == 0 && soc.dsp.network.serves(resource, id) {
            self.note("network: a question to the phone's own server answered by our stand-in");
            cpu.poke8(soc, at + 1, there);
        } else if sender == server && from == 0 && soc.dsp.network.silences(resource, id) {
            self.note("network: an announcement by the phone's own server kept back");
            cpu.poke8(soc, at + 1, there);
        }
    }

    /// Services we cannot reproduce report failure; the firmware has a path for that.
    fn service(&mut self, number: u32, cpu: &mut Cpu, soc: &mut Soc) -> u32 {
        let entry = self.services.entry(number).or_default();
        *entry = (entry.0 + 1, cpu.r[14]);
        match number {
            SERVICE_VERIFY_IMAGE => {
                self.note("boot ROM: signed image check reported success");
                SUCCESS
            }
            SERVICE_RUN => self.application(cpu, soc),
            _ => FAILURE,
        }
    }

    /// Run a protected application: r2 is its code, and the stack holds the addresses of a request and
    /// a reply. All addresses are physical.
    fn application(&mut self, cpu: &mut Cpu, soc: &mut Soc) -> u32 {
        let argument = |cpu: &mut Cpu, soc: &mut Soc, i: u32| cpu.peek32(soc, cpu.r[13] + 4 * i).unwrap_or(0);
        let (request, reply) = (argument(cpu, soc, 0), argument(cpu, soc, 1));
        let entry = (0..32).map(|i| APPLICATIONS + 32 * i).find(|&e| APPLICATIONS.wrapping_add(soc.read32(e)) == cpu.r[2]);
        let name = entry.map_or("unknown".into(), |e| (e + 0x14..e + 0x20).map(|a| soc.read8(a)).take_while(|&b| b != 0).map(char::from).collect::<String>());
        let command = soc.read8(request + 2);
        let result = match (name.as_str(), command) {
            ("PA_CRYPT", CRYPT_OPEN) => {
                self.note("protected application: opened a copy sealed by this emulator");
                open(soc, request, reply)
            }
            ("PA_CRYPT", CRYPT_SEAL) => {
                self.note("protected application: sealed data with a fixed key");
                seal(soc, request, reply)
            }
            _ => FAILURE,
        };
        let entry = self.applications.entry((name, command)).or_default();
        *entry = (entry.0 + 1, result);
        result
    }
}

/// The parts of a PA_CRYPT request: a purpose number and argument, which select the key, then the
/// data's address and its length.
fn crypt_request(soc: &mut Soc, request: u32) -> ([u8; 8], u32, u32) {
    let purpose = std::array::from_fn(|i| soc.read8(request + 4 + i as u32));
    (purpose, soc.read32(request + 0xc), soc.read32(request + 0x10))
}

/// Write the reply: status, and the length of the data written.
fn crypt_reply(soc: &mut Soc, reply: u32, length: u32) -> u32 {
    soc.write32(reply, SUCCESS);
    soc.write32(reply + 8, length);
    SUCCESS
}

fn seal(soc: &mut Soc, request: u32, reply: u32) -> u32 {
    let (purpose, from, length) = crypt_request(soc, request);
    let (total, to) = (soc.read32(request + 0x14), soc.read32(reply + 4));
    if total < SEAL || length > total - SEAL {
        return FAILURE;
    }
    // The space after the data, up to a multiple of 16 bytes, is sealed as zeros.
    let mut data: Vec<u8> = (0..total - SEAL).map(|i| if i < length { soc.read8(from + i) } else { 0 }).collect();
    let check = check_value(&purpose, length, &data);
    scramble(&check, &mut data);
    let header = check.iter().copied().chain(length.to_le_bytes()).chain([0; 12]);
    for (i, b) in header.chain(data).enumerate() {
        soc.write8(to + i as u32, b);
    }
    crypt_reply(soc, reply, total)
}

fn open(soc: &mut Soc, request: u32, reply: u32) -> u32 {
    let (purpose, from, total) = crypt_request(soc, request);
    let to = soc.read32(reply + 4);
    let mut bytes = (0..total).map(|i| soc.read8(from + i)).collect::<Vec<_>>();
    if total < SEAL {
        return FAILURE;
    }
    let mut data = bytes.split_off(SEAL as usize);
    let length = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
    let check: [u8; 16] = bytes[..16].try_into().unwrap();
    scramble(&check, &mut data);
    if length as usize > data.len() || check != check_value(&purpose, length, &data) {
        return FAILURE;
    }
    for (i, b) in data.into_iter().take(length as usize).enumerate() {
        soc.write8(to + i as u32, b);
    }
    crypt_reply(soc, reply, length)
}

fn check_value(purpose: &[u8; 8], length: u32, data: &[u8]) -> [u8; 16] {
    let mut out = [0; 16];
    for (i, half) in out.chunks_mut(8).enumerate() {
        let message = [&[i as u8][..], purpose, &length.to_le_bytes(), data].concat();
        half.copy_from_slice(&siphash(SEAL_KEY, &message).to_le_bytes());
    }
    out
}

fn scramble(check: &[u8; 16], data: &mut [u8]) {
    for (i, chunk) in data.chunks_mut(8).enumerate() {
        let stream = siphash(SEAL_KEY, &[&[2][..], check, &(i as u32).to_le_bytes()].concat()).to_le_bytes();
        chunk.iter_mut().zip(stream).for_each(|(b, s)| *b ^= s);
    }
}

/// SipHash-2-4. Kept here because sealed data ends up in saved flash, so it must never change.
fn siphash((k0, k1): (u64, u64), message: &[u8]) -> u64 {
    let mut v = [k0 ^ 0x736f_6d65_7073_6575, k1 ^ 0x646f_7261_6e64_6f6d, k0 ^ 0x6c79_6765_6e65_7261, k1 ^ 0x7465_6462_7974_6573];
    let round = |v: &mut [u64; 4]| {
        v[0] = v[0].wrapping_add(v[1]);
        v[1] = v[1].rotate_left(13) ^ v[0];
        v[0] = v[0].rotate_left(32);
        v[2] = v[2].wrapping_add(v[3]);
        v[3] = v[3].rotate_left(16) ^ v[2];
        v[0] = v[0].wrapping_add(v[3]);
        v[3] = v[3].rotate_left(21) ^ v[0];
        v[2] = v[2].wrapping_add(v[1]);
        v[1] = v[1].rotate_left(17) ^ v[2];
        v[2] = v[2].rotate_left(32);
    };
    let mut padded = message.to_vec();
    padded.resize(message.len() / 8 * 8 + 7, 0);
    padded.push(message.len() as u8);
    for word in padded.chunks_exact(8) {
        let m = u64::from_le_bytes(word.try_into().unwrap());
        v[3] ^= m;
        (0..2).for_each(|_| round(&mut v));
        v[0] ^= m;
    }
    v[2] ^= 0xff;
    (0..4).for_each(|_| round(&mut v));
    v[0] ^ v[1] ^ v[2] ^ v[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_data_opens_again_unless_damaged() {
        let mut soc = Soc::new(vec![0xff; 0x10000]);
        const RAM: u32 = 0x1000_0000;
        let (request, reply, buffer) = (RAM, RAM + 0x40, RAM + 0x100);
        let prepare = |soc: &mut Soc, from: u32, length: u32, room: u32, to: u32| {
            for (at, v) in [(4, 0xf), (8, 1), (0xc, from), (0x10, length), (0x14, room)] {
                soc.write32(request + at, v);
            }
            soc.write32(reply + 4, to);
        };
        (0..5).for_each(|i| soc.write8(buffer + SEAL + i, 10 + i as u8));
        // The firmware seals in place, with the data where it will end up.
        prepare(&mut soc, buffer + SEAL, 5, 0x30, buffer);
        assert_eq!((seal(&mut soc, request, reply), soc.read32(reply + 8)), (SUCCESS, 0x30));
        assert_ne!(soc.read8(buffer + SEAL), 10);
        prepare(&mut soc, buffer, 0x30, 0x10, buffer + 0x100);
        assert_eq!((open(&mut soc, request, reply), soc.read32(reply + 8)), (SUCCESS, 5));
        assert_eq!(soc.read8(buffer + 0x104), 14);
        soc.write8(buffer + 0x28, 1);
        assert_eq!(open(&mut soc, request, reply), FAILURE);
    }

    #[test]
    fn siphash_matches_its_published_test_vector() {
        let message: Vec<u8> = (0..15).collect();
        assert_eq!(siphash((0x0706_0504_0302_0100, 0x0f0e_0d0c_0b0a_0908), &message), 0xa129_ca61_49be_45e5);
    }
}
