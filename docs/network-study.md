# Pretend network: what the study found (history)

**None of this is in the emulator any more.** It describes an earlier network that answered in place of three of the phone's own
servers. Since then the phone's own software does that work, with a GSM network [below it](radio-study.md); see
[MISSING.md](MISSING.md). The page stays for what it says about the firmware's messages.

The question was whether the phone can be made to show signal bars and an operator name, and whether that makes
calls and texts realistic. The study used temporary code that changed messages inside the running phone. Bars, a
name, calls and texts have since been built; "What was built" below says how, and corrects what the study got wrong.

## Results

| Tried | Result |
|---|---|
| Signal bars | Work, and follow the strength we give (0 to 100) |
| Operator name | Works. The idle screen shows the SIM card's service name ("Test SIM") or the network's own name, at different moments. When it chooses which was not studied |
| Calling out | "Calling", with its animation, then the screen of a connected call. Hanging up was not tried |
| Being called | The phone rings, with its ringtone, shows the number and offers Answer and Silence. Answering was not tried |
| Sending a text | "Sending message"; the complete message reaches the point where the network would take it. The phone went on after an answer we made up; the format of a good answer is known from the firmware's own refusal, and a clean "sent" was not seen |
| Receiving a text | Not solved in the study, but since; see "Texts" under "What was built". The ways in that we found are for special texts only (see below). An ordinary one never appeared |
| Sound of a call | Not looked at. Speech goes through the DSP |
| Internet (packet data) | Not looked at |

## How it works

The whole GSM and WCDMA protocol runs on the MCU, and only its lowest layer on the DSP. Imitating the radio would mean
imitating that layer, and the firmware hardly talks to it as things are. One level up it is much easier: the parts of
the firmware talk through Phonet (ISI) messages, which the `isimodem` driver of oFono documents. A pretend network can
take the place of the firmware's network, call and text servers there.

Addresses are for firmware 03.43. Every message passes `f012215c`, with its address in r0:

| Byte | Meaning |
|---|---|
| 0 | Medium: 0 inside the MCU, 0x12 from the DSP |
| 1, 2 | Receiving and sending device: 0 or 1 is the MCU, 0x7c the DSP |
| 3 | Resource: 0x01 calls, 0x02 texts, 0x0a network |
| 4, 5 | Length of what follows byte 5, little-endian (big-endian from the DSP) |
| 6, 7 | Receiving and sending object. Servers: 0x7c calls, 0x7e network, 0x7f texts |
| 8 | Transaction number |
| 9 | Message |
| 10… | Contents, mostly a count and sub-blocks (kind, length, data) |

**Network (0x0a).** Status answer 0x01 and announcement 0x02: `00 count`, then sub-blocks. Common block
`00 len status mode 0 0 0 n name`: status 0 is home, 1 roaming, 4 searching (what the phone says today); the name is
UTF-16, big-endian. GSM block `09 len area(2) cell(4) code(3) 02 02 …`. Name blocks `e3 len type 0 0 n name`, type 2 or 3.
Strength: answer 0x0c, fifth byte of the contents; announcement 0x1e with the strength in its first byte.

**Calls (0x01).** Announcement 0x0f is `call count`, then `0a 04 state 0`, `07 04 1 0`, and the number:
`03` (called) or `01` (caller), `len 01 10 0 n digits`. States: 1 created, 2 coming, 3 proceeding, 4 and 5 ringing there and
here, 8 connected. An incoming call needs, in this order: 0x10 (`01 00`), 0x03, 0x0f with state 2, 0x05, 0x0f with state 5. The phone
then asks the call server for the state (0x0d, answer 0x0e), and that answer must agree, or nothing is shown.

**Texts (0x02).** Sending is 0x02 with block `11`, which holds the message centre (`82`) and the message itself (`80`).
The answer is 0x03, `00 01 0c 08 type cause reference …`, with cause 0 for success; the firmware's own server
refuses with cause 4. Incoming texts go to whoever registered for their kind with 0x06. The registrations seen are for binary data (object 0x40), web
settings (0x3c), voicemail notes (0x60) and one we could not place (0x35). Ordinary texts have no
registration: the text server hands them to the messaging program, object 0x3c, by itself.

## Rules learned

- Announcements can come from outside, through the DSP link: bars and calls were shown that way.
- Answers cannot, unless their addresses are corrected inside the phone. One sent through the DSP link as the answer to a question made the phone restart, and one with sending device 0 is
  dropped. Answers have to be the server's own messages, changed on their way out.
- For a longer answer the message must be allocated longer: `f043b148`, with the size in r2, does so for the network
  server.
- The servers do not know about the pretend network, so every question the phone asks them must be answered in agreement
  with what was announced.

## What was built

`network.rs` is the network: its settings, one call, and the messages. It sits behind the link to the DSP. `Hle::route` in
`hle.rs` connects it to the phone, at two functions that it finds by their code: `f012226a` passes on every message, and
`f012454a` publishes an announcement to those who subscribed to its resource (03.31: `f0122226` and `f0124506`).

- Questions to the two servers are sent on to the DSP's address instead, and so reach the stand-in. So are the
  announcements of the firmware's own servers that would contradict it; there they end.
- What the stand-in sends gets medium 0, device 0 and the server's object, so it looks like the server's own. This lifts both
  limits under "Rules learned": answers work from outside, at any length.
- Announcements go to the publishing function, so each part of the phone gets what it asked for.
- The servers' objects differ between versions: 0x7c, 0x7e and 0x7f in 03.43, 0x7d, 0x7f and 0x80 in 03.31. They are learned
  from the phone's first question to each.

**Status.** The phone looks at the name only when it finds a network, so for a new name the network goes away for three
seconds; one is too short. The SIM's service name wins over the network's, so our SIM has none.

**Calls**, contents after the message number. `n` is the number of blocks, the call is always 1:

| Message | Contents |
|---|---|
| 0x01 call, 0x02 answer | `00 n`, blocks `07 04 01 00` and `03` with the number, sometimes `0e` with the contact's name; `01 00 00 00 00 00` |
| 0x07 take a call, 0x08 answer | The call; `01 00` |
| 0x09 end, 0x0a answer | `01 01 08 04 01 03` both ways |
| 0x0b being ended by the other end | `01 02`, cause, `07 04 01 00` |
| 0x0c ended | `01 03`, cause, `07 04 01 00`, `17 08 06 00` and the length of the call in seconds, four bytes |
| 0x0d state?, 0x0e answer | The call, 0xf0 for any or 0x80 for a connected one, and how much to tell; short block `0b 08 call state 00 01 00 00`, or long `1d len call state 00 01 00 named` and the number. No call: `08 04 02 01` and eight zeros |
| 0x10 server | `01 00` before the first call, `00 00` after the last |
| 0x17, 0x19 tone on, off | Answered with `call 00` |

Causes are `08 04 who why`: 1 3 the user, 3 0x10 hung up, 3 0x11 busy, 2 … the server refuses. The phone's `0e` block has to be
repeated in announcements and answers, or it forgets the name of whom it is calling.

**Texts.** The way in was found by giving the firmware's text server, at `f0482428`, what its radio part gives it when a text
arrives, and watching what it does. It first puts the text to resource 0xe4, probably for the SIM card's programs, and then sends the
messaging program the message below. That message alone is enough, so the stand-in sends only that, and calls no function.

| Message | Contents |
|---|---|
| 0x08 text for the phone | `00 01 11 len 00 02`, block `82 0c 02 08` with the message centre in eight bytes, block `80 len n 00` with the `n` bytes of the text's SMS-DELIVER |
| 0x09 taken, 0x0a answer | Six zeros; `00 00` |
| 0x02 text from the phone | `01 01 00 00 01 01`, then the same blocks with an SMS-SUBMIT. Long texts come as several |
| 0x03 answer | `00 01 0c 08 00 cause reference 00 00 00`, cause 0 for sent and 4 for no coverage |

- The messaging program is object 0x3c in 03.43 and 0x3d in 03.31. It is the only one that registers for texts of kind 6, by
  which it is recognised.
- Its 0x09 can take three seconds. A part of a long text that arrives before it is lost.
- After an answer with cause 4 the phone asks again a minute later. The firmware's own server gave no answer at all
  after coverage had gone, and the phone then did not try again, also not with coverage.
- A text that arrives while the phone still starts leaves the idle screen half drawn in 03.31.

`text.rs` turns words into these messages and back, by GSM 03.40 and 03.38.

## What more would take

**Speech in calls** has [a study of its own](speech-study.md). **Internet** too: [here](internet-study.md).
