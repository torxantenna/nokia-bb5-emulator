//! What the cell says to every phone: what it is, whom it calls, and which channel a phone gets
//! (GSM 04.08, section 9.1; timing from 05.02).

use super::bits::put;
use super::Block;

/// Its channel, and its colour: digits that tell cells on one channel apart.
pub const CHANNEL: u16 = 20;
pub const COLOUR: u8 = 0o11;
/// Frames are counted up to here, which takes three and a half hours.
pub const FRAMES: u64 = 26 * 51 * 2048;
/// Network 001 01, which is set aside for tests and is the SIM card's, and area 1.
pub const AREA: [u8; 5] = [0x00, 0xf1, 0x10, 0, 1];

/// Messages about radio resources.
pub const RADIO: u8 = 0x06;
const CELL_IDENTITY: [u8; 2] = [0, 1];
/// How phones choose a cell: any signal the phone can hear will do.
const CHOICE: [u8; 2] = [0x45, 0];
/// How phones ask for a channel: up to 7 times, everyone may, and there is no coming back to a lost call.
const ASKING: [u8; 3] = [0xe5, 0, 0];
/// After these, that there is packet data, and which of the broadcasts tells about it.
const PACKET_CONTROL: [u8; 4] = [0x2c, 0x2b, 0x2b, 0x2b];
const PACKET_CHOICE: u8 = 0x01;
/// The timeslot for packet data.
const PACKET_SLOT: u8 = 5;
/// Phones say when they are switched off; one block in three is for granting channels; phones look
/// for a page in every second round; they need not report from time to time.
const CONTROL: [u8; 3] = [0x49, 0, 0];
/// Power control and sending pauses are off; a phone gives up after 8 unreadable
/// blocks in the slow part, or 4 seconds.
const OPTIONS: u8 = 0x21;

/// A block is filled up with this.
pub fn filled(body: &[u8]) -> Block {
    let mut block = [0x2b; 23];
    block[..body.len()].copy_from_slice(body);
    block
}

/// The channels of the cell itself and of its neighbours, which are the same: there are no others.
fn channels() -> [u8; 16] {
    let mut map = [0; 16];
    map[15 - (CHANNEL as usize - 1) / 8] = 1 << ((CHANNEL - 1) % 8);
    map
}

/// What the cell broadcasts about itself in the round of 51 frames with this number.
pub fn broadcast(round: u64) -> Block {
    filled(&match round % 8 {
        0 => [&[0x55, RADIO, 0x19][..], &channels(), &ASKING].concat(),
        4 => return packet_data(),
        1 | 5 => [&[0x59, RADIO, 0x1a][..], &channels(), &[0xff], &ASKING].concat(),
        2 | 6 => [&[0x49, RADIO, 0x1b][..], &CELL_IDENTITY, &AREA, &CONTROL, &[OPTIONS], &CHOICE, &ASKING, &PACKET_CONTROL].concat(),
        _ => [&[0x31, RADIO, 0x1c][..], &AREA, &CHOICE, &ASKING, &[PACKET_CHOICE]].concat(),
    })
}

/// How packet data works here (04.18, section 10.5.2.37b). The first bit is the inverse of the usual one.
fn packet_data() -> Block {
    let rest = put(
        &[
            // No change, no hopping, no channel for it alone; the area's part 0, no other reports, any phone.
            (1, 1), (0, 3), (0, 4), (0, 1), (0, 1), (0, 8), (0, 1), (6, 3), (0, 2),
            // The network does not join packet data with calls. A phone waits 2.5 s for an answer, stays
            // 80 ms after the last block, and then listens for a while without sleeping.
            (1, 2), (4, 3), (4, 3), (3, 3),
            // Requests of 8 bits, confirmed by four of them; it counts down the last 7 blocks.
            (0, 1), (1, 1), (7, 4), (0, 1), (0, 1),
            // Power as it likes.
            (0, 4), (0, 5), (0, 5), (0, 1), (0, 4),
        ],
        20,
    );
    filled(&[&[0x01, RADIO, 0x00][..], &rest].concat())
}

/// The same for a phone that is busy on another channel; the two take turns.
pub fn reminder(turn: bool) -> Vec<u8> {
    if turn {
        [&[RADIO, 0x1d][..], &channels()].concat()
    } else {
        [&[RADIO, 0x1e][..], &CELL_IDENTITY, &AREA, &[OPTIONS, 0xff]].concat()
    }
}

/// Call a phone by its identity, or nobody.
pub fn page(who: &[u8]) -> Block {
    let who = if who.is_empty() { &[0xf0] } else { who };
    filled(&[&[(4 + who.len() as u8) << 2 | 1, RADIO, 0x21, 0, who.len() as u8], who].concat())
}

/// A frame's number as far as grants tell it.
pub fn when(frame: u64) -> [u8; 2] {
    let frame = frame % FRAMES;
    let (t1, t2, t3) = (frame / 1326 % 32, frame % 26, frame % 51);
    [(t1 << 3 | t3 >> 3) as u8, ((t3 & 7) << 5 | t2) as u8]
}

/// Give the phone that asked with this number in this frame a small channel of its own.
pub fn grant(asked: u8, frame: u64) -> Block {
    let [high, low] = CHANNEL.to_be_bytes();
    let when = when(frame);
    filled(&[0x2d, RADIO, 0x3f, 0, 0x20, (COLOUR & 7) << 5 | high, low, asked, when[0], when[1], 0, 0])
}

/// The head of a message that sends a phone to the packet channel. `kind` tells to which end it belongs.
fn packet_channel(kind: u8, asked: [u8; 3], rest: &[(u32, usize)]) -> Block {
    let [high, low] = CHANNEL.to_be_bytes();
    let head = [0x2d, RADIO, 0x3f, kind, 0x08 | PACKET_SLOT, (COLOUR & 7) << 5 | high, low, asked[0], asked[1], asked[2], 0, 0];
    filled(&[&head[..], &put(rest, 11)].concat())
}

/// Let the phone that asked with this number in this frame send on the packet channel.
pub fn packet_grant(asked: u8, frame: u64) -> Block {
    let when = when(frame);
    packet_channel(
        0x10,
        [asked, when[0], when[1]],
        // Transfer 0, a block each time it sees its sign, which is 0. All with the least protection (CS-4), also
        // those with the phone's name, which are all of them: nothing gets lost here.
        &[(3, 2), (0, 2), (1, 1), (0, 5), (0, 1), (0, 1), (0, 3), (0, 1), (0, 1), (3, 2), (1, 1), (0, 1), (0, 5), (0, 1), (0, 1)],
    )
}

/// Send the phone with this name to the packet channel, for what comes there.
pub fn packet_call(name: u32) -> Block {
    packet_channel(
        0x30,
        [0x7f, 0, 0],
        // Transfer 0, everything confirmed, no power control, no exact distance or time.
        &[(3, 2), (1, 2), (name, 32), (1, 1), (0, 5), (0, 1), (0, 1), (0, 5), (0, 1), (1, 1), (0, 1), (0, 1), (0, 1)],
    )
}

/// The cell's colour and the frame number, as phones find them first.
pub fn beacon(frame: u64) -> [u8; 4] {
    let frame = frame % FRAMES;
    let (t1, t2, t3) = (frame / 1326, frame % 26, (frame % 51 - 1) / 10);
    [COLOUR << 2 | (t1 >> 9) as u8, (t1 >> 1) as u8, ((t1 & 1) << 7 | t2 << 2 | t3 >> 1) as u8, (t3 & 1) as u8]
}
