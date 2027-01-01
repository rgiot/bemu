# The Shaker's CSL scripts: what they give, and their weak points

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
| A, B, C, E with `csl_version 1.0` | they use `wait_ssm`, which is newer | to be written 1.5 |
| D, CRTC 2, key H | 030F can be lost, by the moment the key falls | fragile wait; passes |
| D, comments | name codes the program does not send | comments out of date; no effect |

## Details

### `csl_version` lower than an instruction needs

`wait_ssm` came with CSL 1.5, so a script that uses it should not say `csl_version 1.0`: a player may
refuse it. The standard leaves this open: `csl_version` is not mandatory, and is there to explain an
error when an instruction is not known. The scripts of this folder say 1.5.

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

In module A, test AP, 009C is a picture of one colour on CRTC 1, 3 and 4. The program asks for it.

## To reproduce

From `validation/Shaker_CSL`:

```sh
bemu --csl MODULE_B/SHAKER-B-1.CSL --precision ga --display raw --black-level 0 --screenshot out
```

The pictures are 768 x 544 (272 lines, each twice), named `BEMU_<crtc>_<code>.png`, and the log gives
the emulated time of each. A script ends with a `csl_load` of the next CRTC's, which is then played
too.
