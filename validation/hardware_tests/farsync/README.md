# FARSYNC: a second sync long before the line's own, and three sorts of black

A disc for a 464, 664 or 6128 with any CRTC and any monitor, wanted first on a colour one (CTM 640 or 644).
`RUN"FARSYNC` shows six still pictures of the same test card; space, or the fire of the joystick, goes to the
next one, and after the last comes the first.

| Picture | Pulses a line | Where |
|---|---|---|
| 1 | the regular one, at C0 = 46: the reference | |
| 2 | two, at 22 and 46: 24 usec before the regular one | rows 5 to 15 |
| 3 | the same, but 1, 2, 4 then 8 lines in a row do not have the second one | rows 5 to 20; the lines without it begin at rows 8, 11, 14 and 17 |
| 4 | two, at 30 and 46: 16 usec before | rows 5 to 15 |
| 5 | three, at 11, 22 and 46, as Shaker AT F | rows 5 to 15 |
| 6 | as picture 2, white on black, with an HSYNC of 14 usec | rows 5 to 15 |

Every pulse is 4 usec. R3 is 10 in pictures 1 to 5, so a black block is 10 characters wide and its pulse starts
2 usec after its left edge. In picture 6 R3 is 14: from left to right the block is 2 usec blanked by the Gate
Array, 4 of sync, 8 blanked, between black inks.

The program is [MULTISYNC](../multisync/README.md)'s: the writes to R2 are at the same place of every line and the
interrupts are off, so the picture stands still. In bemu the pulses are where the table says on the CRTC 0, 1, 2
and 4 (`examples/probe_hsync.rs`): in picture 3, 24 lines with the second pulse, 1 without, 23, 2, 22, 4, 20, 8, 24.

## What it is for

- **Pictures 2, 4 and 5**: how far a CTM 644 goes with a pulse 24 and 16 usec ahead. Only Shaker AT F and D3 have
  photographs of one so far ahead.
- **Picture 3**: what the picture does on the lines that miss the pulse. No photograph shows it. bemu has it come back
  and go again through the filter of the monitor's diagram; AMSpiriT Lite does not move at all for one line, and
  goes a little further after each longer gap.
- **Picture 6**: whether a sync is darker than the blanking and than a black ink on the glass. bemu draws the sync at 0
  and the two others at the same dark grey.

`farsync.asm` is assembled with cpclib's basm (`bndbuild --direct basm -- farsync.asm`), which writes `farsync.dsk`;
`farsync.csl` runs it in bemu and takes the six pictures: `bemu.png`, left to right then down.
