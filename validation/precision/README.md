# The screens of Shaker that need the Gate Array's ticks

At the precision of a NOP (`--precision nop`) a few screens do not have the picture of the ticks
(`ga`); `auto` owes it to all of them. In Shaker 27, modules A to E on the CRTCs 0 to 4 (25
scripts, 377,000 frames compared on 25 December 2026; the figures below on the 26th), two tests have some:

- **AR**, "Gfx mode update according to the HSYNC delay" (module A): a mode taken where an HSYNC
  of 2 usec ends, inside the display;
- **BI**, "R3 JIT" (module B): the same, by an R3 written while the HSYNC lasts.

Each has a script a CRTC here, which plays that test alone. `cargo test --test it precision_scripts::
shaker -- --include-ignored` compares `auto` with `ga` on all their frames.

| Screen | CRTC | Pixels of a frame that differ at `nop` | Lines | Frames |
|---|---|---|---|---|
| AR A1, B1, C1 | 0, 1, 2 | 480 | 40 | all |
| AR B1, C1 | 3 | 1080 | 40 | all |
| AR B1, C1 | 4 | 560 | 40 | all |
| BI B, C | 0, 1, 2 | 14 | 7 | 2, as the screen comes and goes |
| BI F, G | 0, 1, 2 | 18 | 7 | the same |
| BI B, C, F, G | 3, 4 | 45, 19 | 7 | the same |

AR A2, B2 and C2 differ too in the 2 to 4 frames that still show the screen before them, or
already the one after. Nothing differs in the modules C, D and E.

To make the list again, with a picture of each screen (`ga`, `nop`, and the pixels that differ):

    cargo run --release --example shadow -- validation/precision/ar_crtc0.csl --screens /tmp/ar

## Is `ga` right on them?

`auto` is only as right as `ga`. Against the [photos of real machines](https://shaker.logonsystem.eu/tests)
of Shaker's site, the strip between the black of the HSYNC and the pink bar of AR:

| CRTC | Screen | Photo | `ga` and `auto` | `nop` |
|---|---|---|---|---|
| 0 | A1 | blue | 1 pixel of yellow, 4 of blue: as the photo | 4 of yellow |
| 1 | A1 | blue, as wide as on a CRTC 0 | 4 of blue: as the photo | 3 of yellow |
| 2 | A1 | blue | 1 of yellow, 4 of blue: as the photo | 4 of yellow |
| 3 | B1 | violet then blue, and a dotted column on the right of the black | 1 of yellow, 1 of pink, 3 of magenta, 4 of blue, and the dotted column | 1 of yellow |

On a CRTC 3 the dotted column is AMSpiriT's to the pixel. The strip has its width, but not all its
colours: AMSpiriT has 1 pixel of yellow, 2 of magenta and 6 of blue. Open.

The pixel of yellow is the old mode's: the Compendium (9.3.4.3) and AMSpiriT have it too.

On BI, the letter whose start the black of the HSYNC hides tells when the mode was taken. On the CRTCs
0, 1 and 2 it is AMSpiriT's in C, D, G and H; on the CRTCs 3 and 4 two columns by the black differ, and
three to four faint ones (its images are compressed). In D and H the HSYNC lasts 3 usec and that letter
is wholly in the new mode, as on the photo of a real CRTC 0: the Gate Array has the mode from the
start of the HSYNC's third microsecond, not from its end (`GaKind::MODE_TICKS`).

The black follows the CRTC's pin, so its edges are not the same with the CRTCs 0, 1 and 2. Its width
in pixels of mode 2, on the photos (an edge is averaged over a hundred rows, and scaled by the width
of the display on them, which leaves up to 2 % of error):

| Screen | CRTC | Photo | `ga` and `auto` |
|---|---|---|---|
| AY F, G, H | 0 | 81.2, 97.3, 113.8 | 80, 96, 112 |
| AY F, G, H | 1 | 80.7, 96.8, 112.5 | 80, 96, 112 |
| AY F, G, H | 2 | 81.3, 97.2, 113.4 | 81, 97, 113 |
| AY A | 1 | 67.3 (AMSpiriT: 64) | 67 |
| BI F, G, H | 0 | 16.6, 32.8, 49.1 | 16, 32, 48 |
| BI F, G, H | 1 | 16.4, 32.1, 48.3 | 16, 32, 48 |
| BI F, G, H | 2 | 18.4, 34.2, 50.2 | 17, 33, 49 |
| BI B, C, D | 0 | 20.3, 36.9, 53.8 | 20, 36, 52 |
| BI B, C, D | 1 | 19.9, 35.7, 51.6 | 19, 35, 51 |
| BI B, C, D | 2 | 22.5, 36.8, 54.3 | 21, 37, 53 |

AMSpiriT does not move the picture as a real monitor does where an HSYNC falls inside the display (AT,
AY, D4): the place of a whole zone is to be compared with the photos, not with it.

What the monitor is given is another matter than its picture: at `nop` and `auto` it sweeps the lines
of `ga`, each started on the same tick by the same sync, with the same pull (`shadow` and
`precision_scripts` compare them).
