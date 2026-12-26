# The screens of Shaker that need the Gate Array's ticks

At the precision of a NOP (`--precision nop`) a few screens do not have the picture of the ticks
(`ga`); `auto` owes it to all of them. In Shaker 27, modules A to E on the CRTCs 0 to 4 (25
scripts, 377,000 frames compared on 25 December 2026), two tests have some:

- **AR**, "Gfx mode update according to the HSYNC delay" (module A): a mode taken where an HSYNC
  of 2 usec ends, inside the display;
- **BI**, "R3 JIT" (module B): the same, by an R3 written while the HSYNC lasts.

Each has a script a CRTC here, which plays that test alone. `cargo test --test precision_scripts
shaker -- --include-ignored` compares `auto` with `ga` on all their frames.

| Screen | CRTC | Pixels of a frame that differ at `nop` | Lines | Frames |
|---|---|---|---|---|
| AR A1, B1, C1 | 0, 1 | 520 | 40 | all |
| AR A1, B1, C1 | 2 | 440 | 40 | all |
| AR B1, C1 | 3 | 60 | 40 | all |
| BI B, C | 0, 1 | 54 | 7 | 2, as the screen comes and goes |
| BI B, C | 2 | 5 | 5 | the same |
| BI B, C | 3 | 7 | 7 | the same |
| BI F, G, H | 0, 1, 2 | 12 to 21 | 7 | 2 to 4, the same |
| BI F, G | 3 | 7 | 7 | 2, the same |

AR A2, B2 and C2 differ too in the 2 to 4 frames that still show the screen before them, or
already the one after. Nothing differs on a CRTC 4, nor in the modules C, D and E.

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
| 3 | B1 | blue, and a dotted column on the right of the black | **no strip, no column** | 1 of yellow |

On a CRTC 3 bemu never drew the strip, which AMSpiriT shows as well: open. The screens of BI have not
been compared with their photos.

The CRTC 2 takes its mode a pixel sooner than the Compendium says (9.3.4.1: the same pixel with a CRTC
0, 1 and 2). AR does not show it, the strip being the same either way: open too.
