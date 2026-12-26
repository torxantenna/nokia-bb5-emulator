# Speech in calls: what the study found

The question was what a call would need to have sound, in both directions. The study used temporary code and traces of
the running phone; nothing here is built yet. [network-study.md](network-study.md) describes the calls themselves.

## Results

| Question | Answer |
|---|---|
| Does the firmware's main program handle speech? | No. When a call connects it asks nothing of the DSP's audio device: no ring is opened. On the real phone radio, speech codec, microphone and earpiece must meet inside the DSP. So nothing has to be decoded: our stand-in can play and take plain sound |
| Volume, loudspeaker, mute | They work on the screen, and the firmware's audio server announces each change. It also answers a question from our stand-in for the volume. That gives all we need to treat the sound as the phone would |
| Keys pressed during a call | Reach the network as messages with the digit, on and off. The other end could hear or show them |
| Recording a call | Works. "Record" in the call's menu opens the DSP's 8 kHz recording ring. A test sound put there was saved by the phone as an AMR file, and its music player played the same sound back: two tones, changing every half second as put in |
| Ringing tone while the other end rings | The phone plays none, so it expects the network's. We would make it |
| Firmware 03.31 | Announces volume and loudspeaker in the same way. The rest was tried with 03.43 only |

Not tried: a headset, two calls, voice commands, and the voice recorder outside a call. The recorder shows the same screen, so it
probably needs nothing more. No microphone of a computer was used, and nothing was judged by ear.

## The audio server

Resource 0x0b, object 0x47 in both versions. Offsets as in the network study; `10…` are the contents. All was seen on 03.43.

| Message | Contents |
|---|---|
| 0x17 announcement | `kind n`, then `n` blocks `05 08 which …` |
| … volume | `01 01`, `05 08 00 on 0a 00 00 level`: 0x0a is probably the maximum. `on` differed between firmware versions and was not placed |
| … route | `06 01`, `05 08 01 00 01 00 00 route`: 0x0d for the loudspeaker |
| … mute | `05 01`, `05 08 02 00 on 00 00 00`. Only switching it on was seen |
| 0x11 question, 0x12 answer | `kind 00`; `kind 01`, `02 08 which ff 00 value ff ff`. Volume was 3 in a new phone; route 0 is taken to be the earpiece |

- Nothing is announced when a call begins, so the stand-in has to ask then. Questions sent over the DSP link are answered there.
- Subscribing over the link did not work, at least not in the way tried. Announcements pass `Hle::route` like all messages and
  can be read there.

## Recording

The engine sends 0x32 (configure), 0x3b (connect) and 0x3f for ring 3, then 0x36 for four blocks of 20 ms every 80 ms. The
samples are 16 bits, mono, at 8 kHz, as `audio.rs` assumed. Our blocks come 0.2 to 0.3 ms late each time, because the
next ones are timed from the engine's request and not from the end of the last ones. In a long recording this adds up to about 3 ms a second.

## Decision

Not built. All of the sound of a call belongs to the DSP's program, which is part of the phone and which we do not run.
Playing something in its place would be our invention. The microphone is different: the firmware itself takes its sound,
compresses it and saves it. So the voice recorder gets a microphone, and calls stay silent.

## What building it would have taken

1. **Sound of the call in the core.** Small to medium. Two streams at 8 kHz, one to the phone and one from it, on the phone's own clock.
   The first is mixed into what is heard, with volume and route; the second is silent while muted; a recording gets both. Ringing and
   key tones come from us.
2. **The computer's microphone.** Medium. The browser asks for permission and can remove echo; on the desktop, the sound library in
   use can record too. Both also give the voice recorder its microphone. Delay has to be measured on a real computer.
3. **Someone at the other end.** A choice, since both ends are the same computer:
   - an echo line, where you hear yourself a moment later: small;
   - a sound file as the other voice: small;
   - a second emulator, in another tab or window on the same computer, so that two phones call each other: larger, as numbers,
     ringing and hanging up have to pass between them as well. Texts could use the same way.
