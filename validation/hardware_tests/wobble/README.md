# WOBBLE: how far a monitor moves alternate lines when the HSYNC wobbles

In the middle of the screen R2 is 45 on one line and 47 on the next (46 elsewhere), so the HSYNC comes
1 µs early, then 1 µs late. A monitor averages the two, but not completely: alternate lines end up a
little apart. The second part of Onescreen Colonies #2 smooths its diagonal bars that way.

`RUN"WOBBLE"`: from `wobble.dsk`, or `WOBBLE.BIN` alone (AMSDOS header, loaded by the firmware) from a
mass storage. Written for any CRTC; run on a CRTC 0.

- **Upper combs**, steady HSYNC: comb 0 is straight.
- **Lower combs**, wobbling HSYNC: the straight one gives the movement, in mode 2 pixels.
- **Bars**: those of the demo, 4 pixels to the right every other line. They look smooth at 2.
- **SPACE** turns the wobble on and off.

| | straight comb |
|---|---|
| real CTM 644, CRTC 0 (`real_ctm.jpg`) | **2** |
| real GT65, CRTC 0 (`real_gt65.jpg`) | **0** by eye; 0 and 1 are equally straight on the photo, so about half a pixel |
| ACE-DL, CRTC 0 (`ace.png`) | 2 |
| bemu (`bemu.png`) | 2 on the CTM and the raw picture, 0 on the GT65 |

`measure.py` reads the photos: how jagged each lower comb is, 0 when straight.

| comb | -1 | 0 | 1 | 2 | 3 |
|---|---|---|---|---|---|
| CTM 644 | 0.56 | 0.26 | 0.12 | **0.02** | 0.18 |
| GT65 | 0.35 | 0.12 | 0.11 | 0.33 | 0.81 |

**Shaker D7 says 1, not 2.** Its test A3 sends the same syncs (1 µs early, 1 µs late, 4 µs wide, 100 lines in a
row; `examples/probe_hsync.rs`), but on the photos of a real screen (CRTC 0, 1 and 2) the step is 0.8, 0.7 and 0.9
pixel for R2 moved by 2, 3 and 4 characters, about 0.3 for 1 (`d7_step.py`). AMSpiriT Lite draws 1 there and
ACE-DL 1, 2, 2 and 4. Likeness of bemu's D7 to these photos: 0.473 without a step, 0.588 with 1, 0.525 with 2. The
other set, or its much brighter picture, may be why: D7 on the CTM of `real_ctm.jpg` would tell. bemu has the
2 measured here.

It is not a trick of the CRTC 1: the demo writes R2=50 and 52 in turn, each after the line's HSYNC has begun
(no R2.JIT), and these photos are of a CRTC 0. The direction: the picture is to the left on the line that follows the
early sync. With the step, 40 of the 2248 screens of the whole Shaker change, D7's on each CRTC, and no other.

Source: `wobble.asm`, for basm; `wobble.csl` plays it.
