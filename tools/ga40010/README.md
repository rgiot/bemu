# Conformance vectors for the Gate Array 40010

`crates/bemu-chips/src/ga40010.rs` models the Gate Array from Gerald's schematic of the die
(`doc/40010-simplified_V03.pdf`). Its tests replay the fixtures of
`crates/bemu-chips/fixtures/ga40010/`: every pin of a simulated chip, period after period of its
16 MHz clock, while a Z80 and a CRTC run on it. This directory makes those fixtures.

## What is here, what is not

* `tb_conformance.v`: the testbench. Around the chip, a CRTC that counts on the fall of CCLK
  (HSYNCs of every width, late HSYNCs, a short VSYNC), a Z80 that runs the bus cycles of the Zilog
  data sheet on PHI and waits on READY (OUT (C),r, OUT (n),A, OUTI, IN, memory writes, interrupts
  taken and acknowledged), and the video RAM on the data pins.
* `start_state.v`: a start state for the flip-flops, which have no reset.
* `pack.py`: packs the pins the testbench writes into a fixture.

The netlist of the chip is **not** here: it is the Verilog of
<https://github.com/codedchip/AMSGateArray> (directory `Verilog`), under the GPL, which bemu's
licence does not allow in this repository. It is used as an oracle only: `ga40010.rs` is written
from the schematic, sheet by sheet, and no line of it comes from that Verilog.

## The netlist is corrected first

That netlist was written for an FPGA and clocks what the schematic does with plain gates and
latches. Gerald's chronogram of a real 40010 (`doc/gerald/GA_Timings.png`) settles it: /CPU rises
with /RAS, CCLK falls with PHI, which only the schematic gives. So, in a copy of the netlist:

1. `SequenceDecoder.v`: `CPU_n`, `CCLK`, `MWE_n` and `s244E_n` are combinational (sheet 3, U305
   to U308), not registered. As it stands the netlist has them one period late against PHI.
2. `Registers.v`: everything is combinational or a latch (sheet 4 and 5): `reg_sel` and the four
   enables are gates, the registers are open while their enable is high, `IRQ_RESET` is a gate.
   As it stands the netlist changes a register two periods after the write.
3. `CasGen.v`: `u710`, `u712` and `CAS_n` are gates (sheet 7, U710 to U713).
4. `VSync.v`: `irqack_rst` is a latch made of gates (sheet 8, U819, U823, U827), not clocked.

## Making the fixtures

    iverilog -o tb -s tb -s start_state tb_conformance.v start_state.v <corrected netlist>/*.v
    for d in 0 1 2; do
      vvp tb +CRTC_DELAY_TICKS=$d +FRAMES=3      # 4 frames for d = 1; writes pins.txt
      ./pack.py pins.txt ../../crates/bemu-chips/fixtures/ga40010/crtc$d.bin.gz
    done

`CRTC_DELAY_TICKS` is how many 16 MHz periods after the fall of CCLK the CRTC moves its outputs
(0, 1 and 2: the CRTC 2, 0 and 1 of the Shaker measurements). `Z80_DELAY_NS` moves the Z80's
outputs after the PHI edge (30 ns by default), `+TRACE` prints the length of each instruction.

`pins.txt` has one line per period, written 2 ns before the edge the chip's flip-flops take: the
inputs as that edge sees them, the outputs as the edges before left them. Its first line names
the columns.
