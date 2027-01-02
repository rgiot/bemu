# Changes

The release's page shows the section of its version.

## 1.0.0

The first release. Until now there were only development builds.

- **The machines**: CPC 464, 664, 6128, 464+, 6128+ and GX4000, every CRTC (0 to 4), three Gate
  Arrays, the CPC+ ASIC, up to 576K of RAM; the ROMs and the keyboard of each country Amstrad made them
  for (English, French, Spanish, Danish).
- **Media**: discs (DSK, HFE), cartridges (CPR, XPR), containers of ROMs (CRO), snapshots, tapes (CDT, WAV, VOC), BASIC and
  binary files, straight from an archive.
- **Expansions**: Albireo, C4CPC, CPC Booster+, Dandanator, Digiblaster, DMP2000, Gotek, Hackit, M4,
  Mirage Imager, MultiPlay, Multiface II, Nova, PicoGX, Play2CPC, PlayCity, ULIfAC, Vortex's RAM card
  (SP 64 to SP 512), the Virtual Net 96's device and the crossed link cable (played over the network by
  several bemus), Willy, X-MASS, X-MEM, three speech synthesisers, mice and a light gun.
- **For developers**: debugger windows, a kept past to step back in, breakpoints with conditions,
  a profiler, a BASIC debugger, an HTTP debug API, an MCP server for assistants (`--mcp`), an
  assembler, `bndbuild` projects, CSL scripts.
- **The bndbuild window**: a triangle in the margin runs a rule or one of its commands, the targets and the
  sources are followed with Ctrl (Cmd) and a click, the log has its colours, and a rule that starts bemu
  plays what it made in the window already open.
- **Pokes**: bytes held, `.pok` files, the finder of a byte, and the pokes of some 400 games downloaded
  from WinAPE, listed for the game in memory.
- **Online catalogues**: demos and games searched on Demozoo, Pouet, NVG, CPCRulez and CPC Power
  together, in one list with their pictures, and started with one button.
- **The BASIC program window**: lines numbered as they are begun, the line of an error shown with its
  reason, RUN that works from `AUTO` too.
- **Counters and variables**: count NOPs, lines, frames, syncs, interrupts, or each time an
  expression becomes true, reset by any of these; a right click on a label counts its runs.
  Breakpoints, counters and watches share one expression language, with the registers, the
  counters, the variables and the program's labels, completed as they are typed.
- **Programs**: Linux x86-64, macOS ARM64, Windows x86-64 and ARM64, Android, a libretro core, and
  a WebAssembly library for web pages.
- **Updates**: `--update` and Help > Update replace bemu by its last release.

Some tests and demos still differ from a real CPC: see the README's
[Accuracy](https://github.com/rgiot/bemu/blob/master/README.md#accuracy).
