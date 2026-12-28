//! Saving and restoring the whole phone.
//!
//! Each device lists its fields once, with `state!`. The list must be complete, so a new field that
//! is neither saved nor named after `skip` does not compile.

use std::collections::{BTreeMap, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Not a saved state, or one from another version of the emulator.
    Format,
    /// Damaged or cut off.
    Damaged,
    /// Belongs to other firmware.
    Firmware,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Error::Format => "not a saved state of this version of the emulator",
            Error::Damaged => "the saved state is damaged",
            Error::Firmware => "the saved state belongs to other firmware",
        })
    }
}
impl std::error::Error for Error {}

/// Loading works in place, which leaves skipped fields as they were.
pub trait State {
    fn save(&self, out: &mut Vec<u8>);
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error>;
}

/// Read a value that needs no place to go yet.
pub fn read<T: State + Default>(from: &mut &[u8]) -> Result<T, Error> {
    let mut v = T::default();
    v.load(from)?;
    Ok(v)
}

macro_rules! state {
    ($t:ty { $($field:ident),* $(,)? } $(skip { $($other:ident),* $(,)? })?) => {
        impl crate::state::State for $t {
            fn save(&self, out: &mut Vec<u8>) {
                let Self { $($field,)* $($($other: _,)*)? } = self;
                $(crate::state::State::save($field, out);)*
            }
            fn load(&mut self, from: &mut &[u8]) -> Result<(), crate::state::Error> {
                let Self { $($field,)* $($($other: _,)*)? } = self;
                $(crate::state::State::load($field, from)?;)*
                Ok(())
            }
        }
    };
}
pub(crate) use state;

/// An enumeration without contents, saved as the place of its value in the list. The first is the default.
macro_rules! numbered {
    ($(#[$about:meta])* $t:ident { $first:ident $(, $other:ident)* $(,)? }) => {
        $(#[$about])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
        pub enum $t {
            #[default]
            $first,
            $($other,)*
        }
        impl crate::state::State for $t {
            fn save(&self, out: &mut Vec<u8>) {
                out.push(*self as u8);
            }
            fn load(&mut self, from: &mut &[u8]) -> Result<(), crate::state::Error> {
                let number: u8 = crate::state::read(from)?;
                *self = *[$t::$first, $($t::$other),*].get(number as usize).ok_or(crate::state::Error::Damaged)?;
                Ok(())
            }
        }
    };
}
pub(crate) use numbered;

macro_rules! numbers {
    ($($t:ty)*) => { $(
        impl State for $t {
            fn save(&self, out: &mut Vec<u8>) {
                out.extend(self.to_le_bytes());
            }
            fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
                let (first, rest) = from.split_first_chunk().ok_or(Error::Damaged)?;
                (*self, *from) = (Self::from_le_bytes(*first), rest);
                Ok(())
            }
        }
    )* };
}
numbers!(u8 u16 u32 u64 i16 i32 i64);

impl State for usize {
    fn save(&self, out: &mut Vec<u8>) {
        (*self as u64).save(out);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        *self = usize::try_from(read::<u64>(from)?).map_err(|_| Error::Damaged)?;
        Ok(())
    }
}

impl State for bool {
    fn save(&self, out: &mut Vec<u8>) {
        out.push(*self as u8);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        *self = read::<u8>(from)? != 0;
        Ok(())
    }
}

impl<T: State, const N: usize> State for [T; N] {
    fn save(&self, out: &mut Vec<u8>) {
        self.iter().for_each(|v| v.save(out));
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        self.iter_mut().try_for_each(|v| v.load(from))
    }
}

impl<A: State, B: State> State for (A, B) {
    fn save(&self, out: &mut Vec<u8>) {
        self.0.save(out);
        self.1.save(out);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        self.0.load(from)?;
        self.1.load(from)
    }
}

impl<T: State + Default> State for Option<T> {
    fn save(&self, out: &mut Vec<u8>) {
        self.is_some().save(out);
        self.iter().for_each(|v| v.save(out));
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        *self = if read(from)? { Some(read(from)?) } else { None };
        Ok(())
    }
}

impl State for String {
    fn save(&self, out: &mut Vec<u8>) {
        self.clone().into_bytes().save(out);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        *self = String::from_utf8(read(from)?).map_err(|_| Error::Damaged)?;
        Ok(())
    }
}

macro_rules! lists {
    ($($t:ident $add:ident)*) => { $(
        impl<T: State + Default> State for $t<T> {
            fn save(&self, out: &mut Vec<u8>) {
                self.len().save(out);
                self.iter().for_each(|v| v.save(out));
            }
            fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
                self.clear();
                for _ in 0..read::<usize>(from)? {
                    self.$add(read(from)?);
                }
                Ok(())
            }
        }
    )* };
}
lists!(Vec push VecDeque push_back);

impl<K: State + Default + Ord, V: State + Default> State for BTreeMap<K, V> {
    fn save(&self, out: &mut Vec<u8>) {
        self.len().save(out);
        for (k, v) in self {
            k.save(out);
            v.save(out);
        }
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        self.clear();
        for _ in 0..read::<usize>(from)? {
            self.insert(read(from)?, read(from)?);
        }
        Ok(())
    }
}

/// FNV-1a over 64-bit words.
pub fn hash(mut h: u64, bytes: &[u8]) -> u64 {
    for chunk in bytes.chunks(8) {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        h = (h ^ u64::from_le_bytes(word)).wrapping_mul(0x100_0000_01b3);
        h ^= h >> 29;
    }
    h
}
pub const HASH_START: u64 = 0xcbf2_9ce4_8422_2325;

/// Raise when the saved fields change.
const MAGIC: &[u8; 8] = b"BB5STA17";
/// Earlier formats, of which `unpack_flash` still reads the beginning.
const EARLIER: [&[u8; 8]; 14] =
    [b"BB5STA03", b"BB5STA04", b"BB5STA05", b"BB5STA06", b"BB5STA07", b"BB5STA08", b"BB5STA09", b"BB5STA10", b"BB5STA11", b"BB5STA12", b"BB5STA13", b"BB5STA14", b"BB5STA15", b"BB5STA16"];
const PAGE: usize = 256;

/// Wrap saved fields for storage. Empty pages, most of the RAM, take a byte.
pub fn pack(plain: &[u8]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    hash(HASH_START, plain).save(&mut out);
    plain.len().save(&mut out);
    for page in plain.chunks(PAGE) {
        let used = page.iter().any(|b| *b != 0);
        out.push(used as u8);
        if used {
            out.extend(page);
        }
    }
    out
}

pub fn unpack(packed: &[u8]) -> Result<Vec<u8>, Error> {
    unpack_after(packed.strip_prefix(MAGIC).ok_or(Error::Format)?)
}

/// As `unpack`, but also for files from earlier versions. All begin with the flash, whose own format
/// has not changed; nothing after it may be read.
pub fn unpack_flash(packed: &[u8]) -> Result<Vec<u8>, Error> {
    let known = || std::iter::once(MAGIC).chain(EARLIER);
    unpack_after(known().find_map(|m| packed.strip_prefix(m)).ok_or(Error::Format)?)
}

fn unpack_after(mut from: &[u8]) -> Result<Vec<u8>, Error> {
    let sum: u64 = read(&mut from)?;
    let size: usize = read(&mut from)?;
    let mut plain = Vec::new();
    while plain.len() < size {
        let n = PAGE.min(size - plain.len());
        if read(&mut from)? {
            plain.extend(from.get(..n).ok_or(Error::Damaged)?);
            from = &from[n..];
        } else {
            plain.resize(plain.len() + n, 0);
        }
    }
    if hash(HASH_START, &plain) == sum { Ok(plain) } else { Err(Error::Damaged) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packing_round_trips_and_notices_damage() {
        let mut plain = vec![0u8; 1000];
        plain[600] = 7;
        plain[999] = 9;
        let packed = pack(&plain);
        assert!(packed.len() < 600);
        assert_eq!(unpack(&packed).unwrap(), plain);
        let mut bad = packed.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(unpack(&bad), Err(Error::Damaged));
        assert_eq!(unpack(&packed[..packed.len() - 1]), Err(Error::Damaged));
        assert_eq!(unpack(b"something else"), Err(Error::Format));
        let mut earlier = packed.clone();
        earlier[..8].copy_from_slice(EARLIER[0]);
        assert_eq!(unpack(&earlier), Err(Error::Format));
        assert_eq!(unpack_flash(&earlier).unwrap(), plain);
    }
}
