//! Pictures in the size of the phone's screen.

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, Rgb, RgbImage};
use std::io::Cursor;

/// The browser's page is this wide, but for its scroll bar; higher ones cannot be seen whole anyway.
const WIDE: u32 = 220;
const HIGH: u32 = 640;
/// Small ones that the phone reads itself stay as they are, as they may move.
const SMALL: usize = 8 << 10;
const QUALITY: u8 = 60;
const LARGEST: u32 = 12_000;
const MEMORY: u64 = 256 << 20;

/// The picture for the phone, and its kind. None if it is no picture that we can read.
pub fn fit(data: &[u8]) -> Option<(&'static str, Vec<u8>)> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(LARGEST);
    limits.max_image_height = Some(LARGEST);
    limits.max_alloc = Some(MEMORY);
    reader.limits(limits);
    let gif = reader.format() == Some(ImageFormat::Gif);
    let mut picture = reader.decode().ok()?;
    if picture.width() == 0 || picture.height() == 0 {
        return None;
    }
    if gif && data.len() <= SMALL && picture.width() <= WIDE {
        return Some(("image/gif", data.to_vec()));
    }
    if picture.width() > WIDE || picture.height() > HIGH {
        picture = picture.thumbnail(WIDE, HIGH);
    }
    let picture = on_white(&picture);
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, QUALITY).encode_image(&picture).ok()?;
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

    #[test]
    fn pictures_fit() {
        let encode = |wide, high, format| {
            let image = RgbaImage::from_fn(wide, high, |x, _| Rgba([200, x as u8, 0, if x < 10 { 0 } else { 255 }]));
            let mut out = Vec::new();
            image.write_to(&mut Cursor::new(&mut out), format).unwrap();
            out
        };
        for (wide, high) in [(1000, 500), (30, 30), (1, 5000), (5000, 1)] {
            for format in [ImageFormat::Png, ImageFormat::WebP] {
                let (kind, data) = fit(&encode(wide, high, format)).unwrap();
                let back = image::load_from_memory(&data).unwrap();
                assert!(back.width() <= WIDE && back.height() <= HIGH && ["image/png", "image/jpeg"].contains(&kind));
                assert!(wide < 20 || high < 20 || back.to_rgb8().get_pixel(0, 10).0.iter().all(|c| *c > 235));
            }
        }
        let gif = encode(20, 20, ImageFormat::Gif);
        assert_eq!(fit(&gif), Some(("image/gif", gif)));
        assert_eq!(fit(b"<svg/>"), None);
        let png = encode(300, 300, ImageFormat::Png);
        for length in 0..png.len().min(200) {
            fit(&png[..length]);
        }
    }
}
