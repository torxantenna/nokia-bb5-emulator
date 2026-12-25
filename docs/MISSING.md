# What is missing for full emulation

The 03.31 and 03.43 firmware both start and reach the idle screen, and their menus work. This page lists what we do
without, what stands in for it, and what would replace the stand-in. "Inferred" means that the firmware works with
our version, not that we know the hardware does the same.

## Data from a real phone

| Missing | Effect today | Stand-in | How to get it |
|---|---|---|---|
| Boot ROM (0x0 at reset), including the secure services that PRIMAPP and the PA_* programs call | Starting begins at NOLO. No signature is checked | `hle.rs`: service 0x14 always succeeds, PA_CRYPT works with a key of our own, other services report failure | Dump from a phone that allows it; none is known to us |
| NPC (flash 0x20000), HWC (0x25000), R&D (0x2a000) and CCC (0x30000) certificates | No real IMEI, product code or hardware data; security programs refuse | The areas read as erased | Certificate backup of an RM-289 |
| Permanent memory (PM), flash 0x01be0000, 36,992 KB | The phone behaves as one that was never set up. No factory tuning, no user data | Starts erased; the firmware formats it and writes defaults. See [pm-fields.md](pm-fields.md) | PM backup or full flash dump of an RM-289 |
| Battery and temperature calibration (part of PM) | Battery level and temperatures are made up | Every analogue input reads 640; the phone shows a full battery | As above, and measured voltages |
| Firmware 05.00 | Not tried | The update `.exe` was left unopened | Unpack it, if wanted |

## Chips without documentation

| Part | Known | Unknown or assumed |
|---|---|---|
| RAP3G system-on-chip | Registers the firmware uses, see [memory-map.md](memory-map.md). Several blocks match TI's OMAP1 parts | Everything else. Chip ID 0x20030300 is a guess (0x2000). Whether the closed interrupt gate stops acknowledgement, and whether loading a timer withdraws its event, are inferred |
| Speed | NOLO sets the MCU to 224 MHz | We run one instruction per cycle at 96 MHz. Memory waits, caches, DMA speed and flash erase time are not measured |
| Jazelle (Java in hardware) | Reported as absent, so Java runs in software | Whether the real chip has it switched on |
| AVILMA (N2200) | Clock with alarm and calibration, SIM supply and timer, interrupts, power key, watchdog power-off | Watchdog counting, most registers. Status bit 13 of the SIM slot is inferred. An alarm does not switch the phone on |
| BETTY (N2300) | Version, voltages stored, conversions answered, current measurement | Charging. The current unit of 250 ms is assumed and the result is always zero |
| Display drivers (panels ACX559AKM-7 and CL700AQD-A) | MIPI DCS commands; picture formats and orientation right for both | Makers' IDs, commands 0x26 and 0x2d, exact refresh rate (60 Hz assumed). The firmware reports "QVGA LCD DMA TIMEOUT!!!" once or twice per start |
| Keys | All digits, navigation, soft keys, send, end, volume, fold | Matrix numbers 8 and 25 both open the browser; 15 and 20 do nothing visible at the idle screen (camera or push-to-talk?) |

## The DSP

Its program (flash 0x01380000) is never run. `soc/dsp/` answers the messages the MCU sends.

| Missing | Effect |
|---|---|
| Documentation of the DSP core and of the messages between it and the MCU | Mailbox and message layouts come from the firmware's own code and crash dumps |
| Meaning of the shared value table (IDs 2 to 14) | Published with zero values. The audio code reads 2 to 8 |
| Answers to messages f3 (from 34), e6 (32, 36, 39, 80), 15 (39), f0 (03), ed (03, 86, 87), fd (25, 26) | None is sent. No harm seen so far |
| Radio: GSM and WCDMA | No network. The signal icon shows no coverage |
| Sound | Music and tones play. The MCU decodes and mixes music itself, so the DSP's program is not needed for it. Ring sizes, block lengths and the loudness of tones are ours. Loudspeaker, earpiece and headset are not told apart, and the phone's own amplifier and equalizer settings are ignored |
| Microphone | Recording rings run, and carry silence |
| Speech codecs, echo control | None |

## Devices not modelled

| Device | What the firmware sees |
|---|---|
| USB | No cable |
| Bluetooth | No answer |
| Camera (I2C address 0x10) | No answer |
| Serial streams (ring DMA at 0x20042400) | Registers hold values, no data moves |
| Vibration, lights | Ignored; the lights are not shown |

## The SIM card

The card and its interface are modelled, and the phone accepts the card. It is a GSM SIM of our own making
(`crates/bb5-core/src/sim.rs`), not a copy of a real one.

| Missing or made up | Effect |
|---|---|
| Identity: subscriber 001 01 0123456789, card 89001011234567890123, message centre +1 555 010 0000 | The test network 001 01 belongs to nobody |
| The SIM lock's data, which is in the missing permanent memory | The firmware does not complain, so with blank memory it seems to count as unlocked. A phone with its real memory may refuse this card |
| Network | Calls end after a few seconds, and messages wait in the outbox |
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

The phone's own Java runs: the engine (CLDC 1.1, MIDP 2.1) starts MIDlets, and the unsigned built-ins
(Calculator, Converter, World clock) open and work. A new phone takes the computer's date and time, so the
clock is right and no date screen appears (see [pm-fields.md](pm-fields.md)). Your own `.jar`/`.jad` apps
install from the memory card and run in the untrusted domain, as on a real phone.

The twelve preloaded Cingular apps — the games (Tetris, Midnight Pool 3D, BrainChallenge, FF Fugitive 3D,
World Poker Tour) and the network apps (Billboard, MySpace, MobiTV, XM Radio, MusicID, My-Cast, Mobile IM) —
cannot be launched. They are signed, and the phone refuses them with "Certificate not on phone or Smart Chip".

| Missing | Effect | Why it cannot be stood in for |
|---|---|---|
| The Cingular root certificates ("Cingular Preferred Root CA", "Cingular Trusted Root CA"), which lived in the permanent memory we do not have | The preloaded games and operator apps will not start | Each app carries its own chain, leaf → intermediate ("Cingular Preferred/Trusted CA"). The phone verifies that much and then looks in its root store for the **root** above the intermediate, by name (`30cfcc3f…` = SHA-1 of the root's distinguished name). The dump's store holds only GTE, Entrust, Baltimore, RSA and Nokia; the Cingular roots are absent. Nothing can supply them soundly: verifying the intermediate's signature needs the root's public key, which is not in the dump, and the phone re-checks the signature against whatever anchor it is given, so a forged or substituted anchor only turns the refusal into "Invalid application". Injecting the intermediate as its own anchor does not help — the phone has already consumed it from the app's chain and requires the level above. The signing certificates had also all expired by 2017 (leaf) and 2023 (intermediate), so even with the root they would need the clock set back |

Making the preloaded apps run would therefore mean overriding the phone's trust decision inside the emulator
(reporting the root as present and skipping the signature check for the preloaded apps). That is a deliberate
departure that belongs in `hle.rs`, gated to the firmware's own content area, and is not done here: there is
no trusted app in this dump to copy the "operator-trusted" verdict from, so the override would be guesswork.
A permanent-memory or certificate backup of an RM-289, with the Cingular roots, would remove the need for any
of it. Your own apps do not depend on this.

## Not tested

- Sound by ear. A song played by the phone was compared with another decoder's output, and key tones with the
  standard's frequencies; nobody has listened to it yet.
- Sound on a real device: the desktop version was tried with a virtual one.
- The desktop version on Windows and macOS.
- Real phones for comparison. Every claim here comes from the firmware's behaviour.
