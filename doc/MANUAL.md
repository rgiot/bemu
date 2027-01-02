# bemu manual

[Back to the README](../README.md). `bemu --help` lists every option.

## Downloads

The **Build distributions** workflow runs on pushes, pull requests and manual dispatch. Download
its artifacts from a successful run's **Artifacts** section in GitHub Actions: Linux x86-64,
macOS ARM64 and Windows x86-64 archives contain the executable; `bemu-web` contains the web
package and demo; `bemu-android` contains the Android app, bemu-droid (its release and debug
APKs). Extract the Unix tarballs to preserve executable permissions. Artifacts expire according
to the repository's Actions retention policy.

On Linux, bemu in the desktop's menu, with its icon (Wayland's taskbars have it from there only): put
`bemu` in the `PATH`, and copy the archive's `share` folder in `~/.local`.

The builds take cpclib (`cpcsdk/rust.cpclib`) from crates.io, at the version of the lock files.
See [NOTICE.md](../NOTICE.md) for the bundled ROMs and library licences.
The web demo must be served over HTTP, as described in [bemu-web/README.md](../bemu-web/README.md). The Android
app, bemu-droid, is described in [bemu-droid/README.md](../bemu-droid/README.md). `bemu-libretro` is a libretro core (RetroArch...): `cd crates/bemu-libretro && cargo build --release`, then `retroarch -L target/release/libbemu_libretro.dylib game.dsk`; its options are the model, the CRTC, the language, the autorun and the group of a CRO.

### On a Mac

`bemu-macos-arm64.app.zip` holds `bemu.app`, to put in Applications; `bemu-macos-arm64.tar.gz` the program
alone. They are the same bemu. Neither has a certificate of Apple's: macOS refuses a downloaded one at its
first start, until it is allowed in System Settings > Privacy & Security, or with
`xattr -dr com.apple.quarantine bemu.app`.

The application takes the options of the command line (its files by their whole path with `open`, and `open -n` when a
bemu runs already, for another one):

```sh
/Applications/bemu.app/Contents/MacOS/bemu --dsk demo.dsk --autorun
open -a bemu --args --dsk "$PWD/demo.dsk" --autorun
open -a bemu demo.dsk                      # as File > Open file
```

A disc, a tape, a snapshot or a cartridge opens with bemu from the Finder too (Open With), or dropped on
its icon.

`--update` works from the application too: its program is replaced and it is signed again.

The menus are in the Mac's menu bar. Tools > Menus in the Mac's menu bar (in the Preferences too) puts them
in bemu's window instead, and back; the choice is kept. The CPC waits while one of the Mac's menus is open.
Cmd+O opens a file, Cmd+, the Preferences; Cmd+W closes a window other than the main one; Cmd+Q quits as
File > Exit does (a disc not saved is asked about).

## Running the emulator

Use the example binary below to test the emulator:

```sh
cargo run --example emulator
```

### Machines

`--model 464|664|6128` (default 6128; the CPC+ below) picks the firmware and BASIC (1.0 on the
464, 1.1 on the others). The 464 and 664 have 64K: `--ram 128` (up to 576)
adds a RAM expansion, banked through the same `&7Fxx` register as the 6128's
second 64K. The 664 and 6128 have a disc interface; `--ddi` adds a DDI-1
(AMSDOS and the FDC) to a 464, and `--no-disc` removes it. A snapshot
(version 2 or later) runs on the model it was taken on, with its extra RAM
as an expansion on a 464/664. In the library:
`MotherboardBuilder::set_model`, `set_extra_ram_pages`, `set_disc_interface`.

```sh
cargo run --release -- --model 464 --ram 128 --ddi --dsk game.dsk
```

### Precision

The machine is stepped at 16 MHz, a tick of the Gate Array at a time, every chip wired to the
others by its pins. `--precision auto|ga|nop` (Machine > Precision, and the status bar) says how
finely:

| Precision | How the machine is stepped | What it gives |
|---|---|---|
| `ga` | every tick of the Gate Array | the reference |
| `nop` | by short cuts: the Z80 a T-state at a time, the CRTC's character, the FDC and the PSG once per microsecond, the picture made a character of the CRTC (a NOP's worth, 16 ticks) at a time and sent to the monitor 16 ticks in a row, the chips' pins followed an instruction at a time; the ticks' own code during an I/O cycle and while a sync goes through the CRTC or the Gate Array | the same program, the same sound and the same syncs; the picture of `ga` but where something moves inside a character of the CRTC |
| `auto` | by the short cuts of `nop`, with the Gate Array's own pixel logic run at 16 MHz for the few ticks a character at a time does not give; as `nop` when the host says so | the picture of `ga`; that of `nop` where the host cannot afford more |

`nop` runs the same program as `ga`: after every instruction the two machines have the same
state, but for what only the Gate Array's pixels read, and gave the monitor the same syncs on the
same ticks, and their sound samples are equal to the bit (`tests/precision.rs` on the firmware; `tests/precision_scripts.rs` on the games of
`validation/games`, and on the demos of `validation/demos` with
`cargo test --test it precision_scripts:: -- --ignored`;
`cargo run --release --example shadow -- script.csl` for a whole script, which counts the frames
whose picture differs and saves them, and with `--explain` names the first instruction they
differ in). A pen still takes the ink of its own tick (a raster bar is
where `ga` shows it), a byte written while it is shown is the byte seen, and each of the two
bytes of a character has its own DISPEN (the half characters of a CRTC 0 or 2, as on the first
line of a screen hidden with an R6 of 0), the one a write to the CRTC leaves it with if it comes
before the Gate Array takes the byte, and a mode taken while a byte is displayed (an HSYNC
that ends inside the display) is followed: each pen on its way is looked up again in the new
mode, its byte shifted at the old rate and then at the new one. Nothing in `nop` is stepped
more often than once per microsecond: what it does not follow is what the Gate Array's pixel
clock alone tells, the pixel or two where the chip's video control is between two shift
rates after such a mode, a mode 2 taken or left inside a pixel, a write to the CRTC that
moves its address in the middle of a character. On a CPC+ the
ASIC is given the pens of a character at once, and those still on their way are scrolled again
when a write moves the soft scroll or the extended border inside a line (the pixels the scroll
brings out from under the left border included); each pen takes the sprite in front of it, its
palette's colour and the pixels a CPU access to a sprite loses on the tick `ga` does (Roudoudou's
seven test cartridges have the picture of `ga` on every frame). The sound DMA runs in the ASIC's
microsecond: only a LOAD, which takes the PSG's pins, needs the ticks' own code. Barbar, Eerie
Forest, (re)Wired, the CRTC 3 demo, Sonic and Prehistorik II have the picture and the sound of
`ga` throughout their scripts; 108 frames of 8541 of Shaker's module A on a CRTC 3 differ, and
do not at `auto`. The screens of Shaker that differ, all in its tests AR and BI, are listed in
`validation/precision`, with a script for each CRTC. Of the demos
of `validation/demos`, 35 scripts have the picture of `ga` on every frame, those of the
Onescreen Colonies of Vanity and (re)Wired on a 6128 Plus among them; Horny Bytes Lovers has it
on all but 992 of its 6642 frames and Scroll Factory on all but 988 of 7922 (a pixel, or a
column of one, on a few lines). With a Gate Array 40007 more is lost: up to 182 pixels of a frame, on
44 lines, in 1800 frames of Horny Bytes Lovers, and 128 in 996 of Overflow Preview's (`auto` has
the picture of `ga` on all of them). A 6128 at the BASIC prompt takes 6.4 times fewer
instructions of the host at `nop` than at `ga`, run a frame at a time; the four games of
`validation/games`, played, 5.9 to 6.3 times; demos that write to the CRTC or the Gate Array on
every line, 4.3 (Borderline, The Amazing Megademo) to 5.8 times (Horny Bytes Lovers); a 6128 Plus
3.7 to 4.1 times (the CRTC 3 demo, Sonic, its BASIC prompt). Where the CRTC only counts and the Gate
Array's outputs are steady, the Z80 of a CPC with no card runs alone, a memory cycle at a time,
and the other chips have their microseconds in a row before anything they do could be seen, or
a byte about to be shown is written. What `nop` still does on the ticks' own code is the start
and the end of a sync, a write to the CRTC that moves one, and an interrupt's acknowledge.

In the code, what only `nop` may use is named `shortcut_`, says so in its comment, and takes a
permit (`bemu_base::shortcut::Shortcuts`) that only the stepper of `nop` is given: the code of
`ga` has none, so a short cut written into it does not compile. The code the two share is
generic over the way of stepping (`Stepping`, one of two types and no other): it is compiled
once for each, and `ga` tests nothing as it runs. The precision is looked at once per
instruction, where the permit is made. Tests read the sources for the rule
(`shortcut_rules` in `bemu-core`): the names and the comments, a permit under another
parameter name or kept in a field, the one place of the repository that makes one, the list
of the shared functions that ask their way of stepping. The four crates the machine is stepped
in forbid unsafe code, which could make a permit out of nothing. On a 6128 at the BASIC
prompt `ga` takes 9 % fewer instructions of the host than before `nop` existed, with the same
picture, sound and RAM.

`auto` is `nop` with the detail of the picture kept. It takes the same short cuts, on a CPC, a
cost-down CPC and a CPC+, and where a mode is taken inside the display it runs the Gate Array's own
video control and shift register, off the chip, at 16 MHz over the bytes on their way: a few
ticks, where they are needed. It costs what `nop` costs: even in Horny Bytes Lovers, which needs those
ticks in 992 of its 6642 frames, they add 0.1 %. It showed the picture of `ga` on every
frame of the 160 scripts it was compared on: the demos, the games, the test programs and
Shaker's five modules on each CRTC, 1.3 million frames, 260,000 of them a CPC+'s
(`cargo run --release --example shadow -- script.csl --precision auto`). A machine that goes from the short cuts back to the ticks (a card plugged
in, a watch set by a debugger) has the pixels of its next character or two as the ticks last
left them.

The status bar says how much of an `auto` is `nop`: `auto, 94 % nop` is the share of the Z80's
T-states, over the last second, that were one step instead of four ticks of the Gate Array. The
curve beside it is the rest, on the ticks: a column of a pixel for each of the last 100 frames,
as high as the frame's share. Its top is 25 %, most programs of a CPC needing 1 to 15 %, or 100 %
once a frame shown is above (the text under the pointer says which). A sync edge, a write to the CRTC that moves one or an interrupt puts a T-state on the ticks,
and on a CPC+ a LOAD of the sound DMA. (The ticks its pixels alone are given where a mode is taken inside
the display are not counted.)

`auto` gives up its detail only because the host says so, and says it:

- faster than a CPC (Machine > Speed above 100 %, the maximum), `auto` runs as `nop`; a video
  or a series of pictures being recorded, and the debugger, keep the picture of the ticks;
- on a host that does not keep up with real time for half a second, `auto` runs as `nop` until an
  estimate of what the detail costs fits a frame again; the status bar then reads
  `auto, too slow`. The detail of the picture is the first thing a slow host gives up, before the
  CRT's rendering (Android) and the picture of some frames (Video > Skip frames when too slow).

The window starts at `auto`, as do the web page, the Android app and the libretro core
(`precision` in their settings; a web page changes it on the running machine with
`setPrecision()`, and the site's validation and light tabs have a menu for it: 16 MHz is `ga`,
4 MHz is `nop`, and `auto`); a script, a screenshot, a recording made without the window and
the library's `MotherboardBuilder` start at `ga` (`BEMU_PRECISION` changes that default, for the
test suites). A CSL script is played at the precision of its host, whatever machine it asks for:
`--csl` with `--precision` on the command line; in the window and on a web page, the precision
of the machine that runs when the script starts, and the one chosen since (Machine > Precision,
`setPrecision()`) while it plays. The script's `reset`, which builds its machine again (another
CRTC, a CPC+), keeps it, and so does the machine left when the script ends. A device on the joystick port
is looked at on every tick: the machine is then stepped as `ga` whatever is chosen, and the
status bar reads `ga (device)`. So is a machine whose syncs a debugger watches (`ga (watch)`).
The RAM expansions, up to the cards of 4M, and what is on the printer port (a printer, a
Digiblaster) do not need it. Nor does a card on the expansion port while it only waits for the
program to talk to it; the machine goes through every tick, at `nop` and at `auto`, while the
card has more to do: a PlayCity whose timers count (but the one that clocks its sound chips), an
M4 whose ROM is paged in, a Hackit whose ROM is, a Nova, a Multiface or a Mirage Imager in the memory,
a Dandanator always, a Vortex RAM card while one of its halves or its ROM is in the memory, a ULIfAC
while one of its ROMs is. The
precision is not part of the
machine's state: a snapshot, a saved state or the past kept for a step back made under one runs
under another. In the library: `MotherboardBuilder::set_precision`, `Motherboard::set_precision`,
`set_fallback` (the host's word on its speed) and `precision_shown`.

### CPC+ and GX4000

`--model 6128plus|464plus|gx4000` is a CPC+: its ASIC (`crates/bemu-chips/src/asic.rs`) replaces the CRTC
(always type 3), the Gate Array, the PAL and the PPI, and a cartridge replaces the ROMs. The
6128+ has 128K and a disc interface, the 464+ and the GX4000 64K (Arnold V specification).
The system cartridge (firmware, BASIC, AMSDOS, without the menu and the game of Amstrad's; `--language fr` or `es` for
another country's) is built in; `--cart game.cpr` (or a `.xpr`, a `.cro`, or a zip archive, `archive.zip#game.cpr`) puts another one in the slot
and makes the machine a 6128+ unless `--model` names another CPC+. In a CSL script:
`cpc_model 4|5|6` and `rom_config C 0 'game.cpr'` (or `'game.xpr'`; `rom_dir`), at the next `reset`.

```sh
cargo run --release -- --cart sonic.cpr
cargo run --release -- --cart validation/demos/tactical_transmissions/tactical_tracker.xpr
cargo run --release -- --model 6128plus --dsk demo.dsk   # RUN"
```

A cartridge of more than 512K, which no Amstrad machine knows, works as in ACE-DL: it is in slots of
512K, and reading one of the last bytes of page 0 (`&3FFF` for the first slot, `&3FFE` for the
second, and so on) puts another slot there, with its own page 0. A reset goes back to the first slot.

Three formats of cartridge files are read, wherever a cartridge goes in (`--cart`, the File menu, a file
dropped on the window, a zip archive, a CSL script, the debug server, the Play2CPC and the PicoGX), and
told apart by what they hold, not by their names:

- `.cpr`, the usual one: up to 100 pages of 16K (1.6 MB);
- `.xpr`, ACE-DL's extended format, for larger cartridges: bemu takes up to 1024 pages (16 MB). The file
  can say that its slots are of fewer than 32 pages.

- `.cro`, a container of ROMs (<https://github.com/Logon-System/CRO-Format>): see below.

In the machine's own slot they are read only. The C4CPC takes no `.xpr`.

#### CRO files

A CRO holds groups. Each is a cartridge, or a set of ROMs: a lower one, upper ones with their slots, the
one of a Multiface II. bemu asks which group to put in the machine when there are several, and lists
them in File > CRO group to change; `games.cro#3`, wherever a file is named, is the group number 3:

```sh
bemu --cart games.cro#3
bemu --rom 6=tools.cro#0:2                    # the ROM 2 (from 0) of the group 0
bemu --rom 6=tools.cro#0:UTOPIA               # the same, by its name
```

- A cartridge makes the machine a CPC+, a set of ROMs with a lower one makes it a CPC: the one the group
  is for, when the file says so, and the machine there already when it is one of them. The message says it.
- The ROMs of a set take their slots, and leave them when another group is put in their place. AMSDOS
  comes with a disc interface.
- Where one ROM is asked (Machine > ROMs, the cards), a CRO gives one of its ROMs; bemu lists them.
- The Android app and the web page's demo ask too; the libretro core has a core option for it (Group of a
  CRO), and says which one it started.
- A program can ask which group is there and put another one, by the reads of page 0 the format's guide
  describes ([the commands](#picogx)).
- A CSL script has them too: `rom_config C 0 'games.cro#3'`, `rom_config U 6 'tools.cro#0:2'`,
  `rom_config L 0 'os.cro#0:0'` and `rom_config M 0 'mf2.rom'`. It has to say the group when there are
  several.

`crocli`, of [cpclib](https://github.com/cpcsdk/rust.cpclib), makes, shows and takes apart these files.
The ROMs bemu comes with are in CRO files too, made when it is built (`crates/bemu-roms/build.rs`).
Those of the CPC are those Logon System published with the format (`CPC_CLASSIC_ROMS.cro` and the
`CPC_PLUS_6128_BASIC ONLY` cartridges): every country Amstrad made ROMs for, which
Machine > ROM language or `--language` choose. The 464 and the 6128 have English, French, Spanish and Danish ones, the
CPC+ English, French and Spanish ones, the 664 English ones. A firmware loaded from a file (`CPC_CLASSIC_464_DAN.cro`)
sets the language too: typed text and keys follow it.

What the ASIC adds is emulated: the lock (the sequence on `&BCxx`), RMR2 (`&7Fxx`, `&A0-&BF`:
the cartridge page of the lower ROM, where it is, the register page at `&4000`), the cartridge
pages at `&C000` (`&DFxx`, `&80-&9F`), the 32 colours of 4096, the 16 sprites, the soft scroll
(horizontal, vertical, the wider border), the screen split, the programmable raster interrupt,
the vectored interrupts (IVR, DCSR) and the 3 sound DMA channels. Not yet: what an `IN` on the
Gate Array or CRTC ports writes on a CPC+, the snapshot's `CPC+` chunk, the analogue
joysticks (they read as nothing plugged), the vectored interrupt bug.

### Discs and drives

`--dsk` (drive A) and `--dsk-b` take a DSK or extended DSK, an HFE image, or a zip archive:
`--dsk games.zip` takes its first DSK/HFE file, `--dsk 'games.zip#Disk 1 side B.dsk'` that file of
the archive. The same names work in a CSL `disk_insert`, with `--watch` (the archive is watched)
and in the debug server's `/api/media`.

An HFE image (version 1 or 3) stays what it is, the MFM bits of each track. It is read, decoded and
written through the HxC floppy library (the `hxcfe` crate, `src/hfe.rs`): the FDC reads the sectors
the library finds on each track, where they lie on it (CRC errors, deleted or missing marks, weak
bits of HFE v3 as they are), sector writes go through the library and Format Track writes the whole
track.

The disc editor (Tools > Disc tools > Disc editor) shows a disc image it opens itself (Open…, or a
DSK or HFE dropped on it), or a new one: it is in no drive, and the CPC keeps the discs it has. Its
changes are in its file once saved (Save, Save as…): it asks before they are lost. Insert in A or B puts it in a
drive, where nothing starts. The Drive A and Drive B tabs show the discs of the drives, and files are copied
from any of the three to another. File > Drive A > Disc editor… opens it on that drive.

It lists the files of the disc. For the disc of a drive, the ▶ before
a BASIC or binary program (or Run) restarts the CPC and `RUN"`s it, `|B` and `|USER` typed first
where needed; a binary with no execution address cannot be run. A double-click (or View) opens the
file in the Viewer tab: a BASIC program's listing, an ASCII file's text, or the bytes in
hexadecimal. A protected BASIC program runs but is not listed.

`--save-discs` writes the discs back to their files when the CPC wrote to them: when the drive
motor stops, when another disc replaces it and at the end. An HFE is saved as HFE v3, a DSK as an
extended DSK, a disc taken from a zip archive replaces its entry (the other files are kept).

Without it, the window asks before a disc the CPC or the disc editor wrote to is lost (another one
inserted, the disc taken out, the end): Save, Save as..., Don't save or Cancel. A script and the
debug server are not asked.

Drives are 3" ones by default, as on a 664/6128 and the DDI-1's FD-1: one head, so the FDC's side
select is ignored and the side read is the side put up; right Alt+F1 in the window turns the disc of drive A
over (right Alt+Shift+F1: drive B), which reads the other side of a double-sided image. `--drive-a 3.5`
(`--drive-b 3.5`) makes it a double-sided 3.5" drive: the FDC selects the side, multi-track
commands go on with side 1, and the head reaches track 82 (42 on a 3" drive). As on a CPC, a 3.5" drive
forces the READY line of both drives: a command on a drive with no disc, or its motor off, never
ends, and Sense Drive Status does not tell of the second side. The debug server's `POST /api/drive?drive=0&kind=3.5` and `&flip=1` do the
same. `validation/demos/batman` has both: the 3" set and the one disc version for a 3.5" drive.

```sh
cargo run --release -- --drive-a 3.5 --dsk 'batman_forever.zip#Batman Forever (One disk version).dsk'
```

A CPC has one drive: Sense Drive Status finds a 3" drive B once a disc is in it, a 3.5" one always.

File > Drive A > Write protect (`drive-a-write-protect-toggle`, drive B too) opens the write-protect tab
of the disc: the CPC cannot write on it nor format it. A disc comes in with its tab closed, and the
image file does not keep it.

The FDC (a NEC uPD765A, `crates/bemu-chips/src/fdc/`) takes the time of the real one over each
part of a command, polls the drives every 2.048 ms and steps their heads then. Its behaviour follows
measurements on CPCs, Roudoudou's study of the CPC's controller and the chip's microcode
(<https://github.com/dbalsom/uPD765>); `tests/fdc_timing.rs` holds the figures. The LEDs of the
drives in the status bar are as bright as the drives': lit while the FDC selects the drive, the motor on
or off. It ends each round of the drives on drive B, whose LED is therefore on at rest (bemu leaves it dark
with no disc in that drive), and drive A's glimmers but for the commands it is given. Big Cheese 2
makes a level meter of it. The track beside the LED is brighter while the motor turns.

`--autorun` starts the disc in drive A (or the tape) by itself once the machine has booted, as a
user would: `RUN"` of its program (its menu or loader, else its biggest file; CATART entries are
not files), `|CPM` for a CP/M system disc, `|TAPE` then `RUN"` for `--cdt`. It is typed as soon
as BASIC waits for a key (the firmware reaches KM WAIT CHAR: 0.8 s on a 6128, 3.7 s with UniDOS
and the M4, whose ROMs boot for longer), before `--type`.

```sh
cargo run --release -- --dsk validation/Benediction/bnd4_package.dsk --autorun
```

Machine > ROMs > ParaDOS puts ParaDOS 1.2+ in place of AMSDOS (slot 7): it reads AMSDOS's formats and its own,
up to 400K (10 sectors a track, numbered from &91). ParaDOS is for 3.5" drives, so drives A and B become such
(a Gotek stays one). Choosing it again gives AMSDOS and the 3" drives back.

### Tapes

`--cdt` (or File > Tape > Insert) puts a tape (CDT/TZX, or WAV/VOC) in the deck, rewound, PLAY down: it runs
when the CPC starts the motor. Debug > Chips > Tape is the deck. Its keys are rewind, PLAY, STOP,
eject and record. PLAY stays lit while it is down: a stop block or the tape's end pops it up, as on
the real deck. The line under the keys says what the deck does (PLAY down and the motor on: the
tape runs). A click on the tape's bar, or a drag along it, winds the tape there (File > Tape >
Wind to… asks for the seconds); PLAY stays as it was. Below, the tape's blocks: the one under
the head is lit, and a click on another winds the tape to its start.

The deck's motor takes 1.5 s, once the CPC closes its relay, to move the tape, which stays still
until then. The 464's firmware starts the motor and waits some 2.6 s before it listens, so a tape
with little silence before its first block (Sugarlumps) loads all the same.

A real cassette can be loaded from a recording of its sound: a WAV file (PCM, any rate, mono or
stereo) or a VOC file. Record at 44.1 kHz or more, loud but not clipped, and save it uncompressed:
an MP3 moves the edges a loader measures. Of two channels, the one with the most sound is read. Its
"blocks", for the Previous and Next block keys, are the sounds between two silences.

On a 464 or a 464 Plus the tape is heard on the speaker while it runs, under the music: its deck's
preamplifier is wired to it, so a loader that plays music (Breaking Baud) is heard with the tape.
File > Tape > Heard on the 464's speaker (and the Tape window's switch) keeps it silent; the real
machine has no such switch. The deck of a 664 or a 6128 is external, so nothing is heard.

## Menus and command palette

The window (the default, with the winit frontend) has a menu bar with every command of the
emulator, from `crates/bemu-commands/menu-ui.csv` (the menu specification, compiled into the binary by
`build.rs`): media, debugger, machine, sound, video, tools. Right Alt+P opens the command
palette: type a few letters of a command (`crtc 1`, `flip b`, `snapshot`), Enter runs it. A
command that needs something asks it (an address, a value, a file in the system's own file dialog: a system without one, or a build without the `native-dialogs` feature, has a small file browser instead). Files dropped on the window open as File > Open file does. A source opens in its window of the Code menu: `.asm`, `.z80`, `.a80`, `.s` and `.i` in Assembler, `.yml`, `.yaml`, `.bnd` and `.build` in Build, `.csl` in CSL script (File > Load CSL plays it at once), `.bas` and `.asc` listings in BASIC program, put in memory in place of the program there. Each file has a tab of its own in its window, as many as wanted (the BASIC program has none: the CPC's memory has one program). A `.txt` is typed on the CPC keyboard. A file with an AMSDOS header is a CPC's, whatever its extension: a tokenised `.bas` is loaded, and run if File > Autorun says so. A source with changes not saved is never replaced without a question.
In a window too narrow for them all (a phone's) the menus slide, under a finger, the wheel or the arrows at the
ends of the bar. `--no-menu` hides the menu bar (Tools > Show menu bar, or the palette, shows it again).

`--update` replaces bemu by a newer one of its releases on GitHub, then exits: the archive of
this system is downloaded, checked against the digest the release announces, and its program
takes the place of the one that runs. `--update` (or `--update release`) takes the last release,
the build of master while there is none; `--update latest` takes the build of master's last
commit. A release candidate is not a release: it is taken from its page, by hand. An archive
the release announces no digest for is left out. A program that is that release already is
left alone, and so is a bemu built at home (it does not know its commit) whose version is not
older than the release's; master's build always replaces such a one. Help > Update does the same from the window, in the
background: the next start is the new one. The other files of the archive (the manual, the
licences) are not replaced, and there is no build to take for a system the releases have none
for (Linux on ARM, an Intel Mac).

Each window is one of the system's own, the questions too (in the page, or over a fullscreen picture for a
question: drawn over the picture). Its Dock button puts
it in the main window instead, beside the CPC's picture: a tab, to drag onto the edge of another
for a row or a column, or onto its tabs to join them; the lines between them are dragged to size
them. Its tab closes it or gives it its own window again (Undock); Window > Dock all windows and
Undock all windows do it for all. A window that was docked when it closed opens docked, at its
place, by whatever opens it. In fullscreen a window of the system would be behind the main one:
the windows open are docked for that time, one opened then is docked too, and each has its own
window again when the fullscreen is left (one undocked by hand meanwhile keeps its own; the emulator left in fullscreen remembers them as windows of their own too). With
no window open the picture has the whole screen, the bars over it while the pointer is used;
with docked windows the bars stay.

The windows come back at the next session as they were left: open, docked or where they were
(and as large, when sized by hand), each with its own settings (a Memory window's address and
paging, a Disassembly window's bookmarks, its Registers section folded or not), and so does the
emulator's own window, with the folder last browsed to open or save a file. They are kept in
`workspace.json` of the configuration folder: `$BEMU_CONFIG_DIR`, else `~/.config/bemu`
(`$XDG_CONFIG_HOME/bemu`), `~/Library/Application Support/bemu` on macOS, `%APPDATA%\bemu` on
Windows. Delete the file to start from no window.

What is chosen in the menus is kept in `session.json` of the same configuration folder, in two
parts. The preferences are the host's: the display (rendering, curvature, afterglow, brightness,
holds, picture zooms, frame skip, GPU acceleration, the overlays), the sound (stereo or mono,
mute, volume), the interface (its zoom, its theme, the menu bar), the keyboard mapping and the host's
layout, the typing speed, where each joystick comes from, File > Autorun, Write modified discs back, Watch files
for changes, the snapshot version, File > Start with the last session, and the debugger's
options (the debug server and its port, Record the history and its size, Keep the past, the
stops on a bad VSYNC or HSYNC and on an interrupt). They come back at every start, with or
without arguments; an
option given on the command line wins over the one kept, for that run (`--display raw` shows
the raw picture whatever was chosen last, nothing else changes, and the next start without it
shows what was chosen: an option is not kept, unless the menus change the same choice during
the run). The session is the machine (platform, CRTC,
Gate Array, RAM, disc interface, drives, ROM language, brand, speed), its cards and its media.
The cards: the AMX mouse, the Gunstick, the Kempston mouse, the Digiblaster, the AmDrum, the PlayCity, the
Play2CPC (and its cartridge), the speech synthesisers, the Multiface II and the Mirage Imager (and their ROMs), Hackit (its ROM and switch), the Vortex RAM card (its size and ROM), the ULIfAC (its mode, the ROMs of its slots, its key, serial port, EEPROM and firmware), the Virtual Net 96's device, the link cable, Willy's OPL3LPT and S2P (their bases, the SoundFont), the Booster
(its UART and files), the Albireo's USB key, the M4 (its folder, ROM, slot and WiFi), the Nova's
NVRAM file, the DMP2000 (its printout's prefix, character set and real-time printing), the
Dandanator (its romset, writable or not), the C4CPC (its folder and switches) and the PicoGX (its
folder), and the upper ROMs fitted by name (Machine > ROMs: a
file or an embedded one, the sets included). A card is plugged again through its menu command;
a file that is gone is said in a notification, and the rest comes back.

In a web page the preferences and the windows are kept by the browser (`localStorage`, see
`bemu-web/README.md`), the machine and its media are the page's.

Not kept: fullscreen (asked at each start: right Alt+Enter), Save snapshot when the emulator exits (it
names the file of one run), an alternate EPROM of the DMP2000 and the debugger's breakpoints. The
windows are kept apart, in `workspace.json` (above).

File > Machine > Save configuration writes the machine, its cards and the display and keyboard
preferences; Load configuration applies them and leaves the host's own (the sound, the
interface, the debugger's options) as they are.

Started with no argument, the emulator brings back the last session (File > Start with the last
session): the machine and the media (disc A and B, tape, cartridge) put back, nothing started
("Media", the default); the disc or the tape started as File > Open file does ("Media and
autorun"); or the machine as it was, a snapshot kept when the emulator ends (`session.sna`, "Whole
machine"); or nothing ("Nothing": the next starts are a plain 6128 until another choice is made).
With any argument on the command line, the command line alone decides of the machine and the
media, and that run does not replace the session kept: `bemu game.dsk` between two sessions
leaves the second as the first ended.

Both are written as they change (a second after a command at most), not only when the emulator
ends, each file written aside and renamed: a crash loses neither the choices nor the windows.

Each debugger window is as large as its content until it is resized by hand. If one opens at a
wrong size, run with `BEMU_FIT_DEBUG=1`: each window prints what its content measured, the size
it asked for, and when it took a size as the user's.

Each row of `crates/bemu-commands/menu-ui.csv` is a menu item: its menu path, its id (`area-verb`, the name the
palette, CSL, the configurations and the web API use), its type (`act`, `tog`, `rad`, `inp`,
`ss` start/stop, `sub`, or `sep` for a line in the menu), its aim and note (the tooltips: the note
also says why an item is greyed) and its shortcuts by default (`Emu`: right Alt), a chord being
of one command (right Alt+F8 pauses or resumes, right Alt+F4 switches between the maximum speed and
real time). Its `Config` column is the key it is kept
under in `session.json` and the configuration files (`order:key` for the items of a radio group,
a `*` after the default; `machine.key` for the machine's, `host.key` for a preference no
configuration file holds): a radio item or a switch without one must be listed, with the reason,
in the test that guards them (`crates/bemu-commands/src/commands/config.rs`). Its `Feature` column is the
Cargo feature the command is of (`ext-m4`...): a build without that feature has not the command, nor its
item in the menus. Where each command came from (the options
and API routes it replaced, the emulators that have it) is kept in `doc/menu-ui-origins.csv`.

The machine changes while it runs: another CRTC takes over the registers and counters of the
previous one, more or less RAM keeps what is in the RAM left, cards are plugged and unplugged
with the power on, a CPC+ gives back its CRTC when it becomes a CPC again.

The function keys, the menus, the palette and the debug server's routes all run the same
commands (`crates/bemu-commands`). Debug > Code and memory and Debug > Chips open the debugger's
windows (registers, disassembly, memory, CRTC, Gate Array, PSG, FDC...); Debug > Breakpoints,
History and Change do what their names say (File > Load symbols reads a symbol file); breakpoints, stepping (in, over, out, a
frame) and counters work without the debug server, which Debug > Debug server starts on demand.
Three stops of Debug > Breakpoints are switches, not addresses: on a bad VSYNC (one that does
not start 312 lines after the previous one), on a bad HSYNC (not 64 NOPs after), and on an
interrupt, which stops on the first instruction of the handler of each interrupt taken,
whatever the mode and wherever the handler is (a breakpoint on `&0038` misses mode 2 and stops
on an `RST &38` too); the stop tells whose interrupt it was (the Gate Array's, the raster's or a
sound channel's of a CPC+, the NMI) and the address the program was about to run. A change of
the upper ROM is the "Upper ROM select" preset of the I/O breakpoints.
The Code menu opens the windows a source is written in: Assembler, Build, BASIC program, CSL script. The BASIC menu loads and exports a listing, steps a statement, runs to a line or stops at one. A
command that cannot run now (no disc to flip, no script to stop) is greyed out, its tooltip says
why.

The firmware's entries have their names: the disassembly shows `CALL TXT_OUTPUT` for `CALL &BB5A`, and a
name is taken wherever an address is asked (a breakpoint on `KM_WAIT_CHAR`). They are the names basm knows
(cpclib's `inner://firmware` files), for the machine emulated: the mathematics entries are known for the 464
(those it alone has) and the 6128. A program's own symbols come first, and the names are left out once a
program has put its code in the jumpblock's place. Debug > Code and memory > Name the firmware's entries
turns them off.

A program read in the debugger is written about as it is understood. A right click on a row of the
disassembly names its address (Label…), writes a comment on it (Comment…), shown after the instruction,
or keeps the operand of its instruction as a number (Operand as a number) where a label happens to have
its value: a counter, a colour. The same are commands of Debug > Code and memory and of the monitor
(`add_label`, `comment`, `number`). A comment is told by the monitor's disassembly, and is a line of a
block saved as source.

They are kept in a project file: Debug > Code and memory > Open project (or `--project FILE`) reads one,
and from then on writes it each time a name, a comment or a number changes; a file that does not exist
yet starts a project, Save project as writes one elsewhere, Close project stops writing it. The file is a
symbol file to every other tool, basm included: the names as `name equ #4000`, the rest in its comments.

```text
; bemu project: the names, the comments (; comment ADDRESS text) and the operands kept as numbers (; number ADDRESS)
start equ #4000
wait equ #4002
; comment #4002 wait for the frame flyback
; number #4005
```

Debug > History > Keep the past (or the Keep the past switch of the debugger's windows) keeps a
checkpoint of the machine at every frame and every step. It is off until turned on, by hand or
by a configuration saved with it on (the `keepPast` key); while it is on, the status bar shows
the past icon (a clock with an arrow turning back) and how far back the machine can go, and a
click there gives the steps back and Stop keeping the past. Then Debug > Step back, and the Back
buttons of the debugger's windows (shown greyed out while the past is not kept), go back an
instruction (right Alt+B), a raster line (64 NOPs) or a frame (19968
NOPs). Run back (Debug > Step back > To the previous breakpoint, right Alt+Shift+B) runs backwards: it
goes back to where a breakpoint last stopped the machine, an execution, memory or I/O one, where
a run forwards would have stopped (a memory breakpoint just after its access); their conditions
hold, their pass counts and counters are left out, watches are not stops. A run back searches
the past a slice at a time, the newest first, the window alive: the controls and the status bar
show how far it went, Give up (or Run) brings the machine back where it was. Each stretch of the
past keeps which addresses the CPU ran, read and wrote, and which ports it used: a stretch where
no breakpoint's address was used is not replayed, so that a breakpoint an hour back is found in
moments, and one that never stopped the machine is answered at once. Under the controls, a
bar shows the past kept, the oldest checkpoint on the left, the machine marked where it is: a
click (or a drag, at its release) goes there, forward too into the future a step back left,
until the machine runs again.

The BASIC debugger steps back in the program's terms, with the same Back buttons and bar under
its controls (BASIC > Step back): a statement, a line, or to the previous BASIC breakpoint. A
line's start is its first statement, or a statement of another line than the one run before it:
with `20 GOSUB 100:C=3` and `100 D=4:RETURN`, line 20 starts again at `C=3` after the `RETURN`,
and back a line from there goes to `D=4`. The machine's windows say Raster line for
their 64 NOPs: a line, there, is the program's.

A checkpoint holds the chips, the cards and only the RAM banks written since the one before,
compressed, and the discs when the FDC or the disc editor changed them (only what changed): a
step back over a save puts the disc back as it was, a step forward the file saved again.
Beyond the last 10 seconds, the RAM is kept once a second at most, the checkpoints between
keeping the chips' and the cards' state alone (a step back there replays a second at most). A
step back keeps the machines it meets on its way, a frame apart (64 MB at most), so that the
next steps back near it start from one of them: stepping back again and again replays a frame
or two each time, not a second. A checkpoint whose RAM the host changed (a poke, a program put in) keeps it, however old.
Half an hour to more than an hour of a demo fits in the 256 MB the past may take (Batman
Forever keeps some 7 MB a minute, Still Rising 4, Can Robots Take Control? 3.5), the oldest
forgotten beyond. A step back
restores the checkpoint before and runs the machine on from it to the instruction asked (the
emulation is deterministic: the keys, the mouse, a poke happen while the machine stands still,
and a checkpoint is taken when it runs again), drawing the picture again. Running or stepping on
from the past replays the future kept: the keys, the joystick and the pokes come again as they
came, the machine stops at the breakpoints it stopped at, and the future stays kept (the bar
still reaches it); the status bar says "replaying". Once at the present, the machine runs on
live. A change made to the machine in the past (a key pressed, a poke, a register or a chip
edited) starts another future from there, and a checkpoint keeps the change, so that a step back
then a step forward come back to it. The future it left is not forgotten: it becomes a branch,
and the past is a tree. Under the bar, when there is more than one branch, each has its lane
(the machine's path lit); a click on one goes there, the machine as it was at that time on it,
and its context menu forgets it (and the branches from it). Beyond the 256 MB, branches off the
path go first, the least recently visited first. A change made at the present is kept the same
way before a step back. `GET /api/rewind` lists the branches (`branches`: `id`, `parent`, `start` and
`end`, `on_path`, `bytes`) and says whether the machine is `replaying`; `POST /api/branch?id=N&at=T`
goes to branch N at T-state T (default its end), `DELETE /api/branch?id=N` forgets it.

The bar marks what happened on the path: a red line where a breakpoint stopped the machine, an
orange tick under it where the machine was changed (a key, a poke, a register), a blue one over
it where a disc was written; its tooltip tells them. Pin pins where the machine is (a yellow flag
on the bar); the Bookmarks menu goes back to one, on whichever branch it is, or forgets it. A
bookmark is forgotten with the past it is in. `GET /api/rewind` gives them too (`marks`:
`t_state`, `nop`, `kinds` among stop, edit, disc; `bookmarks`: `index`, `name`, `t_state`, `nop`,
`branch`); `POST /api/bookmark?name=X` pins where the machine is, `POST /api/bookmark?go=N` goes
to bookmark N, `DELETE /api/bookmark?index=N` forgets it.

Compare states (Debug > History, or Tools > Compare snapshots…, which asks a snapshot for A)
puts two states of the machine side by side: each side is the machine now, a bookmark (the
machine as it was pinned: a bookmark keeps a snapshot of it), or a snapshot file. It lists the
chips' fields that differ, chip by chip, under their own names (every field a snapshot keeps; a
long table told as how many of its entries differ), with a filter; then each RAM bank that
differs, drawn a pixel a byte (128 × 128, the others grey, shaded by their value in B). The
bytes that differ are lit in the heat colours. When both sides are on the machine's path (now,
or a bookmark on it), the heat says how many stretches of the past between them wrote the byte
(a frame each in the last 10 seconds, a second before; a log scale, the most written the
hottest), and the bytes written but the same again are lit dim: a buffer rewritten every frame
glows, a variable poked once is barely warm. The pointer tells a byte's values in A and B; a click shows its row of 16 bytes
in both. When B is the machine now and its past is kept, Who wrote it? runs back to the last
write to that byte: the machine stops after the instruction that wrote it (the search leaves out
the stretches that wrote nowhere at that offset). Following the machine now, the comparison is
made again as it runs, four times a second at most. The run back is also
`POST /api/step_back?grain=write&at=B01:0123` (or a CPU address: where a write goes now).

Under the bar, Follow takes a RAM byte (an address, the RAM a write there reaches now, or
Bnn:hhhh; word for the word there) and draws its value over the past kept, on the bar's time
scale: the pointer tells it, a click goes there. Nothing is replayed for it: the RAM a checkpoint
keeps is read, so a value that changed and changed back between two checkpoints (a frame apart,
a second apart in the past thinned) is not seen. The Instruction history window (Debug > History
> Show history) tells each instruction's time in NOPs from where the machine is, a click going
there; after a step back it goes on below "the machine is here" with the instructions of the
future left, greyed: a run replaying them takes them back into the history, a run doing
something else forgets them. A loop is folded: when the same 1 to 16 instructions come again at
least three times in a row (a wait for the VSYNC, a copy, a delay), its first pass is shown,
then one line "loop &LLLL-&HHHH again × N (M instructions, K NOPs)" stands for the passes after;
a click opens it, another folds it back. Thirty thousand instructions of a frame then read in a
screen.

Debug > History > Save the history… writes the instructions kept to a file, the oldest first and
none folded: when each started (in NOPs from the first), its address, its bytes as they were
fetched (the memory may hold others since), the instruction, the NOPs it took, and the symbol of
its address. The file's extension chooses its kind: `.csv`, `.jsonl` (a JSON object a line), both
with the T-states too, anything else a listing. The history holds at most the size set by Set
history size… (100000 at most): a longer trace is not kept.

Debug > History > Trace the bus (the Bus box of the window) keeps, for each instruction run from
then on, what it did on the bus: the bytes it read (`r &C000=3E`) and wrote (`w &4000=12 (00)`,
the byte replaced between brackets), and its I/O (`in &F500=7E`, `out &7F00=8C`), in their order.
The bytes of the instruction itself are not told again. `int` marks an interrupt taken once the
instruction ended: the two writes after it push the address it comes back to. The window shows
them at the end of each row, and Save the history… writes them: after the instruction in a
listing, in a `bus` column of the `.csv`, as a `bus` list in the `.jsonl` (`kind`, `address`,
`value`, and `replaced` for a write; an interrupt has its `kind` alone). The instructions run
before it was asked have none. The bus traced, the history is kept as with Record the history,
and the machine runs slower: it is off until asked.

The bar's tooltip shows the picture at that time: the frames shown are kept small as they were
drawn (192 × 136, a pixel picked from each block, so the CPC's colours stay exact, rasters, split
screens and CRTC tricks included: nothing is drawn again), ten a second in the last 10 seconds,
one a second before. A picture costs a hundred bytes for a plain screen and some 26 KB at worst
(lz4 on the colours' indices); they take 32 MB at most, the oldest forgotten beyond, and go with
the past they are in.

Loading a snapshot, another disc, tape or card, another
model, another CRTC, a disc flipped, another drive kind or disc timing, or a reset forgets the
past. A step back over a file the M4 or the Albireo wrote, erased or renamed on the computer is
refused: the replay would do it again. A replay may differ from what the machine did with a card
that keeps no state of its own, a Booster whose serial link is plugged (a loopback, a socket), an
M4 with files or sockets open, or an Albireo with a file open on its key; and an HFE disc is
not kept with the past, so one written since is read as it is now. The stop after a step back
tells which, and so does `GET /api/rewind` (`replayable`). `POST /api/step_back?grain=breakpoint`
runs back.

The debugger is the `debug` feature and the past kept the `rewind` feature, both on by default;
the `bemu` program needs `debug`. The Android app is built without either: its library has
neither the debug server nor the timeline.

The Watch window (Debug > Code and memory > Watch) shows what is typed in it, live: an address
(`&BE00`), a symbol, or an expression of the breakpoint language (`HL`, `peek(&BE00)+1`, `deek(SP)`, `deek(table+2)`), a byte
or a word, lit when it changed lately. "Stop" on an address stops the machine when its value
changes: a write breakpoint whose condition is `VALUE <> OLDVALUE` (`OLDVALUE`, the byte a write
replaced, is bemu's addition to ACE's language). The watches come back at the next session.

The Assembler window (Code > Assembler, desktop only) puts a source typed or
read from a file in the machine's memory. The assembler is chosen among those of bndbuild: basm is
built in, the others (rasm, sjasmplus, vasm...) are downloaded the first time, and compiled for some.
"Assemble" writes the program at its first `ORG`, or at the address given; "Run" starts it too, at
its `RUN` address or its first byte, "Reset first" on a machine that has just booted. "Symbols" gives
its labels to the debugger. A message that names a line leads to it when clicked. Ctrl (Cmd on a Mac)
and a click on the name of an included file (`include "lib.asm"`) open it, and on a symbol go to the line that defines it.
cpclib-lsp finds them, in the files of the project too. So does a click on a symbol in the Disassembly, History
and Symbols windows, once its program is assembled; where a click does something else, it is "Go to its definition
in the source", on a right click. A label cpclib-lsp does not find (a macro's) is shown at its first instruction. The text comes back
at the next session, saved in a file or not. Orgams sources are not assembled here.
A click in the margin, left of a line's number, adds an execution breakpoint there, or removes it. A
full dot is one the debugger has, as the Disassembly window shows it; a ring waits for its line to be
assembled, by basm. A line with no instruction (a comment, a label alone) gives it to the next one that has some;
a line assembled several times (a macro's) stops at each of them. The breakpoints follow their lines when
the text is edited, go where they are when the program is assembled again, before it is started, and come back with the text at the next session.
The `BREAKPOINT` directives of the source, and its labels named `BRK...`, are set as well (basm): on the next
instruction, at each use when they are in a macro, and gone once taken out of the source. Those with a
condition or on a memory or I/O access are only in the snapshots basm makes.
The line of the instruction the machine is at is over a background, kept in view when the machine stops,
found again after the text is edited; when it is in another file (an `INCLUDE`), "Go to it" opens that
one. A program assembled by basm in the window says its lines; so does a snapshot basm made, or the
source map of `basm --sourcemap` (File > Load a source map). In a snapshot they are in a chunk of their
own, `SRCL`, packed with LZ4 when that makes it shorter: the files, without their folders, and the line
of each address (its format is said in `crates/bemu-base/src/source_lines.rs`; `basm --nochunk SRCL`
leaves it out). The version 3 snapshots bemu saves keep it. The files are looked for beside the snapshot.
A line whose bytes are not in memory any more is not shown.
With cpclib-lsp (cpclib's language server), the source is in colours, and basm's errors and warnings
are underlined while it is typed, told when the line is hovered. It is the one "Choose cpclib-lsp"
says, else the one of the `PATH` or of `~/.cargo/bin`, else bemu downloads it from cpclib's release on
GitHub (about 35 MB, in the `tools` folder of its settings), and looks for a newer one once a day.
What may be typed is proposed under the cursor while a word is typed, or when Ctrl+Space is pressed: the
instructions, directives, registers and labels of an assembly source, the keys, commands, options and
files of a bndbuild project, the instructions and values of a CSL script. The arrows choose, Tab or
Enter types the one chosen, Escape closes the list; once a word is whole, Enter is a new line.
The listing of the BASIC window has its colours too; the instructions of the Disassembly and History
windows have theirs without it.
Tools > cpclib's tools > Download when needed turns this off, for cpclib-lsp and bndbuild; "Download
now" does it at once. "Use bemu's cpclib-lsp", in the same menu, uses the one downloaded even when this
machine has its own: an older one may not know CSL scripts. The release has them for Windows, Linux and macOS, on x86-64 and ARM64.

The bndbuild window (Code > bndbuild, desktop only) has a bndbuild project
(`bndbuild.yml`, `*.bnd`, `*.build`): its text, with cpclib-lsp's colours and errors as in the
Assembler window, and its targets, each with the help its rule gives. "Build" makes the target chosen,
or the project's default one, in the project's folder, once what was changed in the bndbuild and Assembler
windows is saved; "Build and open" then opens the file it made in the machine, as File > Open file does: a
disc, a snapshot, a cartridge, an AMSDOS file. "Stop" ends the build and what it started. A message that
names a line of a source opens it in the Assembler window when clicked. What bndbuild says has the colours
it has in a terminal, its errors in red, and is followed to its last line; "Clear" empties it.

A triangle in the margin builds the rule of its line, a smaller one runs a single command of a rule and
nothing else (a menu, where a template's line makes several rules); Ctrl (Cmd on a Mac) and a click on a
target or a source goes to its rule or opens the file. Both come from cpclib-lsp; a command alone needs a
bndbuild of cpclib 0.12 or later.

When a rule starts bemu (the `bemu` command of bndbuild), no second window opens: the machine of
the window is switched off and on again with the disc, the tape, the cartridge, the snapshot, the symbols,
the CRTC, the RAM and the text to type it was asked. With other options (`--debug-server`...), or a bemu older
than this, it has a window of its own.

The build runs in a program of
its own: the `bndbuild` of the `PATH` or of `~/.cargo/bin`, else the one downloaded,
else cpclib-lsp, else bemu itself. The rules it is at are over a background in the project while it
builds, those that failed have their line numbers in red. A rule made by the project's template (a loop, a
variable, a macro) is found by cpclib-lsp, which knows the line each one comes from; the rules of a file included
are shown at its `include`. Without it, only the rules written with their target's name are. A file
another program writes is read again, unless it was changed here too: only "Save" then writes over it.

The CSL script window (Code > CSL script, desktop only) has a script typed or read from a file,
with cpclib-lsp's colours, errors and proposals as in the Assembler window (a cpclib-lsp older than
these colours leaves it plain). "Run" writes it to its file, if it has one, and plays it in the window's
machine as File > Load CSL does, the discs it names looked for in its folder; a script with an error is
not played, the line in error is shown. "Stop" ends it. What it plays is told under it, instruction by
instruction, and "Log" opens the CSL log, with its screenshots. The line it plays is over a background in
the script.

These three windows have a tab for each file open, with a `*` when it has changes not saved. "New" makes one
for a source with no file yet, "Own window" puts the tab shown in a window of its own (8 of them at most), to see
two files side by side. A file opened again is shown where it is. "Assemble" and "Run" write the other sources
changed first: the one assembled may include them.

The BASIC program window (Code > BASIC program, desktop only) has the program in the machine's memory
as text, and the two are kept the same. What is typed there goes in memory at each letter, as long as every
line is understood (the first one that is not is told, as one longer than the 255 characters BASIC takes,
and nothing is written meanwhile); lines may be
typed in any order, a line number alone removes its line. What the CPC does to its program (a line
typed at its prompt, `LOAD`, `NEW`, a reset) comes in the window, and has the last word. A program that
runs is stopped by a change, by ESC typed twice as on a CPC: BASIC loses its variables when its
program changes. A change waits while the machine is paused, or while BASIC does not come back to its
prompt (`ON BREAK CONT`, a machine code program). Return begins the next line with its number, as `AUTO`
does: cpclib-lsp says which, from the lines around. "RUN" types it once the text is in memory, after ESC if
BASIC waits for a line begun or is in `AUTO`; "Break" types ESC twice. The line of the error that stopped the
program is over a red background with what BASIC said of it, until it is changed or the program run again. The line run is over a background, and the BASIC debugger's steps are there too. The program may have a
file: "Open…" puts a listing in memory, not run, "Save as…" and "Save" write the program, and the window tells
when what is in memory is not what the file has.

The Find and blocks window (Debug > Code and memory > Find and blocks) looks for bytes in the 64K as a
paging shows them: `3E ?? CD`, `??` being any byte; a word after `&`, its low byte first (`&BB5A`);
a text between quotes, in any case or whatever its bit 7. Each place found opens in the Memory or
Disassembly window. The same window has the block of memory of Debug > Memory block: its bounds
(`&4000 &7FFF`, or `&4000 +&100`), then fill, copy, compare, load, save, or save as a source with
the known symbols as labels. The source assembles back into the bytes of the block: a relative
jump is written with the address it goes to, a DD or FD prefix that changes nothing as its
byte before the instruction, and an instruction an assembler would make other bytes of (a
second encoding, an undocumented one without a name) as its bytes, what it does in a comment.
The seven other encodings of `BIT n,(IX+d)` are told by a register after it, as basm takes
them (`BIT 0, (IX+5), B`): nothing is copied into it. A block is read as the CPU reads it, ROMs
included, and written in the RAM.

The Access map and profile window (Debug > Code and memory) shows what the program does with the
64K the CPU sees: the addresses run, read and written, the routines called with their time, their
longest call and their callers, the instructions that take the most time. Nothing is followed
until the window is open, and the emulation is slower while it is. Meanwhile the Disassembly
window marks the code that ran, and the Memory window says which instruction wrote a byte last.

The Events window (Debug > Code and memory > Events) lists the I/O accesses and the interrupts of
the last frame, or of the one the machine is stopped in, with the beam's line and NOP, and marks
them on a plan of the frame. A click on one runs the machine to that place.

The Machine settings window (Machine > Settings) holds the Machine menu in pages, with the ROM of
each slot. "Load", beside a slot, puts there a ROM file or one of the ROMs bemu has (BASIC, AMSDOS,
M4...).

The Keys and joysticks window (Machine > Keyboard) lists the keys of the host: what the mapping
gives each on the CPC, and what it presses, chosen in its row. A key chosen presses that key, or that
direction or button of a joystick, in both mappings. The row of a key held is lit: press one to find
it. Autofire presses fire buttons 1 and 2 again and again while they are held.

The Expansions window (Machine > Expansions) has a section a card: what it is doing when it is
plugged (its ports, its files, what it received), its settings, and its own window if it has one.

The Sound window (Audio > Sound window) draws the waveform of each channel of the PSG, of the cards
with the tape, and of a PlayCity's six channels. A channel unchecked is not heard, "Solo" leaves one
alone; the program plays them all the same, a WAV recorded has what is heard, and the next start
plays all of them.

The Performance window (Machine > Performance) draws the time each of the last 250 frames took to
emulate, against the time there is for one, and says the frames a second, the speed this computer
could reach and the pictures skipped.

The Pokes window (Tools > Pokes) holds bytes of the RAM at a value, reads and writes `.pok` files
(the text ones: `N` a name, `M` and `Z` a byte), and finds the byte to change: start, play until
the number of lives changes, keep the bytes that changed as it did, and so on until few are left.
"WinAPE download" gets the database of pokes of [WinAPE](http://www.winape.net), some 400 games, out of
its archive and keeps it in the configuration folder (Load… takes a `WINAPE.POK` too, on the web for
instance). The window then lists the pokes of the game in memory, or of one looked for by its name:
"Hold" keeps the poke written, "Once" writes it and leaves it to the program, which suits a score or a
level. Some ask a value, whose bounds are shown. The commands `poke-game-hold` and `poke-game-once` do the
same by name: `Gryzor > CP: Lives = 9`, without the game when it is the one in memory. A copy of a game may
differ from the one the pokes were made for, and not be recognised.

The Online catalogues window (Tools > Online catalogues) searches demos and games on Demozoo, Pouet, NVG,
CPCRulez and CPC Power together. The sites to ask are ticked, or chosen at once with Demos, Games and All;
their answers make one list, the titles nearest to the text first, each with the name of its site. With no
text, it shows the first of each site's own list. The list goes on as it is scrolled, and a site that does
not answer leaves the others. A site ticked alone also shows its own fields (the type, the year, the
language…). Demozoo needs a free API key, asked when it is ticked. "Run" downloads the production selected
and starts it; "Insert A" and "Insert B" put its disc in a drive, "Save" keeps the file. A window
opened for the first time asks nothing of the network before a search; one that kept a text searches it again.

The Saved states window (File > Snapshot > Saved states, desktop only) keeps the machine's state
under a name, with its picture, in the `states` folder of the configuration. File > Record inputs
writes the machine's state and what is then done on the keyboard and the joysticks; File > Replay
inputs plays it again. The mice, the light guns and the discs are not in the file.

The Media browser (File > Media browser, desktop only) shows the discs, tapes, snapshots and
cartridges of a folder and the files on a disc. The Messages window (Tools > Messages) keeps what
the emulator said and its errors.

The Screen memory window (Debug > Code and memory > Screen memory) draws the memory as graphics: the screen by default, following the
CRTC and the Gate Array, or any address, width, mode, paging and order of the bytes (the CRTC's, by
lines, zig-zag, by columns) for the sprites. The picture fits the window or is zoomed, with a grid of
its bytes and character rows. A rectangle dragged on it is what "Save picture" (PNG), "Save bytes"
and "Copy as db" take; without one, all of it.

It finds the graphics of a program too. "Tiles" lays the bytes out as tiles side by side, each `Tile`
bytes wide and `Lines/row` high: a click chooses one, Shift+click up to another, a drag all those it
touches; -1 and +1 move by a byte until they fall into place. The pixels are read as the screen's, with
their bits together (graphics a program converts as it draws them), or as a CPC+'s sprites (a byte a
pixel, 16 by 16, in the sprites' colours). "Draw" and "Fill" change them in the CPC's RAM with the pen
chosen (the right button takes the pen under the pointer), the buttons beside a selection flip it or
turn it, each tile by itself, and "Undo" puts back what was there. What is read from a ROM or from the
ASIC's registers is not drawn on.

The FDC window draws each disc as the drive turns it, the way C64 tools draw a 1541 disc: its
tracks as rings (track 0 outside), each sector an arc where it lies on its track (from an HFE's
timings, else from MFM's layout), its ID field in cyan then its data coloured by what it is
(data, deleted, CRC error, weak, no data mark, another track's ID), the head on its track (lit
while the motor runs), the sectors the last commands read or wrote glowing. A sector hovered
says its C, H, R, N. The data is shaded by its bytes (darker with more 0 bits, a sector of one
byte repeated dim and flat: the formatted and the empty show at a glance), a missing part is
pale, an ID CRC error is told from a data CRC error, and the colours are the colour-blind safe
ones of Okabe and Ito.

The Sectors tab draws the same disc as Michael Steil's block view: a group of rows a track, a row
a sector (a row a copy of a weak sector, the bytes the copies differ in marked), the ID field
then the data, byte by byte from left to right. A protection or a read error is a pattern in
the rows; a byte hovered says its track, sector, offset and value. It shows the bytes the FDC
decodes, not the raw MFM bits (so a DSK and an HFE look alike): what lives only in the flux, a
dropout for example, does not show there, and the tab says so.

The debugger's windows use cpclib-dap's views (`cpclib-dap` without its debug adapter): the
disassembly with each instruction's cost in NOPs, the call stack read from the stack, the
CRTC's register checks.

The command palette shows each command's name, its id and what it does; a command with a value
to choose (the CRTC, the speed, the rendering...) or an argument to give (an address, a number)
asks it in a second step.

Each part of the status bar is a menu too, as in most emulators: a click on the model, the
CRTC, the Gate Array, the RAM or the cards opens the matching Machine menu (another CRTC, more
RAM, a card plugged in), and a click on the tape, the cartridge or a drive lists the latest files
opened there, then its File menu. The two drives, the tape and the cartridge have a slot each, of the same
width (8 % of the bar) whatever is in it: a longer name scrolls. A CPC has the cartridge's too: a cartridge put there makes it a CPC+
(or goes in its Play2CPC). The latest discs, tapes and cartridges (10 each) are kept in
`session.json` and come back at every start, with or without arguments.

On its right, from the edge: the cartridge; the tape with its counter and two keys (rewind; PLAY or STOP), whose
menu starts with the counter to drag to wind the tape; the drives, each with its LED, the track
under its head, the disc's name (`archive.zip#disc.dsk` for a disc of an archive, `[R]` once
turned over); the speed measured, in a place that keeps its width, in colour when the machine
does not keep up, whose menu pauses, runs, sets the speed (up to 800 % and the maximum) and
skips frames when too slow; the precision (`ga`, `nop`, or `auto` with how much of the machine
the short cuts step, `auto, 94 % nop`, and a curve of the rest, see "Precision";
`auto, too slow` in colour
while this computer does not keep up with the detail of the picture, `ga (device)`
and the like where something forces the ticks), whose menu is Machine > Precision; the monitor and what draws it, whose menu changes the monitor and
turns the GPU acceleration off (the CPU then draws the picture: `--crt-gpu=false` at start); the
volume, or `muted`, with a volume slider and the Audio menu; the joysticks (the host's, the
simulated one or the keys only) with a light lit while a direction or a fire button is held.
`REC WAV`, `REC YM`, `REC VIDEO` and `REC SHOTS` show, with a blinking red light, for as long as
a recording runs (a click stops it), and `skip N/s` while frames are skipped.

The tape also shows the block under the head among the tape's (`[3/12]`; its name under the
pointer), and its menu winds to the previous or the next block. `typing NN %` shows while a text
is typed on the CPC's keyboard (a paste, Tools > Auto-type); a click stops it. The model's menu
also holds the Keyboard menu (symbolic or positional mapping, the host's layout).

The wheel and the right button act at once on the part under the pointer:

| Part | Wheel | Right button |
|---|---|---|
| speed | the next or the previous speed | pause or run |
| precision | more of the picture (`nop`, `auto`, `ga`) or less | |
| monitor | the next rendering | the next rendering |
| sound | louder or quieter | mute or give the sound back |
| tape | wind, 5 s a notch | PLAY or STOP |
| joysticks | | the simulated joystick's window |

The minifb frontend (`--frontend minifb`) has no menu: its function keys run the same commands.

## CPC Booster+ and MiniBooster

`--booster` plugs a CPC Booster+ (Antitec / Dirty Minds) on the expansion port, `--miniboster` its
variant (`INP(&FF01)` reads 238 instead of 85: how software tells them apart). The ports are
&FF00-&FF27, the registers those of the board's BIOS (version 1.2), followed one by one:

| ports | |
|---|---|
| &FF00, &FF01 | IN: 170, 85 (238); OUT: reset the board |
| &FF02, &FF03, &FF26, &FF27 | PWM channels (the card's stereo sound; &FF26 buffered pairs, &FF27 both); the first channel is on the left |
| &FF04-&FF0B | UART: baud rate, data, flags (RXC, TXC, UDRE, DOR), frame format, auto-polling send, wait for a byte, time out, mode |
| &FF1C, &FF1D | the 255 bytes receive buffer |
| &FF0C-&FF0E | 512 bytes of EEPROM |
| &FF0F-&FF11 | ADC: frequency, channel, sample |
| &FF12 | keyboard decoder: 10 lines of the scan in, the key out |
| &FF13-&FF1B | the 16K of program memory: read by pages or by address, written by pages (the BIOS update) |
| &FF1E-&FF20 | the 5 bits TTL port |
| &FF21-&FF24 | 8x8 multiplier |
| &FF25 | the text of the version |

- `--booster-uart loopback` wires TX to RX; `listen:127.0.0.1:2323` or `connect:host:port` make a TCP
  socket the serial line (a null modem: with `socat` or a terminal on the other side). The frames last
  what the baud rate says, so the flags behave.
- `--booster-adc file.wav` (PCM, 8 or 16 bits) or raw unsigned bytes: what the ADC samples, looped.
- `--booster-eeprom file`, `--booster-flash file`: the EEPROM and the program memory are kept in
  these files (a dump of the real BIOS can be given: it is read through the ports).
- Not modelled: the time the board makes the CPC wait (the ADC conversion, the time out of &FF09),
  the RS485 pin, the connectors of the MiniBooster. The documentation does not say which PWM channel is
  which: the first is on the left.

## Sound

The PSG (AY-3-8912) counts its tones, noise and envelopes as the
[`ym2149`](https://crates.io/crates/ym2149) crate does (the tests compare them), clocked at the
CPC's 1MHz (the gate array's CCLK). The library has no
audio-device dependency: enable an output and collect samples yourself.

```rust
use bemu::psg::AudioConfig;
motherboard.set_audio_output(Some(AudioConfig::stereo(48_000))); // or ::mono
// ... run the machine ...
let samples: Vec<f32> = motherboard.take_audio_samples(); // interleaved L/R
```

Record a run to a .wav file:

```sh
# type a BASIC command once booted, record 6 emulated seconds
cargo run --release --example dump_wav -- --type 'sound 1,284,100,15\n' --seconds 6 out.wav
# a disc, in stereo at 48kHz
cargo run --release --example dump_wav -- --dsk game.dsk --type 'run"game\n' --seconds 60 --rate 48000 --stereo out.wav
# the whole run of a CSL script
cargo run --release --example dump_wav -- --csl script.csl out.wav
```

The sound is produced at 192kHz everywhere: the window and Android ask the sound device for it
(a device that refuses gets its own rate), the web page asks the browser, the libretro core and
`--record-wav` give 192kHz; a `--record` video keeps it at 192kHz, lossless (FLAC in `.mp4` and
`.mkv`, ALAC in `.mov`), except in `.webm`, whose Opus stops at 48kHz.
Below 16kHz the sound is the same at any rate.

Sound is played live in the window by default (the `audio` feature, on; build with `--no-default-features` where there is no audio library; on
Linux it needs the ALSA headers, e.g. `libasound2-dev`):

```sh
cargo run --release -- --dsk game.dsk
```

The audio device's clock then paces the emulation; `--mute` silences it.
When the emulator runs slower than real time, the sound has gaps (the pitch
stays right); the number of seconds missed is printed when the window closes.

Audio > Disc drive (`--drive-sounds`) makes the disc drive heard too: its motor starting, turning and stopping, and
its head, step by step or on a longer seek. It is in the window, at the real speed, and in the videos; not in a WAV or a
YM, which are the CPC's own sound. A Gotek is silent. The sounds are a recording of a CPC 6128's 3" drive by Thomas Bressel, from
[TuxAPE](https://github.com/thomas-bressel/tux-ape), under [CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/): bemu does not contain
them, and downloads them (400K) the first time, in the `sounds` folder of its configuration. A video made with
them must credit their author, and may not be used for profit: bemu says so when it records one.

Audio > Keyboard (`--keyboard-sounds`) makes the CPC's keys heard, as they go down and come up: those typed by the
emulator (a text pasted, an autorun) too, a joystick's not. It is where the disc drive is heard: in the window at the real speed, and
in the videos. The sounds are a real keyboard's, recorded for bemu.

See `src/psg.rs` for the mixing (CPC stereo wiring), the resampling and the
known differences with the AY-3-8912.

## 50 frames a second on the host's screen

A CPC shows 50 frames a second. A scroller moves evenly only if each of them stays on the host's
screen for the same time, which depends on the screen's refresh rate:

- **A multiple of 50 Hz** (50, 100, 150 or 200 Hz): each frame is shown on 1, 2, 3 or 4
  refreshes, in a window as in fullscreen, and the screen's own vertical sync times the frames.
- **A variable refresh rate** (G-Sync, FreeSync, an adaptive screen): the frames are handed to the
  screen 20 ms apart, to a few hundredths of a millisecond, and the screen follows at 50 Hz where
  the system lets a program's frames set the rate (often in fullscreen only).
- **Any other fixed rate** (60 Hz): the frames are 20 ms apart as well, and the screen shows one in
  five of them twice. Nothing can be done about it short of another rate.

Fullscreen (right Alt+Enter) looks for a multiple of 50 Hz by itself. On Windows and X11 it takes
a video mode at such a rate when the monitor has one. On macOS it puts the screen at such a rate,
the picture's size unchanged, and gives its own rate back when the fullscreen is left or the
emulator ends. Wayland lets no program choose the rate: set the desktop to 50 or 100 Hz in the
system's settings, which a window follows too, on every system.

A system may tell a rate that the window's frames do not wait for (a compositor that draws two
screens and follows the other one): the emulator notices frames that come faster than 50 a second,
says so, and times them by its clock.

The emulator says in its terminal which case it is in ("window: at the desktop's 100.000 Hz: a
CPC frame every 2 refresh(es)"), and `BEMU_PACE_DEBUG=1` adds, every second, the time between
two frames handed to the screen and the sound queued ahead of the device.

`--pacer` (experimental) times the window's frames as the web page's are, by the pacer both then
share, in the place of what is described above: the sound queued ahead of the device says which
frames to run, and the sound is played as it is made. It is there to compare the two timings on
a screen; `BEMU_PACE_DEBUG=1` works with it.

The sound device's clock and the screen's are not the same one. On a screen at a multiple of
50 Hz the screen's times the frames and the sound follows: it is played slower or faster by what
the two clocks differ, 0.16 % for a "50 Hz" mode that is 49.92 Hz and 0.5 % at most (a twelfth of
a semitone). At any other rate the sound is played as it is made. A recording (WAV, YM, video)
always gets the sound as it is made.

## Flat panel

The window shows the colour monitor sold with the machine: when a CPC becomes a CPC+ (chosen in the
menu, or with a cartridge or a snapshot), a CTM gives its place to a CM14, and the CM14 to the CTM when it is a
CPC again. The other renderings stay (raw, LCD, the green and grey monitors...), and so does one chosen
in Video > Monitor > Rendering or with `--display`, until the machine is next of the other kind. While a
video is recorded nothing changes until its end. The raw picture has no tube, but its lines are where that
monitor puts them: a program that sends two line syncs, or none, bends it as a CTM's on a CPC and as a CM14's on a
CPC+.

The raw picture of another monitor is a choice of its own (Video > Monitor > Rendering > Raw CTM, Raw CM14..., or
`--display raw-ctm`, `raw-cm14`, `raw-gt65`, `raw-mm12`, `raw-trinitron`, `raw-atari`), kept whatever the machine is.
How the CTM, the CM14 and the GT65 take the sync is measured on captures of real ones. The GT65 has another circuit: a
second sync pulls its lines by where it is in the line, so a screen may bend on it and not on a CTM, or the other way
round, and lines without a sync leave its picture straight. They slide a CTM's (S&KOH's first part is bent), but not every
CTM's: `krusty` is one that keeps it straight. Nobody measured a Trinitron: its rules are worked out from
the diagram of a European television of the CPC's years (Sony KV-2096UB). One more sync moves its picture some 32
pixels to a side, two of them on each side undo each other, and lines without a sync leave it straight. Nobody
measured the MM12 and the Atari either: they bend as the CTM. The LCD has no tube, so no raw picture of its own.

A monitor has nothing of the machine but the red, the green, the blue and the sync. On every tube, raw or not, a sync
pulse is drawn at true black (0) wherever it is in the line, and a black ink is a dark grey (`--black-level`, 24 of 255), so
the place of the sync can be seen. The Gate Array turns the colours off for the whole HSYNC (6 µs as a rule), but
its pulse only starts 2 µs into it and lasts 4 µs at most. Before and after the pulse, the four wires carry what
they carry for a black ink, so that part is drawn as one.

`--display lcd` (Video > Monitor > Rendering > LCD, or right Alt+F2) shows the picture as a flat panel
does behind what digitises a 15 kHz signal for it (a television's SCART input, a converter to
HDMI, a capture rig), not as a tube:

- Nothing is bent and nothing is hidden. The panel takes the window of the 625-line standard, 52
  µs of each line and 288 lines, where a tube's plastic leaves about 48 µs and 272 lines to see:
  the whole of what the Gate Array does not blank is in it (50 µs, 287 lines), with a strip of
  the blanking beside and above it. Border effects go further out than on a CTM.
- It is sampled by the panel's clock, not the CPC's: 768 samples for 832 sixteenths of a
  microsecond. The finest pixels of mode 2 are a little narrower than a sample, so thin vertical
  lines come out uneven.
- It goes black when a frame is not the standard's. A single frame of 311 or 313 lines (a demo
  changing its screen) is followed by 2.4 s of black, then the picture is back at once; frames
  that stay at another length (55 Hz, no VSYNC at all) keep it black. An interlaced picture's two
  fields are the standard. It is black for its first 2.4 s too.
- A sync pulse in the middle of the screen leaves a thin dim line, a little after it starts, in the
  black the Gate Array sends there; the lines around it stay in place (a CTM is pulled by such a
  pulse). An HSYNC of 2 µs has its line too: the Gate Array sends the monitor a spike for it, too
  short to pull a tube. Measured on the capture of *Horny Bytes Lovers* at Revision 2026; the spike
  is deduced from it, nobody measured the wire.

The black is fitted on the capture of *Can Robots Take Control?* at Revision 2026: what the demo
does on a CRTC 1 gives the capture's black screens, to a few frames. Four single frames of 311
lines that the capture shows through are black here too: the panel is stricter than that rig. The
captures themselves are cropped to about 48 µs and 270 lines; the panel here shows what a screen
would. Not in the web page nor in the Android application, whose monitor is a tube's.

```sh
cargo run --release -- --display lcd --dsk demo.dsk
```

## Video capture

`--record <file>` records a video with sound through `ffmpeg` (which must be
installed; the file extension picks the format), at the CPC's exact frame rate
(~50.08 fps), picture and sound in sync in emulated time:

```sh
# 30 emulated seconds (--seconds), headless
cargo run --release -- --console --dsk demo.dsk --record demo.mp4 --seconds 30
# what the window shows and plays, until it is closed
cargo run --release -- --dsk game.dsk --record game.mkv
```

A CRT's phosphors keep glowing a little once the beam has gone: a moving sprite leaves a fading
trail. `--afterglow` scales the tube's persistence, from 0 (none) to 4; 1, the tube's own, is the
default in the window, and the headless runs have none (`--afterglow 1` to record it). It is also
Video > Monitor > Afterglow. The fall is counted in the monitor's frames, not the host's refreshes,
so it looks the same at any refresh rate and in a recording (see `crates/bemu-crt/README.md`).

```sh
# a longer afterglow than the CTM's own, in the window
cargo run --release -- --display ctm --afterglow 2 --dsk game.dsk
# recorded headless, with the tube's afterglow
cargo run --release -- --console --dsk demo.dsk --display ctm --afterglow 1 --record demo.mp4 --seconds 30
```

Ctrl+C stops a recording early; the file is still finished properly.

## Screenshots of a CSL script

`--csl script.csl` plays a CSL script headless: the machine, the discs, the keys typed and the
waits it says, then the pictures it asks for with `screenshot` (or SSM codes). The machine is
stepped as `--precision` says (`ga` without it) from the first instruction to the last, through
every `reset` and `csl_load` of the script. They are rendered as
`--display`, `--curvature` and `--black-level` say, so a CRT's look is kept (`--display gt64` or
`gt65` is the green monitor, `mm12` the grey one, `cm14` the colour one of the CPC+; `--brightness` is `--black-level`, and `--hhold` and
`--vhold`, -100 to 100, are the hold knobs of the monitor: 0 is steady, the picture slides, tears or
rolls away from it):

```sh
# one lossless WebP, DIR/demo.webp (a still for one screenshot, else an animation: --frame-ms each)
bemu --csl demo.csl --csl-archive downloads/ --screenshot DIR \
        --screenshot-format webp --display ctm --curvature 1
```

`disk_insert` looks for its disc beside the script, then in the `--csl-archive` files, which are
disc images, archives (zip, 7z, tar.gz) or folders of them. With `--screenshot-format png` (the
default) each screenshot is a PNG named by the script (`screenshot_name`).

An instruction newer than the `csl_version` of the script is played all the same, and noted in the
log. `validation/SHAKER_SCRIPTS.md` tells what the scripts of the Shaker give in bemu.

## Debug server

`--debug-server` serves an HTTP debug API compatible with the
[AMSpiriT-Lite web API](https://github.com/AMSpiriT-Emulator/amspirit-releases/blob/main/docs/lite/web_api.md)
on `127.0.0.1:6128` (`--debug-port N` to change it), for debugger front ends
such as `cpclib-dap`. It runs with the window or headless with `--console` (real time, Ctrl+C to
quit; `--debug-paused` starts it paused, so a debugger sets its breakpoints
before anything runs). `GET /api/doc` lists the implemented endpoints;
extensions to the AMSpiriT API are flagged there, and `ping` answers
`"frontend":"bemu"`. The API documents itself: `/api/doc?endpoint=ram` gives
an endpoint's query parameters, body fields, answer and an example,
`/api/doc?format=openapi` the whole API as OpenAPI 3 (for Swagger UI or client
generators), and `/api/doc?format=html` a page to read in a browser. An assistant drives the
debugger with `--mcp` (see "MCP: an assistant drives the debugger").

The server answers this computer only: it listens on `127.0.0.1`, and a request made by a web
page of another site, or sent to a name that is not `localhost` or an address in numbers, gets
a 403. Pages served from this computer and editor panels are answered. For a debugger on
another computer:

- `--debug-bind ADDRESS` listens on another address (`0.0.0.0`: every network of the computer).
- `--debug-allow NAME`, as many times as needed, adds a name the server is asked under
  (`cpc.local`) or a site whose pages it answers (`https://ide.example`); `*` is any.
- `--debug-token TOKEN` asks every request for the token, as `Authorization: Bearer TOKEN` or
  `?token=TOKEN`. Give one whenever the server is reached from elsewhere: the API reads and
  writes the machine's memory. The link is not encrypted; over a network that is not yours, go
  through an SSH tunnel (`ssh -L 6128:127.0.0.1:6128 host`) and keep the default address.
- `--debug-files FOLDER` is where the server's callers may read and write files of this
  computer through the monitor's commands (`load`, `save`, `record`, `playback`, `dump`...):
  the folder bemu is started in unless said, `any` for no limit. (The API's own routes that
  name a file, a recording's or a snapshot's, write where they are told.) What is typed
  in the terminal or in the Monitor window is not a caller's: it goes anywhere you do.

```sh
bemu --debug-server --debug-bind 0.0.0.0 --debug-token s3cret
curl -H 'Authorization: Bearer s3cret' http://192.168.1.20:6128/api/ping
```

Beyond the first endpoints (`ping`, `state`, `z80`, `ram` on every 16K bank,
`exec`, `step`, `config`, `keytype`), it streams Server-Sent Events
(`GET /api/events`: `frame`, `z80_bp`, `pause`, `reset`, `watch`), takes
breakpoints on physical locations (`z80_bp` with `Bnn:hhhh`; CPU addresses are
resolved to the RAM bank or ROM mapped at that time) and, as an extension,
advanced breakpoints as rasm/basm/ACE describe them (`/api/breakpoints`:
memory/IO, read/write, stop or watch, masks, sizes, values, and conditions
in [ACE's language](https://roudoudou.com/ACE-DL/breakpoints.html), as basm,
rasm and ACE write them - `A = &12 AND NOT FlagZ`, `PC = my_label`, `LineCount > 100 AND
CrtcR12 = &30`, with the registers, flags, CRTC counters and registers, the
beam and the memory mapping - or with C's operators (`A == #12 &&
peek(HL) <> 0`, `value & %1000`); see `bemu::breakpoints::Condition`). A snapshot's
breakpoints (REMU, ACE `BRKC`, WinAPE `WABP` and rasm/basm `BRKS` chunks) are
set when it is loaded, `--sna` or `POST /api/media`. Also: `history`, `screenshot` (PNG: the visible
area, or with `crop=0` the whole 1024x350 frame, sync and borders included;
`live=1` the frame being drawn, `full=0` over the previous one), `media`
(sna, dsk, bin), `quit`.

The chips are inspected one by one (`memmap`, `crtc`, `ga`, `psg`, `fdc`).
BASIC programs are debugged natively, BASIC 1.0 (464) and 1.1 (664, 6128): `basic` loads a program (`?reset=1`,
`?run=1`), `basic_state`, `basic_listing` (lines of statements, with the
addresses the ROM runs them from) and `basic_export` read it, `basic_bp`
(line breakpoints), `basic_step` (`?mode=line`) and `basic_runto` (`?line=`,
`?addr=`) stop it, reported by `basic_bp` events.

The beam is where the monitor draws (`GET /api/beam`): AMSpiriT's video buffer
coordinates (x 0-1023, 16 per NOP; y 0-349 lines since the VSYNC), and the
same in NOPs: `nop` 0-63 in the `line`, `frame_nop` 0-19967 (64 NOPs a line,
19968 a frame). `raster_bp` stops when the beam goes past a position, given
either way: `?x=&y=`, `?line=&nop=`, `?frame_nop=`, or `?nop=` alone for every
line (`add=1` keeps the others, `enable=0` clears them). Named NOP counters
(`/api/counters`, an extension) count the NOPs run while they run: create,
reset, start, stop, delete; stop events report them and the beam.
Advanced breakpoints drive them: `"start"`, `"stop"`, `"reset"` name the
counters a hit acts on, and `"run":"count"` only does that (no stop, no
event), so the NOPs between two points of a running program are measured
without stopping it. The Counters window (Debug > Counters) makes such a pair from two addresses or
labels ("Time from … to …"), and shows how many times the program went from one to the other with the
last, least, most and mean time: a NOP is a microsecond, 64 make a line. `"after": N` ignores the first N hits, and each
breakpoint reports its `hits`.

A counter may count something else than NOPs. Its definition has a name, what it counts, what resets it and
the variable that keeps what it had at that reset, the last two if wanted:

| Trigger | Counts, or resets, each time |
|---|---|
| `nop` | the Z80 advances by a NOP |
| `line` | the monitor's beam starts a line (its x goes back) |
| `frame` | the monitor's beam starts a frame (its y goes back) |
| `vsync`, `hsync` | the CRTC starts a VSYNC, an HSYNC |
| `sync` | the Gate Array starts a pulse of the composite sync sent to the monitor |
| `interrupt` | an interrupt is asked for |
| a variable (`SIZE`, `SIZE=312`) | the variable is written (with this value) |
| `if` an expression (`if PC = &4000`) | the expression, written as a breakpoint's condition, becomes true |

An expression is looked at after each instruction, and counts when it holds and did not before: `counter new
calls on if PC = &4000 reset vsync backup PER_FRAME` counts the calls of the routine at &4000 in each frame. It may
read the other counters and the variables, and the counter itself: `counter new third on line reset if third = 3`.
`if` may be left out where nothing else can be meant. `ADDRESS`, `VALUE` and `OLDVALUE` are refused: only a memory or
I/O breakpoint knows them.

It is filled in a form, Debug > Counters > New counter or the Counters window, or typed: `counter new lines on
line reset vsync backup SIZE` in the monitor, `lines on line reset vsync backup SIZE` for the command
`counter-new`. The monitor's `counter` lists them, starts, stops, resets and deletes them, and `counter history
lines` tells what one had at its last resets, those alike in a row on one line, as "History" does in the window. A
first count begun in the middle is not kept. `variable` lists the variables, and `variable LIMIT = SIZE + 8`
writes one.

The conditions read four kinds of names: constants, which the emulator gives (the registers, the CRTC, the
beam...), counters, variables and labels. A label is its address: `PC = my_routine`, `HL >= table + 16`, the
firmware's names too (`PC = TXT_OUTPUT`). The others go first: a dot before a name makes it a label whatever else has it (`.a`,
where `A` is the register). A name is looked for when the condition is given: an unknown one is refused. When a label
moves (the program is assembled again), the conditions follow it; one that is forgotten keeps its last address there.
A condition that reads a variable nothing was written in yet does not hold.

Where an expression is typed (a breakpoint's condition, a counter's trigger, a watch), the names that fit are
proposed as you type (the labels once a letter is), or with Ctrl+Space, each with what it is: the arrows choose, Tab or Enter types the one chosen,
Escape closes the list. After a value the operators are proposed. In the monitor, Tab completes them. The pointer on a
name, in the field, tells where it comes from, its role and its value now.

Wherever a window shows a label (the disassembly and its operands, the memory, the stack, the history, the symbols,
the breakpoints, the watches, the profile, what the monitor printed, a source...), a right click has "Count the runs of
...": a counter on `PC = label`, named after it (`my_routine_runs`), up each time the instruction there is reached.
Once it is there, the menu tells what it counted.

Two counters are the system's, defined the same way: `VSYNC_NOPS_ELAPSED` (`nop`) and `VSYNC_LINES_ELAPSED`
(`line`), reset at the VSYNC, with their backups in `VSYNC_NOPS_LAST` and `VSYNC_LINES_LAST`: the length of the
frame that just ended. They run while a breakpoint needs them, or once started. A breakpoint may be on an
event: `break vsync if VSYNC_LINES_LAST <> 312` stops at the end of a frame of another length, and `trace vsync`
writes what the counters it resets had, without stopping. The Breakpoints window has the same ("At each ... if").
Such a breakpoint is not listed by `/api/breakpoints` (the monitor and the window do), and a run back does not
stop at it. While something waits for an event, bemu is stepped on the Gate Array's ticks.

```sh
curl -s -X POST http://127.0.0.1:6128/api/breakpoints -d '{"addr":"0x4000","run":"count","reset":"t","start":"t"}'
curl -s -X POST http://127.0.0.1:6128/api/breakpoints -d '{"addr":"0x4100","run":"count","stop":"t"}'
curl -s http://127.0.0.1:6128/api/counters      # NOPs from 0x4000 to 0x4100, last time through
```

```sh
curl -s -X POST 'http://127.0.0.1:6128/api/raster_bp?line=100&nop=0'  # stop at line 100
curl -s -X POST http://127.0.0.1:6128/api/counters -d '{"name":"loop"}'
curl -s -X POST 'http://127.0.0.1:6128/api/basic?run=1' --data-binary @prog.bas
curl -s -X POST http://127.0.0.1:6128/api/basic_bp -d '20,40'
```

`/api/command` (an extension) runs the commands of the menus, the same way a click does: `GET` lists
them with their place in the menus, what each is for and what it asks (`?q=crtc tape` keeps the ones
that hold these words), `POST {"id", "arg"}` runs one, and `POST {"commands": [{"id", "arg"}, ...]}`
several in order in one request, a whole machine for instance. The answer gives what each said; the
first that fails ends the request (a 400 with the error and the results of the ones before it, which
stay done). A command that asks something (a file of the computer bemu runs on, an address, a value)
takes it as `arg`.

Most commands act on the machine or the debugger and are done when the answer comes: the model, the
CRTC, the memory, the drives, the tape, the ROMs, the expansions. The ones that are the host's (the
speed, the sound, the display, a recording) are handed to it and run within a frame (`"handed":
true`); what it says of them is in `GET`'s `notes`. The window takes any of them; without a window
(`--console --debug-server`, `--mcp`) the speed and the recordings only, the others being refused.

```sh
curl -s 'http://127.0.0.1:6128/api/command?q=crtc'
curl -s -X POST http://127.0.0.1:6128/api/command -d '{"id":"speed-max"}'
curl -s -X POST http://127.0.0.1:6128/api/command -d '{"commands":[
  {"id":"machine-platform-cpc464"},{"id":"machine-crtc-1"},{"id":"machine-ram-64"},
  {"id":"drive-a-select-disc","arg":"game.dsk"},{"id":"machine-reset-hard"}]}'
```

Two routes are forms, for settings that go together: read with `GET`, and with `POST` several fields
set in one request, in an order that suits them, with a `reset` (`"soft"` or `"hard"`) at the end. The
fields are checked first: none is set when one is wrong. A field that already has the value given is
left alone, so a form read and sent back changes nothing.

- `/api/machine`: `model`, `ga`, `crtc`, `ram` (in K, or `"default"` for the model's own),
  `disc_interface`, `language`, `brand`, `precision`. `GET` also gives what each can be (`choices`).
- `/api/expansions`: each expansion card by name (`m4`, `playcity`, `multiface`...), `true` when
  plugged. A card that keeps a file (its ROM, its folder) is the host's to plug, as above: `said`
  tells it was handed over. The files themselves are commands (`m4-select-folder`,
  `multiface-select-rom`...), for `/api/command`.

```sh
curl -s http://127.0.0.1:6128/api/machine
curl -s -X POST http://127.0.0.1:6128/api/machine -d '{"model":"cpc464","crtc":"1","ram":64,"reset":"hard"}'
curl -s -X POST http://127.0.0.1:6128/api/expansions -d '{"playcity":true,"m4":false,"reset":"hard"}'
```

`/api/keys` (an extension) holds keys and joystick switches down, where `/api/keytype` types a text:
what a program that plays needs. `POST {"down": [...]}` holds keys with the ones held already,
`{"up": [...]}` lets some go, `{"held": [...]}` gives all the keys held (`[]` lets all go). They stay
down until told otherwise, whatever the keyboard of the computer does; with `"frames": N` they are let
go by themselves after N frames of the machine (50 a second), so a key is struck or a joystick pushed
for a while in one request. A key has the name `GET` gives it (`a`, `digit1`, `space`, `shift`,
`cursor_up`, `keypad_enter`), however it is written, and the joysticks' switches are keys too
(`joy0_up`, `joy0_fire1`, `joy1_left`...). `GET` also tells every key down in the machine (`down`) and
the ten lines of the keyboard as it is scanned (`matrix`).

```sh
curl -s -X POST http://127.0.0.1:6128/api/keys -d '{"down":["joy0_right","joy0_fire1"],"frames":25}'
curl -s -X POST http://127.0.0.1:6128/api/keys -d '{"down":["shift"]}'   # until {"up":["shift"]}
curl -s -X POST http://127.0.0.1:6128/api/keys -d '{"held":[]}'
```

`/api/disc` (an extension) is the disc of a drive (`?drive=0` or `1`). `GET` gives its image as the
machine has it now, with what the CPC wrote on it, as an extended DSK: what a program saved is read
back without a file of the computer bemu runs on. `DELETE` takes the disc out, `POST ?new=data` puts
a blank one in (with no file), `POST ?swap=1` exchanges the discs of the two drives. A disc image is
inserted with `/api/media`.

```sh
curl -s -X POST 'http://127.0.0.1:6128/api/disc?drive=1&new=data'
curl -s 'http://127.0.0.1:6128/api/disc?drive=1' -o saved.dsk
curl -s -X DELETE 'http://127.0.0.1:6128/api/disc?drive=1'
```

`/api/record` (an extension) starts and stops what Audio > Record and Video > Record do, to a file
of the computer bemu runs on: the sound (`wav`), the registers of the sound chip (`ym`), a video
(`video`, through `ffmpeg` as `--record`) or screenshots now and then (`screenshots`, a folder, with
`"every"`: seconds as `"2"`, frames as `"50f"`). It works with the window and without one
(`--console --debug-server`, `--mcp`), where the picture is the `--display` one. The emulator does it
at its next turn: `POST` answers it as `pending`, `GET` tells what runs (`recording`), what can be
recorded (`can`) and what was said lately (`notes`: a file written, `ffmpeg` not found). A recording
is of the emulated time, so nothing is added while the machine is paused; a video is encoded once
stopped, and a note tells when its file is written (bemu waits for it before it ends).

```sh
curl -s -X POST http://127.0.0.1:6128/api/record -d '{"kind":"video","on":true,"path":"demo.mp4"}'
curl -s -X POST http://127.0.0.1:6128/api/record -d '{"kind":"video","on":false}'
curl -s http://127.0.0.1:6128/api/record        # "notes": [..., "demo.mp4: 1502 frames (30.0s) written"]
```

```sh
cargo run --release -- --debug-server &
curl -sN http://127.0.0.1:6128/api/events &                   # follow the events
curl -s -X POST http://127.0.0.1:6128/api/breakpoints \
     -d '{"kind":"mem","access":"w","run":"watch","addr":"0xC000","size":16384}' # screen writes
curl -s -X POST http://127.0.0.1:6128/api/z80_bp -d '0x38'     # break on RST 38
curl -s http://127.0.0.1:6128/api/z80                          # registers once stopped
curl -s -X POST http://127.0.0.1:6128/api/step                 # one instruction
curl -s -X POST http://127.0.0.1:6128/api/config -d '{"paused":false}'
```

## Monitor: VICE's commands

bemu has the machine-language monitor of [VICE](https://vice-emu.sourceforge.io/vice_12.html), the
Commodore emulator: the same commands under the same letters, on the Z80 and the CPC. It is typed
in its window (Debug > Monitor > Show the monitor), in the terminal (`--console`, with no script,
no recording and no debug server), or sent to the debug server (`POST /api/monitor`). The
debugger's windows, the menus and the rest of the API act on the same machine and the same
breakpoints: the monitor is another way to ask.

```text
$ bemu --console
0x0000  01 89 7f     LD BC, 0x7f89      - AF:0xffff BC:0x0000 DE:0x0000 HL:0x0000 IX:0x0000 IY:0x0000 SP:0xffff SZ5H3PNC
(PC=0x0000) break bb5a
#0: Stop on exec 0xbb5a (0 crossing(s))
(PC=0x0000) goto
#0 (Stop on exec 0xbb5a)
TXT_OUTPUT:
0xbb5a  cf           RST 0x8            - AF:0x209b BC:0x0120 DE:0x016f HL:0xc034 IX:0x0000 IY:0x0000 SP:0xbfec S--H3-NC
(PC=0xbb5a) mem c000 c00f
```

In the window, the console goes back to its end at each command. `disass` is drawn there as in
the Disassembly window (the arrows of the jumps, the colours, the NOPs of each instruction), and
`io` as in the chip's own window; both show the machine as it was when the line was run.

While the machine runs, Ctrl+C stops it and gives the prompt back. In the terminal it runs as fast
as the host can, with no picture and no sound (`warp` has nothing to change there; `screenshot` saves
the last frame drawn).

A command is typed as its word (`step`, `registers`, `disass`), as VICE's short form (`z`, `r`,
`d`), or as the start of its word that no other command shares (`reg`, `back`). `help` lists them
and `help <command>` describes one. Tab completes what is being typed, and lists the choices when
there are several: the command (a short form becomes its word: `z` Tab gives `step`), then what
the command takes there: its keywords (`break load`, `io crtc`), the registers of `registers`, the
labels wherever an address goes (the firmware's too once a letter is typed, and `.pc`, `.hl`...
after a dot), the files of a folder after a `"`. An empty line repeats the last command, and the
lines typed are kept from one session to the next.

| Commands | For |
| --- | --- |
| `goto [address]` (`g`), `exit` (`x`) | run, from an address or from where the machine is |
| `step [count]` (`z`), `next [count]` (`n`), `return` (`ret`) | one instruction, entering the calls (`step`) or taking them whole (`next`); to the end of the routine |
| `until address` (`un`) | run to an address, once |
| `registers` (`r`), `r hl = 1234, a = 0` | the Z80's registers, or set some |
| `mem` (`m`), `text` (`i`), `disass` (`d`) | memory in hexadecimal, as text, disassembled; with no address they go on where they stopped |
| `write address bytes` (`>`), `fill` (`f`), `hunt` (`h`), `compare` (`c`), `move` (`t`) | write, fill, look for (`xx`: any byte), compare, copy |
| `break` (`bk`), `watch` (`w`), `trace` (`tr`) | checkpoints that stop when an address is run (`break`), read or written (`watch`), or only tell (`trace`); `load`, `store`, `exec`, `in`, `out` choose the access, `if` adds a condition |
| `delete` (`del`), `condition` (`cond`), `ignore` | remove a checkpoint, give it a condition, let its next crossings pass |
| `disable [number]` (`dis`), `enable [number]` (`en`), `command number "line"` | keep a checkpoint (or all) with nothing done when it is crossed, have it act again; a line of the monitor it runs each time it acts |
| `a address [instructions]` (`assemble`) | assemble instructions into memory (`:` between two); the lines that follow are instructions too, until an empty one |
| `backtrace` (`bt`) | the calls the stack holds |
| `record "file"` (`rec`), `stop`, `playback "file"` (`pb`) | keep the lines typed and write them to a file; run the lines of a file |
| `radix [h\|d\|o\|b]` (`rad`) | the base of the numbers typed with nothing before them |
| `load` (`l`), `bload` (`bl`), `save` (`s`), `bsave` (`bs`) | a file to memory and memory to a file, with an AMSDOS header (`load`, `save`) or without |
| `dump`, `undump`, `attach`, `autostart`, `screenshot` (`scrsh`) | snapshots, any file File > Open takes, a screenshot |
| `add_label` (`al`), `delete_label` (`dl`), `load_labels` (`ll`), `save_labels` (`sl`), `show_labels` (`shl`), `clear_labels` (`cl`) | labels: name an address, forget one, read and write a symbol file (a project file, with the comments and the numbers), list, forget all |
| `comment` (`com`) `<address> [text]`, `number` (`num`) `<address> [off]` | a comment on an address, told after its instruction (no text: forgotten); the operand of an instruction kept as a number, not named after a label (`off`: named again) |
| `counter`, `counter new lines on line reset vsync backup SIZE`, `counter history lines` | the counters, define one, what it had at its resets |
| `variable`, `variable LIMIT = 312` | the variables, write one |
| `stopwatch` (`sw`), `cpuhistory` (`chis`), `io`, `bank` | the time run in NOPs, the last instructions, a chip's state, what each 16K reads and writes |
| `reset`, `warp`, `keybuf`, `tapectrl`, `cartfreeze` | the reset button (`reset 1`: off and on), full speed, typing on the CPC, the cassette deck, the Multiface's button |
| `print expression` (`p`), `convert number` (`~`) | a value; a number in every base |
| `quit` (`q`) | leave bemu |

The Monitor window is that prompt in the interface: the lines typed and their answers above, the
prompt below. Enter runs the line, Tab completes the word at the cursor (its candidates are listed
under the prompt when there are several), the Up and Down arrows bring back the lines typed, which a
workspace keeps. What the machine does after a command is told there as in the terminal: the
instructions of `step 3`, the lines of a `trace`, what the command of a checkpoint prints, the
checkpoint that stopped a run and where.
Debug > Monitor > Run a monitor command… runs one line from anywhere (the palette, a shortcut
given to it) and opens the window on its answer.

What to know when coming from VICE:

- Numbers are hexadecimal, as in VICE: `+100` is decimal, `%1010` binary, and `$`, `&`, `#` and
  `0x` are accepted in front of a hexadecimal one (the numbers are read by cpclib's parser,
  the assembler's, as everywhere in bemu: `@17` is octal, `_` may separate digits).
  `radix d` (`o`, `b`, `h`) changes what a number with nothing in front of it is, an address too (`m $c000` then); what the monitor prints stays
  hexadecimal. An address is also a label (`start`, `.start`,
  `start+3`; the firmware's names too once it is up: `bk TXT_OUTPUT`) or a register (`.pc`, `.sp`,
  `.hl+2`).
- A condition (`if ...`, and what `p` takes) is written in the language of bemu's breakpoints,
  where a number with no prefix is decimal: `bk 4000 if A = &12 AND NOT FlagZ`.
- The checkpoints are the breakpoints of the Breakpoints window and of `/api/breakpoints`, under
  the same numbers, from 0. `tr` tells of the instructions run at an address unless an access is
  named. A checkpoint disabled, or given a command, is so for the monitor only: the Breakpoints
  window and `/api/breakpoints` do not show it, and a workspace does not keep it.
- `command 1 "mem c000 c00f"` runs its line each time checkpoint 1 stops the machine or tells of
  a crossing, and prints with it. A line that runs the machine (`command 1 "goto"`) makes a
  `break` tell and go on. For several lines, the command plays a file:
  `command 1 "playback "seen.mon""`.
- `playback` runs the lines of a file as if they were typed. The ones after a line that makes the
  machine run (`goto`, `step`, `until`...) wait for it to stop, and are given up if it is paused
  by hand. A file may play another; a line that is wrong ends it. `record "file"` keeps the lines
  typed from then on (the ones that were accepted), and `stop` writes them.
- `a 4000 ld a,1 : call TXT_OUTPUT` assembles with basm, the labels of the monitor and the
  firmware's names standing for their addresses, lists what it put in memory, and the prompt becomes the
  next address (`.4005`): each line is then an instruction (a command's name too: `ret` is the
  Z80's), until an empty line gives the commands back. The numbers of an instruction are the
  assembler's: decimal unless `&`, `#`, `$` or `0x` leads them. Only the desktop program has the
  assembler.
- `backtrace` lists the words of the stack that follow a `CALL`, the last call first, as the
  Stack window finds them: a value pushed that happens to follow one is listed too.
- The addresses are the Z80's, through what is paged in now; `bank` shows it, and does not change
  it.
- `load` and `save` take VICE's device number (`0`) and ignore it: files are the host's. `load`
  reads where the file's AMSDOS header says when no address is given.
- `reset` leaves the machine running, as in VICE.

Through the debug server, `POST /api/monitor` takes the lines as the request's body and answers
what they printed, an error if one stopped them, whether the machine is left running, and the next
prompt. Lines are run in order until one runs the machine. `z`, `n`, `ret` and `un` answer once
the machine has stopped again (after two seconds at most: `"running": true` then); `g` and `x`
answer at once, and what the run met (the lines of a `tr`, the checkpoint that stopped it and
where) comes at the head of the next answer: a request with an empty body asks for just that.
`POST /api/monitor_complete` completes a line as Tab does in the terminal: the body is the line up
to the cursor, the answer where the word being typed starts and what it may be.

```sh
curl -s -X POST http://127.0.0.1:6128/api/monitor -d 'bk bb5a
g'
curl -s -X POST http://127.0.0.1:6128/api/monitor -d 'r
m .sp'
curl -s -X POST http://127.0.0.1:6128/api/monitor_complete -d 'break TXT_O'  # {"start":6,"candidates":["TXT_OUTPUT","TXT_OUT_ACTION"]}
```

## MCP: an assistant drives the debugger

`--mcp` makes bemu a [Model Context Protocol](https://modelcontextprotocol.io) server: an
assistant that speaks it (Claude Code, an editor's) reads the machine, sets its breakpoints,
steps, types on the CPC and looks at its screen. bemu then has no window: the machine runs in real
time, and the protocol is spoken on the standard input and output, as a language server's is. The
assistant starts bemu itself, with the options of any run, and bemu ends with it:

```sh
claude mcp add bemu -- bemu --mcp game.dsk
```

Its tools:

| Tool | For |
| --- | --- |
| `monitor` | lines of the monitor's commands (the section above): registers, memory, disassembly, steps, checkpoints, labels, the assembler, files. A step is answered once it is made; after `goto`, a call with no line tells what the run met |
| `screenshot` | the CPC's screen as a picture in the shape a monitor gives it, each line twice: the visible part (768x544), or the whole raster (`whole`, 1024x700) |
| `state` | the Z80, the Gate Array, the CRTC, the sound chip and the emulator, as JSON |
| `type_text` | a text typed on the CPC's keyboard |
| `api` | any route of the debug API, by its method, path, query and body: its answer as it is (a recording of the sound or of a video is `/api/record`, keys held down `/api/keys`, the disc of a drive read back `/api/disc`, any command of the menus `/api/command`, the machine as a whole `/api/machine`) |
| `api_doc` | the routes of the API, or one in detail with the types it names |

It also gives two documents to read: the API as OpenAPI (`bemu://api/openapi.json`) and the
monitor's commands (`bemu://monitor/help`). `--debug-paused` starts the machine stopped. What
bemu has to say goes to the standard error; on Linux and macOS anything else that would be
printed on the standard output goes there too, the output being the protocol's alone.

For an assistant that does not start programs, `--mcp --port N` serves the protocol over HTTP
instead, at `http://127.0.0.1:N/mcp`, still without a window:

```sh
bemu --mcp --port 6640 game.dsk
claude mcp add --transport http bemu http://127.0.0.1:6640/mcp
```

That port is a debug server's, answered to the same callers: this computer only unless
`--debug-bind`, `--debug-allow` and `--debug-token` say otherwise (the token as a header:
`--header "Authorization: Bearer s3cret"`). A bemu started with `--debug-server` answers `/mcp`
on its own port too, window included. Over HTTP the answers are plain JSON: the server sends
nothing of its own. The revisions of the protocol answered are 2025-06-18, 2025-03-26 and
2024-11-05.

## C4CPC

gerald's C4CPC is a cartridge for the 464+, the 6128+ and the GX4000 with 512K of RAM, filled from
a micro SD card. Here the card is a folder of the computer: `--c4cpc FOLDER`, or File > C4CPC >
Select SD card folder. A CPC becomes a 6128+.

The card has sixteen slots, its folders `_C4CPC/0` to `_C4CPC/F`, each with files and folders. The
four switches choose the slot: the cartridge at the top of its folder (a `.cpr`, or else a `.bin`) is
loaded at power on, or with the cartridge's reset button. `--c4cpc-switches 3` sets them. Without a
choice it is slot F, where the card it is sold with has its menu, CprSelect, or else the first slot
that starts something.

File > C4CPC > Window has the four switches, the reset button and a browser of the card, which opens
on the switches' slot: a click enters a folder or starts a cartridge, without a menu on the card.

Taken out (Machine > Expansions > Cartridges > C4CPC > Plugged) and put back, the C4CPC keeps its card and its
switches; another cartridge inserted takes its place.

CprSelect works as on the C4CPC: it browses the card, shows the texts and starts any cartridge. It
talks to the cartridge's microcontroller through the addresses it reads; bemu answers as the
firmware 1.00.07, for the commands CprSelect uses. bemu comes with neither CprSelect nor any
other cartridge: they are on the card the C4CPC is sold with, and on CPCWiki.

Snapshots do not keep which cartridge the C4CPC holds, and Debug > Step back does not work with it.

## PicoGX

Rodrik Studio's PicoGX (<https://github.com/Neo2003/PicoGX>) is another cartridge for the 464+, the
6128+ and the GX4000 filled from a micro SD card, here a folder of the computer: `--picogx FOLDER`,
or File > PicoGX > Select SD card folder. A CPC becomes a 6128+. The card's folders are as you like.

Its menu is in its firmware, which bemu does not come with: when there is no `.uf2` file at the top
of the folder, bemu downloads `PicoGX_1.2.3.uf2` there from the project's releases. The cartridge
starts with the menu, as the real one, and File > PicoGX > Menu goes back to it. Without the
firmware (no network, a folder that cannot be written), choose a cartridge in
File > PicoGX > Window, a browser of the card, which works in both cases.

The menu shows the last cartridge started first (until bemu is closed or the PicoGX taken out), and
with P the text beside a cartridge (`Game.txt` for `Game.cpr`). `PicoGX.cfg` sets its colours, and
with `AutoFlash` the cartridge started in its place. The cartridges are `.cpr`, `.bin` and `.xpr`
files, up to 1.5 MB, a program choosing its block of 512K, and `.cro` files, a program choosing its group
(below). What a program saves is in the folder `saves`, in a file with the cartridge's name.

The commands for the groups are those of the [integration guide](https://github.com/Logon-System/CRO-Format/blob/main/doc/Guide_integration_CRO_emulateurs.md)
of the CRO format, and a CRO in the machine's own slot has them too. In the cartridge's page 0, with
code in RAM and the interrupts off, read `&133C`, `&25C4`, then the number of the command:

- `&0010`, GROUPSELECT: the low byte of the next address read is the number of the group to put there,
  at once. A number the file does not have as a cartridge changes nothing.
- `&0011`, GROUPQUERY: the next two reads give the number of the group that is there, then 0 (done), 1
  (no such group) or 2 (the PicoGX's cartridge is not a CRO).

While a program reads or writes its save, these are reads as any others.

Not emulated: the `.dsk` files, which are not listed, and the return to the menu when the
machine is reset. Snapshots and Debug > Step back are as with the C4CPC.

## X-MEM and X-MASS

ACME's two cards for the expansion port. Machine > Expansions has both.

The X-MEM is 512K of RAM (the machine has 576K with it) and 512K of flash memory that holds 32 ROMs of 16K.
`--xmem FILE` plugs one: the file (512K) keeps its flash, and is made when the flash is first written; a ROM
is not one, it goes in the flash by the window below. The CPC
sees the ROM of each number, but 7, which stays the machine's own AMSDOS, and 0, its BASIC. Machine >
Expansions > Memory and ROMs > X-MEM > Window lists the ROMs, loads and erases them, and has the card's switches:

- Boot from the X-MEM (`--xmem-switches boot`): the firmware in the place 7 and the BASIC in the place 0
  take the place of the machine's. A file of 32K loaded in the place 7, as the card's firmware is, fills both.
- Flash can be written (`free`): a program of the CPC can write it, as the `|FLASH,"FILE.ROM",5` of the
  card's own firmware does.
- Hide its ROMs (`hidden`): the CPC sees none of them, to start one that a ROM stops.

Loading a snapshot puts the switches back as they were, but leaves the flash as its file has it: a ROM
put there since is not lost. The Dandanator's romset, the Nova's memory and the Booster's files stay in the
same way.

The X-MASS is an IDE disc at the SYMBiFACE II's addresses (`&FD06`-`&FD0F`), which UniDOS, CubeMDOS and
JarvisOS know. `--xmass FILE` plugs one: the file is the disc, 512 MB or as long as the file when it is
longer. It is a raw image, which grows as sectors are written, and which a computer can mount. A new one
is empty: the DOS of the CPC formats it, or a computer makes the image, with an MBR and a FAT16
partition.

```sh
cargo run --release -- --xmem xmem.rom --xmem-switches boot,free --xmass disc.img
```

SymbOS runs from the X-MASS, on an image of a FAT disc with a partition table. bemu does not come with
the cards' own software.

## SymbOS

Machine > ROMs > SymbOS starts SymbOS 4.0 with the hardware chosen: an M4, an X-MASS, an Albireo, two of them
(a USB key, and a USB mouse), an X-MASS with that mouse, or a floppy disc. Each takes out the other cards
SymbOS could read, plugs its own and a Nova for the time (an M4 has it), gives the CPC 576K, restarts it and
types `|SYM`. The disc is bemu's: SymbOS's files, downloaded from symbos.de the first time (24 MB), are kept in the
folder `symbos` beside bemu's preferences, as a folder for the M4, a 500 MB image for the X-MASS and the Albireo, a DSK
for drive A. The files of your own cards are not touched. "Plugged" puts the ROMs in, or takes them out, and
leaves the cards as they are. What bemu downloads (this, FutureOS, impDOS, the PicoGX's firmware, the
sounds of the disc drive) comes while the machine goes on: a message says so, and the command goes on by itself after it.

The ROMs are the preview of 4 March 2025, the first that reads a disc on an Albireo. SymbOS reads and writes
sectors: on an Albireo whose key is a folder it reads all, but saves nothing, and bemu says so; give it the
image of a FAT disc to save files. The cartridge for the CPC Plus is the release of 31 January 2025.

## FutureOS

Machine > ROMs > FutureOS starts FutureOS (system .8, by Dr. Stefan W. Stumpferl), on a CPC 6128 or a CPC Plus. It
needs no mass storage. Its set-ups are a Nova, for the time, with its applications on a disc in drive A; the same with
a USB mouse on an Albireo; the same with a PlayCity and a Digiblaster; or an M4, its files on the SD card. `|OS`
starts it; SPACE, A, then D lists the disc. On the M4, H opens the shell of its card, which D lists. The ROMs are in
English, French or Spanish as those of the CPC.

FutureOS is free for non commercial use, all rights reserved: bemu does not come with it, but downloads it from
[its author's site](https://futureos.cpcwiki.de) the first time, in the folder `futureos` beside bemu's preferences.
Delete that folder, and its archives in `downloads`, to have a newer version.

## impDOS

Machine > ROMs > impDOS starts impDOS (by AsT of iMPACT), a DOS for the X-MASS with folders and long discs: alone, with
an Albireo or with an M4 beside it, whose files its manager SYSco (`|SYS`) copies. The disc is bemu's, a file in the
folder `impdos` beside bemu's preferences, formatted the first time. Its ROMs go in slots 3 and 4, in place of
SymbOS's, and not with UniDOS. They too are downloaded from [its author's site](https://impdos.wikidot.com).

## Gotek

A Gotek is a floppy drive emulator that fits in place of a disc drive and reads disc images from a
USB key. It is a kind of drive, for A, for B or for both: File > Drive A > Kind > Gotek, then
File > Drive A > Gotek > USB key folder… for its key (choosing the key makes the drive a Gotek too). The
key is a folder, or a file with USB key image…: the image of a FAT disc, such as a real key copied sector
by sector. On the command line, `--gotek KEY` is for drive A and `--gotek-b KEY` for drive B, a folder or an
image. A key is in one of them at a time; a drive that was a Gotek finds its key again when it is
one again. It works as one with the HxC firmware:

- Next disc and Previous disc are its two buttons, First slot is both together. File > Drive A >
  Gotek > Window has them, the three digits, and a browser of the key: a click shows any image of it.
- With `HXCSDFE.CFG` on the key, the images are those of its slots. The HxC manager fills them from the
  CPC. Its ROM comes with bemu (version 5.1, by NoRecess): `--hxc`, or Machine > ROMs > HxC manager,
  puts it in slot 9 (5 on a 464). After a reset, `|HXC` starts it (`|HXC,1` for drive B). It
  browses the key, puts images in slots, saves them, and offers to make `HXCSDFE.CFG` on a new key. H
  shows its keys. The slot chosen last is shown again at the next start.
- The slot 0 is `AUTOBOOT.HFE`, if the key has one: the same manager as a disc (`RUN"HXC`), found with
  the ROM in [its archive](https://www.norecess464.com/productions/hxc-manager-v4/index.html).
- Without `HXCSDFE.CFG`, the images are the files `DSKA0000*` to `DSKA0999*`, or else the DSK and HFE at the
  top of the key, by name.

```sh
cargo run --release -- --hxc --gotek FOLDER --gotek-b key.img
```

What the CPC writes on a disc goes to its image on the key, whatever "Save discs automatically" says:
when the motor stops, and before another disc is shown. A disc inserted in that drive by File > Drive
takes the place of the Gotek's until a button is pressed, and is not written on the key. A `--dsk` for a
drive that has a key is left out. An image that cannot be written (a read-only file) is said in the window.

A program of the CPC reads the sectors of the key itself by the firmware's "direct access" (the
cylinder 255), as the manager does. In an image, it may write any of them. Those of a folder are made up
from its files: what it writes in a file goes to the file, which cannot grow; a file it adds at the top of the key is added to the folder when it leaves the direct access; what else it
writes in the FAT or a folder is lost then. Snapshots do not keep which
disc the Gotek shows, and Debug > Step back does not work with it. Not emulated: FlashFloppy's own
browsing of folders with the buttons, and its files `FF.CFG` and `IMG.CFG`.

## CATRUN

CATRUN 2.0, by NoRecess, saves typing `CAT` then `RUN"NAME`: it lists the files of the disc, and runs the one
chosen. Its ROM comes with bemu: `--catrun`, or Machine > ROMs > CATRUN, puts it in slot 2, on every model.
After a reset, Ctrl+Tab (Shift+Tab on a 464) or `|CATRUN` starts it, from the prompt of BASIC, in MODE 1 or 2:

- the arrows choose a file, Return runs it, Esc goes back to BASIC;
- H shows the other keys: A and B for the drive, R to rename, D to delete, S to choose several files, U for
  the user number. With UniDOS it also browses the folders, and copies and moves files.

SymbOS wants the same slot: the last one plugged has it. With the M4 it lists the
files of the card, and runs them, in a folder that holds only files; where there are folders too it only shows
a CAT. `|DISC` first goes back to the discs.

```sh
cargo run --release -- --catrun --dsk FILE.dsk
```

## Vortex RAM card

`--model 464 --vortex`, or Machine > Expansions > Memory and ROMs > Vortex RAM > Fitted: the RAM expansion
vortex Computersysteme sold from 1985 for the CPC 464 and 664, a board fitted inside the computer, on the
sockets of its Z80 and its Gate Array. `--vortex KB`, or the sizes of its menu, pick the model: SP 64, 128,
256, 320 or 512 (the default). Its RAM is not the 6128's: a program picks one of its 64K blocks with port
`&FBBD` (bits 0 to 2 the block, bit 5 the card's RAM), and one half of that block with the byte written to the
Gate Array's memory register (bit 5 the card's RAM, bit 6 the half: `&0000`-`&7FFF` or `&8000`-`&FFFF`). The
half then takes the place of the CPC's own RAM, at the same addresses; the screen is always the CPC's.

The card comes with BOS, its system, as upper ROM 6: BOS 2.1 (1987, the 464's or the 664's, by the
machine) or BOS 1.0 (1985, for the 464): `--vortex-rom 1.0`, or the menu; `--vortex-rom FILE.rom`, or ROM…,
for another dump of 16K. BOS 2.1 says what it found when the CPC starts (`BOS 2.1 SP512`), and adds its
commands to BASIC: `|ID` (how the RAM is shared), `|BOS` (BASIC over the banks: `|BANK`, `|GOSUB`, `|GOTO`,
`|RETURN`), `|POKE`, `|PEEK`, a RAM disc and a printer spooler under CP/M 2.2... BOS 1.0 draws the card's
size at the start, and has its commands after `|BOS`. Their handbook is vortex's.

The card goes in a 464 or a 664 only, with their socketed chips: the machine refuses it in a 6128, a CPC+
or a cost-down 464 (CRTC 4), whatever asks for it (the command line, the menus, the library's
`try_plug_expansion`), and takes it out when it becomes one of them. It does not go with `--ram`: both sit
on the Gate Array's register. Its RAM and its registers are part of a saved state; its RAM is empty when
bemu starts. Under BOS 2.1, `|PEEK` of an address below `&8000` in a bank from 1 on gives the CPC's own
byte: its ROM does so (it does not write `&FBBD` there), on a real machine too as far as its code tells;
BOS 1.0's `|PEEK` reads the bank.

## ULIfAC

`--ulifac`, or Machine > Expansions > Memory and ROMs > ULIfAC > Plugged: ikonsgr's "Ultimate Interface for
Amstrad CPC", a card of the expansion port that is a RAM expansion, a ROM board or both, with a USB key and
disc images behind its microcontroller. The card's own ROM runs as it is (`|HELP` lists its commands), out of
the author's firmware file, revision 5, which bemu comes with; `--ulifac-firmware FILE.hex`, or Firmware… in
its menu, takes another file of the same layout (Firmware of revision 5 goes back to bemu's). The microcontroller's program is not run: bemu does what it does.

Its USB key is a folder or a FAT image: `--ulifac-usb DIR|IMAGE`, or USB key… in its menu. The card looks for
it when the CPC starts (or `|USB`); then `CAT`, `LOAD`, `RUN` and `SAVE` are about its files (`SAVE"NAME"`
adds no `.BAS`: the card does so), `|CD,"FOLDER"` goes in a folder and `|CD` back. `|MG,"DISC.DSK"` names a disc image of the key and `|FDC` gives it to the disc
controller: the image is put in drive A of the machine, and what is written on it goes back to the file once
the motor has stopped. `|EN` leaves the disc for the key's files. `|MROM,"FILE.ROM",6` puts a ROM of the key
in slot 6, and `|SW` goes to the ROM board (the RAM/ROM button). `|6128` fills the slots with the 6128's
firmware and BASIC. `|GALA`, `|PACMAN` and `|KGOR` start Galachip, Pac-Man and Killer Gorilla.

The card is in one of three modes. `--ulifac` (or `--ulifac ram`): 512K of RAM, a standard expansion (576K in
all). `--ulifac rom`: 32 ROMs of 16K, and the machine's own RAM. `--ulifac dual`: 16 ROMs beside 256K of RAM
(320K in all), or 192K on a 464 (256K in all), where the configuration `&C3` works as on a 6128. The RAM is
the machine's (Machine > Memory expansion shows it): plugging the card, pressing its button or unplugging it
sets it, and the CPC restarts (a program that presses it, `OUT &EF00,90`, goes on). The card's RAM/ROM button is ROM board on, in its menu: from the RAM mode to
the ROM mode chosen below it (32 ROMs, or dual), and back. A program chooses that mode too (`OUT &EF00,71`
or `72`), for the next press of the button.

`--ulifac-rom SLOT=FILE` (several times), or Load a ROM…, puts a ROM in a slot, 0 to 31 (the first 16 in dual
mode), and enables it, as `|MROM` does: a file of 16K at most (an AMSDOS header before it is skipped) or an
embedded ROM (`inner://NAME`); `5=none` empties the slot. The CPC finds the ROM at its next reset. An upper ROM whose number is enabled is read from
the card, the others from the CPC. `--ulifac-lower`, or Slot 0 is the lower ROM, puts slot 0 in the firmware's
place (it needs a ROM there); upper ROM 0 is then read from slot 1. So `--model 464 --ulifac dual --ulifac-lower --ulifac-rom
0=inner://os6128 --ulifac-rom 1=inner://basic6128` starts a 464 as a 6128, which is what `|6128` does on the
real card. The mode, the lower ROM, the names of the ROMs, the key and the firmware chosen are kept with the session.

Port `&EF00` configures the board, as the guide lists: 0-31 enable a slot, 100-131 disable it, 61 and 60 all
of them, 51 and 50 the lower ROM, 151-181 the slot (1-31) upper ROM 0 is read from while the lower ROM is on,
71 and 72 the ROM mode. A question written there is answered by `INP(&EF00)`: 200-231 (a slot: 170 enabled, 0
not), 199 (the lower ROM: 150 or 100), 195 (the slot of upper ROM 0), 196 (1 in RAM mode, 2 with the ROM
board on), 194 (the RAM: 100 or 0), 191 and 192. A reset leaves the board as it was configured. 40 and 41
(the RAM off and on) are kept and read back, no more: the RAM stays. The real card has no `&C3` in the RAM
mode of a 464; here it has.

The serial port: `OUT &FBD0,x` sends a byte, `INP(&FBD1)` is 255 when one was received and 1 when none,
`INP(&FBD0)` reads it; `OUT &FBD1,x` is a command of the interface, `OUT &FBD2,x` the number of the card's
ROM (5). With the USB key connected (`|USB`), the USB chip is at its other end. Without, it is what
`--ulifac-serial`, or Serial port in the card's menu, puts there (Nothing at first):

- `pc=FOLDER`, or PC folder…: the author's PC program, serving that folder. `|EN` (or `|EN2`), then `CAT`,
  `LOAD`, `RUN`, `SAVE`, `|CD` and `|DEL` are about its files, and `|MG,"DISC.DSK"` with `|FDC` puts one of its
  disc images in the drive (`|CAT,1` lists them). `|2PC` copies files of a floppy to the folder once Receive
  files from the CPC is ticked in that menu (hold RETURN to send); `|2CPC` and `|DSK` write to the floppy the
  files, or the disc image, chosen with Send a file to the CPC….
- `wifi`, or WiFi module: an ESP8266 module, with its AT commands, on the network of the computer: `AT+CIPSTART`
  connects, `AT+CIPSERVER` serves. It joins any access point, whatever its name and password. `|COM` and `|TER`
  talk to it, `|WF,1` configures it and connects to a host, `|WF` does it again.
- `listen:ADDRESS:PORT` or `connect:ADDRESS:PORT`, or TCP null modem…: a TCP socket, one byte of it a byte of
  the port.

A USB key is connected before the serial port is: with one, `OUT &FBD1,93` stops the card from looking for it
at each start (`OUT &FBD1,92` starts again), and `|USB` lets it go.

The card's EEPROM (1K: `|WROM` and `|LROM`, the settings `|WF,1` saves, the number of the card's ROM, "auto
USB") is kept with the session. `|WF,1` saves the password it was given there, as typed: any will do.

Its buttons are in its menu: Reset (the CPC is reset), Pause (the emulation is paused, or runs again), and
Disc swap, which goes to the next of the four images named (`|MG`, `|MG2`, `|MG3`, `|MG4`). The Expansions
window shows the mode, the slots enabled, the lower ROM, the key and the disc image.

## Links between CPCs: Virtual Net 96 and the crossed cable

Two ways the printer ports of several CPCs were wired together to play. They are different wirings: a
program written for one does not work on the other unless it was made for both.

### Virtual Net 96

`--vn96`, or Machine > Expansions > Printer and serial > Virtual Net 96 > Plugged: the device of the network
Hage and Steve of Wizcat made in 1996, on the printer port. It is a transistor: it pulls the network's one
data wire to zero while the CPC's /STROBE is high (a byte with bit 7 at 0 written to `&EFxx`, as after a
reset) and lets it go with bit 7 at 1 (`OUT &EF00,128`); the CPC reads the wire on BUSY (bit 6 of `&F5xx`:
1 with the wire at one). The wire is at one only when every CPC lets it go, and the programs send their bits
on it themselves, one every 16 to 23 microseconds. Any number of CPCs share the wire.

The device has a switch, off when it is plugged: Switch on, in the same menu, puts the CPC on the wire. As
on the real one, switch it on once the program of the network runs: before, the CPC holds the wire at zero
and the others cannot talk: Shoulder Dash then says "GAME RUNS ALREADY!" on one CPC and "DATA ERROR!" on the
other, until the CPC that holds the wire is reset with its switch off, or runs the game too. Off, BUSY follows
the CPC's own transistor. The device may be plugged before the program starts or after.

### The crossed cable

`--link-cable`, or Machine > Expansions > Printer and serial > Link cable > Plugged: an end of the cable of
"The CPC Connection" (Andreas Stroiczek's Power Tetris, CPC Amstrad International, 1990), which Rubik's Race
asks for too: D0 of each CPC (bit 0 of what it writes to `&EFxx`) on BUSY of the other, and the grounds
together. Two CPCs, each reading only what the other writes. With nothing at the other end BUSY reads one,
as the pin left alone.

### Playing with other bemus

A window runs one CPC; the others at the other end of the wire or the cable are in other bemus, on this
computer or on others. Each player plugs the same device and starts the game. Then, in
Machine > Expansions > Printer and serial > Network play:

| | One player | The others |
|---|---|---|
| On the same network | Wait for them on this network | Join one…, nothing to type |
| Over the Internet | Wait for them on the Internet, and send the address it shows (`1.2.3.4/k7m2qx`) | Join one…, with that address |

With the Virtual Net 96, Switch on in its own menu once the game shows its menu, as on the real device.
Leave, in Network play, puts the CPC back alone. The session, with the address to give, is in the Expansions
window. The cable takes two CPCs, the wire up to eight.

The command line does the same: `--link-host [PORT]` (TCP port 6128 when none is given), with
`--link-internet` for the Internet, and `--link-join [ADDRESS]`. Two players at Shoulder Dash on a home
network:

    bemu --vn96 --dsk validation/link/shoulder_dash.dsk --autorun --link-host
    bemu --vn96 --dsk validation/link/shoulder_dash.dsk --autorun --link-join

When it does not work:

- **"No route to host" on a Mac**, whichever side it is on: macOS keeps bemu from the local network, and
  bemu says so as soon as it waits or joins. In System Settings > Privacy & Security > Local Network, allow
  the application bemu was started from (Visual Studio Code, for a bemu run in its terminal), or bemu itself,
  then start both again. Programs run in macOS's own Terminal need no permission.
- **No bemu found on the network**: join the address the one that waits shows (`192.168.1.20`). Its
  computer's firewall must let bemu receive connections (the system asks the first time): TCP port 6128, and
  UDP port 6128 to be found without an address.
- **The router does not open the port**: bemu asks it by UPnP, which some have off, and some Internet
  providers share one address between several customers, so that nobody can be reached. Either send the TCP
  port 6128 to the computer that waits in the router's settings, or have both computers on the same VPN and
  join the address the VPN gives to the one that waits. With a port opened by hand, the address to give is
  that of the router on the Internet, with the `/` and the code bemu shows after it.

**What goes through the network.** Not the wire: its bits last 11 to 23 microseconds and a CPC looks at it
every ten or so, when the fastest network takes hundreds to answer. Each bemu has a copy of every CPC and
runs them all, linked in the same program to the microsecond; only the keys (and the joysticks) go through
the network, fifty times a second. A key counts at the same fiftieth of a second in every bemu, 40 ms after
it was pressed on a home network, more on a slower one: the session says how long when it starts. When the
keys of a CPC are late all the others wait for them, so that a bad network slows the game down and never
makes the CPCs differ.

The bemus compare their CPCs once a second. Were they to differ, each gives its own again and they go on
from there, with a note; what the game had said meanwhile on the wire may be lost to it. The same happens,
without a fault, when a player inserts a disc, resets their CPC or changes its memory. A window's own CPC is
never replaced by the copy another bemu has.

What to know:

- **Who joins has a copy of your CPC**, its RAM and its discs, and you of theirs, and nothing is encrypted.
  Play with people you trust, and leave the session after: the router's port closes then. On the Internet
  only those who have the whole address, its end after the `/` too, are taken; on the same network, any
  bemu.
- The same version of bemu is needed on all sides: another one is refused, and both players are shown the
  two versions and which bemu is the older. Builds of one version may differ too: the machine format and
  the network format the message gives must be the same.
- The printer port's link is the only card of the CPC: the others (an M4, an Albireo, a mouse) have files or
  a clock of their computer's. Unplug them first; bemu names the one that prevents a session.
- Each bemu runs all the CPCs: with many of them, or on a slow computer, choose Machine > Precision > auto
  or nop.
- The debugger pauses a linked CPC (the others then wait), but no breakpoint nor step stops it. The writes
  to the hardware are not drawn on the picture. CSL scripts wait for the end of the session.
- Not in the web page, the Android app nor the libretro core.

### Several CPCs in a program

In the library, CPCs share a wire (`bemu::link::Wire`, `Vn96::on(&wire)`) or a cable (`bemu::link::Cable`,
`CableEnd::on(&cable)`), each device given to `plug_printer`, and see one another to the microsecond when
they are run together, a tick each in turn (`bemu::link::run_together`), from `Wire::align` or
`Cable::align` on; `bemu::link::screens` takes their pictures. `tests/link.rs` does so: routines written
from the documentation send bytes both ways, Wizcat's chat program, DIALOG, talks between two CPCs, and the
games of `validation/link` (Shoulder Dash on the Virtual Net, Power Tetris and Rubik's Race on the cable)
are played by two machines. `examples/link.rs` runs several linked CPCs from a script of keys and saves
their screens (`cargo run --profile test --example link -- --help`; `validation/link/README.md` has a script
for each game). Start the CPCs at different times, as it does: twins draw the same random numbers, and the
programs of the Virtual Net order the CPCs by them. What a device holds is part of a saved state; a CPC
wired to others is not one whose run can be played again.

## Multiface II

Romantic Robot's Multiface II comes with its 1986 ROM: `--multiface2`, or Machine > Expansions >
Stop buttons > Multiface II > Plugged. Another dump of its 8K program can replace it: `--multiface2 FILE.rom`, or
ROM… in the same menu. A file saved on a CPC's disc, with its 128-byte AMSDOS header, is taken
too.

Machine > Expansions > Stop buttons > Multiface II > Window shows the card with its two buttons, Stop (the red
one) and Reset (the CPC's), and what the card is doing: hidden or not, paged in or not, a program
stopped or not.

Its stop button is also Machine > Expansions > Stop buttons > Multiface II > Stop button, or right Alt+Shift+F8: the program
stops and the Multiface's menu takes over. The button does nothing more until the menu gives
the program back. Then, as the real card does, the Multiface hides itself: OUT &FEE8 (page in)
and &FEEA (page out) only work after a reset or a stop, so the program it gave back can't find
it.

While paged in, its ROM is at &0000-&1FFF and its RAM at &2000-&3FFF, in place of the CPC's
ROM or RAM there; the writes there go to its RAM, the CPC's keeps its bytes. It keeps in its
RAM what the CPU writes to the Gate Array, the CRTC, the PPI's control and the ROM select, for
its program to save and restore the machine.

## Mirage Imager

`--mirage-imager`, or Machine > Expansions > Stop buttons > Mirage Imager > Plugged: Mirage Microcomputers' card with a
red button, as the Multiface II. It comes with its ROM (`--mirage-imager FILE.rom`, or ROM… in the same menu, for
another), and has its window and its Stop button in its menu. Stopped, a program is given back by a letter (its
title goes), then R (Run) and RETURN.

## Hackit

`--hackit FILE.rom`, or Machine > Expansions > Stop buttons > Hackit > Plugged: Siren Software's Hackit (Le Hacker
in France). bemu comes without its ROM: FILE.rom is your dump of its 16K program, which the menu asks for the
first time. The card has a switch and a reset button and no memory of its own: with Switch on (in its menu), its
ROM is in BASIC's place, and a reset (Machine > Reset) starts Hackit instead of BASIC, with the memory as the
program left it (but what the firmware sets again at a reset). Switch off and a reset give BASIC back. The
switch is off when the card is plugged, and is kept with the session.

## M4: the hack menu and the reset button

The M4 (`--m4 DIR`, or Machine > Expansions > Storage > M4) has two buttons in its menu.

Hack button stops the program and starts the board's hack menu: the Z80's registers, the palette, the
CRTC and the sound chip as the program left them, a snapshot saved to or loaded from the SD card, pokes,
the memory shown. R gives the program back. Its keys are read a few times a second: hold them a moment.
bemu comes without that menu, which has no licence: it is the file `NMIROM.BIN` at the root of the SD
card folder, where the real board (firmware 2.0.7) looks for it too. It is assembled with rasm from
<https://github.com/M4Duke/m4hackmenu>. Without the file, the button says so.

Reset button is the board's: the board starts again at the root of its SD card and resets the CPC.
Machine > Reset is the reset switch of the later boards: the CPC alone, the board stays in its folder.

## Play2CPC

The Play2CPC (`--play2cpc`, or Machine > Expansions > Cartridges > Play2CPC > Plugged) adds to a CPC what a program made for
it uses:

- 512K of V-ROM: RAM in the place of the upper ROMs &E0 to &FF;
- a Yamaha OPN3 (YMF288): three AY channels, where the PlayCity has its left AY, and six FM channels. A register
  is chosen at &F988 (first page) or &F984 (second), its value goes to &F888. Its drums are silent: their samples
  are in a ROM inside the chip, which bemu does not have. It answers at &F98A, &F98B, &F88A and &F88B too, the
  ports of the one program known for it (`validation/play2cpc`): inferred, no document says so;
- an NMI on the CRTC's CURSOR, as the PlayCity's: `OUT &7Exx` starts it, `OUT &7Fxx` stops it.

With a cartridge in it (`--play2cpc FILE.cpr`, or Cartridge… in the same menu), the CPC restarts on it, paged as on a
CPC+; it needs a cartridge that does without the CPC+'s own chips. An `.xpr` is a rewritable cartridge: what
the program writes stays in memory (and in the snapshots), not in the file. On a CPC+, the cartridge goes in the
machine's own port.

## Speech synthesisers

Machine > Expansions > Sound has three, which a program drives by itself, or through the software that came with them:

| card | option | chip | ports |
|---|---|---|---|
| Amstrad's SSA-1 | `--ssa1` | SP0256-AL2 | &FBEE |
| dk'tronics' | `--dk-speech` | SP0256-AL2 | &FBFE |
| Techni-Musique's (TMPI) | `--techni-musique` | MEA 8000 | &FBFE, &FBFF |

Their software (`|SAY`...) is not in bemu: the SSA-1's came on a tape; dk'tronics' is a 16K ROM, to load in an upper
ROM slot (Machine > ROMs).

## Keyboard

The host's keys press the CPC's: the letters, digits and punctuation, RETURN (Enter), the
keypad's ENTER, DEL (Backspace), CLR (Delete), ESC, TAB, CAPS LOCK, SHIFT, CONTROL (Ctrl),
COPY (left Alt) and the cursor keys; the keypad's digits and dot are the CPC's f0-f9 and f., and
F1 to F10 are f1 to f9 and f0. Right Alt is none of them: it is the shortcuts' (below).
`--keyboard` picks how (right Alt+K switches it in the window), as VICE's mappings:
- **symbolic** (the default): a key types the character it types on your keyboard, whatever
  its language and the CPC's (`--language fr`, `es` or `dk`: the ROMs of that country, French ones being AZERTY);
- **positional**: a key presses the CPC key at its place, for games (on Linux, in the default
  window, give `--host-keyboard-layout azerty` or `qwertz` if yours isn't QWERTY).

On the CPC, the cursor keys alone move only inside the line being typed: at `Ready` they move
nothing. To edit a line already on the screen, hold SHIFT with the cursor keys to move the copy
cursor to it, then press COPY (left Alt) to copy its characters into the line being typed, as on a
real CPC. That is also how a character the CPC has no key for is typed: the `~` of an M4's 8.3
name (`COLUMN~1.DSK`, as `CAT` shows it) is copied from the screen, or written `CHR$(126)`.

Video > Overlay > Show the interrupts (`--overlay-interrupts`) draws where they fall: a dashed line across
the picture where the Z80 takes one, with a block where the beam was, and a dotted one where one is
asked for and has to wait (the program has them disabled). The Gate Array's are red, a CPC+'s raster
interrupts blue, those of its sound channels green.

Video > Overlay > Show the keys pressed (`--show-keys`) writes the keys the CPC has down in the bottom left corner
of its picture, over what the monitor shows (the tube does not bend them), by the names on its own keyboard: on the window, and on the screenshots and the videos too, those made
with no window included (but not a `--csl` script's screenshots).

## Shortcuts

The emulator's shortcuts have right Alt with them (right Option on a Mac), a key the CPC does not
have: right Alt+F5 runs and pauses, F10 with it steps over, F11 steps in, F9 toggles a breakpoint, F7
saves a snapshot, F4 toggles the maximum speed, Enter the fullscreen, P opens the command palette,
O a file, Q quits. The menus and the buttons say each command's; Help > Keyboard shortcuts lists
them all and changes them (kept with the preferences).

- The keys are the CPC's while its picture has the keyboard. In a debugger's window, or a window
  docked beside the picture once it was clicked, they are not: the function keys and Enter do
  without right Alt there (F5, F10...). Beside docked windows, the picture has a frame while it has
  the keyboard; a click on it gives it back.
- Right Alt pressed alone goes to the menu bar: then the underlined letters, the arrows, Enter and
  Escape.
- Right Alt is AltGr on many keyboards. A character it types that the CPC has (`|`, `#`, `@`...)
  is typed: the key is then not a shortcut (on an AZERTY keyboard, most of right Alt+2 to 9, which
  open the debugger's windows elsewhere: give them other keys if you use them).

## Mouse

A Kempston mouse (`--kempston-mouse`, or Machine > Expansions > Joysticks and mice >
Kempston mouse) follows the
host's mouse while it is over the CPC's screen, in the default window (`--frontend winit`): its
counters, read at &FBEE (X) and &FBEF (Y), count a mode 1 pixel for each one the pointer
crosses, X to the right and Y upwards. Its left and right buttons are bits 0 and 1 of &FAEF,
active low. The interface keeps its own moves and clicks: a menu or a window under the pointer
moves nothing.

An AMX mouse (`--amx-mouse`, or Machine > Joystick > AMX mouse) takes joystick 1's place, on
the keyboard matrix's line 9: for each mode 1 pixel (or scanline) the pointer crosses, it holds
a direction bit low (0 up, 1 down, 2 left, 3 right) for 1/300 s, the time between two
interrupts, as the real one does. A faster move than 12 steps ahead is cut short. Its buttons
are bits 4 (left), 5 (right) and 6 (middle), low when held; bit 7 stays the keyboard's DEL.

An Albireo has a USB port, where a mouse goes (`--albireo-mouse`, or Machine > Expansions > Storage > Albireo >
USB mouse; it plugs the Albireo when it is not): SymbOS uses it. One board does a mouse or a key, not both:
the folder or the image, if there is one, is then on a second Albireo at &FE40, which UniDOS knows, and the
mouse on the first at &FE80, where SymbOS looks for it. SymbOS reads the key there.

A MultiPlay (`--multiplay`, or Machine > Expansions > Joysticks and mice > MultiPlay) has two ports of its own, each for a joystick or
a mouse. Its joysticks are the third and the fourth of the computer, for games with four players; the first goes to
the port A, and the second to the port B, when Machine > Joystick gives them to nothing else. `--multiplay
joystick,mouse`, or "Mouse in the port B", puts the mouse where SymbOS looks for it.

With one of these mice plugged, a click on the CPC's screen captures the host's pointer: it is
hidden and held in the window, and the mouse's own moves go to the CPC's, however far it goes
(the click itself is not the CPC's). Ctrl+left Alt gives the pointer back, as does leaving the
window or unplugging the mouse. The status bar says which of the two to do. The Gunstick aims where the pointer is: it does not capture it.

A Gunstick, MHT's light gun (`--gunstick`, or Machine > Joystick > Gunstick), also takes
joystick 1's place: it aims where the host's mouse points on the CPC's screen, and the left
button is its trigger (bit 4 of line 9, low when pulled). Its sensor (bit 1, low when it sees
light) sees the screen under the pointer as the beam draws it, as a real one does: a flash
for 8 lines once the beam has drawn the pixel under the pointer, then dark until the next
frame draws it (games count the lit reads over a frame). It sees light when that pixel's
luminance is above 45%: white, yellow, grey or cyan targets, not red or blue ones. The frames
a slow phone skips are drawn all the same while it is plugged: it needs them. In a CRT
display, aim with the raw picture's geometry: the glass's curvature is not taken into account.

The web build plugs one with its `mouse` setting (`'kempston'`, `'amx'` or `'gunstick'`, see
`bemu-web/README.md`): a click on the picture locks the pointer for a mouse (the browser's
Pointer Lock), Escape gives it back. In the libretro core, port 1's device (RetroArch's
Controls > Port 1 Controls > Device Type) is the joystick, a Kempston mouse, an AMX mouse or
the Gunstick, which reads RetroArch's light gun (its place on the screen, its trigger). With
the joystick, the "Mouse" core option still plugs one: the frontend's mouse moves a Kempston
or AMX mouse, and its pointer aims the Gunstick. The controls menu names the joystick's
buttons: B is Fire 2 (the main button), A Fire 1. Port 2 is the second joystick.

## Example scripts

`examples/` holds scripts that set a machine up and run something on it; each
one's header says more.

| script | what it shows |
|---|---|
| `examples/unidos.sh FOLDER [RUN]` | UniDOS on a Nova and an Albireo, the USB key a host folder |
| `examples/uniload.sh [FOLDER]` | UniLoad, Roudoudou's game launcher, on UniDOS |
| `examples/willy.sh --pack [FOLDER] [PATH]` | Willy's OPL3: PulkoMandy's vgmplay plays a tune of the OPL3 player pack |
| `examples/willy.sh [--s2p FILE.sf2] [DSK]` | Willy's OPL3 and S2P, from BASIC |
| `examples/rulezcharge.sh [SD_FOLDER]` | RulezCharge on the M4, downloading from cpcrulez.fr |
| `examples/dandanator.sh [ROMSET.rom]` | the CPC Dandanator Mini |

UniLoad and the OPL3 player pack are their authors' archives, not part of bemu: without a
FOLDER, the scripts download them from roudoudou.com (about 60 MB each, once) into
`examples/downloads/`. `examples/willy.sh --pack` alone plays Wolfenstein 3D's title tune;
PATH picks another (`MUS0F/ALONEDRK/01INTRO.VGM`), or `-` leaves the player's prompt to you.
