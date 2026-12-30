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

## The real monitors

Captured on a 6128 with a CRTC 0 ([issue 433](https://github.com/rgiot/bemu/issues/433)): short videos of a CTM
(pictures 1 to 6, and the black of picture 6 close up) and of a GT65 (1 to 6). `measure.py` lays every
frame on the flat card and finds where each line is: `real.csv`, in pixels of mode 2 (1/16 usec), `+` to the
right, to 0.1 or 0.5 pixel from one frame to the next. `real.jpg` has the pictures so laid: the CTM's 2, 3, 4
and 5, then the GT65's.

| Picture | CTM | GT65 |
|---|---|---|
| 2 | 22 pixels to the right: half way after 3 lines, there after 8. Back as fast, and 1.5 past its place | 9 to the right: half way after 3 lines, there after 15, and it stays there |
| 3 | the same. One line without the pulse: 6 pixels back, 3 lines later; two: 13; four: 19; eight: in its place, or nearly | 9 to the right. The lines without the pulse bring it back by 1.5, 2.5, 5 and 8 |
| 4 | 21 to the right | 33 to the right, slowly: 9 after 5 lines, 20 after 25, 30 after 60, still going after 88 |
| 5 | 14 to 16 to the right | 3 to the right at first, then 1; 2.7 to the left when the pulses stop |
| 6 | no band: see below | |

**The CTM** is pulled as much by a pulse 16 usec ahead as by one 24 ahead. In picture 5 the first pulse, 29 usec
after the line's own, pulls the other way.

**The GT65** is pulled by where the pulse is in the line. Its diagram says so (6128 service manual): two diodes look at
a sawtooth made from the monitor's own flyback, high near the line's sync, nothing in the middle of the
line and turned over past it. With that law alone the fit puts the middle 33 usec ahead, where half a line is 32. So a
screen that bends a CTM may stand straight on a GT65, when its other pulse is near the middle or when
two of them undo each other (nearly so in picture 5), and another may bend more.

**Two demos on the same GT65** (issue 433 too). Madness, whose lines on a CRTC 0 have two more pulses of 3 usec, 12 and
44 usec ahead, bends slowly to the right: its two black blocks end 14 and 17 pixels from where they start, after 64 lines, more than
half of it in the first 20 (one photo taken by hand, so to 2 or 3 pixels). bemu's end at 17, and are never more than 3
from the photo's. The first part of S&KOH, 285 lines
of the frame without any sync, stands straight, so bemu's GT65 does not slide without a sync as its CTM does (measured
on photos of Shaker D8).

**The blacks.** On the GT65 the sync alone is black. Picture 6, filmed with the brightness up, has the green at 62 of 255
in the sync's band, at 153 and 139 in the blanking on its two sides, and at 128 to 151 in the black ink
around: the blanking is a black ink, and only the pulse is darker. On the CTM, picture 6 was filmed with the text
glaring on the black: no band can be seen, from the blanking to the sync or from there to the ink, only a very
faint light line about where the pulse ends. bemu draws the sync at 0 there all the same, to tell it from a black
ink.

bemu's CTM and GT65 (`crates/bemu-core/src/monitor.rs` and `monitor/gt65.rs`) are fitted on `real.csv`: 0.6 to 0.9
pixel off (RMS) on the CTM, 0.5 to 0.8 on the GT65. Picture 2 of the GT65 was filmed after the
fit, and checks it: 9 pixels on both, bemu's rising some 2 pixels late in the first ten lines. Still to be captured:
pulses of another width alone, and pulses elsewhere in the line.

**A Trinitron**, if somebody has one: bemu's is worked out from a diagram (`monitor/trinitron.rs`), and these pictures
would check it. It expects pictures 2 and 4 to go the same way, some 30 to 40 pixels to the right, and picture 5
to stay straight.

`farsync.asm` is assembled with cpclib's basm (`bndbuild --direct basm -- farsync.asm`), which writes `farsync.dsk`;
`farsync.csl` runs it in bemu and takes the six pictures: `bemu.png`, left to right then down.
