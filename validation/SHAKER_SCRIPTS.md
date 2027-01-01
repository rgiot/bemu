# The Shaker's CSL scripts in bemu: what fails, and why

The [Shaker](https://shaker.logonsystem.eu), by Longshot (Logon System), tests a CRTC and a Gate
Array with five programs, the modules A to E. A CSL script per module and per CRTC (0 to 4) starts
the program and types the keys of its menu. The program sends an SSM code (two `ED xx` instructions)
when a screen is ready, and the emulator then takes a picture named by that code.

This document is about the 25 scripts and the disc of `validation/Shaker_CSL`, played by bemu
1.0.0-rc1 with `--precision ga`. It counts pictures; it does not judge what they show: a complete set
is not a passed test.

## Result

All 25 scripts run to their end and give every picture, 2248 in all:

| Module | CRTC 0 | CRTC 1 | CRTC 2 | CRTC 3 | CRTC 4 |
|---|---|---|---|---|---|
| A | 122 | 127 | 106 | 123 | 123 |
| B | 221 | 139 | 172 | 121 | 121 |
| C | 22 | 80 | 44 | 23 | 23 |
| D | 111 | 127 | 109 | 150 | 150 |
| E | 11 | 7 | 6 | 5 | 5 |

"Every picture" means: each code that a `wait_ssm` names (modules A, B, C, E). Module D has fixed waits
and no `wait_ssm`: its codes are those of the Shaker's published list of tests, no more, no less.

What was found on the way:

| Where | What | Verdict |
|---|---|---|
| E, CRTC 1, key 2 | 0401 and 0402 were black | bemu bug, fixed |
| A, B, C, E with `csl_version 1.0` | bemu refused the script | ambiguity; bemu now plays it |
| D, CRTC 2, key H | 030F can be lost, by the moment the key falls | fragile wait; passes |
| D, comments | name codes the program does not send | comments out of date; no effect |

## Details

### R4 or R9 written on C0=R0, CRTC 1 (bemu bug, fixed)

The test "VMA UPDATE ON SPEC ADJ FROM C4=0 WHEN R4=0" has R4=0 and R5=8. Page 2 writes R4=1, and page
3 writes R9=15, on C0=R0 of the last line of the frame. bemu put off the lines of R5, as it rightly
does for a write made earlier on that line; the picture rolled, and 0401 and 0402 were black.

The Compendium, chapter 11.2.4 (CRTC 1), gives the rule: on C0=R0 it is too late, the additional
lines start all the same and count with the new values; with an R4 above 0, C4=1 no longer shows
R12/R13. Both pages now say "YOU'VE WON THIS STAGE".

Fixed in `crates/bemu-chips/src/crtc/type1.rs`; the unit test is
`test_crtc1_r4_r9_written_on_the_last_c0`. Of the 2248 pictures, four changed: 0401, 0402, 03FB and
03FC, all in module E on CRTC 1. The 2244 others are the same pixel for pixel.

### `csl_version` lower than an instruction needs (ambiguity)

`wait_ssm` came with CSL 1.5. A script that says `csl_version 1.0` and uses it was refused. The
standard says that `csl_version` should not be mandatory, and that it is there to explain an error when an
instruction is not known; it does not say to refuse an instruction the player does know. bemu now
plays the script and notes it in the log. The scripts of this folder say 1.5.

### Module D, CRTC 2, screen 030F: a key held 90 ms (fragile wait)

Line 79 of script 2 makes the keys longer: `key_delay 90000 90000 400000`. On the screen before 030F, the program
can see the space bar still down and take it for a second press, which leaves the test before its last
picture. A script that plays only this test, with the last space 0 to 38 ms later in steps of 2 ms,
gives (`+` with 030F, `-` without):

| Key held | bemu |
|---|---|
| 70 ms | `++++++++++++++++++++` |
| 90 ms | `+++++++++-+++++++++-` |

So one moment out of ten, every 20 ms (a frame), loses the picture. Script 2 does not fall on it in bemu. On
another emulator or a real CPC, which starts in another phase, it might. What would decide: hold the
space bar 90 ms some twenty times on that screen, on a real CPC with a CRTC 2. A hold of 70 ms, or a
`wait_ssm`, would avoid the question.

### Module D: comments that name other codes

The comments after the waits of test T name 02FE and 02FF: no CRTC has them in the Shaker's published
list, where the codes go from 02FD to 0300. In the same way, 02F2 and 02F4 are not in the list for CRTC 1
and 2, nor 0312 and 0313 for CRTC 3 and 4. A player that counts the pictures from the comments would
report them missing.

### 009C of one colour

In module A, test AP, 009C is a picture of one colour on CRTC 1, 3 and 4. The program asks for it, and it
was so before the fix above.

## What changed in bemu's script player

- `csl_version`: see above.
- A picture that an SSM code asks for and that cannot be taken is now reported; it was ignored.
- The reserved codes FFxx no longer take a picture; `reset soft`, `screenshot vsync` and
  `snapshot vsync` are played. The Shaker's scripts do not use them.

Nothing in bemu stretches a wait. Known differences from the standard that remain: without
`key_delay`, bemu types slower than the standard's defaults; `wait_ssm` and `wait_driveonoff` give up
after 300 s.

## To reproduce

From `validation/Shaker_CSL`:

```sh
bemu --csl MODULE_B/SHAKER-B-1.CSL --precision ga --display raw --black-level 0 --screenshot out
```

The pictures are 768 x 544 (272 lines, each twice), named `BEMU_<crtc>_<code>.png`, and the log gives
the emulated time of each. A script ends with a `csl_load` of the next CRTC's, which is then played
too.
