# nokia-bb5-emulator

An emulator for the Nokia 6555b (RM-289), a BB5 phone with the RAP3G chip. It runs the phone's own firmware, in a
browser or as a desktop program. Both use the same Rust core, so they behave the same to the instruction.

**Works:** firmware 03.43 and 03.31 start and reach the idle screen; menus, dialling, text entry, both displays,
the fold, clock, power off and on, key tones, ringtones and music, a memory card, a made-up SIM
card with contacts, messages and PIN, the camera, the voice recorder, a made-up network with signal, a name, texts, email, messages with pictures and tunes, and calls without speech,
the web browser with a start page, files of yours and, on the desktop, real websites in a simple form, and saving the phone.

**Does not:** speech in calls, Bluetooth, USB, video recording. The DSP, the radio and the boot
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

## Network, calls and texts

The phone finds a made-up GSM network called Emulator, and uses it with its own software, as it would a real one. The network exists only inside the emulator: no call, text, email, picture or tune leaves it, not even to an
emergency number, and none can come in from outside.

Dial any number on the phone, press Send, and decide what happens at the other end: it answers, is busy, or hangs up.
You can also call the phone, from any number or from a withheld one, and answer with its Send key. Calls have no speech.

| | Browser, panel "Network" | Desktop |
|---|---|---|
| Other end answers, is busy, hangs up | **Answer**, **Busy**, **Hang up** | Ctrl+A, Ctrl+B, Ctrl+H |
| Call the phone | Type a number, **Call the phone** | Ctrl+L, from the number given with `--caller` |
| Text the phone | Type a number or name and the words, **Send to the phone** | In the terminal: `text 5551234 Hello`, `text "My Bank" Hello` |
| Email the phone | Give an address such as `anna@example.com` in place of the number, a subject and the words | In the terminal: `mail anna@example.com "Holiday plans" Hello` |
| Texts and email from the phone | Listed in the panel | Printed in the terminal |
| Picture message to the phone | **Add picture**, then as a text | In the terminal: `picture 5551234 photo.jpg Hello` |
| Tune to the phone | **Add tune**, then as a text; also together with a picture | In the terminal: `tune 5551234 song.mp3 Hello`; with a picture: `card 5551234 photo.jpg song.mp3 Hello` |
| Pictures and sounds from the phone | Shown in the panel, with a link to save them | Saved in the folder given with `--pictures FOLDER`; without it, type `save 5551234 photo.jpg` |
| Coverage off or on | **Turn network off** | Ctrl+N, or start with `--network none` |
| Name and signal strength | In the panel | `--network "My name:60"` |

Texts from the phone always arrive. Without coverage they wait in its outbox, and it tries again after about a minute.
After coverage returns, the phone needs up to a minute to find the network, or more if it was gone for long.
While its screen is dark, it shows a new name or strength only when you press a key.
Texts to the phone can have up to 1530 characters, or 670 with letters or signs that the network's own alphabet lacks;
they wait until the phone is ready. The browser keeps the last 100 texts with the phone until you clear them.

Email uses the phone's own message editor and inbox. On the phone, write a message and give an email address in place of a number: hold # for letters, and press 1 twice for @.
Or press Reply, and the phone fills in the address and "RE:" with the subject. Nothing has to be set up. Nobody gets that email but you: the operator's email centre, and
everyone with an address, are ours. Email to the phone can have up to 10,000 characters. If it is too long for a text, or has a picture or tune, it goes as a picture message.
Brackets in a subject become [ ], as the phone takes the first ")" for its end. The menu item Mobile Email is another program and [does not open](docs/MISSING.md).
A phone saved by a version of the emulator without email starts again once, as its SIM card gets the number of the email centre; its settings and data are kept.

Picture messages carry one picture (JPEG, PNG, GIF, or whatever else the browser or program can read) and up to 1000 characters. The emulator makes the picture fit first,
at most 640x640 and mostly below 100 KB; GIFs up to 100 KB stay as they are and may move. The phone fetches it by itself, at 2 KB a second, and then says "1 message".
To send one from the phone, open Messaging, New message, Message, and go down to the picture symbol: it takes a new photo or one from its folders.
It makes photos smaller, to about 9 KB. Anything that you send while the phone fetches a message leaves after that. Its audio messages work too, and come out as AMR files. Up to 8 MB of files stay with the phone; then the oldest go.

Tunes to the phone can be MIDI, MP3, AMR, AAC, M4A or WAV files. They go as they are, and play when you press **Play**. A message has room for 600 KB, as the phone itself
refuses more; at 2 KB a second that takes five minutes. Larger files can go on the memory card. To keep a tune, open the message and choose Options, Objects, the tune,
Options, Save, and the folder Music files. There, Options, Use tone makes it the ringtone.

On the desktop the window's title shows the call, and that a text came. The terminal is the one the program was started from. Without a SIM card there is no network. While there is one, the first
press of a menu key at the idle screen only hides the network's name and the date; the second one acts. The firmware does this
by itself.

## Internet

The phone's own browser goes online through the made-up network, with the phone's own packet data, TCP/IP and HTTP. Press its
**WEB** key for a start page. From there it opens files of yours, as a small website at `http://files/`: pages, GIF, PNG and JPEG pictures.
Nothing leaves the emulator, unless you switch on [real websites](#real-websites).

| | Browser, panel "Internet" | Desktop |
|---|---|---|
| Your files | **Add files** or **Add a folder**; kept until you close the page | `--share FOLDER`; the phone sees changes to the files at once |
| Real websites | No | Ctrl+W, or start with `--internet` |

An `index.html` is shown if there is one, otherwise a list. Hidden files, links to other places and anything outside the folder are not
shown. To type an address, use the box on the start page or the browser's Options, Go to.

Like the network of its time, it is slow: about 2 KB a second, so a page of 20 KB takes about 15 seconds. Pages of 100 KB open too, after
about two minutes; keep them short. A call or text during a download makes it wait, then it goes on.
With `--osmocom` there is no internet.

### Real websites

On the desktop, Ctrl+W lets the phone open real websites, and stops it again. The window's title says "real internet" while it may.
Then type an address without `https://`, such as `example.com`; one with it is refused, as the phone's old encryption does not
work with today's sites.

The phone cannot read modern pages, so the emulator fetches them, over `https` where a site has it, and makes them simple: text, headings,
links, forms with fields and buttons, and small pictures. Long pages come in parts; **Next** at the end opens the following one. Scripts do not
run, so sites that are programs rather than pages stay empty. Pages made for phones like this one are left as they are.
Java programs can go online too, after the phone has asked you; they get everything unchanged.

Before you switch it on:

- **The phone then really goes online**, from your computer and with its internet address. Sites see that, and the name `bb5-gateway`, but nothing
  else about you or your computer.
- **The emulator sees everything you type into pages**, and hands it on encrypted only if the site has `https`. Do not use passwords there.
- Addresses on your computer and your home network are refused, so that a website cannot use the phone to reach your router.
- The emulator keeps the last few pages in its memory for their next parts, and writes none to the disk. What the phone itself remembers of
  them is in a saved phone.

Tried so far with example.com, Wikipedia, PyPI, docs.rs, the Rust book and the RFC Editor. To see how the phone would get a page, without the phone:

```bash
cargo run --release -p bb5-gateway --example page -- example.com
```

## Several phones, with Osmocom

On Linux, several desktop phones can call and text each other. The network between them is then not ours but
[Osmocom](https://osmocom.org)'s, free software that also runs real GSM networks. It takes the place of the made-up one. Nothing is
transmitted: its base station here is one without a radio, and everything stays on your computer.

Install it once. On Debian and Ubuntu:

```bash
sudo apt install osmo-stp osmo-hlr osmo-mgw osmo-msc osmo-bsc osmo-bts
```

The packages also start services of their own, which are in the way here. If you do not use them otherwise, switch them off
(these are the ones of Ubuntu 24.04):

```bash
sudo systemctl disable --now osmo-stp osmo-hlr osmo-mgw osmo-msc osmo-bsc osmo-bts-virtual osmo-bts-trx osmo-bts
```

Then start the network and as many phones as you like, each with a name:

```bash
osmocom/network start
```

```bash
target/release/bb5-desktop firmware/RM-289.zip --osmocom --phone anna &
```

```bash
target/release/bb5-desktop firmware/RM-289.zip --osmocom --phone ben &
```

A new phone needs about half a minute until it has coverage. The network then gives it a number of four digits: dial `*#100#` on
the phone to see it, or list all with `osmocom/network numbers`. Dial or text that number from another phone.
`osmocom/network stop` ends the network; it remembers the numbers and undelivered texts.

- Each name has a phone, a SIM card and a memory card of its own, next to the firmware: `RM-289.anna.phone`, `.sim` and `.card`.
- Calls have no speech here either. Texts to a phone that is off wait for it, and can take about two minutes after it is switched on.
- The phone shows `01`, the network's number, instead of a name.
- The keys and commands that play the other end have no use here, and say so. Ctrl+N still takes this phone's coverage away.
- Closing a window ends its call first. If a phone's program is killed instead, the other phone stays in the call until you
  hang up, as Osmocom's base station without a radio does not notice. Started again, the killed phone may need half a minute until it
  can call.
- The network runs in real time, and so must the phones. One that falls more than four seconds behind loses coverage
  and finds it again. Two phones worked well on the 4-core cloud machine, and even on one of its cores, where they took about
  a minute to start.
- **Not tried yet:** two parts of the network talk over SCTP, a protocol of the Linux kernel, which the machine that this was developed on lacks.
  There a small substitute carried it. If the script says that SCTP is missing, try `sudo modprobe sctp`.

## SIM card

A new phone has a SIM card we made up, for the test network 001 01. Its PIN is 0000 and
is not asked for unless you switch that on, under Menu, Settings, Security. After three wrong ones, the PUK is 12345678.

Its contacts (up to 250) can be changed from the computer. In the browser, use the panel "SIM card": add, remove, import
a contacts file (.vcf), export one. On the desktop, drop a contacts file on the window, or close it and use:

```bash
cargo run --release -p bb5-cli -- sim list firmware.sim
```
```bash
cargo run --release -p bb5-cli -- sim import firmware.sim people.vcf
```

`sim add`, `sim remove`, `sim export` and `sim new` work the same way. The SIM is kept beside the zip, as
`firmware.sim`, apart from the phone. Ctrl+I takes it out or puts it in, `--no-sim` starts without it, and `--sim FILE` uses
another one. Each change makes the phone start again. Phones saved by earlier versions have none until you put it in.

A SIM holds one number to a name, and names of up to 18 characters, or 15 or 8 with letters outside the basic
alphabet. The emulator says which names it shortened. In the phone, contacts are saved to the phone's own memory unless you
choose otherwise under Menu, Addr. Book, Settings, Memory in use, where the SIM is called Smart Chip.

## Memory card

In the browser, use the buttons under "Memory card". On the desktop, drop files on the window; the card is kept beside the
zip, as `firmware.card`, and `--card FILE` uses another card image. Pictures, music and videos go into the card's `Images`,
`Music` and `Videos` folders. On the phone they are under Menu, My Stuff, Tones & Graphics, MEMORY CARD.
Java programs go into `Games`; see below.

The phone looks for a card only when it starts, so it starts again after each change made from outside. To get files off
the card on the desktop, close the window first:

```bash
cargo run --release -p bb5-cli -- card list firmware.card
```
```bash
cargo run --release -p bb5-cli -- card get firmware.card Images/photo.jpg
```

## Java games and apps

Add a `.jar` file made for phones like this one (MIDP 2.0, 240 x 320 screen) to the memory card; its `.jad` is not needed. On
the phone, open Menu, My Stuff, Games & Apps, MEMORY CARD, Games, and then the program. It runs from the card, without
being installed, and keeps its saved data beside it in an `.rms` file.

Most of the games that came with the phone do not open, because the certificates they are checked against are not in the
firmware. [docs/MISSING.md](docs/MISSING.md) lists them and says why.

`tools/midlet` holds the source of a small test program. With a JDK (tried with 21), this builds `target/midlet/check.jar`:

```bash
tools/midlet/build.sh
```

## Keys

Digits, `*`, `#`; arrows and Enter; Q and E for the soft keys; S to send; Esc to end, held to switch off or on;
Page up and down for the volume; F for the fold. The keys on the screen work too.

A new phone starts with the computer's date and time. Without its SIM card, it first asks "Start up phone without Smart
Chip?"; press OK. Like the real one, it locks its keys when left alone for a while: press Unlock, then `*`.

The screen's and keypad's lights go out after a while, as on the phone; the next key brings them back. When the phone
vibrates it shakes on the screen, and a telephone with the browser version open vibrates too, where its browser allows that.

## Battery and charger

The battery lasts and charges about as long as a real one. To save waiting, set its level: with the slider in the
browser, or Ctrl+up and Ctrl+down on the desktop. **Plug charger in** or Ctrl+P connects a charger. The phone's own battery
display follows within a minute or two. When the battery is nearly empty the phone asks for its charger and then
switches itself off. It charges only while it is on, so raise the level before you switch it on again.

## Camera

On the phone it is under Menu, My Stuff, Multimedia, Camera. It sees a drawn landscape until you show it something else:

- In the browser, **Show a picture** or **Use webcam**. The webcam's pictures stay in the page and are used only while
  the phone looks. Browsers offer a webcam only to pages opened from `localhost` or over HTTPS.
- On the desktop, press Ctrl+K and drop a JPEG or PNG file on the window, or start with `--camera FILE`. Ctrl+K again
  brings the landscape back. The desktop version cannot use a webcam.

The up and down keys zoom, except at the largest picture size. **Do not record video:** the phone never finishes the
recording, and only a restart gets it out.

## Microphone

On the phone the voice recorder is under Menu, My Stuff, Multimedia, Voice recorder. The phone's own software compresses the
sound, saves it and plays it. The microphone hears silence until you give it something:

- In the browser, **Use microphone** or **Play a file to it**. The browser asks for permission first, and offers a microphone
  only to pages opened from `localhost` or over HTTPS. The sound stays in the page and reaches the phone only while it records.
- On the desktop, Ctrl+U switches your computer's microphone on and off; it is opened only while the phone records. To play a WAV
  file instead, start with `--microphone FILE.wav`.

A file starts from its beginning each time the phone records. During a call the recorder also works, but calls have no
speech, so it records only you.

## Speed

The emulator counts 96 million instructions as one second of the phone's time. On the 4-core cloud machine it was
developed on, a busy phone runs at 103 million a second on the desktop (107% of full speed) and starts at 82 million
in the browser (85%). A phone at rest needs far less. A Java program that never rests keeps the phone's processor busy
all the time: our test program, which redraws without a pause, ran at 85 million a second on the desktop, or 89% of
full speed.

## Command line

`bb5` runs the phone without a window and helps to study the firmware: traces, call logs, watched memory, profiles,
screenshots, saved states. Run it without arguments for the options.

```bash
cargo run --release -p bb5-cli -- run firmware.zip --clock "2026-12-25 14:30" --count 3500000000 --screens idle
```

## Layout

| Folder | Content |
|---|---|
| `crates/bb5-fw` | Firmware files, flash image |
| `crates/bb5-card` | Files on the memory card |
| `crates/bb5-photo` | Reads pictures for the camera, makes them fit the phone, and saves those from it |
| `crates/bb5-core` | CPU, devices, camera, SIM card, DSP stand-in, made-up GSM network with packet data, start page, keys, saved state |
| `crates/bb5-gateway` | Fetches real websites and makes them simple, for the desktop and `bb5` |
| `crates/bb5-cli`, `bb5-desktop`, `bb5-web` | Front ends; the page is in `web` |
| `docs` | [Missing pieces](docs/MISSING.md), [feature ideas](docs/ROADMAP.md), [memory map](docs/memory-map.md), [PM records](docs/pm-fields.md), [start-up](docs/boot-log.md) |
| `tools/midlet` | A Java test program for the phone |

## Tests

Everything, with one command; it ends with a list of what was skipped:

```bash
BB5_FIRMWARE=/path/to/firmware.zip tools/check.sh
```

| | |
|---|---|
| `crates/*/src` | Unit tests of the devices, the SIM card, the network and so on |
| `bb5-core/tests/cpu_vectors.rs` | 7,000 single instructions, compared with Unicorn's results |
| `bb5-core/tests/cpu_programs.rs` | 8,000 random programs that branch, fault, and change their own code and mappings |
| `bb5-core/tests/firmware` | The real firmware used by pressing keys: start, calls, texts, web pages, contacts, pictures, tunes, music, camera, voice recorder, Java, battery. All but one with both versions |
| `bb5-cli/tests` | The commands of `bb5` |
| `web/test.js` | The page in Chromium: the same steps as a native run, then all of its controls |
| `bb5-core/tests/osmocom.rs` | Two phones on Osmocom's network. Not part of the command's work unless that network runs; it needs an otherwise idle computer |

The emulator leaves nothing to chance, so the tests in `firmware` also compare the whole phone at named points
(memory, registers, displays, sound, count of instructions) with what an earlier version recorded in
`bb5-core/tests/fingerprints`. A change that only makes things faster or tidier must leave them alone. If a change
is meant to alter what the phone does, look at what the tests report, then record anew and commit the files:

```bash
BB5_FIRMWARE=/path/to/firmware.zip BB5_RECORD=1 cargo test --release -p bb5-core --test firmware --test cpu_programs
```

Tests that need the firmware are skipped without `BB5_FIRMWARE`. The browser test needs Playwright and the
`wasm32-unknown-unknown` target.
