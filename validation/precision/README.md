# The screens of Shaker that need the Gate Array's ticks

At the precision of a NOP (`--precision nop`) a few screens do not have the picture of the ticks
(`ga`); `auto` owes it to all of them. In Shaker 27, modules A to E on the CRTCs 0 to 4 (25
scripts, 377,000 frames compared on 25 December 2026; the figures below on the 26th), two tests have some:

- **AR**, "Gfx mode update according to the HSYNC delay" (module A): a mode taken where an HSYNC
  of 2 usec ends, inside the display;
- **BI**, "R3 JIT" (module B): the same, by an R3 written while the HSYNC lasts.

Each has a script a CRTC here, which plays that test alone. `cargo test --test precision_scripts
shaker -- --include-ignored` compares `auto` with `ga` on all their frames.

| Screen | CRTC | Pixels of a frame that differ at `nop` | Lines | Frames |
|---|---|---|---|---|
| AR A1, B1, C1 | 0, 1 | 520 | 40 | all |
| AR A1, B1, C1 | 2 | 440 | 40 | all |
| AR B1, C1 | 3 | 1080 | 40 | all |
| AR B1, C1 | 4 | 560 | 40 | all |
| BI B, C | 0, 1 | 49 to 54 | 7 | 2, as the screen comes and goes |
| BI B, C | 2 | 7 | 7 | the same |
| BI B, F | 3, 4 | 45, 19 | 7 | the same |
| BI C, D, G, H | 3, 4 | 89, 20 | 7 | 2 to 4, the same |
| BI F, G, H | 0, 1, 2 | 9 to 18 | 7 | 2 to 4, the same |

AR A2, B2 and C2 differ too in the 2 to 4 frames that still show the screen before them, or
already the one after. Nothing differs in the modules C, D and E.

To make the list again, with a picture of each screen (`ga`, `nop`, and the pixels that differ):

    cargo run --release --example shadow -- validation/precision/ar_crtc0.csl --screens /tmp/ar

## Is `ga` right on them?

`auto` is only as right as `ga`. Against the [photos of real machines](https://shaker.logonsystem.eu/tests)
of Shaker's site, the strip between the black of the HSYNC and the pink bar of AR:

| CRTC | Screen | Photo | `ga` and `auto` | `nop` |
|---|---|---|---|---|
| 0 | A1 | blue | 4 pixels of blue: as the photo | 1 of blue, 2 of yellow |
| 1 | A1 | blue, as wide as on a CRTC 0 | 4 of blue: as the photo | 3 of yellow |
| 2 | A1 | blue | 4 of blue: as the photo | 3 of blue |
| 3 | B1 | violet then blue, and a dotted column on the right of the black | 1 of yellow, 1 of pink, 3 of magenta, 4 of blue, and the dotted column | 1 of yellow |

On a CRTC 3 the dotted column is AMSpiriT's to the pixel. The strip has its width, but not all its
colours: AMSpiriT has 1 pixel of yellow, 2 of magenta and 6 of blue. Open.

On BI, the letter whose start the black of the HSYNC hides tells when the mode was taken. Against
AMSpiriT, the columns of pixels that differ in it:

| CRTC | C, D: an R3 written during the HSYNC | G, H: the HSYNC ends by itself |
|---|---|---|
| 0, 2 | the last of the black | the last of the black |
| 1 | the last of the black | none |
| 3, 4 | two by the black, and three to four faint ones (its image is compressed) | the same |

In D and H the HSYNC lasts 3 usec and that letter is wholly in the new mode, as on the photo of a real CRTC 0: the Gate Array has the mode from the start of the HSYNC's third
microsecond, not from its end (`GaKind::MODE_TICKS`).

The black itself does not start and end on the pixel AMSpiriT and the Compendium (14.7.1) have for each
of the CRTCs 0, 1 and 2: `ga` draws the same black with the three. Open.

What the monitor is given is another matter than its picture: at `nop` and `auto` it sweeps the lines
of `ga`, each started on the same tick by the same sync, with the same pull (`shadow` and
`precision_scripts` compare them).
