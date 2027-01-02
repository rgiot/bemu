# Notice

## bemu's own code

bemu's source code is licensed under either of the [MIT licence](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option. That covers this repository's code:
the emulator, the web package, the Android app (bemu-droid), the libretro core (crates/bemu-libretro) and their tools. cpclib
([cpcsdk/rust.cpclib](https://github.com/cpcsdk/rust.cpclib)), from the same author, is under the
MIT licence.

## bemu's binaries: GNU GPL, version 3

The desktop executables, the Android app and the libretro core link the **HxC floppy library** (`hxcfe`, `hxcfe-sys`:
HFE images), which is GPL-3.0-only, with parts under the GPL-2.0-or-later (ADFlib, the FAT File IO
Library, libsap). As combined works, **these binaries are distributed under the
[GNU GPL, version 3](LICENSE-GPL-3.0)**. bemu's own code keeps its MIT / Apache-2.0 licence, which
the GPL-3.0 accepts.

Their corresponding source is:
- this repository, at the release's tag;
- the crates, [cpclib](https://github.com/cpcsdk/rust.cpclib)'s among them (`SOURCE.txt`, in each
  archive, and the release's page name its version), at the versions of `Cargo.lock`, `bemu-web/Cargo.lock`, `bemu-droid/rust/Cargo.lock` and `crates/bemu-libretro/Cargo.lock`.

The web package does not contain HxC: it is MIT / Apache-2.0 plus the third-party components it
lists.

**bemu's binaries must be given away, not sold.** The CPC's ROMs are distributed with Amstrad's
permission for emulators that are not charged for. HxC contains an LZW packer from Parallax
Software (`xml_disk/packer/lzw.c`) whose licence forbids revenue-bearing use.

## What is not bemu's

Everything bemu's binaries contain and is not its author's, with its licence text, is listed in
[crates/bemu-ui/licenses.json](crates/bemu-ui/licenses.json). The desktop window and the web page show it
in Help > Third-party licences, and the Android app in Settings > Licences & credits.
`tools/licenses.py` writes that file from Cargo's dependency graph (the crates linked into each
build) and from [third_party/extra.json](third_party/extra.json) (what Cargo does not know). The CI
checks that it is up to date.

### The ROMs in `crates/bemu-roms/roms/`

They are embedded in the executable (`inner://NAME`, `--list-roms`) so that one file runs
everything. Each stays its authors' property, under its own terms, and is distributed unmodified, except the
CPC+ system cartridges, five bytes of which start BASIC without their menu.

| Files | What | Whose |
|---|---|---|
| `os464`, `os664`, `os6128`, `basic464`, `basic664`, `basic6128`, `amsdos`; French: `os464_fr`, `basic464_fr`, `os6128_azerty`, `basic6128_azerty`; Spanish: `os464_es`, `os6128_es`, `basic6128_es`; Danish: `os464_dk`, `basic464_dk`, `os6128_dk` | The CPC's firmware, BASIC and AMSDOS, of every country, in one file (`cpc_classic.cro`: `CPC_CLASSIC_ROMS.cro` of <https://github.com/Logon-System/CRO-Format>) | Amstrad and Locomotive Software. Amstrad has allowed their distribution with emulators that are not charged for, keeping its copyright. |
| `plus_basic_uk`, `plus_basic_fr`, `plus_basic_es` | The system cartridge of the 464+ and 6128+ (English, French, Spanish) that only starts BASIC: firmware, BASIC, AMSDOS. The `CPC_PLUS_6128_BASIC ONLY` files of <https://github.com/Logon-System/CRO-Format>; they do not start the game of Amstrad's cartridge, Burnin' Rubber, of which one page of data is left | Amstrad and Locomotive Software, as above; Burnin' Rubber is Ocean Software's |
| `m4rom` | The M4 board's ROM, v2.0.8 | Duke (M4Duke); its source is published at <https://github.com/M4Duke/m4rom>. |
| `parados` | ParaDOS 1.2+, a DOS in place of AMSDOS. No licence is stated. | Quantum Solutions; version 1.2+ by Richard Wilson (BitWise Systems, 2015) |
| `unidos`, `unidos-nova`, `unidos-albireo`, `unidos-m4`, `unitools` | UniDOS 1.51, its nodes, UniTools | Futurs' |
| `orgams`, `orgext`, `monogams`, `bricbrac`, `orgass` | The Orgams assembler and its ROMs | The Orgams authors |
| `hxc` | The HxC manager 5.1 for the CPC (`HXC51.ROM` of `HxC_Manager_V51.zip`, 2026-12-01, <https://www.norecess464.com/productions/hxc-manager-v4/index.html>; its source is published there). No licence is stated. | Arnaud Storq (NoRecess), after Jean-François Del Nero's |
| `catrun` | CATRUN 2.0 for the CPC (`CATRUN20.ROM` of <https://www.norecess464.com/assets/downloads/CATRUN20.zip>, 2026-12-01; its source is published there too, `CATRUN_SourceCode.zip`). No licence is stated. | Arnaud Storq (NoRecess) |
| `dmp2000` | The EPROM of the Amstrad DMP2000 printer (its characters; the Spanish version, dumped by the CPC community and published on CPCWiki's DMP2000 page) | Amstrad |
| `multiface2` | The Multiface II's 8K ROM, its 1986 version | Romantic Robot |
| `mirageimager` | The Mirage Imager's 8K ROM. No permission was found. | Mirage Microcomputers |
| `bos21`, `bos21_664`, `bos10` | BOS 2.1 (1987, for the CPC 464 and for the 664) and BOS 1.0 (1985), the ROM of Vortex's RAM expansions SP 64 to SP 512 (the images published on CPCWiki's page of the card). No permission was found. | vortex Computersysteme GmbH |
| `ulifac5.hex` | The firmware of the ULIfAC, revision 5, as its author distributes it: the program of its microcontroller, with the card's Z80 ROM, and AMSDOS and PARADOS. No licence is stated. | ikonsgr; AMSDOS is Amstrad's, PARADOS its authors' |
| `ulifac-galachip.bin`, `ulifac-pacman.bin`, `ulifac-kgor.bin` | The three games in the ULIfAC (`\|GALA`, `\|PACMAN`, `\|KGOR`): Galachip (1985, <https://cpcrulez.fr/GamesTest/galachip.htm>, the zeros at its end cut), Pac-Man (1986, <https://cpcrulez.fr/GamesTest/pac-man-t_and_t.htm>), Killer Gorilla (1984, <https://cpcrulez.fr/GamesTest/killer_gorilla.htm>), without their AMSDOS headers. No permission was found. | Chip (Carlo Perconti); T and T; Micro Power |
| `sp0256-al2` | The 2K of allophones inside the SP0256-AL2, the speech chip of the SSA-1 and of dk'tronics' synthesiser. No permission was found. | General Instrument (now Microchip Technology) |
| `rulezcharge` | RulezCharge 0.9b3m4 for the M4 | CPCrulez (<https://cpcrulez.fr>); its licence is unknown. |
| `symbos-a`, `symbos-b`, `symbos-c`, `symbos-d`, `symbos-plus.cpr` | SymbOS 4.0 for the CPC: its four ROMs, from the preview "4.0 (improved)" of 4 March 2025 (<https://www.symbos.org/store/get.php?file=14>, `symbos-d` padded to 16K with zeros), and its CPC Plus cartridge, from `SymbOS-CPC40-ROM.zip` of <http://www.symbos.de/download/20250131-V40/symbos-cpc40.zip>. Its applications for a mass storage are not here: bemu downloads them from the same site when they are asked for. | Prodatron / SymbiosiS (<http://www.symbos.org>) |

The executable has them packed, those of one system or program in one CRO file, which `crates/bemu-roms/build.rs` makes
of these files as they are.

Anyone who owns one of these and does not want it here can ask for its removal. Each sits behind
a Cargo feature (`os-unidos`, `os-parados`, `os-symbos`, `app-orgams`, `app-hxc`, `app-catrun`, `ext-m4`, `ext-m4-wifi`, `ext-multiface`, `ext-speech`, `ext-ulifac`, `ext-vortex`), so a build can also leave it out.

### The Amstrad CPC CRTC Compendium, Shaker, CSL and SSM

CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium, by Longshot (CC BY-NC-ND 4.0).

- **The Compendium** (ACCC in the sources) is a document, not a part of bemu's programs: `doc/` has it as
  published, unmodified, under [CC BY-NC-ND 4.0](https://creativecommons.org/licenses/by-nc-nd/4.0/): its author is to
  be credited, it may not be used for profit, and a modified version may not be distributed. bemu's sources quote
  its section numbers; they are written from its specifications and stay under bemu's licence. Its last version is on
  <https://shaker.logonsystem.eu>.
- **Shaker**, the test suite of the CRTC and the Gate Array, by Longshot (Logon System), and its CSL scripts
  (`validation/Shaker_CSL/`) are on the same site. They are test data: bemu's programs do not contain them, its
  web site runs them.
- **The CSL and SSM standards** are specified by Longshot (Logon System).

### The disc drive's sounds

bemu does not contain them: Audio > Disc drive downloads them the first time, from the repository of
[TuxAPE](https://github.com/thomas-bressel/tux-ape) (`src/app/resources/drive.raw`). They are Thomas Bressel's recording of
the 3" drive of a CPC 6128, licensed under [CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/): their author is
to be credited, and they may not be used for profit. bemu keeps the file as it is, plays it louder and fades one sound into
the next. The code that plays it is bemu's own. A build without the `drive-sounds` feature leaves it out.

### WinAPE's pokes

bemu does not contain them: Tools > Pokes > Download WinAPE's pokes gets `WINAPE.POK` out of the archive of
[WinAPE](http://www.winape.net), by Richard Wilson, from its site. The code that reads it is bemu's own, written from the
format he published. A build without the `poke-games` feature does not download it.

### Libraries under copyleft or special licences

- **HxC floppy library** (`hxcfe`, `hxcfe-sys`): GPL-3.0-only, see above. Besides ADFlib, the FAT File IO
  Library and libsap (GPL-2.0-or-later), it compiles in the following:
  - zlib and minizip (Zlib);
  - Expat (MIT);
  - LZ4 and xxHash (BSD-2-Clause);
  - libspng (BSD-2-Clause);
  - xDMS (public domain);
  - Dave Dunfield's Teledisk decoder (his terms);
  - Parallax Software's LZW packer (non-commercial).
- **nuked-opl3** (Willy's OPL3: the `ext-willy` feature): [GNU LGPL 2.1 or later](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html),
  linked statically. The source offer above lets its users relink it against a modified nuked-opl3.
  A build without the `ext-willy` feature leaves it out.
- **MAME's speech chips** (the `ext-speech` feature): the SP0256 (Joseph Zbiciak, Tim Lindner) and the MEA 8000
  (Antoine Mine) are ported from it, under the BSD-3-Clause licence.
- **ymfm** (the Play2CPC's sound chip: the `ext-play2cpc` feature), by Aaron Giles, through `ymfm-sys`:
  BSD-3-Clause.
- **buildid** (MPL-2.0), used unmodified.
- **egui's default fonts** (OFL-1.1, Ubuntu Font Licence) are in the desktop and web builds.
- **webpki-roots** (CDLA-Permissive-2.0) and the Unicode-3.0 crates (ICU4X) are used too.
- **The Android app** also contains the following:
  - LLVM's libc++ (Apache-2.0 WITH LLVM-exception);
  - AndroidX, Jetpack Compose, the Kotlin standard library and kotlinx.coroutines (Apache-2.0).
- The other dependencies are under permissive licences (MIT, Apache-2.0, BSD, ISC, Zlib...). All are
  in `crates/bemu-ui/licenses.json`.

bemu's builds leave out the following parts of cpclib, because some of their licences forbid commercial
use or are not stated. bemu uses cpclib without their features (`Cargo.toml`).
- **The compressors** (`cpclib-crunchers`: Exomizer, Shrinkler, PuCrunch...).
- **cpclib-asm's `inner://` include files** (`cpclib-asm/assets`): Z80 decrunchers by various authors and
  firmware labels. Its `embedded-files` feature puts them in.

## Test data

The tests build their own data (a Dandanator romset, a SoundFont, cpcrulez.fr's replies, Z80
programs, discs). Besides the discs of `validation/`, no third-party romset, disc or tape is bundled
for them.

`tests/z80_single_step/vectors.txt` is a sample of [SingleStepTests/z80](https://github.com/SingleStepTests/z80),
under the MIT licence ([its text](tests/z80_single_step/LICENSE)).
