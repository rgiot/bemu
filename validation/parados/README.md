# ParaDOS discs

Written by ParaDOS 1.2+ itself, running in bemu, from programs and data of our own: nothing here
is a third party's. The Disc Editor's tests read them.

| Disc | Format |
| --- | --- |
| `parados_400k.dsk` | 80 tracks of 10 sectors numbered from `&91`, 2K blocks (400K) |
| `parados_10_sectors.dsk` | the same numbered from `&81`, 1K blocks |

Each holds `HELLO.BAS` (a tokenised program), `LISTING.TXT` (the same, saved in ASCII),
`CODE.BIN` (256 bytes at `&8000`) and `SCREEN.SCR` (the screen, 16K at `&C000`).

To make them again (a few minutes):

    cargo test --test it make_the_parados_discs -- --ignored
