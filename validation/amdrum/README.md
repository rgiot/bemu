# AmDrum

Cheetah Marketing's software for its AmDrum (1986), to hear the card (`--amdrum`) as its own program
drives it. The tapes are as Johnny Farragut made them; the `.txt` files are the notes that came with them.
The copyright is Cheetah Marketing's, A. Pateman's and P. Hennig's: the licence of bemu is not theirs.

| tape | what it has |
|---|---|
| `amdrum_1.cdt` | the sequencer |
| `amdrum_2.cdt` | the kit `AMKIT`, then nine demo songs (dump 99) |
| `afro_1.cdt`, `electro_1.cdt`, `latin_1.cdt` | the kits `AFRKIT`, `ELEKIT`, `LATKIT` |
| `afro_2.cdt`, `electro_2.cdt`, `latin_2.cdt` | a kit editor each (not tried) |

## To hear the demo song

    bemu --model 464 --amdrum --cdt validation/amdrum/amdrum_1.cdt --autorun

1. The sequencer takes about 12 minutes to load (set the speed higher). Press a key on its title: it opens on LOAD/SAVE.
2. Put `amdrum_2.cdt` in the deck.
3. `5` (LOAD VOICE), `9` RETURN (the whole kit), `AMKIT` RETURN: about 5 minutes. "KIT" is shown once
   it is found; go on when the menu answers again.
4. `3` (LOAD Dump), `99` RETURN: a little over a minute, the nine names come on the left.
5. `R` (RETURN), then `D` (DRUM PLAY). Another song: `C`, its number, RETURN.

Every number wants RETURN after it.

## What was checked

On a 464, on 26 December 2026: the demo song and a rhythm written in "REALTIME" are heard, and their
sound is the same, bit for bit, with `--precision ga` and `nop` (the rhythm with `auto` too). Without
`--amdrum` the rhythm is silent.
