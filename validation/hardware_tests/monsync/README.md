# MONSYNC: how the CPC+'s monitor takes the line syncs

A monitor gets one sync pulse a line. When a program sends two, or none for a while, the picture
bends, and how much is the monitor's own business. bemu's CTM 644 follows photographs of a real one.
Nothing tells how the CM14, the colour monitor of the Plus range, does: the Shaker site's
photographs of a CPC+ lean less (Shaker D1), but the tube they show is not a CM14's by its outline.

`monsync.cpr` is a cartridge for a 6128+, a 464+ or a GX4000. It shows ten still pictures of the
same test card; space, or the fire of the joystick, goes to the next one, and after the last comes
the first.

| Picture | The syncs | Shaker's |
|---|---|---|
| 1 | one pulse of 4 usec on each line: the reference | D1 |
| 2 | two pulses of 2 usec, 5 usec apart, on every line of the frame | D1 |
| 3 to 6 | a second pulse of 4 usec on rows 8 to 15, 7, 19, 29 and 30 usec after the line's | D3 A |
| 7, 8 | the same, 13 and 7 usec before the line's | D3 A |
| 9, 10 | no pulse at all for 16 lines, for 64 lines | D8 |

The writes are 6 usec apart and made at the same place of every line, R3 is written once a picture,
and the interrupts are off: the picture stands still. The pulses of picture 2 are those of Shaker
D1 to the tick in bemu (`examples/probe_hsync.rs`).

`bemu.png` and `acedl.png` are the ten pictures in bemu (its CTM 644) and in ACE-DL, left to right
then down. The second pulses (the black blocks) are at the same places in both, the bends are not.

`make_cartridge.py` builds the cartridge from `monsync.asm` (with bndbuild's basm); `monsync.csl` runs
it in bemu and takes the ten pictures.
