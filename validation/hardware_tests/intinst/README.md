# INTINST

After which instruction of a run is the interrupt taken? This test is for Shaker DI A.

**The DI A mismatch:**
- The real CRTC 0 lands in DI A's "HSYNC OFF on 0/16 MHz" column: SET n,(IX+n') #40, CP (IX+n) C2/C2.
- bemu lands in the "1-2/16 MHz" column: #44, C5/C5.
- ACCC 27.7.2 explains why the column matters. If the HSYNC ends before the Gate Array's first 1/16 µs cycle under T3, the interrupt is taken at the end of the current instruction. If it ends later, it is taken after the next one. Which way an instruction falls depends on how its M-cycles sit against the Gate Array's WAIT pattern.
- CLAUDESTRAD's INTPOS covers only LD A,(nn), EX (SP),HL and NOP. bemu passes it, and the one change that made DI A give #40 broke INTPOS. This test measures the instructions DI A uses, and a few others, on real hardware.

**The second question, the late /INT of a store** (rows LD (HL),A to RLD): see "What a real CRTC 1 would tell" below.

**What it does:** for each instruction, it:
1. synchronises on an interrupt (the VSYNC, then two HALTs);
2. waits so that the next interrupt, 52 lines later, falls in the middle of a run of copies of the instruction;
3. shifts that run by 0 to 7 µs (the 8 columns);
4. reads, in the interrupt handler, how many copies ran before the interrupt (hex).

Each row is measured twice. A `!` at the end of a row means the second pass differed.

The value drops by one each time the shift adds an instruction's length. The column where it drops is the point to compare.

**Build:** `basm intinst.asm` (or `bndbuild --direct -- basm intinst.asm`): it writes INTINST.BIN on intinst.dsk, which must not hold it yet (`bndbuild --direct -- dsk intinst.dsk format` makes an empty disc), and beside it, for `tests/intinst_probe.rs`. **Run:** `RUN"INTINST"`. In bemu: `bemu --csl intinst.csl`.

`tests/intinst_probe.rs` runs INTINST.BIN on a bare machine and holds bemu's two tables below.

bemu, CRTC 1:
```
shift (us)    0  1  2  3  4  5  6  7
NOP          66 65 64 63 62 61 60 5F
LD A,(nn)    1A 1A 1A 19 19 19 19 18
EX (SP),HL   12 11 11 11 11 11 11 10
SET 0,(IX+0) 0F 0F 0F 0F 0F 0E 0E 0E
BIT 0,(IX+0) 11 11 11 11 11 11 10 10
CP (IX+0)    15 15 15 14 14 14 14 14
LD (IX+0),n  12 11 11 11 11 11 11 10
DEC DE       34 33 33 32 32 31 31 30
ADD HL,DE    23 22 22 22 21 21 21 20
INC (HL)     22 22 22 21 21 21 20 20
RLC (HL)     1A 1A 19 19 19 19 18 18
LDI          15 15 15 14 14 14 14 14
IN A,(C)     1A 1A 1A 19 19 19 19 18
LD HL,(nn)   15 15 15 14 14 14 14 14
DJNZ next    1A 1A 19 19 19 19 18 18
LD (HL),A    33 33 32 32 31 31 30 30
LD (IX+0),A  15 15 15 14 14 14 14 14
LD A,(IX+0)  15 15 15 14 14 14 14 14
LD (nn),A    1A 1A 19 19 19 19 18 18
PUSH HL      1A 1A 19 19 19 19 18 18
RLD          15 15 15 14 14 14 14 14
```

bemu, CRTC 0 and CRTC 2 (AMSpiriT's CRTC 0 and 2, for the rows it was run on):
```
shift (us)    0  1  2  3  4  5  6  7
NOP          66 65 64 63 62 61 60 5F
LD A,(nn)    1A 1A 19 19 19 19 18 18
EX (SP),HL   12 11 11 11 11 11 11 10
SET 0,(IX+0) 0F 0F 0F 0F 0E 0E 0E 0E
BIT 0,(IX+0) 11 11 11 11 11 11 10 10
CP (IX+0)    15 15 14 14 14 14 14 13
LD (IX+0),n  11 11 11 11 11 11 10 10
DEC DE       34 33 33 32 32 31 31 30
ADD HL,DE    22 22 22 21 21 21 20 20
INC (HL)     22 22 22 21 21 21 20 20
RLC (HL)     1A 1A 19 19 19 19 18 18
LDI          15 15 15 14 14 14 14 14
IN A,(C)     1A 1A 19 19 19 19 18 18
LD HL,(nn)   15 15 14 14 14 14 14 13
DJNZ next    1A 1A 19 19 19 19 18 18
LD (HL),A    33 33 32 32 31 31 30 30
LD (IX+0),A  15 15 14 14 14 14 14 13
LD A,(IX+0)  15 15 14 14 14 14 14 13
LD (nn),A    1A 1A 19 19 19 19 18 18
PUSH HL      1A 1A 19 19 19 19 18 18
RLD          15 15 14 14 14 14 14 13
```

## What a real CRTC 1 would tell

CLAUDESTRAD's INTPOS3, photographed on a real 6128 with a CRTC 1, shows LD (HL),A taking an interrupt that
INC HL, as long, misses. bemu's Z80 has a rule for it: an instruction that ends on a memory write looks at
/INT one T-state more. The rule is FITTED, and so is its list: the instructions with an index register, and
RLD, RRD, INI and IND, end on a write the same way and are left out, because Shaker's DI A and DI B6 pictures
change with them (`looks_at_int_after_its_write` in crates/bemu-chip-z80/src/interrupts.rs). No photograph
tells an indexed store from a plain one.

The rule only shows on a CRTC 1, whose interrupt comes a tick later: on a CRTC 0 or 2 the three columns
below are the same. On a CRTC 1, bemu gives, for the rows that move:

| row | no rule at all | bemu (no index register) | every instruction ending on a write |
|---|---|---|---|
| SET 0,(IX+0) | 0F 0F 0F 0F 0F 0E 0E 0E | 0F 0F 0F 0F 0F 0E 0E 0E | 0F 0F 0F 0F 0E 0E 0E 0E |
| LD (IX+0),n | 12 11 11 11 11 11 11 10 | 12 11 11 11 11 11 11 10 | 11 11 11 11 11 11 10 10 |
| INC (HL) | 23 22 22 22 21 21 21 20 | 22 22 22 21 21 21 20 20 | 22 22 22 21 21 21 20 20 |
| RLC (HL) | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 | 1A 1A 19 19 19 19 18 18 |
| LD (HL),A | 34 33 33 32 32 31 31 30 | 33 33 32 32 31 31 30 30 | 33 33 32 32 31 31 30 30 |
| LD (IX+0),A | 15 15 15 14 14 14 14 14 | 15 15 15 14 14 14 14 14 | 15 15 14 14 14 14 14 13 |
| LD (nn),A | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 | 1A 1A 19 19 19 19 18 18 |
| PUSH HL | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 | 1A 1A 19 19 19 19 18 18 |
| RLD | 15 15 15 14 14 14 14 14 | 15 15 15 14 14 14 14 14 | 15 15 14 14 14 14 14 13 |

So, **on a real CPC with a CRTC 1** (no M4 board plugged in: it delays the interrupt), `RUN"INTINST"` and a
photograph of the screen tell:
- INC (HL), RLC (HL), LD (HL),A, LD (nn),A and PUSH HL: whether the rule holds for the plain stores other
  than LD (HL),A (the only one photographed so far);
- SET 0,(IX+0), LD (IX+0),n and LD (IX+0),A: whether an indexed store takes the late interrupt too.
  LD A,(IX+0), as long, is the row to compare LD (IX+0),A with: bemu gives them the same row;
- RLD: the same for an ED instruction that ends on a write.

The rows that do not move are the check that the photograph is of the expected machine: if LD A,(nn) reads
1A 1A 19 19 19 19 18 18, it is the table of a CRTC 0 or 2.

## What the compendium says

ACCC 1.11, 27.7.2 ("Reliability of interruptions") gives the mechanism, and one rule for every instruction:
the Gate Array raises INT on its first 1/16 MHz cycles after the HSYNC ends, and the Z80A takes the interrupt
at the end of the current instruction only if INT is there when that instruction's last T3 starts. NOP always
makes it; ADD HL,DE and SET n,(IX+n') can miss it by 1/16 MHz and run once more. It has no table by
instruction and says nothing of an instruction that ends on a write: it does not tell a store from a load.

What it does say is that the machines differ: "The CRTC 1 has significant differences, even between different
types 1. In a 464, for example, it can behave like a CRTC 0", and the Gate Array's model may count too.
Shaker's photographs show it. DI A on the Shaker site's real CRTC 1 reads SET n,(IX+n') #40 and CP (IX+n)
#C2,#C2: the "HSYNC OFF on 0/16 MHz" column, the CRTC 0's. bemu's CRTC 1 reads #44 and #C5,#C5, the
"1-2/16 MHz" column, because it is fitted on the CLAUDESTRAD 6128: that machine's INTPOS3 has
3264 3265 3266 3267 for LD A,(nn), where the early column gives 3264 3265 3266 3263 (ACE's row above). Two
real CRTC 1, two columns.

So Shaker's DI A, run on the CLAUDESTRAD 6128 itself, is a second photograph worth taking with INTINST's:
- #44 and #C5,#C5: bemu's rule as it is;
- #40 and #C5,#C5: the indexed stores take the late interrupt too (bemu gives #40 for SET with the rule
  widened to them; CP (IX+n) writes nothing);
- #40 and #C2,#C2: the early column, which that machine's INTPOS3 says it is not in.

## Shaker's DI B tables on its real CRTC 1

DI B1 to B6 ("INT Z80A SIGNAL"), read from the test's code in memory: a run of one instruction from &0100,
and at &38 `DEC B : JP Z,end : IN A,(#FF) : EI : JP (HL)`, HL = &0100. Each interrupt restarts the run, 48
times, and a table shows the 48 addresses the interrupts were taken at: how many copies ran in the 3328 us
between two interrupts. B1 NOP, B2 DEC DE, B3 CP (HL), B4 ADD HL,DE, B5 CP (IX+d), B6 SET d,(IX+d').

In bemu, a tick more on the CRTC's HS pin moves B2 (its first value), B4, B5 and B6 by one copy: those four
instructions look at /INT on the same T-state of the microsecond, the one the interrupt arrives on. Read off
the photographs of the Shaker site:

| table | real CRTC 0, 2, 3, 4 | real CRTC 1 | bemu, HS pin at 1 tick (its CRTC 0) | bemu, HS pin at 2 ticks (its CRTC 1) |
|---|---|---|---|---|
| B2 DEC DE, #00 | #0758 | #0759 | #0758 | #0759 |
| B4 ADD HL,DE | #0550 at 2, 5, 8... | #0550 at 3, 5, 9, 11, 15, 17... | 2, 5, 8... | 3, 6, 9... |
| B5 CP (IX+d) | | #08C2 at 3, 8, 13... | 3, 8, 13... | 4, 9, 14... |
| B6 SET d,(IX+d') | | #0840, #0868, #0864... | the same | #0844, #0864, #0864... |
| A: SET, CP | #40, #C2/#C2 (CRTC 0) | #40, #C2/#C2 | #40, #C2/#C2 | #44, #C5/#C5 |

(B1 and B3 are the same everywhere. The other CRTCs' photographs were read on their first eight rows.)

So that real CRTC 1 is neither: DEC DE misses the interrupt as with the later pin, CP (IX+d) and
SET d,(IX+d') take it as with the sooner one, and ADD HL,DE takes it on one of the two interrupts of a frame
that test it and misses it on the other (its table has a period of 6, a frame's interrupts, where bemu's has
3 with either pin). Its HSYNC ends between the two ticks, where the instructions no longer agree: a whole
tick on the pin cannot give it, and neither can a tick more during the VSYNC (tried: B2 then shows #0778 and
#077A, which the photograph does not have).

With the CLAUDESTRAD 6128 (INTPOS3: INC HL, LD A,R and LD A,(nn) miss the interrupt, LD (HL),A takes it) the
two machines put the instructions in one order, by what they end on:

| ends on | Shaker's CRTC 1 | CLAUDESTRAD's CRTC 1 |
|---|---|---|
| a T-state of its own (DEC DE, INC HL, LD A,R) | misses | misses |
| (ADD HL,DE) | misses or takes | not measured |
| a memory read (LD A,(nn), CP (IX+d)) | takes | misses |
| a memory write (LD (HL),A, SET d,(IX+d')) | takes | takes (LD (HL),A; the indexed ones not measured) |

Read so, bemu's "late /INT after a write" is the last step of that order, and an indexed store would take
the late interrupt like a plain one. It is two machines and nine instructions: INTINST's 21 rows on the
CLAUDESTRAD 6128 are what would confirm it or not.

## The 21 rows on AMSpiriT Lite and ACE (24 December 2026)

AMSpiriT Lite 1.18.3 (Linux AppImage) and ACE-DL (build of 9 December 2026, Ubuntu 24.04 package), the disc
run through BASIC on CRTC 0, 1 and 2. No `!` anywhere.

- **CRTC 0 and 2.** AMSpiriT gives bemu's table on the 21 rows. ACE gives it but for EX (SP),HL
  (11 11 11 11 11 11 10 10), DEC DE (33 33 32 32 31 31 30 30) and LDI (15 15 14 14 14 14 14 13), as before:
  the six new rows are the same in the three emulators.
- **CRTC 1, ACE.** The same table as on CRTC 0 and 2: ACE does not time the interrupt by CRTC type.
- **CRTC 1, AMSpiriT.** bemu's table but for the five plain stores, where it has the "no rule at all" column:

| row | bemu CRTC 1 | AMSpiriT CRTC 1 | ACE (any CRTC) |
|---|---|---|---|
| INC (HL) | 22 22 22 21 21 21 20 20 | 23 22 22 22 21 21 21 20 | 22 22 22 21 21 21 20 20 |
| RLC (HL) | 1A 1A 19 19 19 19 18 18 | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 |
| LD (HL),A | 33 33 32 32 31 31 30 30 | 34 33 33 32 32 31 31 30 | 33 33 32 32 31 31 30 30 |
| LD (nn),A | 1A 1A 19 19 19 19 18 18 | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 |
| PUSH HL | 1A 1A 19 19 19 19 18 18 | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 |

  On the indexed stores and RLD, AMSpiriT and bemu agree (no late interrupt); ACE's rows are a tick early
  like all its rows, LD A,(IX+0) included, and tell nothing about stores.

**This agreement settles nothing**, because neither emulator gives what the real 6128 gave. INTPOS3 on
CRTC 1, against the photograph (tests/fixtures/claudestrad/truth/INTPOS3_crtc1.txt):

| row | real 6128, CRTC 1 | AMSpiriT CRTC 1 | ACE CRTC 1 |
|---|---|---|---|
| LD A,(nn) | 3264 3265 3266 3267 (twice) | the same | 3264 3265 3266 3263 (twice) |
| INC HL | 3264 3265 (four times) | the same | 3264 3263 (four times) |
| LD (HL),A | 3264 3263 (four times) | 3264 3265 (four times) | the same as the real one |
| LD A,R | 3264 3265 3266 3264 3265 3266 3264 3265 | the same | 3264 3265 3263 3264 3265 3263 3264 3265 |
| NOP | 3263 (eight times) | the same | the same |

AMSpiriT misses exactly the row the rule is for (it has no late interrupt for any store, so its indexed rows
say nothing), and ACE gives LD (HL),A and INC HL the same row where the real machine tells them apart.
bemu gives the five rows of the photograph. The photograph of INTINST on a real CRTC 1 is still what tells.

## Other emulators (the first 15 rows, earlier versions)

These runs were made with the first 15 rows, and bemu's columns are the ones it gave then. Since then, on a
CRTC 1, bemu's IN A,(C) and DJNZ rows have become AMSpiriT's CRTC 1 ones (1A 1A 1A 19 19 19 19 18 and
1A 1A 19 19 19 19 18 18).

All runs below are complete and stable: no `!`.
- AMSpiriT Lite 1.18.3 on CRTC 0 and CRTC 2 gives exactly bemu's CRTC 2 table (above, its first 15 rows).
- ACE-DL gives the same table on CRTC 0, 1 and 2.

On CRTC 0, AMSpiriT and ACE agree with each other, against bemu, on 7 rows: LD A,(nn), SET, CP (IX+0), LD (IX+0),n, ADD HL,DE, LD HL,(nn) and DJNZ. In each, bemu takes the interrupt one instruction later. That fits DI A's "1-2/16 MHz too late". The two emulators disagree with each other on EX (SP),HL, DEC DE and LDI.

| row | bemu CRTC 0 (before) and 1 | bemu CRTC 2 = AMSpiriT CRTC 0/2 | AMSpiriT CRTC 1 | ACE CRTC 0/1/2 |
|---|---|---|---|---|
| NOP | 66 65 64 63 62 61 60 5F | 66 65 64 63 62 61 60 5F | 66 65 64 63 62 61 60 5F | 66 65 64 63 62 61 60 5F |
| LD A,(nn) | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 |
| EX (SP),HL | 12 11 11 11 11 11 11 10 | 12 11 11 11 11 11 11 10 | 12 11 11 11 11 11 11 10 | 11 11 11 11 11 11 10 10 |
| SET 0,(IX+0) | 0F 0F 0F 0F 0F 0E 0E 0E | 0F 0F 0F 0F 0E 0E 0E 0E | 0F 0F 0F 0F 0F 0E 0E 0E | 0F 0F 0F 0F 0E 0E 0E 0E |
| BIT 0,(IX+0) | 11 11 11 11 11 11 10 10 | 11 11 11 11 11 11 10 10 | 11 11 11 11 11 11 10 10 | 11 11 11 11 11 11 10 10 |
| CP (IX+0) | 15 15 15 14 14 14 14 14 | 15 15 14 14 14 14 14 13 | 15 15 15 14 14 14 14 14 | 15 15 14 14 14 14 14 13 |
| LD (IX+0),n | 12 11 11 11 11 11 11 10 | 11 11 11 11 11 11 10 10 | 12 11 11 11 11 11 11 10 | 11 11 11 11 11 11 10 10 |
| DEC DE | 34 33 33 32 32 31 31 30 | 34 33 33 32 32 31 31 30 | 34 33 33 32 32 31 31 30 | 33 33 32 32 31 31 30 30 |
| ADD HL,DE | 23 22 22 22 21 21 21 20 | 22 22 22 21 21 21 20 20 | 23 22 22 22 21 21 21 20 | 22 22 22 21 21 21 20 20 |
| INC (HL) | 22 22 22 21 21 21 20 20 | 22 22 22 21 21 21 20 20 | 23 22 22 22 21 21 21 20 | 22 22 22 21 21 21 20 20 |
| RLC (HL) | 1A 1A 19 19 19 19 18 18 | 1A 1A 19 19 19 19 18 18 | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 |
| LDI | 15 15 15 14 14 14 14 14 | 15 15 15 14 14 14 14 14 | 15 15 15 14 14 14 14 14 | 15 15 14 14 14 14 14 13 |
| IN A,(C) | 1A 1A 19 19 19 19 18 18 | 1A 1A 19 19 19 19 18 18 | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 |
| LD HL,(nn) | 15 15 15 14 14 14 14 14 | 15 15 14 14 14 14 14 13 | 15 15 15 14 14 14 14 14 | 15 15 14 14 14 14 14 13 |
| DJNZ next | 1A 1A 1A 19 19 19 19 18 | 1A 1A 19 19 19 19 18 18 | 1A 1A 19 19 19 19 18 18 | 1A 1A 19 19 19 19 18 18 |

## The M4 board, a likely suspect

CLAUDESTRAD's notes say a plugged-in M4 board delays the interrupt by one tick. All the CRTC 0 interrupt truths bemu was tuned on (INTPOS, INTPOS2, HALTPOS, INTLAT) were measured with an M4 plugged in. That may be why bemu's CRTC 0 is one step later than the Shaker DI A photo, AMSpiriT and ACE.

If you can, please run INTINST on CRTC 0 twice, **with and without the M4**. Since the M4's ROM answers `RUN"` from its SD card, either put INTINST.BIN on the SD card for the run with the M4, or unplug it for the run from the disc. If the M4 explains it:
- without the M4, the table should match the "bemu CRTC 2 = AMSpiriT CRTC 0/2" column;
- with the M4, it should match bemu's current CRTC 0 column.

Since e71ad8ec, bemu's CRTC 0 has the interrupt timing of a CPC without an M4 board, and the M4 adds its
own delay (4 ticks). INTINST then gives AMSpiriT's tables on CRTC 0 and 2. CPCSyntaxError 0.14.2 (bundled
with bndbuild) gives AMSpiriT's CRTC 0 table except EX (SP),HL. On CRTC 1 it misses the real CLAUDESTRAD
truths (INTPOS, INTPOS2, INTPOS3, INTREP), as it does INTPOS2's EX (SP),HL on CRTC 2.
