# The holes of the CPC+'s register page

With the ASIC's registers mapped at &4000-&7FFF, what does a read give where no register is?
Two sources contradict each other:

- Kevin Thacker's acid tests (`asicfloat`, `asicrom`), run on a real 6128+: the last byte the bus
  carried (`LD A,(HL)` gives &7E, its opcode; `LDI` would give &A0);
- BarBar (Benediction, 2016) copies its balls from a table at &7800 to the sprites with `LDI`, the page
  mapped, and they are balls: the RAM below.

bemu shows the RAM. ACE-DL gives noise (&B0-&BE) to this program, and still draws BarBar's balls:
what makes the difference there was not found. (The ROMs, the place of the code, the screen's address
and the sprites shown were tried.)

`plusholes.dsk`, `RUN"PLUSHOLE` on a 6128+, prints three lines of 16 bytes read from &7800, where the
RAM holds 00 01 02... 0F:

1. copied by `LDI` to a sprite, as BarBar does (4 bits of each);
2. copied by `LDI` to the RAM;
3. read by `LD A,(HL)`.

| Lines 1, 2 and 3 | Meaning |
|---|---|
| `00 01 02...`, `00 01 02...`, `00 01 02...` | the RAM below, as bemu |
| `00 00 00...`, `A0 A0 A0...`, `7E 7E 7E...` | the last byte of the bus, as Kevin's tests |

A run on a real 6128+, and BarBar on the same machine, would settle it.
