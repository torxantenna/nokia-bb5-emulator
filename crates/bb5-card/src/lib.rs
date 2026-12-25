//! Files on the memory card: a blank card, and what moves files in and out.
//!
//! Only for a card that is out of the phone. The phone keeps parts of the file system in its RAM, so
//! two systems writing at once would damage it.

use bb5_core::soc::sd::{Card, BLOCK, CHUNK};
use fatfs::{FatType, FileSystem, FormatVolumeOptions, FsOptions, ReadWriteSeek};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub use fatfs::{Date, DateTime, Time};

pub const DEFAULT_BYTES: u64 = 256 << 20;
/// Where the partition starts on a blank card, in blocks.
const START: u32 = 128;

/// Part of a card, as something to read and write.
struct Volume<'a> {
    card: &'a mut Card,
    start: u64,
    length: u64,
    at: u64,
}

/// Make a folder. `fatfs` gives its entries "." and ".." long names, which others take for damage, so
/// remove those afterwards.
fn make_folder(card: &mut Card, path: &str) -> io::Result<()> {
    if mount(card)?.root_dir().open_dir(path).is_ok() {
        return Ok(());
    }
    let before = card.take_changed();
    let made = mount(card).and_then(|files| files.root_dir().create_dir(path).map(|_| ()));
    let changed = card.take_changed();
    for at in changed.iter().flat_map(|&chunk| (0..CHUNK / BLOCK).map(move |b| (chunk as usize * CHUNK + b * BLOCK) as u64)) {
        let mut block = [0; BLOCK];
        card.read(at, &mut block);
        let long = |entry: usize, start: &[u8]| block[entry * 32 + 11] == 0x0f && block[entry * 32..].starts_with(start);
        // Nothing follows the four entries of a folder just made.
        if long(0, b"\x41.\0\0\0") && long(2, b"\x41.\0.\0\0\0") && block[4 * 32] == 0 {
            block.copy_within(32..64, 0);
            block.copy_within(96..128, 32);
            block[64..128].fill(0);
            card.write(at, &block);
        }
    }
    card.mark_changed(before);
    card.mark_changed(changed);
    made
}

impl Read for Volume<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.length.saturating_sub(self.at).min(buf.len() as u64) as usize;
        self.card.read(self.start + self.at, &mut buf[..n]);
        self.at += n as u64;
        Ok(n)
    }
}

impl Write for Volume<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.length.saturating_sub(self.at).min(buf.len() as u64) as usize;
        self.card.write(self.start + self.at, &buf[..n]);
        self.at += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Volume<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(by) => self.length.checked_add_signed(by),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

type Files<'a> = FileSystem<Volume<'a>>;
type Folder<'a, 'b> = fatfs::Dir<'a, Volume<'b>>;

fn word(block: &[u8], at: usize) -> u64 {
    u32::from_le_bytes(block[at..at + 4].try_into().unwrap()) as u64
}

/// The file system: in the first partition, or on the whole card.
fn volume(card: &mut Card) -> io::Result<Volume<'_>> {
    let mut block = [0; BLOCK];
    card.read(0, &mut block);
    let entry = &block[0x1be..0x1ce];
    let boot_sector = matches!(block[0], 0xeb | 0xe9) && block[11..13] == [0, 2];
    let (mut start, mut length) = (0, card.bytes());
    if block[510..] == [0x55, 0xaa] && !boot_sector && matches!(entry[4], 1 | 4 | 6 | 0xb | 0xc | 0xe) {
        (start, length) = (word(entry, 8) * BLOCK as u64, word(entry, 12) * BLOCK as u64);
    }
    if start + length > card.bytes() {
        return Err(io::Error::other("the partition is larger than the card"));
    }
    Ok(Volume { card, start, length, at: 0 })
}

fn mount(card: &mut Card) -> io::Result<Files<'_>> {
    FileSystem::new(volume(card)?, FsOptions::new().update_accessed_date(false))
        .map_err(|e| io::Error::new(e.kind(), format!("no readable FAT file system on the card: {e}")))
}

/// A formatted card without files.
pub fn blank(bytes: u64) -> Result<Card, String> {
    let mut card = Card::new(bytes)?;
    format(&mut card).map_err(|e| e.to_string())?;
    Ok(card)
}

fn format(card: &mut Card) -> io::Result<()> {
    // FAT12 below 16 MB, as usual for cards. FAT16 has room for 65524 clusters, of 32 KB at most, so
    // the last few blocks of a 2 GB card stay unused.
    let blocks = (card.blocks() - START).min(65_500 * 64);
    let small = blocks < 32_680;
    let cluster = (2..7).map(|n| 1 << n).find(|n| blocks / n < if small { 4_085 } else { 65_000 }).unwrap_or(64);
    let options = FormatVolumeOptions::new()
        .volume_label(*b"MEMORY CARD")
        .total_sectors(blocks)
        .bytes_per_cluster(cluster * BLOCK as u32)
        .fat_type(if small { FatType::Fat12 } else { FatType::Fat16 });
    let mut volume = Volume { start: START as u64 * BLOCK as u64, length: blocks as u64 * BLOCK as u64, at: 0, card };
    fatfs::format_volume(&mut volume as &mut dyn ReadWriteSeek, options)?;
    // Blocks before the partition, which the formatter does not know.
    volume.seek(SeekFrom::Start(0x1c))?;
    volume.write_all(&START.to_le_bytes())?;

    let mut table = [0; BLOCK];
    // The cylinder numbers say "beyond reach", so only the block numbers count.
    table[0x1be..0x1c6].copy_from_slice(&[0, 0xfe, 0xff, 0xff, if small { 1 } else { 6 }, 0xfe, 0xff, 0xff]);
    table[0x1c6..0x1ca].copy_from_slice(&START.to_le_bytes());
    table[0x1ca..0x1ce].copy_from_slice(&blocks.to_le_bytes());
    table[510..].copy_from_slice(&[0x55, 0xaa]);
    volume.card.write(0, &table);
    Ok(())
}

pub struct Entry {
    /// With slashes, from the top of the card.
    pub path: String,
    pub bytes: u64,
    pub folder: bool,
}

/// Everything on the card, each folder before what is in it.
pub fn list(card: &mut Card) -> io::Result<Vec<Entry>> {
    fn walk(folder: &Folder, prefix: &str, depth: u32, found: &mut Vec<Entry>) -> io::Result<()> {
        let mut entries = folder.iter().collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| (!e.is_dir(), e.file_name().to_lowercase()));
        for e in entries.iter().filter(|e| !matches!(&*e.file_name(), "." | "..")) {
            let path = format!("{prefix}{}", e.file_name());
            found.push(Entry { path: path.clone(), bytes: e.len(), folder: e.is_dir() });
            // A damaged card could hold a folder within itself.
            if e.is_dir() && depth < 16 {
                walk(&e.to_dir(), &format!("{path}/"), depth + 1, found)?;
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(&mount(card)?.root_dir(), "", 0, &mut found)?;
    Ok(found)
}

pub fn read(card: &mut Card, path: &str) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    mount(card)?.root_dir().open_file(path)?.read_to_end(&mut data)?;
    Ok(data)
}

/// Add a file, replacing one of the same name. Folders are made as needed. When it does not fit, the
/// card stays without it.
#[allow(deprecated)] // Setting the date is, without a replacement.
pub fn add(card: &mut Card, path: &str, data: &[u8], date: Option<DateTime>) -> io::Result<()> {
    let room = {
        let files = mount(card)?;
        let stats = files.stats()?;
        let old = files.root_dir().open_file(path).and_then(|mut f| f.seek(SeekFrom::End(0))).unwrap_or(0);
        // Leaves space for a folder or two besides.
        (stats.free_clusters() as u64).saturating_sub(4) * stats.cluster_size() as u64 + old
    };
    if data.len() as u64 > room {
        return Err(io::Error::new(io::ErrorKind::StorageFull, "the card is full"));
    }
    for (slash, _) in path.match_indices('/') {
        make_folder(card, &path[..slash])?;
    }
    let files = mount(card)?;
    let root = files.root_dir();
    let mut file = root.create_file(path)?;
    file.truncate()?;
    file.write_all(data)?;
    if let Some(date) = date {
        file.set_created(date);
        file.set_modified(date);
    }
    file.flush()?;
    Ok(())
}

/// Delete a file, or an empty folder.
pub fn remove(card: &mut Card, path: &str) -> io::Result<()> {
    mount(card)?.root_dir().remove(path)
}

/// Bytes free and in all.
pub fn space(card: &mut Card) -> io::Result<(u64, u64)> {
    let stats = mount(card)?.stats()?;
    let cluster = stats.cluster_size() as u64;
    Ok((stats.free_clusters() as u64 * cluster, stats.total_clusters() as u64 * cluster))
}

/// A date from seconds since 1970, in whatever time zone those are. FAT dates go from 1980 to 2107.
pub fn date(seconds: i64) -> Option<DateTime> {
    let (mut day, second) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let leap = |y: i64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let mut year = 1970;
    while (1970..2108).contains(&year) && day >= 365 + leap(year) as i64 {
        day -= 365 + leap(year) as i64;
        year += 1;
    }
    let months = [31, 28 + leap(year) as i64, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut month = 0;
    while month < 11 && day >= months[month] {
        day -= months[month];
        month += 1;
    }
    (1980..2108).contains(&year).then(|| DateTime {
        date: Date { year: year as u16, month: month as u16 + 1, day: day as u16 + 1 },
        time: Time { hour: (second / 3600) as u16, min: (second / 60 % 60) as u16, sec: (second % 60) as u16, millis: 0 },
    })
}

/// When a file on this computer was last changed, in world time.
pub fn modified(path: &Path) -> Option<DateTime> {
    let time = std::fs::metadata(path).ok()?.modified().ok()?;
    date(time.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}

/// Where a file from the computer goes: a folder for its kind, and a name the card can hold.
pub fn place(name: &str) -> String {
    let name = clean_name(name);
    let kind = name.rsplit_once('.').map_or(String::new(), |(_, kind)| kind.to_lowercase());
    let folder = match &*kind {
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "wbmp" => "Images/",
        "mp3" | "aac" | "m4a" | "amr" | "awb" | "wma" | "mid" | "midi" | "wav" => "Music/",
        "3gp" | "3gpp" | "3g2" | "mp4" => "Videos/",
        "jar" | "jad" => "Games/",
        _ => "",
    };
    format!("{folder}{name}")
}

/// Characters that a FAT name cannot hold become underscores.
pub fn clean_name(name: &str) -> String {
    let name: String = name.chars().map(|c| if c < ' ' || "\\/:*?\"<>|".contains(c) { '_' } else { c }).take(200).collect();
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() { "file".into() } else { name.into() }
}

/// Read a card image from a file.
pub fn open(path: &Path) -> Result<Card, String> {
    let fail = |e: io::Error| format!("{}: {e}", path.display());
    let mut file = std::fs::File::open(path).map_err(fail)?;
    let bytes = file.metadata().map_err(fail)?.len();
    let mut card = Card::new(bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if card.bytes() != bytes {
        return Err(format!("{}: no card has exactly this size", path.display()));
    }
    let mut piece = vec![0; CHUNK];
    for chunk in 0..card.chunks() as u64 {
        let n = (bytes - chunk * CHUNK as u64).min(CHUNK as u64) as usize;
        file.read_exact(&mut piece[..n]).map_err(fail)?;
        card.write(chunk * CHUNK as u64, &piece[..n]);
    }
    card.take_changed();
    Ok(card)
}

/// Bring a card's file up to date. A new file takes no more disk space than the card's contents.
pub fn store(path: &Path, card: &mut Card) -> Result<(), String> {
    let mut write = || {
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
        if file.metadata()?.len() != card.bytes() {
            file.set_len(card.bytes())?;
        }
        let changed = card.take_changed();
        let result = changed.iter().try_for_each(|&chunk| {
            let at = chunk as u64 * CHUNK as u64;
            let n = (card.bytes() - at).min(CHUNK as u64) as usize;
            file.seek(SeekFrom::Start(at))?;
            file.write_all(&card.chunk(chunk).unwrap_or(&[0; CHUNK])[..n])
        });
        if result.is_err() {
            card.mark_changed(changed);
        }
        result
    };
    write().map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_come_back() {
        for mb in [4u64, 16, 17, 64, 128, 256, 1000, 2048] {
            let mut card = blank(mb << 20).unwrap();
            let data: Vec<u8> = (0..300_000u64).map(|i| ((i * i) >> 7) as u8).collect();
            let date = DateTime { date: Date { year: 2007, month: 10, day: 5 }, time: Time { hour: 9, min: 0, sec: 0, millis: 0 } };
            add(&mut card, "Music/A long name.mp3", &data, Some(date)).unwrap();
            add(&mut card, "Music/A long name.mp3", &data[..200_000], None).unwrap();
            add(&mut card, "note.txt", b"hello", None).unwrap();
            let names: Vec<_> = list(&mut card).unwrap().into_iter().map(|e| (e.path, e.bytes, e.folder)).collect();
            assert_eq!(names, [("Music".into(), 0, true), ("Music/A long name.mp3".into(), 200_000, false), ("note.txt".into(), 5, false)]);
            assert!(read(&mut card, "Music/A long name.mp3").unwrap() == data[..200_000]);
            // The folder begins with its own name and nothing else.
            let bytes: Vec<u8> = (0..card.chunks()).filter_map(|c| card.chunk(c)).flatten().copied().collect();
            assert!(!bytes.windows(12).any(|w| w == b"\x41.\0\0\0\xff\xff\xff\xff\xff\xff\x0f"));
            assert!(bytes.windows(32 + 11).any(|w| w.starts_with(b".          \x10") && w.ends_with(b"..         ")));
            assert!(remove(&mut card, "Music").is_err(), "not empty");
            remove(&mut card, "Music/A long name.mp3").unwrap();
            remove(&mut card, "Music").unwrap();
            assert_eq!(list(&mut card).unwrap().len(), 1);
        }
    }

    #[test]
    fn a_full_card_refuses() {
        let mut card = blank(4 << 20).unwrap();
        let e = add(&mut card, "big", &vec![1; 5 << 20], None).unwrap_err();
        assert_eq!(e.to_string(), "the card is full");
        assert!(list(&mut card).unwrap().is_empty());
        let (free, _) = space(&mut card).unwrap();
        add(&mut card, "big", &vec![1; free as usize - (64 << 10)], None).unwrap();
        // Replacing a file counts the room it already has.
        add(&mut card, "big", &vec![2; free as usize - (64 << 10)], None).unwrap();
    }

    #[test]
    fn other_contents_are_refused() {
        assert!(list(&mut Card::new(4 << 20).unwrap()).is_err());
    }

    #[test]
    fn names_are_made_to_fit() {
        assert_eq!(clean_name("a:b/c?.jpg"), "a_b_c_.jpg");
        assert_eq!(clean_name("..."), "file");
    }

    #[test]
    fn dates_and_places() {
        let d = date(1_191_574_861).unwrap();
        assert_eq!((d.date.year, d.date.month, d.date.day, d.time.hour, d.time.min, d.time.sec), (2007, 10, 5, 9, 1, 1));
        let d = date(951_868_799).unwrap();
        assert_eq!((d.date.year, d.date.month, d.date.day, d.time.hour, d.time.sec), (2000, 2, 29, 23, 59));
        assert!(date(0).is_none() && date(-1).is_none() && date(i64::MAX / 2).is_none());
        assert_eq!((&*place("A.JPG"), &*place("b.mp3"), &*place("notes")), ("Images/A.JPG", "Music/b.mp3", "notes"));
        assert_eq!((&*place("Game.jar"), &*place("game.JAD")), ("Games/Game.jar", "Games/game.JAD"));
    }

    #[test]
    fn images_survive_a_file() {
        let path = std::env::temp_dir().join(format!("bb5-card-{}.card", std::process::id()));
        let mut card = blank(16 << 20).unwrap();
        store(&path, &mut card).unwrap();
        add(&mut card, "x", b"y", None).unwrap();
        store(&path, &mut card).unwrap();
        let again = open(&path).map(|mut c| read(&mut c, "x").unwrap());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(again.unwrap(), b"y");
    }
}
