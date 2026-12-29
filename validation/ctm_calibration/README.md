# CTM644 calibration photos

`CTMCAL.BIN` (an AMSDOS binary) shows 34 screens to photograph on a real CPC and CTM644.
`ctmcal.dsk` holds the same file. Run it with `RUN"CTMCAL`; with a DDI-1 on a 464, type `|DISC` first.
Press SPACE for the next screen and B for the previous one.
Each screen's number is at its top left, so a photo can be matched to its screen.

| Screen | What it shows | What it measures |
|---|---|---|
| 00 | what to do | |
| 01, 02 | the 27 colours in large patches: colours 1-12, then 14-25; white (26) and grey (13) in the four corners of both, black around them | the colours side by side; the corners tie the two photos together and show how even the tube is |
| 03 | mode 2, white on black: solid, columns of 1, 2, 4 and 8 dots, every other line, a 1-dot checkerboard | sharpness, how the beam spreads, the scanlines |
| 04 | mode 1: red, green, blue, then red/green, red/blue, green/blue, and each beside black, a pixel each | how neighbouring colours mix |
| 05 | a grid of 1-dot lines, every 32 dots and 20 lines, framing the picture | the geometry: curvature, size, tilt |
| 06 | a white border around the black picture, with its frame and a cross at its centre | where the picture sits inside the scanned area |
| 07-33 | each colour 0 to 26 alone, on the whole tube with the border | each colour on its own, with no neighbour to influence it |

## Before the photos

- Let the CTM warm up for 15 minutes.
- Keep the brightness and contrast knobs where you usually have them. Note their positions (a photo of the knobs is enough).
- Clean the glass.

## The camera

Everything must stay the same for every photo of a series. Automatic settings would change the colours from one photo to the next.

- **Manual mode** (Pro mode on a phone).
- **Shutter speed: a multiple of 1/50 s**: 1/25 s, 1/12 s or 1/6 s. Shorter catches only part of a frame, and a dark band appears.
- **ISO fixed**, as low as possible (100-200).
- **White balance fixed**: Daylight, about 5500 K. Not Auto.
- **RAW (DNG)** if the camera can, in addition to JPEG.
- **Exposure:** set it on screen 01. The white patches must be bright but not clipped: on the histogram, nothing touches the right edge. Lower the shutter speed (or the ISO) until they aren't. Keep that exposure for every photo of the series, even when a full-screen colour looks too dark or too bright.
- **Focus** fixed on the glass. Tap to focus on screen 05, then lock it.
- **Position:** on a tripod, or the camera resting on something. Square to the screen, level with the centre of the tube, about 1 m away (zoom in a little rather than going closer). The whole tube with its plastic edges should fill most of the photo. Don't move between photos.

## The series

1. **Dark room**, lights off and no window: screens 01 to 33, one photo each. This is the important series: the colours and the geometry.
2. **Daylight or a lit room**, same settings and position, the exposure set again on screen 01: screens 01, 02, 05, 18 (grey) and 33 (white). Also one photo of the CTM switched off. This series shows the glass under light: how grey "black" is, and the reflections.
3. **Close-ups**, optional: the camera close to the centre of the glass (macro, or zoomed in fully) on screens 03, 04 and 33. These show the shadow mask: the size and layout of the phosphor dots.

Name the photos with the screen number (`dark_01.jpg`, `day_05.jpg`, `close_03.jpg`) or keep them in order. Also note the CTM's serial number or version if you have it.

## What the photos give

- **Colours:** the 27 colours as the CTM shows them, against the white and grey patches. This gives a correction to apply to the CPC's colours before display: how each gun level looks (half level and full), the tint of the whites and greys, and the saturation.
- **Uniformity:** the corner patches show how the brightness falls off towards the edges.
- **Sharpness and mixing** (screens 03-04): the spread of the beam across and down, and how two colours side by side blend.
- **Geometry** (screens 05-06): the curvature of the picture, its size and position in the tube, and any tilt.
- **Daylight:** the colour of the glass when nothing is shown, and the reflections.

`make_ctmcal.py` writes `ctmcal.asm`. To change the screens, run it again, then `basm ctmcal.asm`. Delete `ctmcal.dsk` first: basm won't replace a file already on the disc.

## If the camera cannot expose 1/50 s: film bursts instead

A burst (or "4K photo" mode: a one-second video of 30 frames, each exposed about 1/125 s) works as well as a photo, and is what Krusty's CTM was measured on (`krusty2`). Each frame shows only a part of the picture, but over the 30 frames every point of the screen is caught fully lit several times.

- One burst per screen, the same manual exposure, ISO and white balance for all, camera resting on something.
- At least screens 01 and 02 (palette) and 33 (white), in the dark. Screens 03, 05, 06, 09, 13 and 25 add the stripes, the geometry, the glow and the pure blue, red and green.
- The same screens with the room lit, plus screen 00 or 05 (a nearly black screen): the lit series is what tells the camera's tone curve, so don't skip it.

Then list the files in a `screens.txt` in their folder (`file series screen`, see `krusty2/screens.txt`) and run:

    python3 measure_ctm.py krusty2

It needs numpy and OpenCV, prints its measures and writes them to `krusty2/measures.json`: the camera's tone curve, the light of each gun for the 27 colours, the half level, the white, the fall-off towards the edges, the glow around a white border and the phosphors' decay. Add `--cache DIR` to decode the videos only once, `--sheets DIR` for pictures of where each patch was read.

What limits it: the camera makes colours more vivid than they are and cuts dark channels to zero, so the grey and white patches are trusted more than the saturated colours; and its white balance decides what "white" is.

## The CM14 of the Plus

`cm14/` holds seven photographs of another monitor of the same owner, the CM14 of a CPC+, showing the 27
colours of Amstrad's diagnostic cartridge (`../plus_arnold5/arnold5.cpr`, "27 Color Palette Test"), and
`python3 measure_cm14.py` measures them (half a minute; its figures go to `cm14/measures.json`). They were
taken by hand, without a word on their exposure, so they tell the shapes and not the colours:

| | Measured | How sure |
|---|---|---|
| The glass | bulge 0.042 across and 0.068 down, corners of 0.125; it shows 47.6 us by 266 lines | five photographs agree within a few hundredths |
| The bulge of the picture | 0.010 across, 0.027 down | across, yes; down, from 0.007 to 0.065 |
| The scan lines | 14 % of the light of the grey, 16 to 19 % of the half blue, red and magenta, 2 to 3 % of the bright colours | one sharp photograph; the phone's blur and sharpening are not known |
| The light of the half level, the white, the glow | not measurable: the phone's processing is not known and many colours are clipped | bemu's CM14 has those of the CTM measured above |
| How the picture bends with two line syncs a line, or none | measured apart, on ten captures: [`hardware_tests/monsync`](../hardware_tests/monsync/README.md) | the same |

To measure these too: the calibration screens above, on the CM14, as a burst with the exposure locked.

In bemu it is `--display cm14`, or Video > Monitor > Rendering > CM14 Krusty.
