# Play2CPC

`Megasound.zip`, of CPCWiki's page on the Play2CPC ("the only available software at the moment that makes full
use of the Play2CPC soundchip"), as it was there in December 2026. Who made it is not said; its sound driver is
Sega's for the Mega Drive ("Ver 1.21 90.02.24 (C)T.SEND"). The copyright is theirs: the licence of bemu is not.

| file | what it is |
|---|---|
| `megasound.dsk` | the program: a tune at the start, the others with the cursor keys left and right |
| `fm_test.mp3` | a recording of a real machine: its start, the disc loading, several tunes from the 29th second |

## To hear it

    bemu --play2cpc --dsk validation/play2cpc/megasound.dsk --autorun

The screen is left blank: there is only the sound, about 25 seconds after the start.

## What it tells of the card

The program does not use the ports CPCWiki gives for the card (&F988, &F984, &F888). It has the FM at &F98A,
&F98B (registers), &F88A, &F88B (values), and a PSG as the Mega Drive's at &F889: those of another card. From it
and the recording, bemu's card has, besides what is documented:

- the FM at the program's ports too: it waits for ever for a chip that does not answer;
- its six FM channels from the start. The program never asks for them (register &29), and channels 4 to 6 are in
  the recording;
- a clock of 8 MHz: the recording is in tune with that one only, not with the 7.67 MHz of a Mega Drive.

The PSG is not in the recording, nor in bemu. All this is inferred: the recording does not say what card it is
of. If it is of another one, the ports and the six channels are to go.

## What was checked

On a 6128, on 26 December 2026: the first 15 seconds of the first tune, against the recording. The spectrograms
(100 a second, 125 Hz to 7.8 kHz) correlate at 0.86 to 0.90, at 0.46 out of time, and the tempo is the same. The sound is
the same, bit for bit, with `--precision ga` and `nop`. The other tunes were not compared.
