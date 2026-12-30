# MULTISYNC: which sync pulse the CPC+'s monitor locks on

When a line has several sync pulses, a monitor may leave the regular one for another. On the photos of
Shaker AT F (three pulses a line) taken on a CRTC 3 and on a CRTC 4, the picture goes about 24 characters
to the right, locks there on the second pulse, and comes back slowly afterwards. Those photos are of
other monitors than the CM14 that bemu's is measured on ([MONSYNC](../monsync/README.md), which has at
most two pulses a line). This cartridge asks it to that CM14: it does the same.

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

## A real CM14

Captured on a 6128+ ([issue 421](https://github.com/rgiot/bemu/issues/421): short videos taken by hand).
`measure.py` lays every frame on the flat card and finds where each line is: `real.csv`, in pixels of mode 2,
`+` to the right. From one frame to the next a line's place changes by 0.2 to 0.4 pixel, and by 3 in picture
2, where few rows are in their place to lay it. `real.jpg` has the pictures so laid, and picture 6 as it was
filmed.

| Picture | The real CM14 |
|---|---|
| 2 | leaves its place at once, 7 then 8 pixels a line, and is locked after 57 lines, 392 to the right: 24 characters and a half. It comes back after the last of these lines, 5 then 6.5 a line |
| 3 | to the right, 20 in 6 lines, then slides on to 100 |
| 4 | 20 to the left, and stays there |
| 5 | to the right as picture 2, 164 in 26 lines, then at once back, 5 then 6 a line, and in its place 30 lines later |
| 6 | locked on the pulse at C0 = 22 from the top to the bottom, from the first frame on |
| 7 | to the right, 19 in 10 lines, then slides on to 41 |

With MONSYNC's pictures these say how the monitor works. **Every sync pulse pulls the picture by about 6
pixels a line, however far it is**: to the left if it comes in the first 29 usec of the line as it is drawn,
to the right after. The pulls add up, through a slow filter, and the line oscillator runs a little fast by
itself. So one pulse brings the picture to its place. A second one draws even with it, or nearly: the
picture stays aside or slides. Two that pull to the right win over the line's own, and the picture goes on
until it has one of them for its own.

The CM14's diagram, in the Plus service manual, says the same. The LA7800 compares each sync pulse with a
wave made from the monitor's own flyback, which is one side of the line or the other. Its filter is drawn
too: 0.01 uF, which follows the pull in one or two lines, and 1 uF with 8.2K and 56K, which keeps some of it
over hundreds of lines. Left free, a fit to the captures finds nearly the same filter. bemu's CM14
(`crates/bemu-core/src/monitor/cm14.rs`) takes the filter from the diagram, and the strength of the pull, the
place where it changes side and the free run from the captures: the diagram does not have those. Its lines
are within 2 pixels (RMS) of the real ones on the pictures of both cartridges, 3 on picture 5
(`tests/monsync.rs`): on all the lines for pictures 2 and 5, and for the others but those where the picture
starts to move or comes back.

Not measured: shorter pulses, and more than 88 lines (64 without any pulse).

`bemu.png` has the seven pictures on bemu's CM14, `acedl.png` in ACE-DL, left to right then down. The black
blocks are at the same places in both; ACE-DL does not bend these pictures.

`make_cartridge.py` builds the cartridge from `multisync.asm` (with bndbuild's basm); `multisync.csl` runs
it in bemu and takes the seven pictures.
