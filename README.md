<div align="center">

# bemu

**The Benediction emulator: an Amstrad CPC and CPC+ emulator in Rust, built for demo makers.**

[![Build](https://github.com/rgiot/bemu/actions/workflows/build.yml/badge.svg?branch=master)](https://github.com/rgiot/bemu/actions/workflows/build.yml?query=branch%3Amaster)
![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20Android%20%7C%20Web%20%7C%20libretro-blue)
![Licence](https://img.shields.io/badge/source-MIT%20or%20Apache--2.0-green)

<img src="doc/screenshots/hbl.webp" width="768" alt="The HBL intro by Benediction running in bemu">

*The HBL intro by Benediction*

**[Try it in your browser](https://rgiot.github.io/bemu/)** · [Features](#features) · [Screenshots](#screenshots) · [Accuracy](#accuracy) · [Download](#download) · [Quick start](#quick-start) · [Manual](doc/MANUAL.md)

</div>

## Features

### The machine

- **Every model**: CPC 464, 664, 6128, 464+, 6128+ and GX4000.
- **Every CRTC**, types 0 to 4, and the three Gate Arrays (40007, 40008, 40010).
- **The CPC+ ASIC**: 4096 colours, sprites, soft scroll, screen split, programmable raster interrupt, DMA sound.
- **Up to 576K** of RAM. The CRTC, RAM and expansion cards can be changed while the machine runs.

### Media

- **Discs**: DSK, extended DSK and HFE (including protections and weak bits).
- **Drives**: 3", 3.5" and Gotek.
- **Cartridges** (CPR) and **snapshots** (SNA).
- **Tapes** (CDT/TZX).
- **AMSDOS files**: load or run a BASIC or binary file directly, or copy it onto a disc.
- Open any of these straight from an archive. `--autorun` finds the program on the disc and starts it.

### Expansions

- Albireo
- CPC Booster+
- C4CPC and PicoGX (CPC+ flash cartridges, their SD card a folder)
- Dandanator Mini
- Digiblaster
- DMP2000 printer, which prints to PNG pages
- Kempston mouse, AMX mouse, Gunstick (light gun)
- M4 board, with Wi-Fi
- Multiface II (its ROM not included)
- Nova
- PlayCity
- Willy: OPL3 and General MIDI

### Operating systems

Built into the executable:

- SymbOS
- UniDOS

### Applications

Built into the executable:

- Orgams, the assembler

### For developers

> **bemu does not edit source code.** Write and build with the tools made for it: [cpclib](https://github.com/cpcsdk/rust.cpclib)'s VS Code extension (cpclib-vscode) and `bndbuild`, or any other cross-development workflow. bemu runs and debugs what they produce.

- **Debugger windows**: registers, disassembly with the cost of each instruction in NOPs, memory, watches, call stack, CRTC, Gate Array, PSG and FDC.
- **A disc viewer** that draws each track and sector as the drive turns.
- **Breakpoints** on code, memory, I/O and raster position, with conditions in ACE's language, and NOP counters between two points.
- **A BASIC debugger**: step by statement, stop at a line.
- **An HTTP debug API** compatible with AMSpiriT Lite, documented by the emulator itself (OpenAPI).
- **A beam overlay** showing where on screen the CPU wrote to the CRTC and Gate Array.
- **Edit, assemble, see**: `--watch` reloads your disc or snapshot when the file changes.
- **Automation**: headless runs, CSL scripts, screenshots, and recording to video, WAV or YM.

### Comfort

CRT monitors drawn by the GPU (colour, green, grey, with curvature and afterglow), a flat panel that goes black when a demo leaves 50 Hz, a menu bar and a command palette (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>), symbolic or positional keyboard, and your last session restored at start.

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

### Operating systems and applications

| | | |
|:---:|:---:|:---:|
| <img src="doc/screenshots/symbos.jpg" width="270"><br>*SymbOS on an M4* | <img src="doc/screenshots/unidos.jpg" width="270"><br>*UniDOS on an Albireo* | <img src="doc/screenshots/orgams.jpg" width="270"><br>*Orgams* |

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

bemu steps the machine at 16 MHz, one tick of the Gate Array at a time (`--precision ga`). `nop` takes short cuts and makes the picture a character of the CRTC at a time: the same program and the same sound for about three times fewer instructions of the host, but not always the same picture. `auto`, the default in the window, takes the same short cuts on a CPC and runs the Gate Array's own pixel logic only for the few ticks that need it. A CPC+ at `auto` is stepped on every tick.

The same demo 15 seconds later, a detail of its picture enlarged 15 times:

| | | |
|:---:|:---:|:---:|
| <img src="doc/screenshots/precision-ga.png" width="270"><br>*`ga`: the reference<br>235 million instructions* | <img src="doc/screenshots/precision-nop.png" width="270"><br>*`nop`: two blocks are a pixel wider on their left (the second from the top, the last but one)<br>80 million* | <img src="doc/screenshots/precision-auto.png" width="270"><br>*`auto`: the picture of `ga`<br>81 million* |

The demo changes the screen mode where an HSYNC ends, while a byte is going through the Gate Array's shift register: for a pixel the chip is between two shift rates, which `nop` does not follow. The instructions are the host's to emulate that one frame (with its raw picture rendered and written: 299, 124 and 124 million); over the 75 seconds of the demo up to it, 865, 255 and 255 billion. `make -C doc/screenshots` retakes these pictures with the others, and fails if the picture of `auto` is not, byte for byte, the picture of `ga` ([what each precision does, and how it is checked](doc/MANUAL.md#precision)).

## Accuracy

Bemu targets demo emulation, not gaming pleasure. It is checked against test suites, real machines and other emulators:

- [**Shaker**](https://shaker.logonsystem.eu), the CRTC test suite, on CRTC 0 to 4, compared with its reference pictures.
- **ACID tests**, by Kevin Thacker (arnoldemu), who ran them on real machines: Gate Array, PPI, PSG, Z80, CRTC status registers and ROM selection ([the binaries and what they test](tests/fixtures/acid/README.md)). Eight of the nine programs are run. Their tests pass except one interrupt timing test (HSYNC width) and two ASIC CRTC tests that also fail on Kevin's real 6128+. The Gate Array I/O decode test gives no result, and the long CRTC program is not run.
- **CLAUDESTRAD test discs**: 41 small discs, each isolating one behaviour (interrupt position, `HALT`, ink timing, FDC, PSG, CPC+ DMA...). bemu's screens are compared with CLAUDESTRAD's, another emulator, and with photos of real CPCs. Where the two disagree, the real machine wins.
- **Demos**, pixel for pixel: Onescreen Colonies #0, #2 and #3 have an identical frame for each of the 40 AMSpiriT Lite reference shots ([details](validation/demos/README.md)).

It is not perfect: some tests and demos still differ from a real CPC. The [demo notes](validation/demos/README.md) record known differences, and bug reports with a disc image are welcome.

## Download

Development builds, refreshed after each change to the main branch ([all files](https://github.com/rgiot/bemu/releases/tag/latest)):

| Platform | Download |
|---|---|
| Linux x86-64 | [**bemu-linux-x86_64.tar.gz**](https://github.com/rgiot/bemu/releases/download/latest/bemu-linux-x86_64.tar.gz) |
| macOS ARM64 | [**bemu-macos-arm64.tar.gz**](https://github.com/rgiot/bemu/releases/download/latest/bemu-macos-arm64.tar.gz) |
| Windows x86-64 | [**bemu-windows-x86_64.zip**](https://github.com/rgiot/bemu/releases/download/latest/bemu-windows-x86_64.zip) |
| Android | [bemu-droid.apk](https://github.com/rgiot/bemu/releases/download/latest/bemu-droid.apk) ([about](bemu-droid/README.md)) |
| Web | [bemu-web.zip](https://github.com/rgiot/bemu/releases/download/latest/bemu-web.zip), a WebAssembly library to embed a CPC in any page ([about](bemu-web/README.md)) |
| RetroArch | libretro core: [Linux](https://github.com/rgiot/bemu/releases/download/latest/bemu-libretro-linux-x86_64.tar.gz), [macOS](https://github.com/rgiot/bemu/releases/download/latest/bemu-libretro-macos-arm64.tar.gz), [Windows](https://github.com/rgiot/bemu/releases/download/latest/bemu-libretro-windows-x86_64.zip) |

The ROMs are built in: one file is all you need.

## Quick start

```sh
bemu                                       # a CPC 6128
bemu --dsk demo.dsk --autorun              # start a disc
bemu --cart game.cpr                       # a CPC+ cartridge
bemu --model 464 --ram 128 --ddi           # an expanded 464
bemu --crtc 1 --dsk demo.dsk --autorun     # choose the CRTC
bemu --debug-server --sna prog.sna --watch # while you code
```

To build from source, check out [cpclib](https://github.com/cpcsdk/rust.cpclib) next to bemu, under the name `rust.cpcdemotools`:

```sh
git clone https://github.com/rgiot/bemu.git
git clone --recursive https://github.com/cpcsdk/rust.cpclib.git rust.cpcdemotools
cd bemu && cargo run --release
```

On Linux, install the development packages of ALSA, udev, X11, xkbcommon and Wayland first.

The [**manual**](doc/MANUAL.md) covers the machines, discs, menus, debugger, debug API, sound, video capture and keyboard.

## Licence

- **Source code**: [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
- **Binaries** (desktop and Android): [GPL 3](LICENSE-GPL-3.0), because they link the HxC floppy library. The web package does not contain it.
- **ROMs and libraries** keep their own licences: see [NOTICE.md](NOTICE.md). Some may not be used for profit, so **bemu's binaries must be given away, not sold**.

Unless you explicitly state otherwise, any contribution you submit for inclusion in bemu is dual-licensed as above, without any additional terms or conditions.

The demos and games shown belong to their authors.

---

*This README has been fully generated by Claude.*
