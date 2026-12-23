//! Nokia BB5 firmware files: container parser, flash image builder, table of contents.
//!
//! A container is a big-endian TLV header followed by blocks. Each block carries a flash address and
//! a payload. Two checksums protect it: an inverted byte sum over the block header, and the XOR of
//! the payload's big-endian halfwords.

mod package;
pub use package::{FirmwareSet, Package};

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotAContainer,
    Truncated(usize),
    UnknownBlock { offset: usize, content: u8, kind: u8 },
    HeaderChecksum { offset: usize },
    DataChecksum { offset: usize },
    OutsideFlash { address: u32, len: usize },
    BadToc(&'static str),
    Package(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotAContainer => write!(f, "not a BB5 firmware container"),
            Error::Truncated(o) => write!(f, "file ends early at offset {o:#x}"),
            Error::UnknownBlock { offset, content, kind } => {
                write!(f, "unknown block {content:#04x}/{kind:#04x} at offset {offset:#x}")
            }
            Error::HeaderChecksum { offset } => write!(f, "bad header checksum at offset {offset:#x}"),
            Error::DataChecksum { offset } => write!(f, "bad data checksum at offset {offset:#x}"),
            Error::OutsideFlash { address, len } => {
                write!(f, "block {address:#x}+{len:#x} is outside the flash")
            }
            Error::BadToc(s) => write!(f, "bad flash table of contents: {s}"),
            Error::Package(s) => write!(f, "{s}"),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}
fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
fn name_of(b: &[u8]) -> String {
    b.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect()
}

/// One flash block. Signed sections start with a named block (`NOLO`, `MCUSW`, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block<'a> {
    pub offset: usize,
    pub kind: u8,
    pub name: Option<String>,
    pub address: u32,
    pub data: &'a [u8],
}

#[derive(Debug, Clone)]
pub struct Container<'a> {
    /// Raw header, kept for its tags (tool version, platform, erase areas).
    pub header: &'a [u8],
    pub blocks: Vec<Block<'a>>,
}

impl<'a> Container<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self> {
        if file.len() < 9 || file[0] != 0xb2 {
            return Err(Error::NotAContainer);
        }
        let start = be32(&file[1..]) as usize + 5;
        if start > file.len() {
            return Err(Error::Truncated(file.len()));
        }
        let mut blocks = Vec::new();
        let mut at = start;
        while at < file.len() {
            let take = |from: usize, len: usize| {
                from.checked_add(len)
                    .and_then(|end| file.get(from..end))
                    .ok_or(Error::Truncated(from))
            };
            let head = take(at, 4)?;
            let (content, kind, head_len) = (head[0], head[2], head[3] as usize);
            // Offsets of (payload checksum, length + address) and whether a name is present.
            let (sum_at, len_at, named) = match (content, kind, head_len) {
                (0x54, 0x17, 14) => (3, 6, false),
                (0x5d, 0x27, 45) | (0x5d, 0x28, 67) => (35, 37, true),
                _ => return Err(Error::UnknownBlock { offset: at, content, kind }),
            };
            let fields = take(at + 4, head_len)?;
            let stored = take(at + 4 + head_len, 1)?[0];
            let sum = file[at + 1..at + 4 + head_len].iter().fold(0u8, |a, &b| a.wrapping_add(b));
            if stored != !sum {
                return Err(Error::HeaderChecksum { offset: at });
            }
            let len = be32(&fields[len_at..]) as usize;
            let address = be32(&fields[len_at + 4..]);
            let data = take(at + 5 + head_len, len)?;
            let xor = data.chunks(2).fold([0u8; 2], |a, c| [a[0] ^ c[0], a[1] ^ c.get(1).unwrap_or(&0)]);
            if xor != fields[sum_at..sum_at + 2] {
                return Err(Error::DataChecksum { offset: at });
            }
            let name = named.then(|| name_of(&fields[20..32]));
            blocks.push(Block { offset: at, kind, name, address, data });
            at += 5 + head_len + len;
        }
        Ok(Container { header: &file[..start], blocks })
    }
}

/// Raw NOR contents, erased to 0xff.
#[derive(Clone)]
pub struct FlashImage {
    pub bytes: Vec<u8>,
}

impl FlashImage {
    pub fn erased(size: usize) -> Self {
        FlashImage { bytes: vec![0xff; size] }
    }

    pub fn program(&mut self, container: &Container) -> Result<()> {
        for b in &container.blocks {
            let at = b.address as usize;
            self.bytes
                .get_mut(at..at + b.data.len())
                .ok_or(Error::OutsideFlash { address: b.address, len: b.data.len() })?
                .copy_from_slice(b.data);
        }
        Ok(())
    }

    pub fn toc(&self) -> Result<Vec<TocEntry>> {
        parse_toc(&self.bytes, TOC_ADDRESS)
    }
}

pub const TOC_ADDRESS: u32 = 0x40000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    pub name: String,
    /// Absolute flash address (stored relative to the table).
    pub address: u32,
    pub size: u32,
}

/// Entries are 32 bytes: offset, size, 12 reserved bytes, 12-byte name. 0xffffffff ends the table.
pub fn parse_toc(flash: &[u8], base: u32) -> Result<Vec<TocEntry>> {
    let table = flash.get(base as usize..).ok_or(Error::BadToc("outside flash"))?;
    let mut out = Vec::new();
    for e in table.chunks_exact(32).take(64) {
        if le32(e) == u32::MAX {
            return Ok(out);
        }
        out.push(TocEntry {
            name: name_of(&e[20..32]),
            address: base.wrapping_add(le32(e)),
            size: le32(&e[4..]),
        });
    }
    Err(Error::BadToc("no end marker"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(address: u32, data: &[u8]) -> Vec<u8> {
        let mut h = vec![0x54, 1, 0x17, 14, 0, 0, 0];
        let x = data.chunks(2).fold([0u8; 2], |a, c| [a[0] ^ c[0], a[1] ^ c.get(1).unwrap_or(&0)]);
        h.extend(x);
        h.push(1);
        h.extend((data.len() as u32).to_be_bytes());
        h.extend(address.to_be_bytes());
        h.push(!h[1..].iter().fold(0u8, |a, &b| a.wrapping_add(b)));
        h.extend(data);
        h
    }
    fn file(blocks: &[Vec<u8>]) -> Vec<u8> {
        let mut f = vec![0xb2, 0, 0, 0, 4, 0, 0, 0, 0];
        blocks.iter().for_each(|b| f.extend(b));
        f
    }

    #[test]
    fn parses_and_programs() {
        let f = file(&[block(0x10, &[1, 2, 3, 4]), block(0x20, &[9])]);
        let c = Container::parse(&f).unwrap();
        assert_eq!(c.blocks.len(), 2);
        let mut flash = FlashImage::erased(0x40);
        flash.program(&c).unwrap();
        assert_eq!(&flash.bytes[0x0f..0x15], &[0xff, 1, 2, 3, 4, 0xff]);
        assert_eq!(FlashImage::erased(8).program(&c), Err(Error::OutsideFlash { address: 0x10, len: 4 }));
    }

    #[test]
    fn detects_corruption() {
        let good = file(&[block(0x10, &[1, 2, 3, 4])]);
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(Container::parse(&bad).unwrap_err(), Error::DataChecksum { offset: 9 });
        let mut bad = good.clone();
        bad[9 + 17] ^= 1;
        assert_eq!(Container::parse(&bad).unwrap_err(), Error::HeaderChecksum { offset: 9 });
        assert!(matches!(Container::parse(&good[..good.len() - 1]), Err(Error::Truncated(_))));
        assert_eq!(Container::parse(b"MZ").unwrap_err(), Error::NotAContainer);
    }

    #[test]
    fn toc_offsets_wrap_below_the_table() {
        let mut flash = vec![0xff; 0x80];
        flash[0x40..0x60].fill(0);
        flash[0x40..0x44].copy_from_slice(&0xffff_ffe0u32.to_le_bytes());
        flash[0x44] = 0x20;
        flash[0x54..0x57].copy_from_slice(b"NPC");
        let toc = parse_toc(&flash, 0x40).unwrap();
        assert_eq!(toc, [TocEntry { name: "NPC".into(), address: 0x20, size: 0x20 }]);
    }
}
