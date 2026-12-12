# CPU accesses to the CPC+ sprite RAM during the display

Two test cartridges (sources here, built with `bndbuild --direct basm -- X.asm -o X.bin`, then
wrapped in a one-page CPR): two sprites of 16x16 pixels at x4 x4, one solid pen each, while the CPU
loops on accesses to their pixels, unsynchronised with the display (a 21 us loop: its phase against
the beam goes round every 21 lines). Where the ASIC loses its read of a sprite to the CPU, a hole
of 4 pixels shows the screen behind.

| Cartridge          | Left sprite                                  | Right sprite                                     |
| ------------------ | -------------------------------------------- | ------------------------------------------------ |
| `reads_writes.cpr` | 4 reads in a row, one address                | 4 writes in a row of the value it already holds  |
| `reads_runs.cpr`   | 4 reads in a row, alternating two addresses  | 2 reads, each followed by a read of the RAM      |

`ace/` holds ACE-DL's screens (a 6128+, `AceDL X.cpr -enable_webapi -alone -skipConfigFile`, the
web API's `getScreen`). What they show: every write takes the ASIC's read; a read does unless the
CPU's data access before it read the same sprite (one hole per run of reads, at any addresses); the
hole is the 4 pixels of the beam's grid. `tests/plus_sprite_ram.rs` compares bemu with them where
the loop's phase does not matter: the lines with holes, and each hole's place and width.

ACE takes the read of a run at its last read, 6 us after its first: knowing a read is the last of
its run needs the next access, which the ASIC does not have; bemu takes it at the first read. The
holes are then the same, on other lines.
