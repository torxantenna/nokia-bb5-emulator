# Memory map

Physical addresses, as recovered from the firmware. Names are ours unless the firmware's text gives one.

| Address | Block | Evidence |
|---|---|---|
| 0x00000000 | NOR flash, 64 MB, Samsung (0xEC, 0x220C) | NOLO's flash table and trace |
| 0x08000000 | On-chip RAM. DSP mailboxes: to the DSP at +0x3800, from it at +0x3c00; shared value table at +0 | Mailbox code, MDI crash dump text |
| 0x10000000 | DDR, 32 MB, mode 0x101 (it does not answer in SDR mode 0x11) | NOLO's memory probing |
| 0x14000000 | Seen by the firmware at virtual 0xffe00000 | Page tables |
| 0x20020700 | Camera receiver (CCP2), below | Camera driver `f03af000`-`f03b5000` |
| 0x20022200 | Display bus | Display driver |
| 0x20030300 | Chip identity | NOLO |
| 0x20030700 | CBUS to AVILMA (address 1) and BETTY (2) | NOLO; frame format as in Nokia's internet tablets |
| 0x20031c00 | GenIO, three groups of 32 pins | Self-tests, keypad driver |
| 0x20032200 | I2C, as in OMAP, interrupt 0x7b; the camera is at address 0x10 | Driver |
| 0x20032700 | MMC/SD, as in OMAP1; data goes by DMA | Driver `f03e9e70`-`f03ea640` |
| 0x20032d14 | Reset request: 2 or 4 | Reset function `f0118c2c` |
| 0x20032d18 | DSP reset release, bit 0 | DSP start |
| 0x20032d20, d40, d80 | Clock generators; bit 0 means locked | NOLO waits for it |
| 0x20036000 | SIM card interface, below | Driver `f039de00`-`f039e480`, interrupt handlers from flash 0x1117698 on |
| 0x20036700 | USB OTG, as in OMAP1 | Driver |
| 0x20040100, 0x20040180 | OS timer (8192 Hz) and microsecond timer (9.6 MHz) | Kernel tick of 40.96 counts, 5 ms |
| 0x20040204-27f | Semaphores shared with the DSP; reading takes one | Lock code |
| 0x20040284, 288 | Doorbells between MCU and DSP | Mailbox code |
| 0x20040480 | Sleep clock counter | Timekeeping |
| 0x20040780 | DMA, channel n at +0x480 + 0x400 n | Display, flash and memory card transfers |
| 0x20042400 | Ring DMA, four channels | Serial streams |
| 0x20100000 | XTI trace; each 4 KB page is a channel, page 0xfd ends a message | Trace functions |
| 0x40000000 | Interrupt controller: IRQ, FIQ at +0x40, master gates at +0x80 | Dispatcher `f02b7d64` |

## The firmware's view

| Virtual | Physical | |
|---|---|---|
| 0xc0000000 | 0x00000000 | Flash |
| 0xd8000000 | 0x10200000 | Data |
| 0xe0800000 | 0x10140000 | Pool shared with the DSP, which has it at 0x140000; messages carry the DSP's addresses, and `f0127ba4` refuses others |
| 0xe1000000 | 0x101d2000 | |
| 0xf0000000 | 0x00040000 | Program; the main image is at 0xf0100000 |
| 0xfe000000 | 0x11ff9000 | Flash driver and other fast code |
| 0xff000000 | 0x08000000 | On-chip RAM |
| 0xffb00000 | 0x20100000 | Trace |
| 0xffc00000 | 0x40000000 | Interrupt controller |
| 0xffd20000, ffd30000, ffd40000 | 0x20020000, 0x20030000, 0x20040000 | Devices |
| 0xffff0000 | 0x11ffd000 | Exception vectors |

Messages between the firmware's parts (Phonet) pass through `f012226a`, and announcements to all subscribers of a resource
through `f012454a`, both with the message's address in r0 (03.31: `f0122226`, `f0124506`). `Hle::route` joins the made-up
network in there; see [network-study.md](network-study.md).

## Flash

| Address | Content |
|---|---|
| 0x20000-0x3ffff | NPC, HWC (0x25000), R&D (0x2a000), CCC (0x30000); see [MISSING.md](MISSING.md) |
| 0x40000 | Table of contents, offsets relative to itself |
| 0x40300 | NOLO, the loader; code from 0x40700 |
| 0x47700, 0x49700 | PRIMAPP and directory of PA_* secure programs |
| 0x60000 | Update agent |
| 0x140000 | Main program (MCUSW) |
| 0x1380000 | DSP program |
| 0x1500000 | PPM, language pack |
| 0x1be0000 | PM and user files, 0x2420000 bytes; the content image lies inside, at 0x1fc0000-0x2ae0000 |

## The camera

GenIO pin 0x36 is its power; it forgets its registers without it. The processor has 16-bit register addresses, high byte first.

| Register | Meaning |
|---|---|
| 0xbe07 | Revision in the upper half, 3 or 4 |
| 0x0880, 0882, 0885, 0981, 0900 | Request to the sensor: 0 and 1 read one or two bytes, 3 and 4 write; number of the request; register; value; number of the answer |
| 0x120c, 120f, 1212, 1214 | Sensor started, model, revision, maker |
| 0x4700, 4780 | Viewfinder: command, state. 0x39 stop (state 0x11), 0x12 ready, 0x14 one picture, 0x15 stream |
| 0x4884-488c | Its picture: width low, high, height low, high, format. 0x66 JPEG, 0x68 and 0x73 RGB565, 0x65 for video |
| 0x4896, 4898-48a0 | 0x55 adds a second picture, set up like the first; the larger one goes first |
| 0x3c15, 3c19 | Part of the sensor to use: width, height |
| 0x8afb, 8aff, 8b12-8b16, 8b1b-8b20, 89f0, 89f2 | The same for photos. After a JPEG and its marker 0x0000ffbe comes a thumbnail of 160 x 120 |
| 0x89e7, 89e6 | Zoom: 1 in, 2 out, 4 stop; a 1 to the second makes it so |
| 0x8a02, 8a04 | Width and height that zoom has left |

The receiver, interrupt 0x73:

| Offset | Meaning |
|---|---|
| 0x18 | Bit 0: on |
| 0x1c | Data, fetched by DMA. The firmware asks for one word more than a picture, so the transfer never completes |
| 0x20 | Status, cleared by reading: bit 3 end of a picture; bits 11 and 12 must be set; 0x740 are errors |
| 0x24, 0x28 | Interrupts not wanted; on |

A picture lies on its side: the sensor's lines run down the phone, the first one at the right. In a word, the first pixel is the upper
half, with its bytes swapped. In a JPEG, a byte that means nothing follows whatever looks like a CCP2 synchronisation code.

## AVILMA and the battery

Register 0x16 bit 12 says that a charger is plugged in; a change raises interrupt 1. Measurements are 10 bits in
register 8, channel in bits 10-13. One step is 1350/1023 mV before the firmware's own scaling:

| Channel | Measures | Read by the firmware as |
|---|---|---|
| 1 | Battery type resistor | |
| 2 | Battery temperature | A 4000 K thermistor: 280 is 29 °C, 340 is 23 °C, 512 is 9 °C. No charging outside -30 to 80 °C |
| 3 | Charger voltage | 12.98 mV a step. Up to 4.6 V is too little; up to 5.25 V a regulated charger; to 9.55 V it tests for older kinds |
| 8 | Battery voltage | 2581 mV and 2.1357 mV for each mV measured. No start below 3.4 V |

Without a voltage calibration in permanent memory the firmware says "Charger not supported" to every charger.
While it runs, its battery display follows the voltage and the counted current about once a minute.

## BETTY registers in use

| Register | Use |
|---|---|
| 1, 3 | Interrupt status and mask: bit 7 current measured |
| 4 | Strength of the charging current, 0-255 |
| 5 | Brightness of the light behind the displays, bits 0-6 |
| 8 | Bit 0: charging on. Bit 6: measure the current, again and again until cleared. Bits 2 and 3 are cleared while the strength in register 4 counts |
| 0xc, 0xd | Length of a current measurement; the result, signed, 0.2 mA a step out of the battery |
| 9 | Lights: bit 7 keypad (inferred), bit 8 displays, bit 9 unknown |

## SIM card interface, 0x20036000

| Offset | Use |
|---|---|
| 0x04 | Control: 0x14, 0x18 or 0x40 by protocol; bit 0 stops, bit 7 stops the card's clock. Only stored here |
| 0x08 | Acknowledge interrupts: 4 sent, 8 received |
| 0x0c | Speed, bits 0-2: 372, 64, 32, 16 or 8 clocks a bit |
| 0x10 | Bits 3-5 empty the FIFOs |
| 0x14 | Received bytes, less one, that raise the interrupt |
| 0x1c | Bit 2: everything is sent |
| 0x20, 0x24, 0x2c | Received byte; read and write positions |
| 0x28 | Byte to send |
| 0x30, 0x34 | Raise and lower lines to the card. Only stored here |

Interrupt sources: 0x92 received, 0x93 sent, 0x8f to 0x91 errors.

## AVILMA registers in use

| Register | Use |
|---|---|
| 1, 2 | Interrupt status and mask: bit 2 second, 3 minute, 4 day, 5 alarm |
| 3 | Clock: day (high byte), second. Writing sets the day |
| 4 | Clock: hour, minute |
| 5 | Alarm: hour (bits 8-12), minute (0-5; 0x3d is off). With bit 15 set, writing sets the clock instead |
| 6 | Clock calibration. 3 to 6 stay powered while the phone is off |
| 0x17 | Watchdog; zero switches the phone off |
| 0x1c | SIM: bit 0 starts the timer, bit 1 makes it a pause to keep, bit 2 a limit to silence, bit 3 is the card's supply |
| 0x1d | SIM timer, at 32,768 Hz; interrupt 10 when it runs out |
