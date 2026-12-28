//! Packet data for the phone: radio blocks, frames in them, what the network says to the phone, and the
//! internet behind it.

mod blocks;
mod frames;
pub mod session;

pub use blocks::Period;
use crate::net::Net;
use crate::state::state;
use frames::{Frames, Heard};

#[derive(Default)]
pub struct Packet {
    blocks: blocks::Blocks,
    frames: Frames,
    session: session::Session,
    pub net: Net,
    /// Messages both ways, for the log.
    pub said: Vec<(bool, Vec<u8>)>,
}
state!(Packet { blocks, frames, session, net } skip { said });

impl Packet {
    pub fn restarted(&mut self) -> Packet {
        Packet { net: self.net.restarted(), ..Default::default() }
    }

    /// When something happens by itself.
    pub fn due(&self) -> Option<u64> {
        self.net.due()
    }

    pub fn step(&mut self, now: u64) {
        let packets = self.net.step(self.blocks.busy(), now);
        self.send(packets);
    }

    /// IP packets for the phone, whose address tells the connection.
    fn send(&mut self, packets: Vec<Vec<u8>>) {
        for packet in packets {
            let connection = packet[19];
            if let Some(service) = self.session.connections.get(&connection) {
                self.frames.pack(*service, connection, &packet).into_iter().for_each(|f| self.blocks.send(f));
            }
        }
    }

    /// The phone listens to the packet channel, or not any more.
    pub fn tuned(&mut self, here: bool) {
        self.blocks.tuned(here);
    }

    /// The phone gets the packet channel that it asked for.
    pub fn grant(&mut self) {
        self.blocks.grant();
    }

    /// What the phone calls itself, if there is something for it on the packet channel.
    pub fn waiting(&self) -> Option<u32> {
        self.blocks.waiting()
    }

    /// The next 20 ms on the packet channel.
    pub fn period(&mut self) -> Period {
        self.blocks.period()
    }

    pub fn control(&mut self, block: &[u8]) {
        self.blocks.control(block);
    }

    /// A data block from the phone.
    pub fn data(&mut self, block: &[u8], now: u64) {
        for frame in self.blocks.data(block) {
            match self.frames.receive(&frame) {
                Heard::Message(message) => {
                    let answer = self.session.hear(&message);
                    self.said.push((true, message));
                    if let Some(answer) = answer {
                        self.blocks.send(self.frames.carry(frames::MESSAGES, &answer));
                        self.said.push((false, answer));
                    }
                }
                Heard::Packet(_, packet) => {
                    let packets = self.net.receive(&packet, now);
                    self.send(packets);
                }
                Heard::Answer(answer) => self.blocks.send(answer),
                Heard::Nothing => {}
            }
        }
    }
}
