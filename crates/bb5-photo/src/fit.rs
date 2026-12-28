//! Pictures made to fit the phone.

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgb, RgbImage};
use std::io::Cursor;

const LARGEST: u32 = 12_000;
const MEMORY: u64 = 256 << 20;

/// What fits.
pub struct Room {
    pub wide: u32,
    pub high: u32,
    /// GIF files up to this many bytes stay as they are, as they may move.
    pub gif: usize,
    /// For JPEG files, from the best one on; the first is taken that has no more than `bytes`, or the last.
    pub qualities: &'static [u8],
    pub bytes: usize,
}

/// For picture messages, which arrive at about 2 KB a second. The phone's screen has 240x320 dots.
pub const MESSAGE: Room = Room { wide: 640, high: 640, gif: 100 << 10, qualities: &[80, 60, 40, 20], bytes: 100 << 10 };

/// The picture for the phone, and its kind. None if it is no picture that we can read.
pub fn fit(data: &[u8], room: &Room) -> Option<(&'static str, Vec<u8>)> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(LARGEST);
    limits.max_image_height = Some(LARGEST);
    limits.max_alloc = Some(MEMORY);
    reader.limits(limits);
    let gif = reader.format() == Some(ImageFormat::Gif);
    let mut decoder = reader.into_decoder().ok()?;
    if decoder.total_bytes() > MEMORY {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    if picture.width() == 0 || picture.height() == 0 {
        return None;
    }
    if gif && data.len() <= room.gif && picture.width() <= room.wide {
        return Some(("image/gif", data.to_vec()));
    }
    if picture.width() > room.wide || picture.height() > room.high {
        picture = picture.thumbnail(room.wide, room.high);
    }
    let picture = on_white(&picture);
    let mut jpeg = Vec::new();
    for quality in room.qualities {
        jpeg.clear();
        JpegEncoder::new_with_quality(&mut jpeg, *quality).encode_image(&picture).ok()?;
        if jpeg.len() <= room.bytes {
            break;
        }
    }
    let mut png = Vec::new();
    picture.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).ok()?;
    Some(if png.len() <= jpeg.len() { ("image/png", png) } else { ("image/jpeg", jpeg) })
}

fn on_white(picture: &DynamicImage) -> RgbImage {
    let picture = picture.to_rgba8();
    RgbImage::from_fn(picture.width(), picture.height(), |x, y| {
        let [r, g, b, a] = picture.get_pixel(x, y).0;
        Rgb([r, g, b].map(|c| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    const PAGE: Room = Room { wide: 220, high: 640, gif: 8 << 10, qualities: &[60], bytes: usize::MAX };

    fn encode(wide: u32, high: u32, format: ImageFormat, dot: impl Fn(u32, u32) -> Rgba<u8>) -> Vec<u8> {
        let mut out = Vec::new();
        RgbaImage::from_fn(wide, high, dot).write_to(&mut Cursor::new(&mut out), format).unwrap();
        out
    }

    #[test]
    fn pictures_fit() {
        let encode = |wide, high, format| encode(wide, high, format, |x, _| Rgba([200, x as u8, 0, if x < 10 { 0 } else { 255 }]));
        for (wide, high) in [(1000, 500), (30, 30), (1, 5000), (5000, 1)] {
            for format in [ImageFormat::Png, ImageFormat::WebP] {
                let (kind, data) = fit(&encode(wide, high, format), &PAGE).unwrap();
                let back = image::load_from_memory(&data).unwrap();
                assert!(back.width() <= PAGE.wide && back.height() <= PAGE.high && ["image/png", "image/jpeg"].contains(&kind));
                assert!(wide < 20 || high < 20 || back.to_rgb8().get_pixel(0, 10).0.iter().all(|c| *c > 235));
            }
        }
        let gif = encode(20, 20, ImageFormat::Gif);
        assert_eq!(fit(&gif, &PAGE), Some(("image/gif", gif)));
        assert_eq!(fit(b"<svg/>", &PAGE), None);
        let png = encode(300, 300, ImageFormat::Png);
        for length in 0..png.len().min(200) {
            fit(&png[..length], &PAGE);
        }
    }

    #[test]
    fn hard_ones_get_smaller() {
        // Noise, which hardly gets smaller at all.
        let noise = encode(1500, 1500, ImageFormat::Png, |x, y| {
            let n = (x * 7919 + y * 104_729).wrapping_mul(2_654_435_761);
            Rgba([(n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8, 255])
        });
        let (kind, data) = fit(&noise, &MESSAGE).unwrap();
        assert!(kind == "image/jpeg" && data.len() <= 200 << 10, "{}", data.len());
    }
}
