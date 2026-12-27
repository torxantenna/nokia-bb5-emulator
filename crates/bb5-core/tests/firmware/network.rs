//! The pretend network: signal, name, and calls in both directions.

use super::*;
use bb5_core::network::{Network, Settings, Stage};

/// Wait for something, in seconds at most.
#[track_caller]
fn until(m: &mut Machine, seconds: u64, or: &str, done: impl Fn(&Machine) -> bool) {
    let end = m.soc.cycles + seconds * CPU_HZ;
    while !done(m) {
        assert!(m.soc.cycles < end, "{or}");
        wait(m, 5);
    }
}

/// The loudest sample since the last call.
fn loudness(story: &mut Story, m: &mut Machine) -> u16 {
    story.sound(m).iter().flatten().map(|s| s.unsigned_abs()).max().unwrap_or(0)
}

#[test]
fn signal_and_calls() {
    try_firmware(NEWER);
}

#[test]
fn signal_and_calls_with_the_older_firmware() {
    try_firmware(OLDER);
}

fn try_firmware(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("network", version);
    frontend::switch_on(&mut m);
    run_to(&mut m, 47);
    story.point(&m, "idle");

    // The bars and the name go away with the network.
    let bars = |m: &Machine| picture(m, 1..20, 0..34);
    let name = |m: &Machine| picture(m, 24..44, 0..80);
    let with = (bars(&m), name(&m));
    let settings = m.soc.dsp.network.settings().clone();
    m.soc.with_network(|n, _| n.set(Settings { on: false, ..settings.clone() }));
    // The older firmware takes away bar after bar.
    wait(&mut m, 120);
    let without = (bars(&m), name(&m));
    assert!(with.0 != without.0 && with.1 != without.1, "no sign of the network");
    m.soc.with_network(|n, _| n.set(settings));
    // The phone looks for it now and then, less and less often.
    until(&mut m, 60, "the network does not come back", |m| (bars(m), name(m)) == with);
    story.point(&m, "the network is back");

    // Call out; the other end takes it, the phone hangs up.
    let stage = |m: &Machine| m.soc.dsp.network.stage();
    for key in ["end", "5", "5", "5", "1", "2", "3", "4", "send"] {
        tap(&mut m, key, 5);
    }
    until(&mut m, 8, "it does not ring at the other end", |m| stage(m) == Stage::RingingThere);
    assert_eq!((stage(&m), m.soc.dsp.network.number()), (Stage::RingingThere, "5551234"));
    story.point(&m, "calling");
    m.soc.with_network(|n, _| n.answer());
    wait(&mut m, 20);
    tap(&mut m, "7", 5);
    assert_eq!(stage(&m), Stage::Connected);
    tap(&mut m, "end", 5);
    assert_eq!(stage(&m), Stage::None);
    wait(&mut m, 20);

    // Be called: the phone rings, takes it, and the other end hangs up.
    loudness(&mut story, &mut m);
    m.soc.with_network(|n, now| n.ring("5559876", now));
    until(&mut m, 8, "the phone is not called", |m| stage(m) == Stage::RingingHere);
    wait(&mut m, 10);
    assert!(loudness(&mut story, &mut m) > 1000, "the phone does not ring");
    tap(&mut m, "send", 5);
    assert_eq!(stage(&m), Stage::Connected);
    wait(&mut m, 10);
    loudness(&mut story, &mut m);
    wait(&mut m, 10);
    assert!(loudness(&mut story, &mut m) < 100, "still ringing");
    story.point(&m, "in a call");

    // Saved during the call, the phone goes on in it.
    let saved = m.save();
    let flash = m.soc.nor.bytes.clone();
    let sim = m.soc.simif.sim.take();
    let mut m = Machine::new(flash);
    m.soc.simif.sim = sim;
    m.load(&saved).unwrap();
    m.soc.with_network(|n: &mut Network, now| n.hang_up(now));
    wait(&mut m, 40);
    assert_eq!(stage(&m), Stage::None);
    assert!((bars(&m), name(&m)) == with, "not back at the idle screen");
    story.point(&m, "the call is over");

    // A number that is withheld, and a call that the phone does not take.
    m.soc.with_network(|n, now| n.ring("", now));
    until(&mut m, 8, "the phone is not called", |m| stage(m) == Stage::RingingHere);
    tap(&mut m, "end", 5);
    wait(&mut m, 5);
    assert_eq!(stage(&m), Stage::None);
    wait(&mut m, 30);

    // The other end is busy, which the phone says, and gives up.
    for key in ["5", "5", "5", "send"] {
        tap(&mut m, key, 5);
    }
    until(&mut m, 8, "it does not ring at the other end", |m| stage(m) == Stage::RingingThere);
    m.soc.with_network(|n, now| n.busy(now));
    wait(&mut m, 5);
    assert_eq!(stage(&m), Stage::None);

    // The network goes away during a call, and the phone notices.
    wait(&mut m, 60);
    tap(&mut m, "end", 5);
    m.soc.with_network(|n, now| n.ring("1", now));
    until(&mut m, 8, "the phone is not called", |m| stage(m) == Stage::RingingHere);
    tap(&mut m, "send", 5);
    m.soc.with_network(|n, _| n.set(Settings { on: false, ..Default::default() }));
    until(&mut m, 12, "the phone stays in the call", |m| name(m) == without.1);
    story.point(&m, "no network");
    story.end();
}
