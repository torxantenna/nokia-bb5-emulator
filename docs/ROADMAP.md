# Feature ideas

What could be added next, in the suggested order. Nothing here is started or promised. Efforts are estimates.
[MISSING.md](MISSING.md) lists what we lack to do some of it properly.

| Feature | What you would get | Effort and risk |
|---|---|---|
| Ready-made downloads | Windows, macOS and Linux programs built automatically, with no Rust setup. It would also show whether the emulator builds on Windows and macOS; someone still has to try it there | Small, low risk |
| Lights and vibration | Keypad glow, and the phone shaking on screen when it vibrates | Small |
| Charger and battery | Plug in a charger and set the battery level | Small to medium. The charging circuit is undocumented |
| Camera | A webcam or a picture as the phone's camera | Medium to large. Little is known about the hardware |
| Pretend network | Signal bars and an operator name, then texts and calls between the emulator and the computer | Very large. It needs a stand-in for the whole radio side. The SIM card it depends on is done |

## Later

Bluetooth and USB: a lot of work for little to see on screen.

## What would help

- Listening to the sound on a real computer. So far it was only checked by measurement.
- A backup of the permanent memory of a real RM-289. It would replace the made-up battery and calibration values,
  might hold the certificates for the built-in games, and show how a phone that has been set up behaves.

## Done

- Sound and the memory card
- Virtual SIM card, with contacts managed from the computer
- Java games and apps of your own, from the memory card, and a clock that starts with the computer's time. The signed games in the
  firmware still need certificates that we lack
