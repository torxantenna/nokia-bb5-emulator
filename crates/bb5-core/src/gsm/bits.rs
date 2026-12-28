//! Fields that do not begin or end at whole bytes, first bit first (as in GSM 04.60 and 04.18).

/// Bits not used have this pattern.
const UNUSED: u8 = 0x2b;

/// These values, each in so many bits, in a block of this length.
pub fn put(fields: &[(u32, usize)], length: usize) -> Vec<u8> {
    let mut out = vec![UNUSED; length];
    let bits = fields.iter().flat_map(|&(value, count)| (0..count).rev().map(move |i| value >> i & 1));
    for (at, bit) in bits.enumerate() {
        let mask = 0x80 >> (at % 8);
        out[at / 8] = out[at / 8] & !mask | if bit == 1 { mask } else { 0 };
    }
    out
}

/// Reads fields one after the other; beyond the end there are zeros.
pub struct Bits<'a>(pub &'a [u8], pub usize);

impl Bits<'_> {
    pub fn take(&mut self, count: usize) -> u32 {
        let mut value = 0;
        for at in self.1..self.1 + count {
            value = value << 1 | self.0.get(at / 8).map_or(0, |b| (b >> (7 - at % 8) & 1) as u32);
        }
        self.1 += count;
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_come_back() {
        let packed = put(&[(1, 1), (5, 3), (0x1234_5678, 32), (0, 2)], 6);
        assert_eq!(packed, [0xd1, 0x23, 0x45, 0x67, 0x83, 0x2b]);
        let mut bits = Bits(&packed, 0);
        assert_eq!([1, 3, 32, 2].map(|n| bits.take(n)), [1, 5, 0x1234_5678, 0]);
        bits.1 = 47;
        assert_eq!(bits.take(9), 0x100);
    }
}
