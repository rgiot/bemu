<div align="center">

# bemu

**The Benediction emulator: an Amstrad CPC and CPC+ emulator in Rust, built for demo makers.**

[![Build](https://github.com/rgiot/bemu/actions/workflows/build.yml/badge.svg?branch=master)](https://github.com/rgiot/bemu/actions/workflows/build.yml?query=branch%3Amaster)
![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20Android%20%7C%20Web%20%7C%20libretro-blue)
![Licence](https://img.shields.io/badge/source-MIT%20or%20Apache--2.0-green)

<img src="doc/screenshots/hbl.webp" width="768" alt="The HBL intro by Benediction running in bemu">

*The HBL intro by Benediction*

**[Try it in your browser](https://rgiot.github.io/bemu/)** · [Features](#features) · [Interface](#the-interface) · [Screenshots](#screenshots) · [Accuracy](#accuracy) · [Download](#download) · [Quick start](#quick-start) · [Credits](#credits) · [Manual](doc/MANUAL.md)

</div>

## Features

### The machine

- **Every model**: CPC 464, 664, 6128, 464+, 6128+ and GX4000.
- **Every CRTC**, types 0 to 4, and the three Gate Arrays (40007, 40008, 40010).
- **The CPC+ ASIC**: 4096 colours, sprites, soft scroll, screen split, programmable raster interrupt, DMA sound.
- **Up to 576K** of RAM. The CRTC, RAM and expansion cards can be changed while the machine runs.

### Media

- **Discs**: DSK, extended DSK and HFE (including protections and weak bits).
- **Drives**: 3", 3.5" and Gotek (a USB key of disc images, a folder), for A and for B.
- **Cartridges** (CPR, and XPR; over 512K too, with the slots of ACE-DL), **containers of ROMs** (CRO) and **snapshots** (SNA).
- **Tapes** (CDT/TZX, or the sound of a cassette: WAV, VOC).
- **The keyboard heard**, if you like: each key as it goes down and comes up.
- **The disc drive heard**, if you like: its motor and its head (a recording by Thomas Bressel, from TuxAPE, downloaded the first time).
- **AMSDOS files**: load or run a BASIC or binary file directly, or copy it onto a disc.
- Open any of these straight from an archive. `--autorun` finds the program on the disc and starts it.

### Expansions

- Albireo, one or two (a USB key: a folder or a disc image; a USB mouse)
- CPC Booster+
- C4CPC and PicoGX (CPC+ flash cartridges, their SD card a folder)
- X-MEM (512K of RAM, 32 ROMs in flash memory) and X-MASS (an IDE disc)
- Dandanator Mini
- Play2CPC (a CPC+'s cartridges on a CPC, 512K of V-ROM, FM sound)
- AmDrum
- Digiblaster
- Speech: Amstrad's SSA-1, dk'tronics' and Techni-Musique's synthesisers
- DMP2000 printer, which prints to PNG pages
- Kempston mouse, AMX mouse, Gunstick (light gun)
- M4 board, with Wi-Fi
- Multiface II, Mirage Imager and Hackit (with your dump of its ROM)
- Vortex RAM card (SP 64 to SP 512, in a 464 or a 664), with BOS 1.0 and 2.1
- ULIfAC (512K of RAM, a board of 32 ROMs, a USB key: a folder or a disc image, its DSK images in the drive;
  a PC's folder or a WiFi module on its serial port)
- Virtual Net 96 and the crossed printer cable, which link CPCs to play together, [each in its bemu, over the network](#cpcs-linked-by-their-printer-ports)
- MultiPlay (two more joysticks, or mice)
- Nova, on this computer's time
- PlayCity
- Willy: OPL3 and General MIDI

### Operating systems

In one click each, with the cards of your choice (Machine > ROMs):

- SymbOS, with its wallpaper and its applications: on an M4, an X-MASS, one or two Albireos (USB mouse), or a disc
- FutureOS: with a Nova, a USB mouse, sound cards, or an M4 (downloaded from its author's site the first time)
- impDOS, for the X-MASS: alone, with an Albireo, or with an M4 (downloaded in the same way)
- UniDOS

### Applications

Built into the executable:

- Orgams, the assembler
- The HxC manager, which chooses the discs of a Gotek
- CATRUN, which lists the files of a disc and runs the one you choose

### For developers

> bemu runs and debugs what your tools produce: [cpclib](https://github.com/cpcsdk/rust.cpclib)'s VS Code extension (cpclib-vscode), `bndbuild`, or any other cross-development workflow. For a quick change it also has an assembler window and runs `bndbuild` projects, both with the colours, the errors and the completion of cpclib-lsp.

- **Debugger windows**: registers, disassembly with the cost of each instruction in NOPs, memory, watches, call stack, CRTC, Gate Array, PSG and FDC.
- **A disc viewer** that draws each track and sector as the drive turns.
- **Breakpoints** on code, memory, I/O and raster position, with conditions in ACE's language, and NOP counters between two points.
- **A BASIC debugger**: step by statement, stop at a line.
- **An HTTP debug API** compatible with AMSpiriT Lite, documented by the emulator itself (OpenAPI).
- **An MCP server** (`--mcp`): an assistant such as Claude Code reads the machine, sets breakpoints, steps, types on the CPC and looks at its screen. See [the manual](doc/MANUAL.md#mcp-an-assistant-drives-the-debugger).
- **An assembler and `bndbuild`** in the emulator: edit, assemble into the memory, build a target and run it.
- **An access map and a profiler**: what runs, reads and writes where, the time of each routine and who calls it.
- **The events of a frame**: every I/O access and interrupt on a plan of the frame.
- **Memory tools**: find, fill, copy, compare, and a graphics explorer.
- **A beam overlay** showing where on screen the CPU wrote to the CRTC and Gate Array.
- **The pressed keys** written in a corner of the picture, for videos and tutorials.
- **Edit, assemble, see**: `--watch` reloads your disc or snapshot when the file changes.
- **Automation**: headless runs, CSL scripts (written and played in a window too), screenshots, and recording to video, WAV or YM.

### Comfort

CRT monitors drawn by the GPU (colour, green, grey, with curvature and afterglow), a flat panel that goes black when a demo leaves 50 Hz, a menu bar and a command palette (right <kbd>Alt</kbd>+<kbd>P</kbd>), symbolic or positional keyboard, and your last session restored at start.

Every window can be docked beside the picture, and every shortcut chosen. Saved states with their pictures, input recordings, pokes and a poke finder, autofire, a media browser. [See the windows](#the-interface).

## The interface

<img src="doc/screenshots/ui/main.webp" width="820" alt="bemu with its debugger docked beside the picture">

*Any window can be docked beside the picture, split and stacked, or left on its own. In dark or light.*

<details open><summary><b>Debugging and history</b></summary>

| | |
|:---:|:---:|
| <img src="doc/screenshots/ui/past.webp" width="400"><br>*The Z80, the past kept: a timeline, a bookmark, a branch left behind* | <img src="doc/screenshots/ui/history.webp" width="400"><br>*The instructions run, each a click away* |
| <img src="doc/screenshots/ui/disassembly.webp" width="400"><br>*Disassembly: jumps, labels, the cost in NOPs* | <img src="doc/screenshots/ui/breakpoints.webp" width="400"><br>*Breakpoints on code, memory, ports and raster* |
| <img src="doc/screenshots/ui/memory.webp" width="400"><br>*Memory, through any paging* | <img src="doc/screenshots/ui/stack.webp" width="274"><br>*Calls and stack* |
| <img src="doc/screenshots/ui/watch.webp" width="400"><br>*Watches: bytes, words, expressions* | <img src="doc/screenshots/ui/symbols.webp" width="279"><br>*Symbols* |
| <img src="doc/screenshots/ui/counters.webp" width="346"><br>*NOP counters* | <img src="doc/screenshots/ui/compare.webp" width="400"><br>*Two states compared* |

</details>

<details><summary><b>Performance</b></summary>

| | |
|:---:|:---:|
| <img src="doc/screenshots/ui/profile.webp" width="400"><br>*What runs, reads and writes in the 64K* | <img src="doc/screenshots/ui/profile-routines.webp" width="400"><br>*The time of each routine* |
| <img src="doc/screenshots/ui/events.webp" width="400"><br>*Every I/O access and interrupt of a frame* | <img src="doc/screenshots/ui/beam.webp" width="400"><br>*Where the beam is* |
| <img src="doc/screenshots/ui/performance.webp" width="400"><br>*The time of each frame on this computer* |  |

</details>

<details><summary><b>BASIC</b></summary>

| | |
|:---:|:---:|
| <img src="doc/screenshots/ui/basic.webp" width="400"><br>*The BASIC debugger: step by statement or line, forward and back* | <img src="doc/screenshots/ui/basic-variables.webp" width="400"><br>*The variables* |

</details>

<details><summary><b>Writing code</b></summary>

| | |
|:---:|:---:|
| <img src="doc/screenshots/ui/assembler.webp" width="400"><br>*The assembler, its colours and errors from cpclib-lsp* | <img src="doc/screenshots/ui/build.webp" width="400"><br>*A bndbuild project: its targets, built and run* |
| <img src="doc/screenshots/ui/csl-script.webp" width="400"><br>*A CSL script, what may be typed proposed* | <img src="doc/screenshots/ui/find.webp" width="400"><br>*Find, fill, copy, compare* |
| <img src="doc/screenshots/ui/screen.webp" width="400"><br>*The graphics explorer* | <img src="doc/screenshots/ui/basic-editor.webp" width="400"><br>*The BASIC program in memory, edited: a change on either side is made on the other* |

</details>

<details><summary><b>Chips</b></summary>

| | |
|:---:|:---:|
| <img src="doc/screenshots/ui/crtc.webp" width="400"><br>*CRTC* | <img src="doc/screenshots/ui/ga.webp" width="400"><br>*Gate Array* |
| <img src="doc/screenshots/ui/asic.webp" width="400"><br>*The ASIC of the CPC+* | <img src="doc/screenshots/ui/psg.webp" width="400"><br>*PSG* |
| <img src="doc/screenshots/ui/ppi.webp" width="400"><br>*PPI and keyboard matrix* | <img src="doc/screenshots/ui/fdc.webp" width="400"><br>*The disc as the drive turns it* |
| <img src="doc/screenshots/ui/memmap.webp" width="284"><br>*Memory map* | <img src="doc/screenshots/ui/playcity.webp" width="400"><br>*PlayCity* |
| <img src="doc/screenshots/ui/sound.webp" width="400"><br>*The waveform of each channel, heard or not* |  |

</details>

<details><summary><b>Discs, tapes and printer</b></summary>

| | |
|:---:|:---:|
| <img src="doc/screenshots/ui/disc.webp" width="400"><br>*The disc editor* | <img src="doc/screenshots/ui/media.webp" width="400"><br>*The media browser* |
| <img src="doc/screenshots/ui/tape.webp" width="400"><br>*The tape deck and its blocks* | <img src="doc/screenshots/ui/printer.webp" width="400"><br>*The printout as text* |
| <img src="doc/screenshots/ui/printer-paper.webp" width="400"><br>*The printout on the DMP2000's paper* | <img src="doc/screenshots/ui/csl-log.webp" width="400"><br>*A CSL script played, its screenshots* |

</details>

<details><summary><b>Expansions</b></summary>

| | |
|:---:|:---:|
| <img src="doc/screenshots/ui/expansions.webp" width="400"><br>*Every card, what it is doing, its settings* | <img src="doc/screenshots/ui/multiface.webp" width="300"><br>*The Multiface II's buttons* |
| <img src="doc/screenshots/ui/c4cpc.webp" width="300"><br>*The C4CPC, its card and its switches* | <img src="doc/screenshots/ui/picogx.webp" width="300"><br>*The PicoGX and its card* |

</details>

<details><summary><b>Online catalogues</b></summary>

| | |
|:---:|:---:|
| <img src="doc/screenshots/ui/demozoo.webp" width="400"><br>*Demozoo* | <img src="doc/screenshots/ui/pouet.webp" width="400"><br>*Pouët* |
| <img src="doc/screenshots/ui/cpc-power.webp" width="400"><br>*CPC-Power* | <img src="doc/screenshots/ui/cpc-rulez.webp" width="400"><br>*CPCRulez* |

</details>

<details><summary><b>Playing and settings</b></summary>

| | |
|:---:|:---:|
| <img src="doc/screenshots/ui/states.webp" width="400"><br>*Saved states* | <img src="doc/screenshots/ui/pokes.webp" width="400"><br>*Pokes, and their finder* |
| <img src="doc/screenshots/ui/keyboard-view.webp" width="400"><br>*The keyboard of each CPC, here the 464 and the 6128+* | <img src="doc/screenshots/ui/joystick-simulated-window.webp" width="400"><br>*A joystick for the mouse: an arcade stick, or the pad and the pause button of a GX4000* |
| <img src="doc/screenshots/ui/keys.webp" width="400"><br>*What each key of the host presses* | <img src="doc/screenshots/ui/palette.webp" width="400"><br>*Every command, by its name* |
| <img src="doc/screenshots/ui/machine.webp" width="400"><br>*Machine settings* | <img src="doc/screenshots/ui/machine-roms.webp" width="400"><br>*The ROM of each slot* |
| <img src="doc/screenshots/ui/preferences.webp" width="340"><br>*Preferences* | <img src="doc/screenshots/ui/help-shortcuts.webp" width="400"><br>*Every shortcut can be changed* |
| <img src="doc/screenshots/ui/log.webp" width="400"><br>*Messages, and a line for commands* | <img src="doc/screenshots/ui/help-licences.webp" width="400"><br>*Licences* |
| <img src="doc/screenshots/ui/help-about.webp" width="340"><br>*About* |  |

</details>

## Screenshots

| | |
|:---:|:---:|
| <img src="doc/screenshots/amazing.jpg" width="400"><br>*The Amazing Megademo, Logon System* | <img src="doc/screenshots/dsc4.jpg" width="400"><br>*DSC4, Logon System* |
| <img src="doc/screenshots/oc4-last.jpg" width="400"><br>*Onescreen Colonies #4, last screen* | <img src="doc/screenshots/batman-dots.jpg" width="400"><br>*Batman Forever, 3960 dots tunnel* |
| <img src="doc/screenshots/ghostnop.jpg" width="400"><br>*Ghost NOP, Pulpo Corrosivo and Futurs'* | <img src="doc/screenshots/wcw.jpg" width="400"><br>*What a Cool Weekend, Benediction* |
| <img src="doc/screenshots/stillrising.jpg" width="400"><br>*Still Rising, the rotozoom* | <img src="doc/screenshots/fromscratch.jpg" width="400"><br>*From Scratch, R.V.I. wobbler* |
| <img src="doc/screenshots/camembert4.jpg" width="400"><br>*Camembert Meeting 4, Mortel* | <img src="doc/screenshots/madness.jpg" width="400"><br>*Madness, Contrast (CRTC 1)* |
| <img src="doc/screenshots/rhino.jpg" width="400"><br>*Rhino-Raster, Madram* | <img src="doc/screenshots/skoh.jpg" width="400"><br>*S&amp;KOH, main part* |
| <img src="doc/screenshots/sp97-eliot.jpg" width="400"><br>*System Party 97, Eliot's part (CPC+)* | <img src="doc/screenshots/sp97-rainbird.jpg" width="400"><br>*System Party 97, Rainbird's part* |
| <img src="doc/screenshots/dtc.jpg" width="400"><br>*DTC, Arkos* | <img src="doc/screenshots/eerie.jpg" width="400"><br>*Eerie Forest, Logon System (CPC+)* |
| <img src="doc/screenshots/rewired.jpg" width="400"><br>*(re)Wired, Da Boxon Team (CPC+)* | <img src="doc/screenshots/batman-movie.jpg" width="400"><br>*Batman the Movie, Ocean (CPC+)* |
| <img src="doc/screenshots/sonic.jpg" width="400"><br>*Sonic the Hedgehog (CPC+)* | <img src="doc/screenshots/crtc3.jpg" width="400"><br>*CRTC 3, Alchimie 2017 demo (CPC+)* |
| <img src="doc/screenshots/delirium-tremens.jpg" width="400"><br>*Delirium Tremens, BDC Iron, Hard'OS (CPC+)* |  |

### Operating systems and applications

| | | |
|:---:|:---:|:---:|
| <img src="doc/screenshots/symbos.jpg" width="270"><br>*SymbOS on an M4* | <img src="doc/screenshots/unidos.jpg" width="270"><br>*UniDOS on an Albireo* | <img src="doc/screenshots/orgams.jpg" width="270"><br>*Orgams* |

### CPCs linked by their printer ports

Games several CPCs play together, on the Virtual Net 96 or on the crossed cable: each player has their CPC in their own bemu, on the same computer or on others ([how](doc/MANUAL.md#playing-with-other-bemus)). Here two CPCs side by side, run by [`examples/link.rs`](examples/link.rs) ([the games, and the two links](validation/link/README.md)).

| |
|:---:|
| <img src="doc/screenshots/link-shoulder-dash.jpg" width="768"><br>*Shoulder Dash, Hage of Wizcat, two players on the Virtual Net 96: each CPC shows both dashers* |
| <img src="doc/screenshots/link-power-tetris.jpg" width="768"><br>*Power Tetris, Andreas Stroiczek, four players on the crossed cable* |

### Monitors and tools

| | |
|:---:|:---:|
| <img src="doc/screenshots/crt-green.jpg" width="400"><br>*GT65 green monitor* | <img src="doc/screenshots/overlay.jpg" width="400"><br>*Beam overlay of the hardware writes* |

### One picture, three renderings

*Horny Bytes Lovers* when its three letters line up, 59 seconds after `RUN"HBL"`. The black around the B is an HSYNC the demo makes in the middle of the screen.

| |
|:---:|
| <img src="doc/screenshots/hbl-raw.png" width="768"><br>*`--display raw`: the pixels as the Gate Array sends them* |
| <img src="doc/screenshots/hbl-lcd.png" width="768"><br>*`--display lcd`: a flat panel shows more of the border, and a thin grey line in the black of the HSYNC, as on the capture of the demo at Revision 2026* |
| <img src="doc/screenshots/hbl-ctm.png" width="768"><br>*`--display ctm`: the CTM colour monitor* |

What that frame costs the host at the `ga` precision: 229 million instructions to emulate its 20 ms of CPC, and with the picture rendered and written, 285 million raw, 334 million for the flat panel, 597 million for the CTM.

### Three precisions

bemu steps the machine at 16 MHz, one tick of the Gate Array at a time (`--precision ga`). `nop` takes short cuts and makes the picture a character of the CRTC at a time: the same program and the same sound for four to five times fewer instructions of the host, but not always the same picture. `auto`, the default in the window, takes the same short cuts and runs the Gate Array's own pixel logic only for the few ticks that need it.

Horny Bytes Lovers shows it, here on a CRTC 1 and a Gate Array 40007. The part framed on the screen is enlarged under it:

| | | |
|:---:|:---:|:---:|
| <img src="doc/screenshots/precision-ga.png" width="270"><br>*`ga`, the reference: three yellow bars* | <img src="doc/screenshots/precision-nop.png" width="270"><br>*`nop`: a thin yellow edge, the rest brown* | <img src="doc/screenshots/precision-auto.png" width="270"><br>*`auto`: the very picture of `ga`* |

The demo changes the screen mode in the middle of its lines, while a byte is going through the Gate Array's shift register: for a few pixels the chip is between two shift rates, which `nop` does not follow. `ga` takes 860 billion instructions of the host to get there (74 seconds of CPC), `nop` 194 and `auto` 195.

Such pictures are rare. Of the demos bemu is checked against, only this one, Overflow Preview and Scroll Factory have some; in Shaker's five modules, on the five CRTCs, only two tests do ([the list](validation/precision/README.md)). `auto` shows the picture of `ga` in all of them. `make -C doc/screenshots` retakes these pictures with the others, and fails if the picture of `auto` is not, byte for byte, the picture of `ga` ([what each precision does, and how it is checked](doc/MANUAL.md#precision)).

## Accuracy

Bemu targets demo emulation, not gaming pleasure. It is checked against test suites, real machines and other emulators:

- [**Shaker**](https://shaker.logonsystem.eu), the CRTC and Gate Array test suite by Longshot (Logon System), on CRTC 0 to 4, compared with its reference pictures.
- **ACID tests**, by Kevin Thacker (arnoldemu), who ran them on real machines: Gate Array, PPI, PSG, Z80, CRTC status registers and ROM selection ([the binaries and what they test](tests/fixtures/acid/README.md)). Eight of the nine programs are run. Their tests pass except one interrupt timing test (HSYNC width) and two ASIC CRTC tests that also fail on Kevin's real 6128+. The Gate Array I/O decode test gives no result, and the long CRTC program is not run.
- **CLAUDESTRAD test discs**: 41 small discs, each isolating one behaviour (interrupt position, `HALT`, ink timing, FDC, PSG, CPC+ DMA...). bemu's screens are compared with CLAUDESTRAD's, another emulator, and with photos of real CPCs. Where the two disagree, the real machine wins.
- **Demos**, pixel for pixel, against four AMSpiriT Lite shots of each: Onescreen Colonies #3 is identical. #0 (2 pixels) and #2 (757 to 1063, of 208,128) differ at the edges of some inks; #1 differs more, its logo wavy and its picture 6 pixels aside. AMSpiriT is not a real CPC either: [photos of a real screen are wanted](https://github.com/rgiot/bemu/issues/438) to tell which is right ([details](validation/demos/README.md)).

It is not perfect: some tests and demos still differ from a real CPC. The [demo notes](validation/demos/README.md) record known differences, and bug reports with a disc image are welcome.

## Download

The [**releases**](https://github.com/rgiot/bemu/releases) have the same files as below, and [what changed](CHANGELOG.md) in each.

Development builds, refreshed after each change to the main branch ([all files](https://github.com/rgiot/bemu/releases/tag/latest)):

| Platform | Download |
|---|---|
| Linux x86-64 | [**bemu-linux-x86_64.tar.gz**](https://github.com/rgiot/bemu/releases/download/latest/bemu-linux-x86_64.tar.gz) |
| macOS ARM64 | [**bemu-macos-arm64.app.zip**](https://github.com/rgiot/bemu/releases/download/latest/bemu-macos-arm64.app.zip), the application; [the program alone](https://github.com/rgiot/bemu/releases/download/latest/bemu-macos-arm64.tar.gz), for the terminal ([first start](doc/MANUAL.md#on-a-mac)) |
| Windows x86-64 | [**bemu-windows-x86_64.zip**](https://github.com/rgiot/bemu/releases/download/latest/bemu-windows-x86_64.zip) |
| Windows ARM64 | [**bemu-windows-aarch64.zip**](https://github.com/rgiot/bemu/releases/download/latest/bemu-windows-aarch64.zip) |
| Android | [bemu-droid.apk](https://github.com/rgiot/bemu/releases/download/latest/bemu-droid.apk) ([about](bemu-droid/README.md)) |
| Web | [bemu-web.zip](https://github.com/rgiot/bemu/releases/download/latest/bemu-web.zip), a WebAssembly library to embed a CPC in any page ([about](bemu-web/README.md)) |
| RetroArch | libretro core: [Linux](https://github.com/rgiot/bemu/releases/download/latest/bemu-libretro-linux-x86_64.tar.gz), [macOS](https://github.com/rgiot/bemu/releases/download/latest/bemu-libretro-macos-arm64.tar.gz), [Windows](https://github.com/rgiot/bemu/releases/download/latest/bemu-libretro-windows-x86_64.zip), [Windows ARM64](https://github.com/rgiot/bemu/releases/download/latest/bemu-libretro-windows-aarch64.zip) |

The ROMs are built in: one file is all you need.

## Quick start

```sh
bemu                                       # a CPC 6128
bemu --dsk demo.dsk --autorun              # start a disc
bemu --cart game.cpr                       # a CPC+ cartridge (or an .xpr, a .cro)
bemu --model 464 --ram 128 --ddi           # an expanded 464
bemu --crtc 1 --dsk demo.dsk --autorun     # choose the CRTC
bemu --debug-server --sna prog.sna --watch # while you code
claude mcp add bemu -- bemu --mcp game.dsk # an assistant drives the debugger
```

To build from source:

```sh
git clone https://github.com/rgiot/bemu.git
cd bemu && cargo run --release
```

[cpclib](https://github.com/cpcsdk/rust.cpclib), which bemu is built with, is taken at a commit of its repository (`rev`, in `Cargo.toml`). To try another state of cpclib, check it out next to bemu under the name `rust.cpcdemotools` and build with `cargo --config .cargo/cpclib-local.toml run --release`.

On Linux, install the development packages of ALSA, udev, X11, xkbcommon and Wayland first.

The [**manual**](doc/MANUAL.md) covers the machines, discs, menus, debugger, debug API, [MCP server](doc/MANUAL.md#mcp-an-assistant-drives-the-debugger), sound, video capture and keyboard.

## Credits

- **CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium, by Longshot (CC BY-NC-ND 4.0).** The [Compendium](https://shaker.logonsystem.eu) (ACCC in the sources, which quote its section numbers) is licensed under [CC BY-NC-ND 4.0](https://creativecommons.org/licenses/by-nc-nd/4.0/); bemu's code keeps its own licence.
- **Shaker**, the test suite of the CRTC and the Gate Array, by Longshot (Logon System): <https://shaker.logonsystem.eu>.
- **CSL and SSM**, the script language and the screenshot codes that play such a suite without a hand on the keyboard: specified by Longshot (Logon System).
- **CRO**, the container of ROMs: a format of [Logon System](https://github.com/Logon-System/CRO-Format), with the group commands its integration guide describes.
- **The Gate Array 40010** follows the schematic Gerald drew from the chip's die ([doc/40010-simplified_V03.pdf](doc/40010-simplified_V03.pdf)).

## Licence

- **Source code**: [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
- **Binaries** (desktop and Android): [GPL 3](LICENSE-GPL-3.0), because they link the HxC floppy library. The web package does not contain it.
- **ROMs and libraries** keep their own licences: see [NOTICE.md](NOTICE.md). Some may not be used for profit, so **bemu's binaries must be given away, not sold**.

Unless you explicitly state otherwise, any contribution you submit for inclusion in bemu is dual-licensed as above, without any additional terms or conditions.

The demos and games shown belong to their authors.

---

*This README has been fully generated by Claude.*
