# nokia-bb5-emulator

An emulator for the Nokia 6555b (RM-289), a BB5 phone with the RAP3G chip. It runs the phone's own firmware, in a
browser or as a desktop program. Both use the same Rust core, so they behave the same to the instruction.

**Works:** firmware 03.43 and 03.31 start and reach the idle screen; menus, dialling, text entry, both displays,
the fold, clock, power off and on, key tones, ringtones and music, a memory card, and saving the phone.

**Does not:** SIM card, network and calls, microphone, Bluetooth, USB, camera. The DSP, the radio and the boot
ROM are replaced by stand-ins. [docs/MISSING.md](docs/MISSING.md) lists what we lack and what would help.

You need your own firmware: a zip with the RM-289 update files. It is not part of this repository, must not be added to
it, and is never uploaded by the emulator.

## Browser

```bash
rustup target add wasm32-unknown-unknown
```
```bash
web/build.sh
```
```bash
python3 -m http.server -d web 8000
```

Open http://localhost:8000 and choose the zip. The firmware and the phone are kept in the browser's own storage.

Sound starts with the first click or key, as browsers require.

## Desktop

```bash
cargo run --release -p bb5-desktop -- firmware.zip
```

The phone is saved beside the zip, as `firmware.phone`, when you close the window. `--new` starts afresh. Tested on
Linux with X11 only. Building it on Linux needs the ALSA development files (`libasound2-dev` on Debian and Ubuntu), or
`--no-default-features` for a version without sound.

## Memory card

In the browser, use the buttons under "Memory card". On the desktop, drop files on the window; the card is kept beside the
zip, as `firmware.card`, and `--card FILE` uses another card image. Pictures, music and videos go into the card's `Images`,
`Music` and `Videos` folders. On the phone they are under Menu, My Stuff, Tones & Graphics, MEMORY CARD.

The phone looks for a card only when it starts, so it starts again after each change made from outside. To get files off
the card on the desktop, close the window first:

```bash
cargo run --release -p bb5-cli -- card list firmware.card
```
```bash
cargo run --release -p bb5-cli -- card get firmware.card Images/photo.jpg
```

## Keys

Digits, `*`, `#`; arrows and Enter; Q and E for the soft keys; S to send; Esc to end, held to switch off or on;
Page up and down for the volume; F for the fold. The keys on the screen work too.

On the first start, press OK at "Start up phone without Smart Chip?" and the right soft key (Exit) at the date and time.

## Speed

The emulator counts 96 million instructions as one second of the phone's time. On the 4-core cloud machine it was
developed on, both versions reach 70 to 100 million a second, so start-up runs a little slow at times and everything after
it at full speed.

## Command line

`bb5` runs the phone without a window and helps to study the firmware: traces, call logs, watched memory, profiles,
screenshots, saved states. Run it without arguments for the options.

```bash
cargo run --release -p bb5-cli -- run firmware.zip --key select@19 --key right-soft@45.2 --count 5280000000 --screens idle
```

## Layout

| Folder | Content |
|---|---|
| `crates/bb5-fw` | Firmware files, flash image |
| `crates/bb5-card` | Files on the memory card |
| `crates/bb5-core` | CPU, devices, DSP stand-in, keys, saved state |
| `crates/bb5-cli`, `bb5-desktop`, `bb5-web` | Front ends; the page is in `web` |
| `docs` | [Missing pieces](docs/MISSING.md), [memory map](docs/memory-map.md), [PM records](docs/pm-fields.md), [start-up](docs/boot-log.md) |

## Tests

```bash
BB5_FIRMWARE=/path/to/firmware.zip cargo test --release --workspace
```
```bash
BB5_FIRMWARE=/path/to/firmware.zip node web/test.js
```

The second needs `web/build.sh`, `cargo build --release` and Playwright; it compares the browser with a native run.
Without `BB5_FIRMWARE`, tests that need the firmware are skipped.
