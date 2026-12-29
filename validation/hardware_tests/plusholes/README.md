# PLUSHOLES: the holes of the CPC+'s register page

With the ASIC's registers mapped at &4000-&7FFF, what does a read give where no register is? **The
last byte of the bus**, as two photographs of a real CPC+ show (`real.jpg`, `real2.jpg`). Two sources
seemed to contradict each other:

- Kevin Thacker's acid tests (`asicfloat`, `asicrom`), checked on a real 6128+: the last byte the bus
  carried. `LD A,(HL)` gives &7E, its opcode; `LDI` would give &A0.
- BarBar (Benediction, 2016) copies its balls to the sprites with `LDI`, from a table at &7800, with
  the page mapped, and they are balls, on a real machine too. That looked like the RAM below the
  page, but it is no proof of it: every byte it reads has a low nibble of 0, transparent, as
  the &A0 of the bus. Its picture is the same to the byte either way (12 pictures, 10 to 65 s).

`plusholes.cpr` is a cartridge for a 6128+, a 464+ or a GX4000. It fills the RAM at &7800 and &5000
with 00 01 02... 0F, maps the page, reads 16 bytes in four ways, first with both ROMs off (as BarBar),
then with the lower ROM on (as Kevin's tests), and prints them:

| Line | What it shows |
|---|---|
| `LDI (7800) SPRITE` | copied to a sprite by `LDI`, as BarBar does (a sprite keeps 4 bits of each) |
| `LDI (7800) RAM` | copied to the RAM by `LDI` |
| `LD A,(HL) 7800` | read by `LD A,(HL)` |
| `LD A,(HL) 5000` | the same, at &5000 |

| | The RAM below | The last byte of the bus |
|---|---|---|
| `LDI (7800) SPRITE` | 00 01 02... 0F | 00 00 00... |
| `LDI (7800) RAM` | 00 01 02... 0F | A0 A0 A0... |
| `LD A,(HL)` | 00 01 02... 0F | 7E 7E 7E... |

The real machine has the bus's on every line, with the lower ROM on or off, and so has bemu
(`bemu.png`). ACE-DL gives changing bytes, &B0-&BE, on every line (`acedl.png`).

## PLUSHOLES 2: where a write to the page goes

Are the reads and the writes of the page mapped alike? `plusholes2.cpr` is the same cartridge with
a third block. The RAM at &7810, &5010 and &4100 holds 00 01 02... 0F; with the page mapped and
both ROMs off, E0 E1... EF is written to the three places by `LD (HL),A`: two holes, and the pixels
of a sprite (hidden), where a register is.

| Line | What it shows |
|---|---|
| `WR 7810 RD MAPPED` | the hole at &7810 read by `LD A,(HL)` after the write, the page still mapped |
| `WR 7810 RAM AFTER` | the RAM at &7810, once the page is away |
| `WR 5010 RAM AFTER` | the same at &5010 |
| `WR 4100 RAM AFTER` | the RAM below a sprite's pixels, once the page is away |

| | 00 01 02... 0F | E0 E1 E2... EF | 7E 7E 7E... |
|---|---|---|---|
| `WR 7810 RD MAPPED` | a read sees the RAM, which the write did not reach | reads and writes both go to the RAM below | the last byte of the bus |
| `... RAM AFTER` | the write did not reach the RAM | the write went to the RAM below | (not expected) |

The real machine (`real2.jpg`) reads 7E 7E 7E... on the first line and has 00 01 02... 0F on the
three others: a write to the page never reaches the RAM below, hole or register. So has bemu
(`bemu2.png`; `tests/plus_real_machine.rs` checks both pictures). It was not run in ACE-DL.

`make_cartridge.py` builds both cartridges from `plusholes.asm` (with bndbuild's basm;
`plusholes2.asm` only turns the writes on); `plusholes.csl` and `plusholes2.csl` run them in bemu.
