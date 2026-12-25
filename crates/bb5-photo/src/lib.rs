//! Picture files, for the phone's camera to look at.

use bb5_core::soc::scene::Picture;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::path::Path;

/// Read a JPEG or PNG file, turned the way it says it is to be seen.
pub fn open(path: &Path) -> Result<Picture, String> {
    let read = || -> Result<DynamicImage, image::ImageError> {
        let mut decoder = ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
        let orientation = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        Ok(image)
    };
    let image = read().map_err(|e| format!("{}: {e}", path.display()))?.into_rgba8();
    Picture::new(image.width() as usize, image.height() as usize, &image).ok_or_else(|| format!("{}: empty picture", path.display()))
}
