# Email: what the study found

The question was whether the emulated phone could send and receive email with its own software, and what our made-up network would have to add.
Temporary code answered it, kept out of the emulator.

## Results

The phone has three programs for email. Two are closed to us, and the third works.

| Way | Result |
|---|---|
| **Mobile Email**, in the Messaging menu: a Java program that talks to Cingular's own mail servers | Does not open, on both versions: "Application not found". It is signed with the Cingular certificates that we lack, like the [games](MISSING.md#java-games-and-apps). We leave that check alone |
| **Email accounts** with IMAP, POP and SMTP, built into the main program | Switched off in this AT&T model. Sent the settings as an operator would (OMA client provisioning), the phone lists "E-mail", but after Save it says "Saved settings not supported by phone", on both versions. The same kind of message with settings for the browser or picture messages is accepted (03.43) |
| **Email in the message editor**, by text message or picture message | **Works in both directions, with the phone's own software unchanged** |

What was tried of the third way:

| Tried | 03.43 | 03.31 |
|---|---|---|
| Receive: the phone shows the address as sender, and the words | Works | Works |
| Reply: address and "RE: Holiday plans" are filled in by the phone | Works | Works |
| Write from a `mailto:` link in the browser, which fills in address and subject | Works | Works |
| The number of the email centre comes from the SIM card, so nothing has to be set up | Works | Works |
| Type an address by hand: hold # for letters; press 1 twice, or * and choose, for @ | Letters and @ can be entered; not sent this way | Not tried |
| Receive 49 short lines, about 1300 characters, in several text messages | Works | Not tried |
| A photo from the phone's camera to an address | Works, as a picture message | Not tried |
| A picture from an address; 6 KB of words with a subject and an address of 29 characters, as a picture message | Works | Not tried |
| Email addresses in contacts, several receivers, long email from the phone, letters beyond the network's own alphabet | Not tried | Not tried |

## How it goes

GSM has email by text message (3GPP TS 23.040, "Internet electronic mail"). An operator's centre turned such texts into email and back.

- **From the phone:** a text to the centre's number with protocol number 0x32 and the words `anna@example.com (RE: Holiday plans)Hello`.
- **To the phone:** a text from any number with the same protocol number and the words `anna@example.com(Holiday plans)Hello`. The phone takes it apart by itself.
- **The centre's number:** a second record in the SIM card's file for message settings (EF_SMSP), with the number and protocol 0x32. Without it the phone asks for
  a number the first time: "No e-mail center number defined. Define one now?"
- **With a picture or tune** the phone sends a picture message to the address instead, over the server that we have. The subject is a field of that message.

## What is not real

The phone's part would be real. The centre, and everyone with an email address, would be ours, as with texts. No email would leave the emulator.
How AT&T's centre worked, and whether it offered one at all, was not looked into.

## What building it would take

1. **Core:** protocol number 0x32 in both directions, address and subject taken from the words and put into them, the subject in picture messages, and the record on the SIM card,
   also on cards that exist already. Short email goes as a text; with files, or when it is too long for one, as a picture message.
2. **Browser version and desktop:** a subject next to the words, and addresses wherever a number can be given.
3. **Tests** with both versions, and the documents.

That is small work with low risk, as the parts exist.

## Since the study

Email is part of the emulator now, as described above. New findings, on both versions unless noted:

- **Typed by hand:** an address in place of a number works. As soon as it has an @, the editor shows a field for a subject. Email without words leaves too.
- **Several receivers**, and numbers mixed with addresses, work: the phone sends each its own message (03.43).
- **Contacts:** Options, Use detail, E-mail address, Save puts a sender's address in a new contact. Add recipient, Contacts then offers it (03.43).
- **Long email to the phone** of 10,000 characters arrives as a picture message without a picture, and can be scrolled (03.43). From the phone, 340 characters went as three texts (03.43).
- **Letters:** Greek and Cyrillic arrive (03.43). From the phone, only letters of the network's own alphabet were tried, such as ù and å.
- **Subjects** end at the first ")", whatever follows (03.43). Words that begin with "(" would be taken for a subject, so the centre then sends an empty one.
- **Cards and phones from before** answer email without asking for a number, once the card has its new record and the phone has started again.
- **While the phone fetches a message** it keeps its own texts and email back, and sends them afterwards (03.43).
- **A photo to an address** leaves as a picture message.
- **A `mailto:` link** with three receivers, brackets and ß did nothing (03.43). Which of these it was, was not examined.
