//! Headless runner: boots the firmware, prints its trace output and reports what is unmodelled.

use bb5_core::{Machine, Stop};
use bb5_fw::Package;
use std::process::ExitCode;

const USAGE: &str = "usage: bb5 info ZIP
       bb5 run ZIP [--version 03.43] [--count N] [--break ADDR]... [--quiet]
                   [--io] [--exceptions] [--report] [--dump ADDR:WORDS]...
ADDR is hexadecimal. --io logs every device access.";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("bb5: {e}");
            ExitCode::FAILURE
        }
    }
}

fn hex(s: &str) -> Result<u32, String> {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| format!("bad address {s}"))
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (Some(command), Some(path)) = (args.next(), args.next()) else {
        return Err(USAGE.into());
    };
    let zip = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
    let package = Package::from_zip(&zip).map_err(|e| e.to_string())?;
    if command == "info" {
        for set in &package.sets {
            println!("version {}", set.version);
            for e in set.flash(64 << 20).and_then(|f| f.toc()).map_err(|e| e.to_string())? {
                println!("  {:08x} {:8x} {}", e.address, e.size, e.name);
            }
        }
        return Ok(());
    }
    if command != "run" {
        return Err(USAGE.into());
    }
    let (mut version, mut count, mut breaks, mut dumps) = (None, 50_000_000u64, vec![], vec![]);
    let (mut quiet, mut io, mut exceptions, mut report) = (false, false, false, false);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--version" => version = Some(value()?),
            "--count" => count = value()?.replace('_', "").parse().map_err(|_| "bad count")?,
            "--break" => breaks.push(hex(&value()?)?),
            "--dump" => {
                let v = value()?;
                let (at, n) = v.split_once(':').ok_or("--dump ADDR:WORDS")?;
                dumps.push((hex(at)?, n.parse::<u32>().map_err(|_| "bad word count")?));
            }
            "--quiet" => quiet = true,
            "--io" => io = true,
            "--exceptions" => exceptions = true,
            "--report" => report = true,
            _ => return Err(format!("unknown option {a}\n{USAGE}")),
        }
    }
    let set = package.select(version.as_deref()).ok_or("no such firmware version")?;
    let mut m = Machine::new(set.flash(64 << 20).map_err(|e| e.to_string())?.bytes);
    m.soc.trace.echo = !quiet;
    m.soc.verbose = io;
    m.log_exceptions = exceptions;
    m.breakpoints = breaks;

    let start = std::time::Instant::now();
    let stop = m.run(count);
    let seconds = start.elapsed().as_secs_f64();
    let n = m.cpu.instructions;
    println!("stopped: {stop:x?} after {n} instructions ({:.0} MIPS)", n as f64 / seconds / 1e6);
    for row in 0..4 {
        println!("{}", (0..4).map(|i| format!("r{:<2} {:08x}  ", row * 4 + i, m.cpu.r[row * 4 + i])).collect::<String>());
    }
    println!("pc  {:08x}  cpsr {:08x}  mmu {}", m.cpu.pc, m.cpu.cpsr(), if m.cpu.mmu.enabled() { "on" } else { "off" });
    if stop != Stop::Budget || report {
        let b: Vec<_> = m.branches().iter().rev().take(16).map(|(f, t)| format!("{f:x}>{t:x}")).collect();
        println!("recent branches, newest first: {}", b.join(" "));
    }
    for (at, words) in dumps {
        for i in 0..words {
            let a = at + i * 4;
            if i % 8 == 0 {
                print!("{}{a:08x}:", if i > 0 { "\n" } else { "" });
            }
            match m.cpu.peek32(&mut m.soc, a) {
                Some(v) => print!(" {v:08x}"),
                None => print!(" --------"),
            }
        }
        println!();
    }
    if report {
        println!("replaced behaviour: {:?}", m.hle.used);
        println!("secure services: {:x?}", m.hle.services);
        println!("I2C addresses without a device: {:x?}", m.soc.i2c.probed);
        println!("interrupts taken: {:x?}", m.soc.intc.taken.iter().enumerate().filter(|(_, n)| **n > 0).collect::<Vec<_>>());
        println!("interrupts enabled {:x?}, blocked {:x?}, gate {:x?}", m.soc.intc.enabled(), m.soc.intc.blocked(), m.soc.intc.read(0x90));
        println!("unmodelled registers:");
        for (a, t) in &m.soc.unmodelled {
            println!("  {a:08x} reads {:<8} writes {:<6} last write {:08x} pc {:08x}..{:08x}", t.reads, t.writes, t.last_write, t.first_pc, t.last_pc);
        }
        let c: Vec<_> = m.soc.cbus.touched.iter().map(|((s, r), n)| format!("{s}:{r:02x} r{} w{} ={:04x}", n[0], n[1], m.soc.cbus.chip[*s as usize][*r as usize])).collect();
        println!("CBUS: {}", c.join(", "));
        println!("unknown flash commands: {:x?}", m.soc.nor.unknown);
    }
    Ok(())
}
