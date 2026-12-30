# Onescreen Colonies #1 on real monitors (issue 438)

Filmed on a real CPC, from one file started from a mass storage. `real_ctm.jpg` and `real_gt65.jpg` are
frames of these films, `*_logo.jpg` the logo closer.

| | CTM 644 | GT65 |
|---|---|---|
| the edges of the logo (the frame's right side, n, s, c, r, e, e) | **straight** | straight |
| the black bar across the picture (the extra HSYNC) | black on black | small kinks |
| second part, Vertical Nightmare | not filmed | not stable: the picture jumps up and down (`real_gt65_part2.jpg`, four moments of the film) |

**What the syncs are** (`examples/probe_hsync.rs`): on most lines an extra pulse of 2 µs, 29 µs ahead of the
line's own of 4 µs. Twice a frame the demo leaves it out for two lines, whose own sync is 3 µs wide. AMSpiriT Lite
keeps the logo straight, as the real CTM does; bemu bends it by some pixels after these lines.

## One file: `cosmo.py`

    ./cosmo.py          # writes COSMO.BIN from ../../demos/oc1/oc1.dsk, for RUN"COSMO"

The demo does not start from a mass storage. Its loader does use AMSDOS (`CAS IN OPEN`, `DIRECT`, `CLOSE`), but
calls `KL INIT BACK` (&BCCE) for ROM 7 just before, at &2347: the loading goes back to the floppy's
AMSDOS and the mass storage's ROM is left out. `cosmo.py` puts the two files it loads in one, around that
same loader, without the introduction. On bemu the finished picture is the original's to the pixel, on CRTC 0
and 1, and the Plasmanoid part follows.
