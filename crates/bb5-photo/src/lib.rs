//! Picture files, for the phone's camera to look at, and files in messages.

use bb5_core::frontend;
use bb5_core::mms::{self, plain};
use bb5_core::network::Text;
use bb5_core::soc::scene::Picture;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

mod fit;
pub use fit::{fit, Room, MESSAGE};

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

/// Read a picture file and make it fit for a message to the phone.
pub fn for_message(path: &Path) -> Result<Vec<u8>, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    fit(&data, &MESSAGE).map(|(_, data)| data).ok_or_else(|| format!("{} is not a picture that can be read (JPEG, PNG, GIF or WebP)", path.display()))
}

/// Read a tune for a message to the phone, with its name. It goes as it is.
pub fn tune_for_message(path: &Path) -> Result<(String, Vec<u8>), String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    mms::tune(&data).ok_or_else(|| format!("{} is not a tune that the phone plays (MIDI, MP3, AMR, AAC, M4A or WAV)", path.display()))?;
    Ok((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), data))
}

/// Write a file that does not exist yet.
pub fn write_new(path: &Path, data: &[u8]) -> std::io::Result<()> {
    std::fs::File::options().write(true).create_new(true).open(path)?.write_all(data)
}

/// Save the files of a message in a folder, each under a name of its own: when it came, the number, and what the
/// phone calls it. Files that are there already stay.
pub fn store(folder: &Path, text: &Text) -> Result<Vec<PathBuf>, String> {
    let time = frontend::written_time(text.time).replace(':', "");
    let mut stored = Vec::new();
    for file in text.files.iter().filter(|f| !f.data.is_empty()) {
        let start = plain(&format!("{time} {}", text.who));
        let name = plain(&file.name);
        let (stem, end) = name.rsplit_once('.').map_or((&name[..], String::new()), |(stem, end)| (stem, format!(".{end}")));
        let mut count = 1;
        stored.push(loop {
            let more = if count > 1 { format!(" ({count})") } else { String::new() };
            let path = folder.join(format!("{start} {stem}{more}{end}"));
            match write_new(&path, &file.data) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists && count < 1000 => count += 1,
                Err(e) => return Err(format!("{}: {e}", path.display())),
                Ok(()) => break path,
            }
        });
    }
    Ok(stored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bb5_core::mms::Attachment;

    #[test]
    fn files_stay_in_their_folder() {
        let folder = std::env::temp_dir().join(format!("bb5-pictures-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let file = |name: &str| Attachment { name: name.into(), kind: "image/jpeg".into(), data: vec![1] };
        let gone = Attachment::default();
        let time = frontend::parse_time("2026-12-25 14:30").unwrap();
        let text = Text { who: "../555".into(), time, files: vec![file("../../a.jpg"), file("a"), file("a"), gone], ..Text::default() };
        let names = |paths: Vec<PathBuf>| paths.iter().map(|p| p.strip_prefix(&folder).unwrap().to_str().unwrap().to_string()).collect::<Vec<_>>();
        let start = "2026-12-25 1430 .._555";
        assert_eq!(names(store(&folder, &text).unwrap()), [format!("{start} _.._a.jpg"), format!("{start} a"), format!("{start} a (2)")]);
        assert_eq!(names(store(&folder, &text).unwrap())[0], format!("{start} _.._a (2).jpg"));
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(store(&folder, &text).is_err());
    }
}
