# bigcart: a cartridge of more than 512K

`make_cartridge.py out.cpr 96` (or `out.xpr 48 8`: 48 pages, 8 a slot) writes a cartridge whose
program notes, from `&4000` on, the pages it sees after reading each of `&3FFF`, `&3FFE`... `&3FF0`.
The cartridges are not kept here (1.5 MB of zeros).

No real cartridge does this: the reference is ACE-DL, whose authors made the scheme. Read there with
its web API (`{"cmd":"readMemory","address":16384,"size":101}`), 25 December 2026, build of
14 December:

| Cartridge | Page 0 after `&3FFF`, `&3FFE`, ... | |
|---|---|---|
| 96 pages (.cpr, .xpr) | 0, 32, 64, 64, 64... | a slot it does not have changes nothing |
| 40 pages (.cpr) | 0, 32, 32... | |
| 128 pages (.xpr) | 0, 32, 64, 96, 96... | |
| 1024 pages (.xpr) | 0, 32, ... 480 | the 16 the program tries |
| 48 pages, `NBBK` 8 (.xpr) | 0, 32, 32... | slots of 32 pages all the same; ROM `&89` is page 1 |

`&FFFE` read in the upper ROM chooses slot 1 with ROM `&80` (the slot's page 0), nothing with ROM
`&81`.

`tests/bigcart.rs` runs the same program on bemu, which has the same pages. The lead came from
[TuxAPE](https://github.com/thomas-bressel/tux-ape), whose author had asked ACE-DL too.
