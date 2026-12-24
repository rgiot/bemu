# PLUSHOLES: the holes of the CPC+'s register page

With the ASIC's registers mapped at &4000-&7FFF, what does a read give where no register is? Two
sources contradict each other:

- Kevin Thacker's acid tests (`asicfloat`, `asicrom`), checked on a real 6128+: the last byte the bus
  carried. `LD A,(HL)` gives &7E, its opcode; `LDI` would give &A0.
- BarBar (Benediction, 2016) copies its balls to the sprites with `LDI`, from a table at &7800, with
  the page mapped, and they are balls: the RAM below the page.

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

bemu shows the RAM on every line (`bemu.png`). ACE-DL gives changing bytes, &B0-&BE, on every line
(`acedl.png`), and still draws BarBar's balls; why was not found.

`make_cartridge.py` builds the cartridge from `plusholes.asm` (with bndbuild's basm); `plusholes.csl`
runs it in bemu.
