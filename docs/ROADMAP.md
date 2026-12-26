# Feature ideas

What could be added next, in the suggested order. Nothing here is started or promised. Efforts are estimates.
[MISSING.md](MISSING.md) lists what we lack to do some of it properly.

| Feature | What you would get | Effort and risk |
|---|---|---|
| Ready-made downloads | Windows, macOS and Linux programs built automatically, with no Rust setup. It would also show whether the emulator builds on Windows and macOS; someone still has to try it there | Small, low risk |
| Speech in calls | Hear and talk in calls, with volume, loudspeaker, mute and recording. The microphone also for the voice recorder | Medium, low risk. See the [study](speech-study.md) |
| Internet | The phone's browser, picture messages | Large, not studied |

## Later

- Recording video. The phone leaves the compression to its DSP, see [MISSING.md](MISSING.md).
- A webcam on the desktop. It needs a library for each system.
- Bluetooth and USB: a lot of work for little to see on screen.

## What would help

- Listening to the sound on a real computer. So far it was only checked by measurement.
- A backup of the permanent memory of a real RM-289. It would replace the made-up battery and calibration values,
  might hold the certificates for the built-in games, and show how a phone that has been set up behaves.

## Done

- Sound and the memory card
- Virtual SIM card, with contacts managed from the computer
- Java games and apps of your own, from the memory card, and a clock that starts with the computer's time. The signed games in the
  firmware still need certificates that we lack
- Lights and vibration: the screen dims, the keypad glows and the phone shakes
- Battery and charger: set the level, plug the charger in, and the phone charges, warns and switches itself off
- Camera: photos and zoom, of a drawn landscape, a picture of yours or, in the browser, your webcam
- Pretend network: signal bars, a name, texts, and calls without speech, in both directions
