//! Emulator core for Nokia BB5 phones built on the RAP3G baseband (Nokia 6555, RM-289).
//! No operating-system dependencies: the same code runs natively and as WebAssembly.

pub mod contacts;
pub mod controls;
pub mod cpu;
pub mod frontend;
pub mod gsm;
pub mod hle;
pub mod machine;
pub mod microphone;
pub mod mms;
pub mod net;
pub mod network;
#[cfg(target_os = "linux")]
pub mod osmocom;
pub mod pm;
pub mod sim;
pub mod soc;
pub mod state;
pub mod text;

pub use machine::{Machine, Stop};
