# A made-up radio: what the study found

**What came of it:** the network recommended here is built, in `crates/bb5-core/src/gsm/` and `soc/dsp/radio.rs`, and the old stand-in is gone.
"Since the study" at the end says what was learned on the way. The text up to there is as it was written.

The question was where to cut between the phone and a made-up network. At the time the cut went through the phone: [`network.rs`](network-study.md)
answered in place of the firmware's own call, network and text servers, and the GSM software below them idled.
This study looked at a cut between that software and the DSP, and at whether an existing GSM network can sit on the other side.

It used temporary code. Nothing was transmitted: everything ran inside one computer.

## Results

**It works.** With our stand-in switched off, the phone's own GSM software runs from beginning to end.

| Tried with firmware 03.43 | With a small cell of our own | With [Osmocom](https://osmocom.org)'s network |
|---|---|---|
| Search, find and read the cell, stay on it | Works | Works |
| Register (location update) | Works, also with 03.31 | Works, with a temporary identity from the network |
| Signal bars | Follow the strength: full at -60 dBm, one at -98 dBm | Full; other strengths not tried |
| Calling out | The call connects on the phone | The network refuses, as it knows no such number, and the phone says so |
| Moving to a channel for speech | Not tried | Works: the phone reports "assignment complete". No sound was carried |
| Receiving a text | Not tried | The phone shows "1 message". Its confirmation did not go out in time, so the network counts the text as failed |
| Being called, sending a text, network name, codes such as `*#100#` | Not tried | Not tried |

- **No tuning data was needed.** The missing permanent memory did not get in the way, and nor did 3G, which the phone does not ask for.
- **The name is not solved.** The idle screen shows "01", the network's code, where our stand-in shows a name.
- **Osmocom needed no change to its GSM part.** The blocks its virtual base station sends and expects are the same 23 bytes that the
  phone's software exchanges with the DSP. This container's kernel lacks SCTP, which two of Osmocom's servers use between them, so a small shim
  carried that link over TCP.
- **Time is the hard part of Osmocom.** Its network runs in real time. When the emulator falls behind, as it does while
  starting, the network's answers come seconds late and are ignored. The runs that worked had the base station's clock slowed to a half or a third.
  A network of our own runs on the phone's clock and does not have this problem.

## The DSP's program

It was not known what it would take to run it, so this looked only at the image (flash 0x01380000, 1.4 MB).

- It is for a TI C55x, stored with the bytes of each 16-bit word swapped: 5,749 times the C55x's return instruction, and calls to the same few hundred
  addresses over and over.
- It is not encrypted, and it looks complete. Of the 816 addresses called four times or more in the two parts we could place, 94% follow directly
  on the end of another function inside the image: the whole image at 0xa00000, and a part copied to 0x20000. About 50 others point elsewhere and
  were not looked at; most are probably data taken for calls. No calls to a ROM stand out.
- So running it is possible in principle. It would take an emulator for the C55x, of which we found no open one that is finished, and the DSP's own
  hardware, about which we know nothing: radio, codec, and whatever helps with coding. In return the phone's own speech codec would
  run, and calls would have real sound. That would be a project as large as the emulator's start.

## Messages

Phonet messages between the MCU (device 0) and the DSP (0x7c), resource 0xf0, object 3. Byte 9 is the message; offsets count from the start, as in the
[network study](network-study.md). Channels are 16-bit numbers and frames are GSM frame numbers in three bytes, both
big-endian. "Block kind" is 0x40 synchronisation, 0x50 broadcast (BCCH), 0x60 paging and grants (CCCH),
0x70 slow associated (SACCH), 0x80 signalling (SDCCH), 0xb0 signalling on a speech channel (FACCH). An older Nokia family uses much the same numbers, which
[dct3-gsmtap](https://github.com/osmocom/dct3-gsmtap) documents; that is how we recognised them.

**From the phone**

| Message | Contents |
|---|---|
| 0x55 measure all channels | `bands count`; bit 0 is 900 MHz, bit 1 is 1800 MHz |
| 0x56 synchronise | `01 00`, then channels, filled up with ffff |
| 0x02 set the channel | Byte 11 the cell's colour (BSIC), 16 the timeslot, 17 and 18 block kinds to receive (`50 50`, `12 60`, `1a 60`, `40 80`, `2f c1` for speech), 20 the channel, 22 bit 6 alternates |
| 0x0c send an access burst | Byte 11 is 0 for the first, 12 the random reference |
| 0x1b send a block | Byte 11 the kind, 14 to 36 the block |
| 0x0f channels to measure from now on | |

**From the DSP**

| Message | Contents |
|---|---|
| 0x8b strengths | `00 bands<<4`, then up to 40 times channel, 0, dBm (signed), strongest first |
| 0x88 found | `00`, frame, channel, 0, 0. 0x8a: nothing on this channel |
| 0x80 block received | `kind colour errors`, frame, channel, 0, 0, then the block: 4 bytes for synchronisation, otherwise 23 |
| 0x89 channel is set | Bit 0 is bit 6 of the request's byte 22. Without this answer the phone waits for ever |
| 0x84 access burst was sent | Reference and frame. The phone compares them with the grant |
| 0x86 ready for a block | `kind 0`. The phone answers with 0x1b |
| 0x83 strength of the cell | Bytes 12 and 13 in dBm. The phone averages five; without it there are no bars |

About 20 more messages from the DSP have a place in the firmware's code and were not needed. Neighbouring cells, handover, packet data (since then in the [internet study](internet-study.md)), ciphering and
everything of 3G were not looked at.

## Recommendation

1. **Replace the stand-in by a small GSM network of our own, below the phone's software.** It serves the browser and the desktop, runs on the phone's
   clock and keeps today's controls: calls, texts, name and strength. Then no server of the phone is replaced any more. It needs the network's side of
   registration, calls and texts, which GSM's public standards describe. Medium to large; the risky part is what this study did. Before the stand-in
   can go, the open points above have to work: the name, both directions of texts and calls, and confirmation.
2. **A bridge to Osmocom for the desktop, afterwards and if wanted.** Small, once the first is there: it hands the same blocks to Osmocom's Virtual Um. Several
   emulated phones could then call and text each other through a real network's software. It needs a Linux computer that runs Osmocom, and an emulator
   that keeps up.
3. **Speech stays out.** With this cut the call connects properly, but its sound is still made by the DSP's program.

## Since the study

The open points work: the name, calls and texts in both directions with their confirmation, and service codes. With 03.43 and 03.31.

- **The name** comes with the standard message for it (MM INFORMATION, long and short name). The phone takes it at any time while it is on a channel, so
  to rename the network we page the phone.
- **Losing the network** has a message of its own, 0x8c. The phone then clears the cell at once and searches again at growing intervals. On a
  channel of its own it instead counts blocks that could not be read, and ends the call when the cell's limit is reached.
- **3G** must be answered. Without a network the phone asks for a 3G search, and stops looking for GSM until it hears that there is nothing. The answers go to the object that asked,
  which is 0x86 in 03.43 and 0x87 in 03.31.
- **Osmocom's missing confirmation** did not come back on the phone's own clock.

**The bridge to Osmocom** is built too (`gsm/outside.rs`, `osmocom.rs` and `osmocom/network`):

- **Time.** The phone follows the network's frame numbers. The base station sends a block at most about a millisecond late, but only when it has something
  to say: a quiet cell is silent for 37 frames (171 ms) in each round of 51. The phone's clock has to go on by itself in between.
- **Falling behind.** Up to four seconds do no harm to a phone that only listens. A request for a channel or an answer must not be later than about a second.
- **Vanished phones.** The virtual base station does not count missing blocks as one with a radio does, so a phone's channel stays until the
  network or the other phone ends the call, or until the phone registers again.
- **Texts to a phone that was off** arrive before its software has room for them, just after it registers. It refuses the first try ("memory exceeded") and
  soon asks for a connection to say that it has room. Osmocom uses that connection at once for its second try. If its link for texts is up before the phone's own,
  the phone answers neither, and after 30 seconds Osmocom gives up until something else happens. Whether a real phone does the same is not known. Our script therefore has the
  network try again every half minute, as the centre for texts of a real network would. In our tests, a text came 20 to 110 seconds after the phone was in the network again.
- **The name** is sent only to a phone that says it was switched on in the same area as before. The script takes a new area at each start, so phones show the network's number, 01.

More messages, resource 0xf0 unless noted:

| Message | Direction | Contents |
|---|---|---|
| 0x57, 0x58 | from the phone | As 0x55 and 0x56, when searching again |
| 0x28, 0x29 | from the phone | Asks to keep or leave the time of a cell; answered with 0x91 and 0x92 |
| 0x80, byte 12 = 1 | to the phone | The block could not be read |
| 0x8c | to the phone | `00 00 00 00`: the cell is lost |
| Resource 0xed, 0x5b | from the phone | Search for 3G. `71 00`: nothing found |
| Resource 0xed, 0x1f | from the phone | Second byte 0: switch 3G off, answered with 0x97. 4: use GSM instead, answered with 0xed |

Their meaning is inferred from the firmware's code and from what the phone does after them.
