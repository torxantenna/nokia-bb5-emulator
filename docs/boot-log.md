# From power-on to the idle screen

03.43 with an erased PM and no SIM card. Times are the phone's own, in seconds.

| Time | What happens |
|---|---|
| 0 | Starts at NOLO (flash 0x40700) with the power key held for 1 s. NOLO reports over XTI: "CBUS initialised", "Betty : v2.1", "DDR 32 MB configured", "NOR Flash 0 detected (Mfr: 00EC, Dev: 220C-0000-0000, Rev: 0000)", "Sub-TOC 1 OK", "HW configuration in SDRAM" |
| about 1-3 | Main program: page tables, kernel, DSP greeting, formatting of the PM area, first records |
| by 16 | "Start up phone without Smart Chip?" OK continues, the right soft key switches off |
| 19-45 | After OK: startup animation, then "Date and time settings". Exit keeps 9:00 on 01/01/2007 |
| 46 | "Default time and date set", then the idle screen |

A later start of the same phone asks only about the Smart Chip and goes straight to the idle screen.

`crates/bb5-core/tests/firmware/boot.rs` repeats this.
