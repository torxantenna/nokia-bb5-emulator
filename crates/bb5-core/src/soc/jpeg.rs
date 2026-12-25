//! A small baseline JPEG encoder, for the pictures the camera's image processor compresses.

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35,
    42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// The example tables of the standard (annex K), in reading order.
const LUMINANCE: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62,
    18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112,
    100, 103, 99,
];
const CHROMINANCE: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// Huffman tables as the standard writes them: how many codes of each length, then their symbols.
type Codes = ([u8; 16], &'static [u8]);
const DC: [Codes; 2] = [
    ([0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
    ([0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
];
const AC: [Codes; 2] = [
    (
        [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d],
        &[
            0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32,
            0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16,
            0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45,
            0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
            0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94,
            0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6,
            0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8,
            0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
            0xf9, 0xfa,
        ],
    ),
    (
        [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77],
        &[
            0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81,
            0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34,
            0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44,
            0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
            0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92,
            0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4,
            0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6,
            0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
            0xf9, 0xfa,
        ],
    ),
];

/// Code and length of each symbol.
fn codes((counts, symbols): Codes) -> [(u16, u8); 256] {
    let mut table = [(0, 0); 256];
    let (mut code, mut next) = (0u16, 0);
    for (length, count) in counts.into_iter().enumerate() {
        for &symbol in &symbols[next..next + count as usize] {
            table[symbol as usize] = (code, length as u8 + 1);
            code += 1;
        }
        next += count as usize;
        code <<= 1;
    }
    table
}

struct Bits {
    out: Vec<u8>,
    held: u32,
    count: u32,
}

impl Bits {
    fn put(&mut self, value: u16, length: u8) {
        self.held = self.held << length | value as u32;
        self.count += length as u32;
        while self.count >= 8 {
            self.count -= 8;
            let byte = (self.held >> self.count) as u8;
            self.out.push(byte);
            if byte == 0xff {
                self.out.push(0);
            }
        }
        self.held &= (1 << self.count) - 1;
    }
}

/// The transform along one line of eight values, scaled up by 2^13 per pass.
fn transform(cosines: &[[i32; 8]; 8], v: [i32; 8]) -> [i32; 8] {
    std::array::from_fn(|u| (0..8).map(|x| v[x] * cosines[u][x]).sum::<i32>())
}

/// Compress a picture of whole blocks (sides divisible by 16), colours at a quarter of the
/// resolution. `pixel` gives red, green and blue. No JFIF header: the phone adds that itself.
pub fn encode(width: usize, height: usize, quality: u32, pixel: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
    let scale = if quality < 50 { 5000 / quality.max(1) } else { 200 - 2 * quality.min(100) };
    let quantizers = [LUMINANCE, CHROMINANCE].map(|t| t.map(|v| ((v as u32 * scale + 50) / 100).clamp(1, 255) as i32));
    let mut out = vec![0xff, 0xd8];
    let mut segment = |marker: u8, body: &[u8]| {
        out.extend([0xff, marker]);
        out.extend((body.len() as u16 + 2).to_be_bytes());
        out.extend(body);
    };
    for (i, table) in quantizers.iter().enumerate() {
        let mut body = vec![i as u8];
        body.extend(ZIGZAG.map(|z| table[z] as u8));
        segment(0xdb, &body);
    }
    let [h1, h0] = (height as u16).to_be_bytes();
    let [w1, w0] = (width as u16).to_be_bytes();
    segment(0xc0, &[8, h1, h0, w1, w0, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    for (class, tables) in [DC, AC].into_iter().enumerate() {
        for (i, (counts, symbols)) in tables.into_iter().enumerate() {
            let mut body = vec![(class << 4 | i) as u8];
            body.extend(counts);
            body.extend(symbols);
            segment(0xc4, &body);
        }
    }
    segment(0xda, &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);

    // Whole numbers throughout, so that every computer makes the same picture.
    // cos(n * pi / 16) / 2 in units of 2^-12, with the first row divided by the square root of 2.
    const COSINES: [i32; 9] = [2048, 2009, 1892, 1703, 1448, 1138, 784, 400, 0];
    let cosines: [[i32; 8]; 8] = std::array::from_fn(|u| {
        std::array::from_fn(|x| {
            if u == 0 {
                return COSINES[4];
            }
            match (2 * x + 1) * u % 32 {
                n @ 0..=8 => COSINES[n],
                n @ 9..=16 => -COSINES[16 - n],
                n @ 17..=24 => -COSINES[n - 16],
                n => COSINES[32 - n],
            }
        })
    });
    let (dc, ac) = (DC.map(codes), AC.map(codes));
    let mut bits = Bits { out, held: 0, count: 0 };
    let mut last = [0; 3];
    let mut block = |samples: [i32; 64], component: usize| {
        let kind = (component > 0) as usize;
        let mut rows = [[0; 8]; 8];
        for (y, row) in rows.iter_mut().enumerate() {
            *row = transform(&cosines, std::array::from_fn(|x| samples[y * 8 + x])).map(|v| (v + 256) >> 9);
        }
        let mut values = [0; 64];
        for x in 0..8 {
            let column = transform(&cosines, std::array::from_fn(|y| rows[y][x]));
            for y in 0..8 {
                let step = quantizers[kind][y * 8 + x] << 15;
                values[y * 8 + x] = (column[y] + column[y].signum() * step / 2) / step;
            }
        }
        // A value goes as its length in bits and then the bits, negative ones less one.
        let put = |bits: &mut Bits, code: (u16, u8), v: i32, size: u8| {
            bits.put(code.0, code.1);
            bits.put((if v < 0 { v - 1 } else { v }) as u16 & ((1u32 << size) - 1) as u16, size);
        };
        let size = |v: i32| (32 - v.unsigned_abs().leading_zeros()) as u8;
        let difference = values[0] - std::mem::replace(&mut last[component], values[0]);
        put(&mut bits, dc[kind][size(difference) as usize], difference, size(difference));
        let mut zeros = 0;
        for z in &ZIGZAG[1..] {
            let v = values[*z];
            if v == 0 {
                zeros += 1;
                continue;
            }
            while zeros > 15 {
                let (code, length) = ac[kind][0xf0];
                bits.put(code, length);
                zeros -= 16;
            }
            put(&mut bits, ac[kind][zeros << 4 | size(v) as usize], v, size(v));
            zeros = 0;
        }
        if zeros > 0 {
            let (code, length) = ac[kind][0];
            bits.put(code, length);
        }
    };
    for top in (0..height).step_by(16) {
        for left in (0..width).step_by(16) {
            let mut planes = [[0i32; 256]; 3];
            for i in 0..256 {
                let [r, g, b] = pixel(left + i % 16, top + i / 16).map(|v| v as i32);
                planes[0][i] = ((19595 * r + 38470 * g + 7471 * b + 32768) >> 16) - 128;
                planes[1][i] = (-11056 * r - 21712 * g + 32768 * b + 32768) >> 16;
                planes[2][i] = (32768 * r - 27440 * g - 5328 * b + 32768) >> 16;
            }
            for quarter in 0..4 {
                let at = quarter / 2 * 128 + quarter % 2 * 8;
                block(std::array::from_fn(|i| planes[0][at + i / 8 * 16 + i % 8]), 0);
            }
            for component in 1..3 {
                let p = &planes[component];
                block(
                    std::array::from_fn(|i| {
                        let at = i / 8 * 32 + i % 8 * 2;
                        (p[at] + p[at + 1] + p[at + 16] + p[at + 17] + 2) >> 2
                    }),
                    component,
                );
            }
        }
    }
    bits.put(0x7f, 7);
    let mut out = bits.out;
    out.extend([0xff, 0xd9]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_the_codes_of_the_standard() {
        let dc = codes(DC[0]);
        assert_eq!((dc[0], dc[5], dc[11]), ((0, 2), (6, 3), (0x1fe, 9)));
        let ac = codes(AC[0]);
        assert_eq!((ac[0x00], ac[0x01], ac[0xf0], ac[0xfa]), ((0xa, 4), (0, 2), (0x7f9, 11), (0xfffe, 16)));
    }

    #[test]
    fn a_plain_picture_is_short_and_complete() {
        let jpeg = encode(32, 16, 90, |_, _| [128, 128, 128]);
        assert_eq!(jpeg[..4], [0xff, 0xd8, 0xff, 0xdb]);
        // Twelve blocks without anything in them: DC of no difference, end of block.
        let data = jpeg.len() - 2 - (8 * 6 + 4 * 4) / 8;
        assert_eq!(jpeg[data - 3..data], [0, 63, 0]);
        assert!(jpeg.ends_with(&[0xff, 0xd9]));
    }
}
