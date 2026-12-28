//! The phone's browser: the start page, files, a form, and a large page with other things in between.

use super::*;
use bb5_core::net::files::Files;
use bb5_core::net::web::Answer;
use bb5_core::network::{Fate, Stage};
use std::sync::{Arc, Mutex};

/// A picture of one colour, 20 by 20; the first is red.
const PICTURE: &str = "47494638376114001400810000ff00000000000000000000002c00000000140014004008220001081c48b0a0c18308132a5cc8b0a1c38710234a9c48b1a2c58b18336adc683120003b";

/// The files of the test, which note what was asked for.
#[derive(Clone, Default)]
struct Site(Arc<Mutex<Vec<String>>>);

impl Files for Site {
    fn list(&self, _: &str) -> Option<Vec<String>> {
        None
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.lock().unwrap().push(path.into());
        let picture = |colour: [u8; 3]| {
            let mut gif: Vec<u8> = (0..PICTURE.len() / 2).map(|i| u8::from_str_radix(&PICTURE[2 * i..][..2], 16).unwrap()).collect();
            gif[13..16].copy_from_slice(&colour);
            gif
        };
        Some(match path {
            "index.html" => b"<html><body><form action=\"http://example.test/find\" method=\"post\"><p><input type=\"text\" name=\"q\"/>\
                <input type=\"submit\"/></p></form><p><img src=\"red.gif\" alt=\"\"/></p></body></html>"
                .to_vec(),
            "red.gif" => picture([255, 0, 0]),
            "green.gif" => picture([0, 255, 0]),
            "large.html" => {
                let lines: String = (0..500).map(|n| format!("<p>This is line {n} of many lines.</p>")).collect();
                format!("<html><body><p><img src=\"green.gif\" alt=\"\"/></p>{lines}</body></html>").into_bytes()
            }
            _ => return None,
        })
    }
}

impl Site {
    fn asked(&self, path: &str) -> usize {
        self.0.lock().unwrap().iter().filter(|p| *p == path).count()
    }
}

/// How much of the main display has this colour.
fn count(m: &Machine, colour: impl Fn(u32, u32, u32) -> bool) -> usize {
    picture(m, 24..290, 0..230).iter().filter(|p| colour(*p >> 16 & 255, *p >> 8 & 255, *p & 255)).count()
}

fn red(m: &Machine) -> usize {
    count(m, |r, g, b| r > 240 && g < 16 && b < 16)
}

fn green(m: &Machine) -> usize {
    count(m, |r, g, b| r < 16 && g > 240 && b < 16)
}

/// Wait for something, in seconds at most.
#[track_caller]
fn until(m: &mut Machine, seconds: u64, or: &str, done: impl Fn(&Machine) -> bool) {
    let end = m.soc.cycles + seconds * CPU_HZ;
    while !done(m) {
        assert!(m.soc.cycles < end, "{or}");
        wait(m, 5);
    }
}

#[test]
fn pages() {
    try_firmware(NEWER);
}

#[test]
fn pages_with_the_older_firmware() {
    try_firmware(OLDER);
}

fn try_firmware(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("internet", version);
    let site = Site::default();
    let connect = |m: &mut Machine| {
        let web = &mut m.soc.dsp.network.gsm.packet.net.web;
        web.files = Some(Box::new(site.clone()));
        web.online = true;
    };
    connect(&mut m);
    frontend::switch_on(&mut m);
    run_to(&mut m, 43);

    // The start page, whose first link leads to the files.
    tap(&mut m, "browser", 200);
    story.point(&m, "the start page");
    tap(&mut m, "select", 0);
    until(&mut m, 15, "the files do not open", |m| red(m) == 400);
    assert_eq!((site.asked("index.html"), site.asked("red.gif")), (1, 1));
    wait(&mut m, 20);
    story.point(&m, "a page with a picture");

    // A form, for a site on the internet, which the test answers.
    tap(&mut m, "select", 20);
    tap(&mut m, "3", 20);
    tap(&mut m, "select", 10);
    tap(&mut m, "down", 10);
    tap(&mut m, "select", 0);
    until(&mut m, 15, "the form does not arrive", |m| !m.soc.dsp.network.gsm.packet.net.web.asked.is_empty());
    let request = m.soc.dsp.network.gsm.packet.net.web.asked.remove(0);
    assert_eq!((&request.method[..], &request.url[..]), ("POST", "http://example.test/find"));
    assert!(request.body.eq_ignore_ascii_case(b"q=d"), "{:?}", request.body);
    let link = "<html><body><p><a href=\"http://files/large.html\">Found</a></p></body></html>";
    m.soc.with_network(|n, _| n.gsm.packet.net.web.answer(request.id, Answer::new(200, "text/html", link.into())));
    until(&mut m, 15, "the answer does not arrive", |m| red(m) == 0);
    wait(&mut m, 20);
    story.point(&m, "the answer to a form");

    // While a large page comes, the phone is saved and goes on elsewhere, and there are a call and a text.
    tap(&mut m, "select", 0);
    until(&mut m, 15, "the large page is not asked for", |_| site.asked("large.html") == 1);
    wait(&mut m, 30);
    let (saved, sim) = (m.save(), m.soc.simif.sim.take());
    let Some(flash) = flash(version) else { return };
    m = Machine::new(flash);
    m.soc.simif.sim = sim;
    m.load(&saved).unwrap();
    connect(&mut m);
    m.soc.with_network(|n, now| {
        n.text("5550101", "Hello", frontend::parse_time("2026-12-25 14:31").unwrap()).unwrap();
        n.ring("5550100", now);
    });
    until(&mut m, 25, "the phone does not ring", |m| m.soc.dsp.network.stage() == Stage::RingingHere);
    tap(&mut m, "send", 10);
    assert_eq!(m.soc.dsp.network.stage(), Stage::Connected);
    assert_eq!(green(&m), 0);
    m.soc.with_network(|n, now| n.hang_up(now));
    until(&mut m, 60, "the large page does not come", |m| green(m) == 400);
    assert_eq!((site.asked("large.html"), site.asked("green.gif")), (1, 1));
    until(&mut m, 30, "the text does not come", |m| m.soc.dsp.network.texts()[0].fate == Fate::Delivered);
    wait(&mut m, 20);
    story.point(&m, "a large page");
    story.end();
}
