# What is missing for full emulation

The 03.31 and 03.43 firmware both start and reach the idle screen, and their menus work. This page lists what we do
without, what stands in for it, and what would replace the stand-in. "Inferred" means that the firmware works with
our version, not that we know the hardware does the same.

## What is real and what is not

The aim is to run the phone's own software. What lies outside the phone (network, SIM card, memory card, battery and charger,
what the camera sees) may be made up. These are the places where we stand in for software *inside* the phone:

| Software of the phone | What we do instead | Why |
|---|---|---|
| 3G protocol software | It runs, asks for a 3G network and is told that there is none, so the phone uses GSM | Only a GSM network is made up |
| The DSP's program | `soc/dsp/` answers its messages: it makes tones, plays and records what the main program hands over, switches the motor, and does the radio's work: finding the cell, keeping its time, passing blocks (`radio.rs`) | It is never run |
| The boot ROM and its secure services | `hle.rs`: signatures always pass, and data is sealed with a key of our own | We do not have it |
| Setting up in the factory | A new phone gets the firmware's own default voltage calibration written to its memory | The data is missing |

## Data from a real phone

| Missing | Effect today | Stand-in | How to get it |
|---|---|---|---|
| Boot ROM (0x0 at reset), including the secure services that PRIMAPP and the PA_* programs call | Starting begins at NOLO. No signature is checked | `hle.rs`: service 0x14 always succeeds, PA_CRYPT works with a key of our own, other services report failure | Dump from a phone that allows it; none is known to us |
| NPC (flash 0x20000), HWC (0x25000), R&D (0x2a000) and CCC (0x30000) certificates | No real IMEI, product code or hardware data; security programs refuse | The areas read as erased | Certificate backup of an RM-289 |
| Permanent memory (PM), flash 0x01be0000, 36,992 KB | The phone behaves as one that was never set up. No factory tuning, no user data | Starts erased; the firmware formats it and writes defaults. See [pm-fields.md](pm-fields.md) | PM backup or full flash dump of an RM-289 |
| Voltage calibration (part of PM) | Without any the phone refuses every charger | A record with the values of an ideal phone, which the firmware also has (block 7; see [pm-fields.md](pm-fields.md)) | As above |
| Battery and charger | The phone measures and charges a made-up pair | A battery of 1020 mAh with a plausible voltage curve, fitted to where the phone changes its bars; 500 mA from a 5 V charger; made-up consumption; always 23 °C. While the phone is off, the battery neither fills nor empties. So an empty phone does not start on its charger, as a real one would after a while | Measurements on a real phone |
| Firmware 05.00 | Not tried | The update `.exe` was left unopened | Unpack it, if wanted |

## Chips without documentation

| Part | Known | Unknown or assumed |
|---|---|---|
| RAP3G system-on-chip | Registers the firmware uses, see [memory-map.md](memory-map.md). Several blocks match TI's OMAP1 parts | Everything else. Chip ID 0x20030300 is a guess (0x2000). Whether the closed interrupt gate stops acknowledgement, and whether loading a timer withdraws its event, are inferred |
| Speed | NOLO sets the MCU to 224 MHz | We run one instruction per cycle at 96 MHz. Memory waits, caches, DMA speed and flash erase time are not measured |
| Jazelle (Java in hardware) | Reported as absent, so Java runs in software | Whether the real chip has it switched on |
| AVILMA (N2200) | Clock with alarm and calibration, SIM supply and timer, interrupts, power key, watchdog power-off | Watchdog counting, most registers. Status bit 13 of the SIM slot is inferred. An alarm does not switch the phone on |
| BETTY (N2300) | Version, voltages stored, conversions answered, current measurement | The unit of 250 ms for the length of current measurements is assumed. The charger's signal is an on/off strength; how the chip limits the voltage is guessed |
| Display drivers (panels ACX559AKM-7 and CL700AQD-A) | MIPI DCS commands; picture formats and orientation right for both | Makers' IDs, commands 0x26 and 0x2d, exact refresh rate (60 Hz assumed). The firmware reports "QVGA LCD DMA TIMEOUT!!!" once or twice per start |
| Keys | All digits, navigation, soft keys, send, end, volume, fold | Matrix numbers 8 and 25 both open the browser; 15 and 20 do nothing visible at the idle screen (camera or push-to-talk?) |

## The DSP

Its program (flash 0x01380000) is never run. `soc/dsp/` answers the messages the MCU sends.

| Missing | Effect |
|---|---|
| Documentation of the DSP core and of the messages between it and the MCU | Mailbox and message layouts come from the firmware's own code and crash dumps. The [radio study](radio-study.md) has those for GSM; their names and some of their meaning are inferred |
| Meaning of the shared value table (IDs 2 to 14) | Published with zero values. The audio code reads 2 to 8 |
| Answers to messages f3 (from 34), e6 (32, 36, 39, 80), 15 (39), fd (25, 26) | None is sent. No harm seen so far |
| Radio | One made-up GSM cell; see "The made-up network" below. No neighbouring cells and no 3G |
| Sound | Music and tones play. The MCU decodes and mixes music itself, so the DSP's program is not needed for it. Ring sizes, block lengths and the loudness of tones are ours. Loudspeaker, earpiece and headset are not told apart, and the phone's own amplifier and equalizer settings are ignored |
| Microphone | The voice recorder records a sound file or the computer's microphone; without either, silence. Its loudness is ours, and the phone's own settings for gain and echo are ignored |
| Speech codecs, echo control | None |

## Devices not modelled

| Device | What the firmware sees |
|---|---|
| USB | No cable |
| Bluetooth | No answer |
| Serial streams (ring DMA at 0x20042400) | Registers hold values, no data moves |
| Lights | Shown. That BETTY's register 9 bit 7 is the keypad's light is inferred from when it goes on and off. Bit 9, a third light, was never seen in use. Without its light the screen is shown darker; how it looks on a real phone was not compared |
| Vibration | Shown. The DSP drives the motor; its strength is ignored |

## Osmocom's network

With `--osmocom` the network is real software, and only the radio between it and the phones is left out (`osmocom.rs`). What is missing:

| Missing | What happens |
|---|---|
| Speech | As with our own network: calls connect and are silent |
| Bad reception | Every block arrives unharmed, or not at all; the signal strength is the one set in the emulator |
| SCTP between two of the network's parts | Used as Osmocom does, but never tried: the kernel of the machine used for development lacks it, and a substitute outside this repository carried it over TCP |

## The made-up network

`crates/bb5-core/src/gsm/` is a small GSM network: one cell and what stands behind it, written from the public standards (GSM 04.06, 04.08,
04.11, 05.02). It is outside the phone. Registering, dialling, ringing and texts are the work of the phone's own software, which talks to
it as to any other network, in blocks of 23 bytes. Packet data (GSM 04.60, 04.64, 04.65) is in `gsm/packet/`, and what is behind it, one
computer that answers for every name, in `crates/bb5-core/src/net/`. Wireshark reads what both sides say without complaint. How the phone hands
over its blocks is in the [radio study](radio-study.md).

| Missing or made up | Effect |
|---|---|
| Speech | Calls are silent, and stay so. The DSP's own program handles speech, which never reaches the main program; anything we played would be our invention. See the [study](speech-study.md) |
| Real websites | On the desktop only, and in a simple form: no scripts, styles, films or SVG pictures. The browser version reaches only our start page and files of yours, as a web page may not read other sites |
| Secure pages (`https`) | Refused. The phone's own encryption is from its time |
| Messages with files | The operator's message server is ours. To the phone they carry one picture, one tune and words; videos not yet. We refuse more than 600 KB, where the phone itself says "Message too large"; the real operator's limit, and what its server did with larger ones, we do not know. See the [study](picture-messages-study.md) |
| Email | Mobile Email needs certificates that we lack, and accounts (IMAP, POP) are switched off in this model. Email in the message editor works, with an email centre of ours; how the real operator's worked, and whether there was one, we do not know. See the [study](email-study.md) |
| Instant messages, the shops | They have nothing to connect to |
| Fast packet data | One timeslot, about 2 KB a second. A real network gave the phone up to four, and EDGE; ours offers neither |
| Packet data on Osmocom's network | Not passed on |
| Compression, confirmed frames (LLC), a second data connection | Refused or not offered. The phone goes on without them |
| Packet data during a call | The phone stops it by itself and goes on afterwards. A call or text reaches a phone that is loading a page about three seconds late |
| Delivery reports, broadcasts | Reports that the phone asks for never come, nor those for picture messages |
| Second call, conference | Refused. One call at a time |
| Service codes such as `*#21#` | The network answers "not supported", and the phone says "Request not completed" |
| Ciphering, checking the SIM card's key | The network asks for neither |
| Finding the network again | After "network off and on" the phone looks for it at growing intervals of its own, so it can take a minute, and longer after a long time without |
| New name or strength while the screen is dark | The phone takes it at once, but shows it only when a key is pressed. This comes from the firmware |
| Losing the network during a call | The phone ends the call by itself after about four seconds. The time is set by our cell; real ones often allow more |
| Texts while the phone starts | It refuses them at first, as if its memory were full, and tells the network when it is ready; then they are sent again. All of this is the phone's own doing |
| Texts the phone does not confirm | Sent once more, then given up. What the phone answers when its memory is really full was not seen; it should be the same as while starting |
| Name of a caller who is in the address book | While it rings the phone shows only the number. It does find the contact, and shows the name in the call log and for missed calls. We did not find out what it waits for |
| First press of a menu key at the idle screen | With coverage it only hides the network's name and the date; digits work at once. It comes from the firmware, but was not compared with a real phone |
| Tones sent by keys during a call | The network takes them and does nothing |
| Emergency calls | Go to the person at the computer like any other. Nothing leaves the emulator |
| Signal strength | 0 to 100 stands for -103 to -77 dBm. The scale is ours, the bars are the phone's |

## The camera

An image processor that the firmware calls 0984 (ST), with a sensor behind it. Viewfinder, photos of every size, picture
sequences and zoom work.

| Missing or made up | Effect |
|---|---|
| Video compression, which the phone leaves to the DSP (Phonet resource 0xe8). We lack its program's messages | The recording screen counts, but after Stop or Pause the phone waits for ever; restart it. The voice recorder works, and records silence |
| Documentation of the processor and its registers | Names and meanings come from the firmware's driver, see [memory-map.md](memory-map.md). Registers we do not know hold what was written |
| Which sensor the phone has | We say ST 750 revision 3, one of 21 the firmware knows |
| Pictures per second, speed of zoom, JPEG quality | 15, 3 % a picture, and 88 are ours |
| White balance, effects, night mode, exposure, sharpness | Accepted without effect |
| Webcam on the desktop | Pictures only |

Photos look more colourful in the phone's viewer than in the viewfinder. The files are right; the phone's own viewer does that.

## The SIM card

The card and its interface are modelled, and the phone accepts the card. It is a GSM SIM of our own making
(`crates/bb5-core/src/sim.rs`), not a copy of a real one.

| Missing or made up | Effect |
|---|---|
| Identity: subscriber 001 01 0123456789, card 89001011234567890123, message centre +1 555 010 0000 | The test network 001 01 belongs to nobody |
| The SIM lock's data, which is in the missing permanent memory | The firmware does not complain, so with blank memory it seems to count as unlocked. A phone with its real memory may refuse this card |
| Service name | Left out, as the phone would show it instead of the network's name. Cards made by earlier versions lose theirs, "Test SIM" |
| Keys and the A3/A8 algorithms | A challenge always gets the same answer, twelve zeros. Nothing asks yet |
| USIM (3G) and SIM toolkit | The firmware tries the card as a USIM once, is told that it is not one, and goes on. No operator menu |
| Interface: error interrupts 0x8f to 0x91, the other bits of the control registers | Never raised; ignored. The card's clock of 3.25 MHz is assumed |
| Whether the phone notices a SIM changed while it runs | Not tried; the slot is under the battery. Both front ends start the phone again |

## The microSD card

Reading, writing, renaming, deleting and formatting work with cards of up to 2 GB.

| Missing | Effect |
|---|---|
| How the phone notices that a card was put in or taken out | We found no such signal. The firmware arms no input pin for it, and none of the power chips' unmasked interrupts leads to the card. It looks for a card when it starts and keeps what it read, so a card changed while it runs would be damaged at the next write. Both front ends therefore start the phone again after each change. The real phone may have a switch that we have not recognised |
| Cards over 2 GB (SDHC) | Not offered. The firmware does ask for them |
| Timing | Transfers and writes take almost no time |
| Protection (CPRM), passwords | Not modelled |

## Java games and apps

The phone's own Java (CLDC 1.1, MIDP 2) runs the unsigned programs in the firmware (Calculator, Converter, World clock) and
programs of your own from the memory card. A small test program (`tools/midlet`) draws, reads keys, plays a tone and
keeps a record that is still there after a restart.

| Missing or open | Effect |
|---|---|
| The root certificates "Cingular Preferred Root CA" and "Cingular Trusted Root CA" | The signed programs in the firmware do not open: BrainChallenge, FF Fugitive 3D, Midnight Pool 3D, Tetris, World Poker Tour, Billboard, MusicID, MySpace Mobile, My-Cast 5 Weather and XM Radio. The phone says "Certificate not on phone or Smart Chip". The roots are not in the firmware; they were probably in the permanent memory, so a backup of it could bring them. The programs' own certificates ran out between 2013 and 2017, so the phone's date may have to be set back as well |
| Length of `Manager.playTone` | Right up to 2.55 s; longer tones start again from zero. The firmware counts them in 10 ms steps and seems to keep one byte; whether a real phone does the same is unknown |
| Speed of a real phone | The test program, which redraws its whole screen each time, reaches 48 pictures a second. A real phone's processor runs at 224 MHz and we count 96 million instructions a second, so heavy games may be slower here, or not: nothing was compared |
| Jazelle, the processor's own Java mode | Reported as absent; the firmware then interprets programs in software |
| Internet | A test program fetched a page over HTTP. Secure connections (`https`), sockets and downloading programs with the phone's browser were not tried |

## Not tested

- Sound by ear. A song played by the phone was compared with another decoder's output, and key tones with the
  standard's frequencies; nobody has listened to it yet.
- A real microphone. The browser was tried with a simulated one, the desktop version with a file only.
- Sound on a real device: the desktop version was tried with a virtual one.
- The desktop version on Windows and macOS.
- Other Java programs than our own test program and the ones in the firmware.
- Real phones for comparison. Every claim here comes from the firmware's behaviour.
