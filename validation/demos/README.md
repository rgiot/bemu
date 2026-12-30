# Demos used as emulator checks (always CRTC 0)

Each folder holds the disc and a CSL script that boots it on a CRTC 0 machine and
takes a screenshot every 5 seconds:

    cargo run --release --example run_csl -- validation/demos/<name>/<name>.csl /tmp/out

| folder | demo | run command |
|---|---|---|
| dsc4 | Logon System, DSC4 | `RUN"-DSC4"` |
| dtc | DTC (Arkos), prints "Crtc 0 detected / Nice one" with the interlace detection | `RUN"-DTC"` |
| borderline | Pulpo Corrosivo, Borderline (BCP24) | `RUN"BORDER"` |
| checkmate | Pulpo Corrosivo, Checkmate (Revision 23, 4K) | `RUN"CHECK"` |
| ghostnop | Pulpo Corrosivo and Futurs', Ghost NOP (Revision 24) | `RUN"GHOSTNOP"` |
| oc0 | Vanity, Onescreen Colonies #0 (2018, pouet 76730). `oc0.csl`: CRTC 1, Gate Array 40007 | `RUN"-OSC0"` |
| oc1 | Vanity, Onescreen Colonies #1 (2018, pouet 75726): Plasmanoid then Vertical Nightmare, a screen split with two HSYNC positions a line (R2=21 and R2=50). CRTC 0 or 1; `oc1.csl` on CRTC 1, 40007 | `RUN"-ONECOL"` |
| oc2 | Vanity, Onescreen Colonies #2 (pouet 91214). `oc2.csl` on CRTC 0; `oc2_crtc1.csl` on CRTC 1 with the 40007, as compared with AMSpiriT | `RUN"-OSC2"` |
| oc3 | Vanity & Futurs, Onescreen Colonies #3 (2023, pouet 94533). `oc3.csl`: CRTC 1, 40007 | `RUN"-OSC3"` |
| oc4 | Vanity, Onescreen Colonies #4 | `RUN"-OSC4"` |
| foursome | Pulpo Corrosivo, Foursome (Benediction Coding Party 2022, scene.org) | `RUN"FOURSOME"` |
| ovfprev | Overflow (Logon System), 5 previews 1992 (genesis8.free.fr). The loader asks `PREVIEW (1/5) ?`: type the preview number, then a key; ESC leaves to BASIC, so the script resets between previews | `RUN"-PREVIEW"`, `1`..`5`, space |
| stillscrolling | Still Scrolling (Lost, Found and More, scene.org). `CREDITS.BAS` waits for a key, then runs it. It does not run on CRTC 1/2 | `RUN"CREDITS"`, space |
| crtc3 | Alchimie 2017 CPC+ demo, CRTC 3 v1.1 (128K cartridge, 2022: Roudoudou, Zik, Hwikaa, Coy Hot, Fra, Disquier). `crtc3.csl`: a 6128+, a screenshot every 5 s up to its end scroller. Its first screen says to try it on a real machine: it tells bemu from a real CPC+ | the cartridge starts it |
| tactical_transmissions | Pattern Syndicate's Tactical Transmissions, a 39 minute Amiga music demo, on a CPC+ or a GX4000 by asic79 (2026, github.com/asic79/tactical-transmissions-gx4000, `player/tactical_tracker.xpr` of its commit 41aa1b5c15; no licence is given there): an extended cartridge of 1.5 MB. The three DMA channels of the ASIC stream the music, one value a line on each AY channel, under a tracker made of a screen split, a scroll by the split's address and sprites for the marker of the row played. `tactical_transmissions.csl`: a 6128+, then its keys, the cursors right and left, the next and the previous pattern. Its author had only run it on a test bench and wondered whether the pattern is a line too high or too low on a real machine: on bemu the marker is on the blank lines above and below its row, as its source has it | the cartridge starts it |
| delirium_tremens | BDC Iron / Hard'OS, the main part of Delirium Tremens, a preview (2001, given out in 2008), a CPC+ demo (`--model 6128plus`) that was never finished, without music. Columns that wave over a background that waves too, by a screen split (SSA) for every line of the monitor, on the last line of CRTC frames of 4 lines whose R1 is never reached; the still strip at the left is those frames' first line, from R12/R13. The loader waits for a key and names the ones that change them (F0, F., F1, F3, F4, F6, 2, 1), which `delirium_tremens.csl` presses in turn but F. (CSL has no name for it). The strip of lines at the bottom: its author says in the disc's `README.TXT` that the split is broken ("la rupture est foireuse"). The background and its strip are as on the captures of [cpc-power.com](https://www.cpc-power.com/index.php?page=detail&num=7530) (which do not say what they were taken on); the first of the lines at the bottom is not: there the split on a frame's last line gives the next frame its address, as measured on a GX4000 (`plus_real_machine`), where the captures have R12/R13. Not compared with a real CPC+ | `RUN"-DELIR+"`, space |
| desert_dream | Kefrens' Desert Dream (The Gathering 1993, Amiga), both of its disks, on a CPC+ with 128K by ASiC (2026): an extended cartridge of 1.5 MB, `desert-dream.xpr`. Its code and notes are in github.com/asic79/desertdream-cpc (MIT, without the graphics, the music and the cartridge, which belong to their authors). Tested by its author on a GX4000: `docs/HWTESTS.md` and `tools/emupatches/FINDINGS.md` there say what the real chips do, and where konCePCja and ACE-DL differ. `desert_dream.csl`: a 6128+, a screenshot every 5 s up to the end of the credits, which then scroll again for ever | the cartridge starts it |
| hardwired | Crionics and The Silents' Hardwired (1991, Amiga) on a CPC+ with 128K by ASiC (2026): an extended cartridge of 1.5 MB, `hardwired.xpr`. Its code and notes are in github.com/asic79/hardwired-cpc (MIT, without the graphics, the music and the cartridge, which belong to their authors). The twister splits the screen on every line. `hardwired.csl`: a 6128+, a screenshot every 5 s up to its THE END, where the music fades and the machine halts | the cartridge starts it |
| bigcheese2 | Mortel, Big Cheese 2 (1996, 128K). Press space for the second part: the LED of drive A follows the music, the motor off (`&7F` then the level of the PSG's channel C, 4 us later, 16 times a frame, no result read: on a loud note it is Read Track on drive A). `tests/fdc_led_disc.rs` | `RUN"-CHEESE2"`, space |
| wcw | Benediction, What a Cool Weekend (2000, scene.org). Press space for the second part (the waving screens: smooth sine on AMSpiriT, jagged on bemu) | `RUN"-WACWE!"`, space |

`../../examples/probe_pc_sample.rs` lists what the Z80 is doing when a demo waits (the ovfprev prompt is a BASIC INPUT).
| rewired | Da Boxon Team, (re)Wired (BND 26, pouet 107256), a CPC+ intro (`--model 6128plus`, `RUN"RE-WIRED"`). A plasma made of one SSCR, SPLT and SSA write a line, a straight rubber bar the scroll is compensated for, and 2 lines in mode 2 (RMR writes at C0=20 and C0=39) between the mode 0 plasma and the mode 1 logo. The bar must be at the same X on those lines (CPCEC and a real CPC+ agree): the discrete Gate Array shows mode 2 one pixel before the other modes, the ASIC does not | `RUN"RE-WIRED"` |
| barbar | Benediction, BarBar (Sundown 2016, pouet 67791), a CPC+ intro (`--model 6128plus`). `RUNME` on the disc is not the one to run | `RUN"#BARBAR"` |
| amazing | Logon System, The Amazing Megademo (rev 2, 2021; cpcrulez.fr/f/9ta). All CRTCs: it prints `CRTC 0 detected`, then a one-line rupture (RVI/RVLL) intro with a QR code page | `RUN"AMAZING"` |
| camenbert4 | Mortel, Camenbert 4 (C-Meeting 2004, scene.org). Loader says `CRTC n DETECTED` on a real machine; bemu (CRTC 1) says `EMULATOR DETECTED : CRTC 1` and the plasma is green where AMSpiriT draws a rainbow: a good test of the limits | `RUN"-CAMENB4"` |
| stillone | iMPACT, Still The One (2023). Needs CRTC 1 and the 512K DK'tronics RAM (`memory_exp 4`, CSL v1.1) | `RUN"STO.BAS"` |
| sp97 | Benediction, System Party 97. Menu: 1 = Eliot's part (an interlude that waits for key `1`, then a maze), 2 = Rainbird's part (the waving rasters; `sp97.csl` starts the menu, the screenshots after are the menu itself: press `2`). The file name has a quote: `a$="-SP"+CHR$(39)+"97":RUN a$` | see script |
| rhino | Mad-Ram, Rhino-Raster (1993): a mode 2 picture in 3 colours, the silhouette made by `OUT` to the pen's ink timed to the microsecond after an `EI`+`HALT`. Needs a key (space) after the title. `../tools/rhino_compare.py` counts the pixels that differ from AMSpiriT's picture (`amspirit_1.13.4_crtc1.png`). Found that a palette write reaches the pixels already in the GA's pipeline, the video byte being fetched about 1 us before it is displayed: 20 pixels back on the GA 40010 (picture identical to ACE-DL's, `ace_dl.png`), 21 on the 40007/8 (identical to AMSpiriT Lite's, with its tiny black pixel); `cargo test --release --test it rhino_raster:: -- --ignored`. The disc is `validation/rhino_mdr.dsk` | `RUN"-RHINO"`, space |
| skoh | S&KOH (its scroller says "achieved the 20th of July 1991"; LOGON bands in part 2). Part 1: bouncing logos between rainbow bars on 16 us lines (R0=15): an HSYNC every 16 us cuts the C-VSYNC into 12 us pulses, the monitor still has to lock (its sync separator integrates). The 285 other lines of the frame have no sync at all: on a CTM the bars bend at the top of the picture (the slide measured on the photos of Shaker D8); on a GT65 they stand straight, as filmed on a real one (issue 433), and on `krusty`, whose real CTM keeps them straight too. Space loads the Overflow part (`YOUR CRTC:0 WAIT WHILE LOADING`), whose pictures scroll in an R.V.I. window under a big scroller (torn letters on AMSpiriT too) | `RUN"S&KOH"`, space |
| batman | Batman Forever (Batman Group, scene.org), the zip as published: the 3" set (disk 1 side A/B, disk 2 side A) and the one disk version, which needs a double-sided 3.5" drive (on a 3" one it says `WRONG DISK FOR YOUR CONFIGURATION`). `batman_3.csl` plays disk 1 and inserts side B when asked; `batman_35.csl` plays the one disk version: `run_csl validation/demos/batman/batman_35.csl /tmp/out --drive-a 3.5`. The scripts take the discs from the zip (`batman_forever.zip#Batman Forever (Disk 1 side A).dsk`) | `RUN"DISC"`, space |
| scrollfactory | Impact, Scroll Factory (2018, astimpact.weebly.com), the Complete version: scrolls of all kinds and the "Vanity HBL Killer" (HBL position). 128K, all CRTCs | `RUN"SCROLLF"` |
| madness | Contrast, Madness Demo (1994, 128K). Its behaviour depends on the CRTC: on CRTC 1 a rainbow plasma, on CRTC 0 a greenish one made of R0=4/R0=58 lines (R0 written on C0=4 must not end the 59 character line; AMSpiriT Lite is the reference), on CRTC 2 noise. The band under the logo also shows the decruncher's data while it loads. The demo does not respect CPC timings: the picture may be distorted on a real screen. `madness.csl` plays it on CRTC 1 (change `crtc_select`) | `RUN"MADNESS"` |
| midline | Arkos, The Midline Process (2004, scene.org), the zip as published (discs A and B): the first CPC demo to read the disc while its music plays, so the FDC is used all along (the catalogue is a picture, the only file is `MP`). `midline.csl` plays the whole demo on CRTC 0, 10 minutes with a screenshot every 5 s: disc A to its TURN DISC (about 235 s after the `RUN`), then disc B inserted and SPACE pressed, to the end texts | `RUN"MP"` |
| sappy | Semilanceata, Sappy (2007), the zip as published, a CPC+ demo (`--model 6128plus`): a twister, then balls made of sprites. On a CPC it only shows a screen that says `YOUR CPC IS EVIL!` | `RUN"SAPPY"` |
| sugarlumps | CRTC (doz, music by mr_lou), Sugarlumps (2012): filled polygons and a scroller | `RUN"SUGRLMPS"` |
| breakingbaud | Breaking Baud (Revision 2014), a tape: its pictures and its music play while it loads, 7 minutes to its end texts, then BASIC again | <code>&#124;TAPE</code>, `RUN"`, space |

## Onescreen Colonies #0-#3 against AMSpiriT Lite 1.16.0

`cargo test --release --test it onescreen_colonies:: -- --ignored`: each demo is played on CRTC 1 with
the Gate Array 40007 (the chip AMSpiriT emulates; bemu's default 40010 puts a palette write one
pixel later: #2's colour bars were all one pixel off), 800 frames in a row from 20 s after the
RUN; every AMSpiriT shot of `ocN/amspirit_1.16.0/` must have an identical frame. The two
emulators start the demos 3 s apart (the CSL typing), then run them the same.

- #0, #2, #3: 40 shots of AMSpiriT out of 40 have an identical frame in bemu. #0 had one pixel
  off in its text box: a palette write that lands in the middle of a mode 1 pixel shows from the
  next pixel in AMSpiriT (the ink is looked up on the pixel's first tick), from the very tick in
  bemu; `validation/fuzz/gen_inkwrite_probe.py` measured it in modes 0, 1 and 2 (the instruction,
  OUT (C),r, OUT (n),A or OUTI, makes no difference) and the Gate Array now does the same.
- #1: its Vertical Nightmare part has, on every line, an HSYNC at C0=21 (R3=4) besides the line
  sync at C0=50 (R3=6), 29 characters ahead of it: AMSpiriT's monitor pulls the picture 4 pixels
  right, which bemu did not do (the pictures were 4-6 pixels apart from the split down).
  `validation/fuzz/gen_pull3_probe.py` measured the pull of such a pulse in AMSpiriT (12 to 33
  characters ahead, 1 to 4 us wide), bemu's monitor now does the same (`MONITOR_AHEAD_PULL`) and
  the pictures match down to the first of two gaps where the demo leaves the second HSYNC out for
  two lines: AMSpiriT then ends one pixel further right each time (4, 5, 6). bemu does too now
  (`AheadPull` in src/monitor.rs, fitted on gaps of 1 to 4 lines). What is left: the demo also
  narrows the line sync (R3=5) on these two lines, and AMSpiriT follows such a short change of
  width differently (`validation/fuzz/gen_pull4_probe.py`: one line later, 1, 2, 5, 6, 7, 8 pixels
  for a 1 us narrower sync, straight back when it lasted 8 lines or less) from bemu's line
  oscillator (3, 5, 6, 7, 8, back by 3/8 a line); a few lines around each gap, up to 4 pixels.
  Left as it is: AMSpiriT's response to the sync's width is not one filter (validation/fuzz/README.md),
  bemu keeps the PLL that follows a moved sync for a narrowed one too (smooth R3 waves).

