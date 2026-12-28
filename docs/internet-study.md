# The phone's internet: what the study found

The question was whether the emulated phone could go online with its own software, what our made-up network would have to offer, and what the phone
could open. Temporary code answered it, kept out of the emulator.

## Since the study

The first two steps of the recommendation are built: packet data in `gsm/packet/`; TCP, HTTP, the start page and files in `net/`; and the gateway to real sites in
`crates/bb5-gateway`. Learned while building it, with both firmware versions:

- Forms work, sent in the address (`GET`) or on their own (`POST`), and so does the address box of our start page.
- **Speed:** about 2 KB a second at CS-4 in one slot, which is most of what the slot carries. From key press to page: about 15 seconds for 20 KB. Of a page of 50 KB
  the phone has all after 30 seconds, and then needs 10 or more to lay it out. 100 KB took about two minutes. Pages for the phone should stay under 20 to 30 KB.
- The phone cannot send while it receives, so its TCP confirmations come every few seconds in bundles. The network may have 16 KB on the way, and must not repeat anything too soon.
- During a download the phone does not hear pages for calls and texts; it takes them when a transfer ends. For a call it asks to suspend packet data
  (06 34), and updates its area afterwards. A download then goes on, also after coverage was lost for ten seconds, or after the phone was saved and loaded.
- The phone's browser does not show a page that comes with an error code; it says "No server access" instead. So what went wrong is told to it in pages without one.
- The phone's first message in a frame can be empty. It says only that the phone is there.

**Real websites** followed, on the desktop. What that taught:

- **How readable are modern pages?** Articles, documentation, lists and searches read well: Wikipedia, PyPI, docs.rs, the Rust book and the RFC Editor were
  tried on the phone. One rule set serves all sites. The main part comes first, and rows of short links go to the end. Sites that need scripts stay empty.
- **Size.** Parts of 8 KB open in 5 to 8 seconds of the phone's time, plus about a second for each 2 KB of pictures.
- **A site's error page** is handed over as a good one, with a line on top, as the phone would not show it otherwise.
- **Opening a connection twice.** The phone asks again after 3 seconds, and the network has to repeat its first answer exactly. Otherwise the page comes half a minute later.
- **Java programs** go online after the phone's question "Allow network access?". A small one fetched example.com and got it byte for byte.
- `CONNECT`, which an address with `https://` begins with, is refused. We forge no certificates.

## Results

**It works.** The phone's own browser opened a page of ours with pictures, styles, a table and a small script, and also today's
[example.com](http://example.com), fetched by the test's gateway. Everything on the phone's side is its own software, unchanged.

| Tried | Firmware 03.43 | Firmware 03.31 |
|---|---|---|
| Attach to packet data; the "G" appears next to the bars | Works | Works |
| Data connection to `wap.cingular`, with the user name built into the firmware | Works | Works |
| Look up a name, connect, ask for a page and show it | Works | Works |
| GIF, PNG and JPEG pictures, over three connections at once | Works | Works |
| A real page from the internet | Works | Not tried |
| Connect to a secure page (`https`) | Offers only TLS 1.0, see below | Not tried |
| Typing an address, forms, large pages, Java programs, picture messages, email, instant messages | Not tried | Not tried |

## The phone's side

The worry was that the packet software sits in the DSP's program, which we do not run. It does not. **The main program does all of it**: cutting data into
radio blocks and repeating lost ones (RLC and MAC), LLC, SNDCP, attaching, the data connection, IP, TCP, HTTP and TLS. The DSP is asked only to
carry finished blocks, as with calls and texts.

## The network's side

The study's network was 450 lines, good for one phone and no mistakes. A proper one needs:

1. **The cell says that it has packet data**, and grants a packet channel.
2. **Radio blocks in both directions**, with confirmation and repetition. The hardest part: windows, several frames in one transfer, lost blocks.
3. **Attach, detach, area update, data connection**: about ten messages.
4. **IP and TCP**: the network has to be the other end of the phone's connections.
5. **A gateway for pages.** The phone never contacts a site itself. It sends every request in plain HTTP to its operator's gateway,
   `wireless.cingular.com` port 80, with the whole address: `GET http://example.com/ HTTP/1.1`. So we only have to be that gateway.

## What it could open

**Secure sites are the obstacle.** For `https` the phone asks the gateway for a tunnel and offers TLS 1.0 with RC4, 3DES or AES-CBC and RSA keys, and does not name the
site it wants. TLS 1.0 [has been retired since 2021](https://www.rfc-editor.org/rfc/rfc8996), so most sites will refuse. The way round is in the
gateway: fetch the page securely ourselves, hand it to the phone as plain HTTP, and write its `https` links as `http`. Everything the user types would then be readable to the gateway, which is this computer, so passwords do not belong there.

**Most pages are too much for the phone.** It understands WML, XHTML Mobile, simple HTML and styles, and a little JavaScript. Large modern pages need
to be cut down to text, links and small pictures, or stay unreadable. How well that goes was not tried: this container may reach few sites.

| | Desktop | Browser version |
|---|---|---|
| Pages of our own (a start page in place of Cingular's, which is gone) | Yes | Yes |
| Files of yours, as a little web site | Yes | Yes |
| Sites on the internet | Yes, through the gateway | Hardly: a web page may only read sites that allow it. It would need a helper program or server |

The old shops, ringtones and the operator's pages no longer exist, and we would not imitate them.

## Recommendation

Worth building, in this order. Each step is useful by itself.

1. **Packet data and pages of our own**, in the core, for the desktop and the browser version. Large; the risky part is what this study did.
2. **The gateway to the internet on the desktop**, off until you switch it on, as the phone would then really go online. Medium. Simplifying modern pages is
   open-ended, so start with text, links and pictures.
3. **Java programs that use the internet, and picture messages** between the phone and the computer. Studied [since then](picture-messages-study.md). Picture messages went through the operator's server
   (`mmsc.cingular.com`), whose place the network would take.

What is real: the phone and all its software. What is ours: the cell, the network and the gateway, as with calls and texts.

## Messages between the phone and the DSP

These add to the ones in the [radio study](radio-study.md). Frames are three bytes. Slots in both directions are relative to the phone's own: 0.

**Data blocks**, Phonet resource 0xfd

| Message | Contents |
|---|---|
| DSP, 0x81 to object 0x25: a block is wanted | Count (low 4 bits; bit 6 for EGPRS), frame, 0, slot. Once per block period, 12 in 52 frames. |
| Phone, 0x01: the block | 0, coding (0x91 to 0x94 for CS-1 to CS-4), then 23, 33, 39 or 53 bytes |
| DSP, 0x82 to object 0x25: a transfer to the phone begins | Byte 7 the slot. **Without it the phone keeps the blocks and never answers** |
| DSP, 0x80 to object 0x25: a block received | Coding, 0, flags (from the firmware's code: bit 0 unreadable, bits 1 to 3 slot), frame, 4 more bytes, then the block |
| Phone, 0x02 to 0x05 | Settings and reset. Not needed |

**Control blocks** go over resource 0xf0 like all others, as kind 0x91 in 0x80 and 0x1b, 23 bytes. In 0x80 the byte before the frame is the slot times two: **0**, as with
the channel's number the phone finds the block to be another's and drops it. A tune request with kind 0x91 means a packet channel.

**The cell.** SI3 and SI4 announce SI13 in their rest octets, and SI13 is sent in round 4 of 0 to 7. The phone asks with 01111xxx and takes a one-phase grant: dynamic
allocation, CS-1, one slot.

**Learned on the way**

- The network has to choose the quality of service (`1b 92 1f` works). Echoing the phone's request gets "invalid mandatory information", as zeros mean "as subscribed".
- An assignment sent in the moment the phone leaves the channel is missed. Repeat it, and give way when the phone asks for the uplink meanwhile.
- One LLC frame takes at most 500 bytes, so TCP segments of 432 bytes go through whole.
- A saved phone keeps its LLC counters, so the network's have to be saved with it.
- The first page took about 9 seconds from the key press, of the phone's time, at one slot with a transfer for each packet.
