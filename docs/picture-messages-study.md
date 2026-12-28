# Picture messages: what the study found

The question was whether the emulated phone could send and receive picture messages (MMS) with its own software, and what our made-up network would
have to add. Temporary code answered it, kept out of the emulator. What was built afterwards is [at the end](#since-the-study).

## Results

**It works in both directions.** Everything on the phone's side is its own software, unchanged. The network needs only a message server and a new kind of text.

| Tried | Firmware 03.43 | Firmware 03.31 |
|---|---|---|
| Receive a picture with words; the phone fetches it by itself and says "1 message" | Works | Works |
| JPEG, PNG, moving GIF, a tune (MIDI), words only, a message without a layout | Works | Not tried |
| A picture larger than the screen (640x480) | Works, shown smaller | Not tried |
| Write a message, take a photo for it with the phone's camera, and send it | Works | Works |
| A message of 150 KB | Fetched in 88 seconds; opening it was not tried | Not tried |
| Video, sound recordings, several pages, several receivers, delivery reports, pictures from Java programs | Not tried | Not tried |

The photo of our drawn landscape left the phone as a JPEG of 360x480 and 8.5 KB: the phone makes pictures smaller before it sends them. While a message is written,
the phone shows the room left, 585 KB after that photo. So it takes up to about 600 KB.

## How it goes

The phone has an address for the message server built in, `http://mmsc.cingular.com`, and reaches it over the packet data and proxy that its browser uses. Nothing has to be set up.

**To the phone**

1. A text in binary form (8-bit, port 2948) carries a notification: from whom, how large, until when, and the address of the message.
2. The phone answers the server at once (`M-NotifyResp`, "deferred"), then fetches the address with `GET`.
3. It gets the message: sender, date, subject, a layout in SMIL, and the pictures and words as parts.
4. It confirms (`M-Acknowledge`), and shows "1 message". That took about 14 seconds of the phone's time for a small picture.

**From the phone**

1. The phone sends the whole message to the server with `POST` (`M-Send`, version 1.2), with a layout of its own making.
2. The server says that it took it (`M-Send.conf`).

When the server refused a message, the phone kept the arrow for unsent messages at the top and said nothing more for two minutes.

## Speed

About 1.7 KB a second to the phone, as for web pages, but only about 0.5 KB a second from it: the photo of 9 KB took some 20 seconds. The network
lets the phone send with the slowest coding (CS-1), and the phone repeats packets whose confirmation is late. A faster coding should help; this was not tried.

## What was not real in the test

The message server, as with calls, texts and web pages. That is the operator's side, which no longer exists. The phone's own part is all there, and none of it in the DSP.

## Recommendation

Worth building; small to medium, as packet data, HTTP and texts are there already.

1. **In the core:** write and read these messages (a small format, written from the public specification, without new dependencies), the binary text, and the server's
   answers at `mmsc.cingular.com`. Pictures join the texts in the conversation that the emulator keeps, and saved phones with it.
2. **In the browser version:** a picture next to the words in the panel for texts, and the phone's pictures shown there, with a way to save them.
3. **On the desktop and `bb5 run`:** a picture by command, such as `picture 5550123 photo.jpg Hello`; those from the phone go into a folder that you name.
4. **Faster sending** from the phone, if a better coding works.

Pictures from the computer should be made to fit the phone first, about 640x480 at most, so that they arrive in seconds. All of it stays in the emulator: no message goes to a real number.
With `--osmocom` it does not work, as packet data does not.

## Since the study

Picture messages are part of the emulator now, as recommended. New findings, on both versions unless noted:

- **Speed from the phone:** all of it now goes out with the fastest coding (CS-4), and the photo takes 8 seconds instead of 18. The phone puts its name in every block,
  not only in the first ones, and blocks with the name keep the slowest coding unless the network's grant says otherwise. The study had missed that bit of the grant.
- **A name as sender** works as with texts (03.43). Several receivers arrive as several numbers in one message (03.43).
- **Interrupted while fetching:** after a loss of coverage the phone goes on where it was (03.43). Switched off halfway, it fetches the message about
  a minute after it is on again. The server keeps it until then, also in a saved phone.
- **Audio messages** that the phone records leave it as AMR files (03.43). Videos and delivery reports are still not tried.
- **A message sent while the phone starts** waits, as texts do (03.43).
- **Tunes and sounds to the phone:** MIDI, MP3, AMR, AAC, M4A and WAV all play, alone or with a picture, when **Play** is pressed. Saved from the message, a MIDI tune
  became the ringtone and was heard at the next call (03.43).
- **The phone's own limit** is 600 KB: it took a message of 613,285 bytes, and refused one of 621,509 (03.43) and of 819,709 (both). It does not look at the size
  it is told beforehand. It fetches as much as it can hold, for five minutes, and then says "Unable to receive message. Message too large."
