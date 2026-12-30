# MONSYNC: how the CPC+'s monitor takes the line syncs

A monitor gets one sync pulse a line. When a program sends two, or none for a while, the picture
bends, and how much is the monitor's own business. bemu's CTM 644 follows photographs of a real one,
its CM14 (`--display cm14`), the colour monitor of the Plus range, the captures below.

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

## A real CM14

Captured on a 6128+ ([issue 414](https://github.com/rgiot/bemu/issues/414): nine short videos and a
photograph, taken by hand). `measure.py` lays every frame on the flat card and finds where each line
is: `real.csv`, in pixels of mode 2, `+` to the right. From one frame to the next a line's place changes
by less than 0.1 pixel. `real.jpg` has the ten pictures so laid.

| Picture | The real CM14 | bemu's CTM 644 |
|---|---|---|
| 2 | straight | leans 43 to the left |
| 3, 4 | 24 and 22 to the left, and stays there | 20 to the left, and creeps on to 53 |
| 5 | 19 to the left | 14 to the left |
| 6 | to the **right**, 19 after 14 lines, then faster and faster: 75 | 7 to the left |
| 7, 8 | 18 to the right in 5 lines, then slides on to 68 and 84 | 23 to the right, and stays there |
| 9, 10 | slides to the **right**: 12 after 16 lines, 58 after 64 | to the left: 4, then 12 |

Its line oscillator runs a little fast when nothing holds it, and a second pulse ahead of the line sync
lets it go. What makes it do so was found with a second cartridge, [MULTISYNC](../multisync/README.md):
every pulse pulls the picture alike, and to which side depends on where in the line it comes. bemu's CM14 has
that one law (`crates/bemu-core/src/monitor/cm14.rs`): its lines are within 1.4 pixel (RMS) of the real ones,
1.9 for picture 3, of which there is only the photograph (`tests/monsync.rs`). Not measured: shorter pulses.

These are places within a picture. Where the whole of picture 2 is can only be told from the edges of the
glass: about 9 pixels to the right of the others on the capture, 16 on bemu's CM14. One capture taken by
hand is too little to settle it, so bemu is left as it is there.

`bemu.png` has the ten pictures on bemu's CM14, `ctm644.png` on its CTM 644 and `acedl.png` in ACE-DL,
left to right then down. The second pulses (the black blocks) are at the same places in all.

`make_cartridge.py` builds the cartridge from `monsync.asm` (with bndbuild's basm); `monsync.csl` runs
it in bemu and takes the ten pictures.
