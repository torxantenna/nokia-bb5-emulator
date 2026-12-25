//! The phone's permanent memory (PM): numbered records in flash, see docs/pm-fields.md. Only what is
//! needed to give a new phone a clock that has kept the time.
//!
//! Records sit one after another in 128 KB sectors. A sector starts with a 12-byte header and ends
//! with 0xf0f0. A record has a 16-byte header: state (0xff valid, 0xcc replaced), 0x30, the block and
//! record numbers, 0xffff, the length, and the length with the header; then the data, to an even size.

/// The PM area in flash, and the sectors in it that hold records; the rest belongs to file systems,
/// which the firmware formats itself.
const PM: usize = 0x01be_0000;
const SECTOR: usize = 0x2_0000;
const RECORD_SECTORS: [std::ops::Range<usize>; 2] = [0..0x3e_0000, 0x23c_0000..0x242_0000];
/// Header of a formatted sector that is still empty, and the state bytes of one in use.
const EMPTY: [u8; 12] = [0xf0, 0xf0, 3, 0, 0xff, 0xff, 0xff, 0xfc, 0, 0, 0, 0];
const IN_USE: [u8; 4] = [0xff, 0xff, 0xff, 0xcc];
const END: [u8; 2] = [0xf0, 0xf0];

/// Block 8: date and time and a copy, and the alarm with the clock's calibration.
const CLOCK: u16 = 8;
/// The date part counts seconds from this day.
const EPOCH_DAYS: i64 = 3652; // 1980-01-01 is day 3652 after 1970-01-01.
/// The time was set by the user, rather than being the default.
const SET: u32 = 4;
/// Alarm time meaning none, in seconds.
const NO_ALARM: u32 = 0x1_a5e0;

/// Give a phone whose records are all erased a date and time: `local` counts seconds from
/// 1970-01-01 in local time. Returns false, changing nothing, if the PM already holds anything.
pub fn set_clock(flash: &mut [u8], local: i64) -> bool {
    let sectors = || RECORD_SECTORS.iter().flat_map(|r| r.clone().step_by(SECTOR)).map(|s| PM + s);
    if flash.len() < PM + RECORD_SECTORS[1].end || !sectors().all(|s| flash[s..s + SECTOR].iter().all(|&b| b == 0xff)) {
        return false;
    }
    for s in sectors() {
        flash[s..s + 12].copy_from_slice(&EMPTY);
        flash[s + SECTOR - 2..s + SECTOR].copy_from_slice(&END);
    }
    let first = PM + RECORD_SECTORS[0].start;
    flash[first + 4..first + 8].copy_from_slice(&IN_USE);
    let (day, second) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    let date = ((day - EPOCH_DAYS).max(0) * 86_400) as u32;
    let time: Vec<u8> = [second as u32, date, SET].iter().flat_map(|w| w.to_le_bytes()).collect();
    let alarm: Vec<u8> = [NO_ALARM, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
    let mut at = first + 12;
    for (record, data) in [(0, &time), (1, &time), (7, &alarm)] {
        at += put(&mut flash[at..], CLOCK, record, data);
    }
    true
}

/// The flash blocks of 128 KB that `set_clock` writes.
pub fn changed_blocks() -> impl Iterator<Item = u32> {
    RECORD_SECTORS.into_iter().flat_map(|r| r.step_by(SECTOR)).map(|s| ((PM + s) / SECTOR) as u32)
}

fn put(to: &mut [u8], block: u16, record: u16, data: &[u8]) -> usize {
    let mut header = vec![0xff, 0x30];
    header.extend(block.to_le_bytes());
    header.extend(record.to_le_bytes());
    header.extend([0xff, 0xff]);
    header.extend((data.len() as u32).to_le_bytes());
    header.extend((data.len() as u32 + 16).to_le_bytes());
    to[..16].copy_from_slice(&header);
    to[16..16 + data.len()].copy_from_slice(data);
    (16 + data.len() + 1) & !1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_phone_gets_its_clock_once() {
        let mut flash = vec![0xff; 0x400_0000];
        // 25 December 2026, 14:30:05.
        let local = 20_812 * 86_400 + 14 * 3600 + 30 * 60 + 5;
        assert!(set_clock(&mut flash, local));
        let first = &flash[PM..PM + 12 + 3 * 28];
        assert_eq!(&first[..12], &[0xf0, 0xf0, 3, 0, 0xff, 0xff, 0xff, 0xcc, 0, 0, 0, 0]);
        assert_eq!(&first[12..28], &[0xff, 0x30, 8, 0, 0, 0, 0xff, 0xff, 12, 0, 0, 0, 28, 0, 0, 0]);
        let word = |at: usize| u32::from_le_bytes(first[at..at + 4].try_into().unwrap());
        assert_eq!(word(28), 14 * 3600 + 30 * 60 + 5);
        assert_eq!(word(32), (20_812 - 3652) * 86_400);
        assert_eq!((word(36), word(84)), (SET, NO_ALARM));
        assert_eq!(&flash[PM + 0x23e_0000..PM + 0x23e_0000 + 12], &EMPTY);
        assert_eq!(&flash[PM + 0x3e_0000 - 2..PM + 0x3e_0000 + 2], &[0xf0, 0xf0, 0xff, 0xff]);
        // Not again, and not over anything stored.
        let before = flash.clone();
        assert!(!set_clock(&mut flash, 0));
        assert!(flash == before);
    }
}
