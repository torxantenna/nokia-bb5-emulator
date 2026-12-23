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
| AVILMA (N2200) | Clock with alarm and calibration, SIM interface registers, interrupts, power key, watchdog power-off | Watchdog counting, most registers. The empty SIM slot's status bit 13 and the self-clearing timer are inferred. An alarm does not switch the phone on |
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
| Sound | PCM is collected but played nowhere. Startup music arrives as silence for reasons not looked into. Key tones (message f3, id 0: frequencies in quarter hertz) are not produced. Ring sizes and sample rates are inferred |
| Speech codecs, echo control | None |

## Devices not modelled

| Device | What the firmware sees |
|---|---|
| SIM card | Empty slot |
| microSD card | Empty slot; the controller itself exists |
| USB | No cable |
| Bluetooth | No answer |
| Camera (I2C address 0x10) | No answer |
| Serial streams (ring DMA at 0x20042400) | Registers hold values, no data moves |
| Vibration, lights | Ignored; the lights are not shown |

## Not tested

- The desktop version on Windows and macOS.
- Real phones for comparison. Every claim here comes from the firmware's behaviour.
