# Permanent memory (PM)

Settings and tuning live in the flash area at 0x01be0000 as numbered blocks of numbered records. No public
description of the numbers was found. Everything here was seen in the 03.43 firmware, unless marked otherwise.

## Access

| Function | Arguments | Result |
|---|---|---|
| `f05177be` read | block, record, offset, size, buffer (fifth, on the stack) | 0, or 0x11 when the record does not exist |
| `f0517434` write | block, record, buffer, size | 0; 0x13 also seen, for block 309 |
| `f0594036` read with defaults | descriptor, record, offset, size, buffer | On 0x11 it takes the default from the descriptor, or fills with 0xff |

A descriptor holds a pointer to the table of defaults at +8 (pointer and size for each record), the number of records at
+0xc and the block number at +0x10.

## In flash

Records follow one another in 128 KB sectors, at 0-0x3e0000 and 0x23c0000-0x2420000 of the area; the space between holds
file systems. Blocks 1, 4, 7, 88, 120, 208, 218, 308, 309, 341 and 356, factory data by the look of them, are found only in
the second range, and all others only in the first. A sector starts with `f0 f0 03 00 ff ff ff fc 00 00 00 00` when empty (`cc` in place of `fc` once in use)
and ends with `f0 f0`. A record has a 16-byte header: state (`ff` valid, `cc` replaced), `30`, block and record as 16-bit
numbers, `ff ff`, the length, and the length plus 16; the data follows, padded to an even length. The firmware keeps
written records in memory for a while before it puts them in flash.

## Meanings

| Block | Record | Meaning | Basis |
|---|---|---|---|
| 7 | 0 | Voltage calibration: zero offset and gain, two big-endian 16-bit numbers. The firmware's own default is 0 and 13196, for 1.3196 mV a step | Loader at `f02a7264`; `pm.rs` writes the default for a new phone |
| 8 | 0, 1 | Date and time and a copy, 12 bytes: second of the day, the day as seconds from 1980-01-01, and 4 once set (2 for the default). When the two differ the time counts as lost. The time of day itself comes from AVILMA's clock | Clock code around `f01b408a`; `pm.rs` writes them for a new phone |
| 8 | 7 | Alarm time in seconds (0x1a5e0 for none) and the clock's calibration byte. When AVILMA disagrees, the phone asks for date and time | Same |
| 8 | others | Used by the clock and alarm code | Same |
| 308 | 5 | Security code, 10 bytes | A [forum post](https://www.forensicfocus.com/forums/general/nokia-bb5-physical-extraction/) names "308 - 5"; the size fits. Not confirmed |
| 182-188 | all | Seven blocks with the same layout, one per profile? | Guess from the repetition |
| 42, 116, 301 | all | Three lists with a header and equal entries | Guess from the sizes |

## Records used in a first start

From power-on to the idle screen, starting with an erased PM. "Looked for, absent" is what a dump of a real phone
might fill in: records that the firmware asks for but does not create. Callers are the direct ones; `f0594120` and
`f059406a` are inside the function with defaults.

| Block | Written at first start | Looked for, absent | First callers |
|---|---|---|---|
| 2 | 0 (440 B) |  | `f03eb584`, `f04bcf92` |
| 3 |  | 0 (2 B) | `f0594120` |
| 4 |  | 3 (10 B), 11 (16 B), 26 (132 B) | `f0594120` |
| 7 |  | 0 (4 B), 1 (24 B), 2 (2 B), 3 (6 B) | `f02a7278`, `f02a72b8` |
| 8 | 0-1 (12 B), 2-3 (128 B), 6 (4 B), 7-8 (8 B), 9 (16 B) | 4 (8 B), 5 (1 B) | `f059406a`, `f0594120` |
| 11 | 0-3 (4 B), 4 (1 B), 5 (6 B), 6 (2 B), 7-13 (1 B), 14-17 (2 B), 18 (16 B), 19-20 (32 B), 21-64 (2 B), 65 (4 B), 66 (1 B), 67-70 (4 B), 71 (16 B), 72 (4 B), 73 (2 B) | 74 (13 B) | `f052bba6`, `f052bbf2` |
| 12 | 0 (102 B) |  | `f059409a`, `f05940de` |
| 13 | 0 (1 B), 1 (2 B), 2 (1 B), 3 (2 B), 4-7 (1 B), 8 (2 B), 9-10 (1 B), 11 (48 B), 12 (4 B), 13-14 (1 B), 15 (886 B), 16 (2 B), 17-18 (1 B), 19 (8 B), 20-24 (1 B), 25 (2 B), 26-36 (1 B), 37 (4 B), 38-41 (1 B), 42-43 (4 B), 44 (1 B), 45-46 (4 B), 47 (1 B), 48 (4 B), 49-51 (1 B), 52 (2 B), 53-54 (4 B), 55-57 (1 B), 58 (2 B), 59 (1 B), 60-61 (4 B), 62 (1 B), 63-64 (4 B), 65 (1 B), 66-67 (4 B), 68-70 (1 B), 71-72 (4 B), 73 (1 B), 74 (4 B), 75-77 (2 B), 78-82 (1 B), 83 (2 B), 84 (1 B), 85-86 (4 B), 87 (2 B), 88 (1 B), 89-90 (4 B), 91 (2 B), 92 (1 B), 93-94 (4 B), 95 (2 B), 96 (1 B), 97-98 (4 B), 99 (2 B), 100 (4 B), 101 (2 B), 102 (1 B), 103-107 (4 B), 108 (2 B), 109-111 (4 B), 112 (2 B), 113-114 (4 B), 115-117 (1 B), 118-119 (4 B), 120-122 (1 B), 123 (8 B), 124-128 (1 B), 129-130 (4 B), 131-132 (1 B), 133 (2 B), 134 (1 B), 135 (2 B), 136-137 (1 B), 138-139 (4 B), 140-143 (1 B), 144 (4 B), 145 (8 B), 146-147 (4 B), 148-158 (1 B), 159-160 (2 B), 161-166 (1 B), 167 (8 B), 168 (4 B), 169-176 (1 B), 177 (4 B), 178 (2 B), 179-189 (1 B), 190 (4 B), 191 (2 B), 192 (1 B) |  | `f084531a`, `f084543a` |
| 14 |  | 0 (1 B) | `f0594120` |
| 21 |  | 0 (1 B), 1 (90 B) | `f0594120` |
| 24 |  | 0 (1 B) | `f077eb7c` |
| 26 |  | 0 (16 B), 1 (68 B) | `f0594120` |
| 41 |  | 0 (1 B) | `f0594120` |
| 42 | 0 (2 B), 1 (12 B), 2-6 (36 B), 7-14 (40 B) |  | `f07eff1a`, `f07f0086` |
| 43 |  | 0-1 (1 B) | `f0224368`, `f02247c8` |
| 44 |  | 0 (202 B), 2-3 (1 B) | `f0594120` |
| 49 |  | 1-2 (4 B) | `f0594120` |
| 50 |  |  | `f03d43d4` |
| 54 | 0 (2 B) | 1 (8 B), 2 (24 B) | `f02a17d8`, `f02a18fc` |
| 55 | 0 (72 B), 1 (2 B) | 2 (72 B) | `f059406a`, `f0594120` |
| 56 | 0-1 (4 B) |  | `f078ba62`, `f078ba86` |
| 66 | 0-1 (240 B), 2-3 (1 B), 4 (240 B), 5-8 (4 B), 9-10 (240 B), 17 (2 B), 19 (2 B), 27 (2 B), 29 (2 B), 31 (2 B), 33 (2 B), 35 (2 B), 37 (2 B), 39 (2 B), 41 (2 B), 43 (2 B), 124 (1 B) |  | `f0b4f608`, `f0b4f65a` |
| 67 | 0 (2072 B) |  | `f06a286c`, `f06a29e4` |
| 76 | 0 (536 B), 1 (514 B) |  | `f0b96e26`, `f0b96e36` |
| 88 |  | 0 | `f04598b8` |
| 92 |  | 0 (10 B) | `f0594120` |
| 96 | 0 (24 B) |  | `f059406a`, `f0594120` |
| 111 | 0 (7 B) | 1 (4 B) | `f08cd4b0`, `f08cd4ce` |
| 116 | 0 (2 B), 1 (12 B), 2-6 (36 B), 7-16 (40 B) |  | `f07eff1a`, `f07f0086` |
| 123 |  | 0-1 (3 B), 2 (4 B), 4-5 (3 B) | `f0594120` |
| 153 |  | 0-5 (68 B) | `f0594120` |
| 165 |  | 0 (16 B), 1 (8 B) | `f0594120` |
| 181 | 0 (8 B), 1 (10 B), 2 (1 B) |  | `f088bb78`, `f088c030` |
| 182 | 0-2 (1 B), 3 (8 B), 4 (1 B), 5 (8 B), 6-10 (1 B), 13 (8 B), 17 (1 B), 18-19 (8 B), 22 (8 B), 23 (1 B), 25 (1 B) |  | `f088b882`, `f088bc96` |
| 183 | 0-2 (1 B), 3 (8 B), 4 (1 B), 5 (8 B), 6-10 (1 B), 13 (8 B), 17 (1 B), 18-19 (8 B), 22 (8 B), 23 (1 B), 25 (1 B) |  | `f088bc96`, `f088bf4c` |
| 184 | 0-2 (1 B), 3 (8 B), 4 (1 B), 5 (8 B), 6-10 (1 B), 13 (8 B), 17 (1 B), 18-19 (8 B), 22 (8 B), 23 (1 B), 25 (1 B) |  | `f088bc96`, `f088bf4c` |
| 185 | 0-2 (1 B), 3 (8 B), 4 (1 B), 5 (8 B), 6-10 (1 B), 13 (8 B), 17 (1 B), 18-19 (8 B), 22 (8 B), 23 (1 B), 25 (1 B) |  | `f088bc96`, `f088bf4c` |
| 186 | 0-2 (1 B), 3 (8 B), 4 (1 B), 5 (8 B), 6-10 (1 B), 13 (8 B), 17 (1 B), 18-19 (8 B), 22 (8 B), 23 (1 B), 25 (1 B) |  | `f088bc96`, `f088bf4c` |
| 187 | 0-2 (1 B), 3 (8 B), 4 (1 B), 5 (8 B), 6-10 (1 B), 13 (8 B), 17 (1 B), 18-19 (8 B), 22 (8 B), 23 (1 B), 25 (1 B) |  | `f088bc96`, `f088bf4c` |
| 188 | 0-2 (1 B), 3 (8 B), 4 (1 B), 5 (8 B), 6-10 (1 B), 13 (8 B), 17 (1 B), 18-19 (8 B), 22 (8 B), 23 (1 B), 25 (1 B) |  | `f088bc96`, `f088bf4c` |
| 190 | 0 (355 B) |  | `f0adbfc6`, `f0adbfe2` |
| 191 | 0 (5 B) |  | `f0c8ebf2` |
| 193 | 2 (8 B), 3-4 (32 B), 9 (64 B) | 0 (218 B), 1 (8 B), 6 (32 B) | `f01bc2b2`, `f01bc318` |
| 202 | 4 (42 B) | 0-1 (1 B), 3 (1 B) | `f059406a`, `f0594120` |
| 217 |  | 0 (32 B) | `f013cac0` |
| 231 |  | 0 (16 B) | `f0594120` |
| 232 | 0 (20 B), 1 (1 B), 3-8 (1 B), 9 (4 B), 10 (1 B) |  | `f0b4b3d0`, `f0b4b3f4` |
| 238 | 1 (1 B) | 0 (78 B) | `f059406a`, `f0594120` |
| 250 | 1 (1992 B), 2 (128 B), 3 (642 B), 4 (36 B), 5 |  | `f0739d20`, `f0739dc8` |
| 299 |  | 0 (64 B) | `f0594120` |
| 301 | 0 (2 B), 1 (12 B), 2-6 (36 B), 7-16 (40 B) |  | `f07eff1a`, `f07f0086` |
| 304 | 5 (4 B) | 0-1 (4 B), 3 (4 B), 7-8 (4 B) | `f059406a`, `f0594120` |
| 308 | 0 (1 B), 1 (8192 B), 3-4 (1 B), 5 (10 B), 6-8 (1 B) |  | `f027e9c4`, `f027e9e6` |
| 309 | 0 (4 B) |  | `f02a7512`, `f02a7d2c` |
| 322 | 0 (1 B) |  | `f027eb32`, `f027eb5e` |
| 326 |  | 0 (20 B) | `f0121904` |
| 327 |  | 0 (2 B) | `f0594120` |
| 329 |  | 0 (8392 B) | `f0594120` |
| 330 |  | 0 (1 B) | `f0594120` |
| 334 |  | 0 (1 B) | `f0594120` |
| 341 | 0 (1 B) |  | `f027eb90`, `f027ebba` |
| 356 | 0 (2 B) |  | `f0277c1e`, `f0277c3c` |

To repeat this:

```bash
target/release/bb5 run firmware.zip --quiet --count 5280000000 --key select@19 --key right-soft@45.2 --calls f05177be,f0517434
```
