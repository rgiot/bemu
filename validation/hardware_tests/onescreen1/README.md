# Onescreen Colonies #1 on real monitors (issue 438)

Filmed on a real CPC, from one file started from a mass storage. `real_ctm.jpg` and `real_gt65.jpg` are
frames of these films, `*_logo.jpg` the logo closer, `bemu_and_*.jpg` the same with bemu's below.

| | CTM 644 | GT65 |
|---|---|---|
| the edges of the logo (the frame's right side, n, s, c, r, e, e) | straight but for the two places below, barely visible | two small steps |
| the black bar across the picture (the extra HSYNC) | black on black | small kinks |
| second part, Vertical Nightmare | steady, not filmed | the picture jumps up and down (`real_gt65_part2.jpg`, four moments of the film) on this CPC, not on the CTM, see below |

**What the syncs are** (`examples/probe_hsync.rs`): on most lines an extra pulse of 2 µs, 29 µs ahead of the
line's own of 4 µs. Twice a frame the demo leaves it out for two lines, whose own sync is 3 µs wide. AMSpiriT Lite
keeps the logo straight; the real monitors very nearly do.

The logo is altered at two places, 48 lines apart, on both monitors: clearly on the GT65, barely on the CTM (seen on the real
sets). They are the two places where the demo leaves its extra pulse out. Measured line by line on the films (35 frames of the CTM,
25 of the GT65), the picture's own content giving errors of about a pixel: some 1.5 pixels on the CTM, to the left, over
half a dozen lines; about 2 on the GT65, to the right, fading over a dozen.

The missing pulse lets the picture go left, the narrower sync takes it right by nearly as much, provided they go
through the same loop. bemu had a slower one for the sync's width, and bent the logo by 6 to 7 pixels on the CTM. Now
1 pixel to the left on the CTM, 1 to 2 to the right on the GT65. The width goes through that loop only while an extra pulse
pulls: alone, it is followed more slowly (HSYNCPOS on a real CTM 644, Shaker D3).

## The second part jumps on the GT65 (not reproduced, not explained)

The same CPC (CRTC 0) and part are steady on the CTM 644, says the one who filmed it. On the GT65 no position of V-HOLD
steadies it. What the second film (15 s, the knob being turned) shows:

- every 1.295 s, 12 times out of 12, wherever the knob is: every 64 frames of the demo (314 lines each, 1.286 s);
- the picture then moves down by some 45 pixels of the film a frame, for about 4 frames;
- within one sweep, the scroller stays where it was, the logo under it is lower by as much, and a band of garbage, the
  same few lines over and over, fills the gap: some 35 lines (32 is within what the film allows).

The last point looks like some frames sent about 35 lines too long by the CPC. The two monitors do not have the same circuits,
nor the same tolerance. A CTM that waits for the late VSYNC keeps the picture in place: the text, the bars and the scroller
come after the VSYNC, only the logo, at the very bottom, goes down for less than a tenth of a second. A GT65 that cannot
wait that long starts a new picture before the VSYNC, and the picture jumps. Deduced, not shown. To check on the CTM: a band
of garbage should flash just above the logo when the two bright bars cross.

On bemu, CRTC 0, the syncs of 475 frames of this part are all the same, and no frame is longer (CRTC 1, 2 and 4 neither). The
demo has code of its own for 4 frames out of 64: the routines at &16EE, &1AC7 and &20AA, picked at &13B6 when a table's
value is &3F. In those, between the scroller and the logo, R9 is set to 0 at C0=23 (3 to 5 in the
other frames looked at) of a line where C9=7. A C9 that missed its R9 would count to 31, which would give such a band: a
lead, not shown.

## One file: `cosmo.py`

    ./cosmo.py          # writes COSMO.BIN from ../../demos/oc1/oc1.dsk, for RUN"COSMO"

The demo does not start from a mass storage. Its loader does use AMSDOS (`CAS IN OPEN`, `DIRECT`, `CLOSE`), but
calls `KL INIT BACK` (&BCCE) for ROM 7 just before, at &2347: the loading goes back to the floppy's
AMSDOS and the mass storage's ROM is left out. `cosmo.py` puts the two files it loads in one, around that
same loader, without the introduction. On bemu the finished picture is the original's to the pixel, on CRTC 0
and 1, and the Plasmanoid part follows.
