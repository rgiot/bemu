# MULTISYNC: which sync pulse the CPC+'s monitor locks on

When a line has several sync pulses, a monitor may leave the regular one for another. On the photos of
Shaker AT F (three pulses a line) taken on a CRTC 3 and on a CRTC 4, the picture goes about 24 characters
to the right, locks there on the second pulse, and comes back slowly afterwards. Those photos are of
other monitors than the CM14 that bemu's is measured on ([MONSYNC](../monsync/README.md)), which has at
most two pulses a line.

`multisync.cpr` is a cartridge for a 6128+, a 464+ or a GX4000. It shows seven still pictures of the same
test card; space, or the fire of the joystick, goes to the next one, and after the last comes the first.
The columns have letters, to tell how far the picture went when it slides by more than one.

| Picture | Pulses a line | Where |
|---|---|---|
| 1 | the regular one, at C0 = 46: the reference | |
| 2 | three, at C0 = 11, 22 and 46, as Shaker AT F | rows 5 to 15 |
| 3 | two, at 22 and 46: 24 usec before the regular one | rows 5 to 15 |
| 4 | two, at 11 and 46: 29 usec after the regular one | rows 5 to 15 |
| 5 | three, as picture 2 | rows 5 to 7 |
| 6 | three, as picture 2 | every line of the frame but one |
| 7 | eight, 8 usec apart, as Shaker D4 | rows 5 to 12 |

Every pulse is 4 usec. R3 is 10 in pictures 1 to 6, as in AT F, so a black block is 10 characters wide and
its pulse starts 2 usec after its left edge.

The writes to R2 are 8 usec apart and made at the same place of every line, R3 is written once a picture,
and the interrupts are off: the picture stands still. In bemu the pulses of picture 2 are those of Shaker
AT F, 88 lines of them (`examples/probe_hsync.rs`); the loop may start 2 usec earlier or 1 later without
any pulse being lost.

`bemu.png` has the seven pictures on bemu's CM14, `acedl.png` in ACE-DL, left to right then down. The black
blocks are at the same places in both; ACE-DL does not bend these pictures.

A real CM14 is still to be captured.

`make_cartridge.py` builds the cartridge from `multisync.asm` (with bndbuild's basm); `multisync.csl` runs
it in bemu and takes the seven pictures.
