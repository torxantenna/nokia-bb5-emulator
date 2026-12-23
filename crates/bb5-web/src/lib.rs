//! The emulator as a WebAssembly module, called by web/worker.js.
//!
//! The interface is plain numbers and byte buffers, so that no binding generator is needed. Calls
//! that return bytes leave them in one output buffer, valid until the next call.

use bb5_core::controls::CONTROLS;
use bb5_core::frontend::{self, describe, Pace};
use bb5_core::{Machine, Stop};
use bb5_fw::Package;
use std::cell::RefCell;

#[derive(Default)]
struct Module {
    machine: Option<Machine>,
    pace: Pace,
    output: Vec<u8>,
}

thread_local!(static MODULE: RefCell<Module> = RefCell::default());

fn with<T>(f: impl FnOnce(&mut Module) -> T) -> T {
    MODULE.with(|m| f(&mut m.borrow_mut()))
}

/// Room for `length` bytes from JavaScript; the call it is passed to frees it.
#[no_mangle]
pub extern "C" fn allocate(length: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; length].into_boxed_slice()) as *mut u8
}

/// # Safety
/// `at` must come from `allocate(length)` and must not be used again.
unsafe fn take(at: *mut u8, length: usize) -> Vec<u8> {
    Vec::from(Box::from_raw(std::ptr::slice_from_raw_parts_mut(at, length)))
}

#[no_mangle]
pub extern "C" fn output() -> *const u8 {
    with(|m| m.output.as_ptr())
}

#[no_mangle]
pub extern "C" fn output_length() -> usize {
    with(|m| m.output.len())
}

/// The key layout, a line each: name, label, left, top, width, height.
#[no_mangle]
pub extern "C" fn controls() {
    let lines = CONTROLS.iter().map(|c| {
        let [x, y, w, h] = c.place;
        format!("{}\t{}\t{x}\t{y}\t{w}\t{h}\n", c.name, c.label)
    });
    with(|m| m.output = lines.collect::<String>().into_bytes());
}

/// Put a phone together from a firmware zip; `load` or `switch_on` comes next. Returns 1, or 0 with a message in the output.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn start(zip: *mut u8, length: usize) -> u32 {
    let zip = take(zip, length);
    let machine = || -> Result<(Machine, String), String> {
        let package = Package::from_zip(&zip).map_err(|e| e.to_string())?;
        let set = package.select(None).ok_or("this file holds no complete firmware")?;
        let flash = set.flash(64 << 20).map_err(|e| e.to_string())?;
        Ok((Machine::new(flash.bytes), set.version.clone()))
    };
    let result = machine();
    with(|m| {
        m.pace = Pace::default();
        match result {
            Ok((machine, version)) => {
                m.machine = Some(machine);
                m.output = version.into_bytes();
                1
            }
            Err(e) => {
                m.output = e.into_bytes();
                0
            }
        }
    })
}

/// Catch up with real time, working for at most `limit` ms. Returns 0
/// while the phone runs, 1 when it is off and 2 when it crashed, with a message in the output.
#[no_mangle]
pub extern "C" fn run(limit: f64) -> u32 {
    with(|m| match &mut m.machine {
        Some(machine) => {
            let stop = m.pace.run(machine, limit, now);
            report(&mut m.output, stop)
        }
        None => 0,
    })
}

/// Switch the phone off and on, whatever it was doing. Its flash and clock stay.
#[no_mangle]
pub extern "C" fn restart() {
    with(|m| {
        if let Some(machine) = &mut m.machine {
            machine.power_on();
            frontend::switch_on(machine);
        }
    })
}

#[no_mangle]
pub extern "C" fn switch_on() -> u32 {
    with(|m| match &mut m.machine {
        Some(machine) => {
            let stop = frontend::switch_on(machine);
            report(&mut m.output, stop)
        }
        None => 0,
    })
}

/// Run for a number of cycles, whatever time that takes.
#[no_mangle]
pub extern "C" fn run_exactly(cycles: f64) -> u32 {
    with(|m| match &mut m.machine {
        Some(machine) => {
            let stop = machine.run(cycles as u64);
            report(&mut m.output, stop)
        }
        None => 0,
    })
}

fn report(output: &mut Vec<u8>, stop: Stop) -> u32 {
    match describe(stop) {
        None => 0,
        Some(text) => {
            *output = text.into_bytes();
            1 + (stop != Stop::PowerOff) as u32
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn now() -> f64 {
    #[link(wasm_import_module = "env")]
    extern "C" {
        fn now() -> f64;
    }
    // SAFETY: a JavaScript clock without side effects.
    unsafe { now() }
}

#[cfg(not(target_arch = "wasm32"))]
fn now() -> f64 {
    0.0
}

/// Press or release a key, by its line in `controls`.
#[no_mangle]
pub extern "C" fn key(index: usize, down: u32) {
    with(|m| {
        if let (Some(machine), Some(control)) = (&mut m.machine, CONTROLS.get(index)) {
            control.key.set(machine, down != 0);
        }
    })
}

/// Virtual time in cycles.
#[no_mangle]
pub extern "C" fn cycles() -> f64 {
    with(|m| m.machine.as_ref().map_or(0.0, |m| m.soc.cycles as f64))
}

#[no_mangle]
pub extern "C" fn instructions() -> f64 {
    with(|m| m.machine.as_ref().map_or(0.0, |m| m.cpu.instructions as f64))
}

/// A number that changes with the picture on a display: 0 main, 1 outer.
#[no_mangle]
pub extern "C" fn picture(display: usize) -> f64 {
    with(|m| {
        let panel = m.machine.as_ref().and_then(|m| m.soc.lcd.panels.get(display));
        panel.map_or(0.0, |p| p.changes as f64 * 2.0 + p.visible() as u8 as f64)
    })
}

/// Put a display's picture in the output, as RGBA.
#[no_mangle]
pub extern "C" fn draw(display: usize) {
    with(|m| {
        let Some(panel) = m.machine.as_ref().and_then(|m| m.soc.lcd.panels.get(display)) else { return };
        let light = panel.visible() as u32 * 0xff_ffff;
        m.output = panel.pixels.iter().flat_map(|p| ((p & light) << 8 | 0xff).to_be_bytes()).collect();
    })
}

/// Put the sound since the last call in the output: 48 kHz, stereo, 16 bits.
#[no_mangle]
pub extern "C" fn sound() {
    with(|m| {
        let Some(machine) = &mut m.machine else { return };
        m.output = machine.soc.take_sound().iter().flatten().flat_map(|s| s.to_le_bytes()).collect();
    })
}

/// Put new trace messages in the output, a line each.
#[no_mangle]
pub extern "C" fn trace() {
    with(|m| {
        let Some(machine) = &mut m.machine else { return };
        // Collected for the command line's report only; it would grow without end here.
        machine.soc.dsp.log.clear();
        let lines = std::mem::take(&mut machine.soc.trace.messages);
        m.output = lines.iter().map(|(channel, text)| format!("{channel:02x} {}\n", text.replace('\n', " "))).collect::<String>().into_bytes();
    })
}

/// Put the whole phone in the output.
#[no_mangle]
pub extern "C" fn save() {
    with(|m| {
        if let Some(machine) = &m.machine {
            m.output = machine.save();
        }
    })
}

/// Load what `save` made into a phone fresh from `start`. Returns 1 if it goes on, 2 with a message
/// if it had to be switched on again, or 0 with a message if it could not be used.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn load(at: *mut u8, length: usize) -> u32 {
    let saved = take(at, length);
    with(|m| {
        let Some(machine) = &mut m.machine else { return 0 };
        match frontend::resume(machine, &saved) {
            Ok(true) => 1,
            Ok(false) => {
                m.output = frontend::RESTARTED.into();
                2
            }
            Err(e) => {
                m.output = e.to_string().into_bytes();
                0
            }
        }
    })
}
