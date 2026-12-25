# Pretend network: what the study found

The question was whether the phone can be made to show signal bars and an operator name, and whether that makes
calls and texts realistic. The study used temporary code that changed messages inside the running phone. None of it
is in the emulator: the phone still shows no coverage.

## Results

| Tried | Result |
|---|---|
| Signal bars | Work, and follow the strength we give (0 to 100) |
| Operator name | Works. The idle screen shows the SIM card's service name ("Test SIM") or the network's own name, at different moments. When it chooses which was not studied |
| Calling out | "Calling", with its animation, then the screen of a connected call. Hanging up was not tried |
| Being called | The phone rings, with its ringtone, shows the number and offers Answer and Silence. Answering was not tried |
| Sending a text | "Sending message"; the complete message reaches the point where the network would take it. The phone went on after an answer we made up; the format of a good answer is known from the firmware's own refusal, and a clean "sent" was not seen |
| Receiving a text | **Not solved.** The ways in that we found are for special texts only (see below). An ordinary one never appeared |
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
settings (0x3c), voicemail notes (0x60) and one we could not place (0x35). Ordinary texts probably go from the text server
straight into the message store.

## Rules learned

- Announcements can come from outside, through the DSP link: bars and calls were shown that way.
- Answers cannot. One sent through the DSP link as the answer to a question made the phone restart, and one with sending device 0 is
  dropped. Answers have to be the server's own messages, changed on their way out.
- For a longer answer the message must be allocated longer: `f043b148`, with the size in r2, does so for the network
  server.
- The servers do not know about the pretend network, so every question the phone asks them must be answered in agreement
  with what was announced.

## What building it would take

1. **Bars and name.** Small: a network that is there from the start, as a counted replacement in `hle.rs`.
2. **Calls without speech.** Medium: a stand-in that keeps the state of a call and answers for the call server, and
   controls outside the phone to ring it, answer and hang up.
3. **Sending texts.** Medium: take the message, answer, show it outside.
4. **Receiving texts.** Unknown until the way into the message store is found.
5. **Speech in calls, and internet.** Large, and not studied.
