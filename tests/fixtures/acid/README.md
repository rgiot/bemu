# Kevin Thacker's CPC "Acid tests"

The binaries here are from Kevin Thacker's (arnoldemu) "Acid tests", a suite that checks how
closely an emulator follows real Amstrad hardware. They ship with the Arnold emulator, and
emu-info (`tests/cpc/acid`) mirrors them. They are copied unmodified. Their sources carry this
notice:

    ;; (c) Copyright Kevin Thacker 2015-2016
    ;; This code is part of the Arnold emulator distribution.
    ;; This code is free to distribute without modification
    ;; this copyright header must be retained.

| File | Source | What it tests |
|---|---|---|
| `cpctest.bin` | `cpc/cpctest.asm` | Gate Array: ROM/mode register, interrupt timing against HSYNC |
| `ppi.bin` | `ppi/ppi.asm` | 8255 PPI: modes, latches, port reads and writes |
| `psg.bin` | `psg/psg.asm` | AY-3-8912: register masks, its bus seen through PPI port A |
| `cpu.bin` | `z80tests/cpu.asm` | Z80: OUT (C),0, interrupts after EI/DD/FD, LD A,I P/V |
| `inout.bin` | `z80tests/inout.asm` | Z80: the flags of IN |
| `crtc3_4_status.bin` | `crtc/crtc3_4_status.asm` | The CPC+'s ASIC CRTC: its status registers |
| `type1ctrl.bin` | `crtc/type1ctrl.asm` | CRTC 1: its status register |
| `crtctest.bin` | `crtc/crtctest.asm` | The CPC+'s CRTC (as shipped, whatever type is chosen): registers, VSYNC, HSYNC, I/O decoding. Over three hours of emulated time, and a machine with 64K: it writes &FF to port &0000, which pages its own code out of a 6128 |
| `romtest.bin` | `cpcrom/romtest.asm` | Expansion ROM selection without expansions |
| `itest.bin` | `z80tests/itest.asm` | Z80: interrupts between the instructions |
| `asiclock.bin` | `plus/asiclock.asm` | CPC+: the lock's sequence |
| `asicfloat.bin` | `plus/asicfloat.asm` | CPC+: the parts of the register page without a register |
| `asicrom.bin` | `plus/asicrom.asm` | CPC+: RMR2, the cartridge's pages |
| `asictest.bin` | `plus/asictest.asm` | CPC+: palette, sprites' registers, I/O decoding |
| `asicppi.bin` | `plus/asicppi.asm` | CPC+: the ASIC's PPI |
| `dmatest.bin` | `plus/dmatest.asm` | CPC+: the sound DMA |
| `pritest.bin` | `plus/pritest.asm` | CPC+: the programmable raster interrupt |

Kevin ran them on the machines described in the suite's `desc.txt` (a 6128 with each CRTC type,
a 6128+, a GX4000 and others). `tests/acid.rs` runs them.

`asicfloat.bin` expects the last byte of the bus from the parts of the CPC+'s register page without
a register, as a real CPC+ was photographed to give (`validation/hardware_tests/plusholes`).

Which of the CPC+'s tests to run, and with which machine, came from looking at
[TuxAPE](https://github.com/thomas-bressel/tux-ape) (Thomas Bressel), which runs them too. None of its code is here.
