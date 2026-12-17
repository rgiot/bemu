// The flip-flops of the netlist have no reset: a simulator needs them out of the unknown state.
// (The real chip powers up in any state and its sequencer falls into its cycle by itself.)
module start_state;
  initial begin
    tb.ga.sequencer.S = 8'b00000000; tb.ga.sequencer.u204 = 0;
    tb.ga.sequenceDecoder.READY = 0; tb.ga.sequenceDecoder.RAS_n = 1; tb.ga.sequenceDecoder.CCLK = 0;
    tb.ga.sequenceDecoder.PHI_n = 0; tb.ga.sequenceDecoder.CASAD_n = 1; tb.ga.sequenceDecoder.CPU_n = 1;
    tb.ga.sequenceDecoder.MWE_n = 1; tb.ga.sequenceDecoder.s244E_n = 1;
    tb.ga.vsync.intcnt = 0; tb.ga.vsync.hcnt = 0; tb.ga.vsync.hdelay = 0; tb.ga.vsync.intcntclr_52_r = 0;
    tb.ga.vsync.irqack_rst = 0; tb.ga.vsync.INT_n = 1; tb.ga.vsync.vsync_d = 0; tb.ga.vsync.vsync_o_d = 0;
    tb.ga.casGen.u705 = 1; tb.ga.casGen.u706 = 0; tb.ga.casGen.u708 = 1; tb.ga.casGen.u709 = 0;
    tb.ga.casGen.u710 = 1; tb.ga.casGen.u712 = 0; tb.ga.casGen.CAS_n = 1;
    tb.ga.videoControl.u1005 = 0; tb.ga.videoControl.u1013 = 0; tb.ga.videoControl.u1007 = 0;
    tb.ga.videoControl._load = 0; tb.ga.videoControl._colour_keep = 0; tb.ga.videoControl._ink_sel = 0;
    tb.ga.videoControl._border_sel = 0; tb.ga.videoControl._shift = 0; tb.ga.videoControl._keep = 0;
    tb.ga.videoControl._mode_is_0 = 0; tb.ga.videoControl._mode_is_1 = 1; tb.ga.videoControl._mode_is_2 = 0;
    tb.ga.videoBuffer.VIDEO_BUF = 0; tb.ga.videoBuffer.DISPEN_BUF = 0; tb.ga.videoShift.shift_reg = 0;
    tb.ga.registers.MODE = 1; tb.ga.registers.HROMEN = 0; tb.ga.registers.LROMEN = 0; tb.ga.registers.BORDER = 5'h10;
    tb.ga.registers.inksel = 0; tb.ga.registers.reg_sel = 0; tb.ga.registers.inksel_en = 0; tb.ga.registers.border_en = 0;
    tb.ga.registers.reg_en = 0; tb.ga.registers.ink_en = 0; tb.ga.registers.IRQ_RESET = 0;
    tb.ga.registers.INKR0 = 0; tb.ga.registers.INKR1 = 0; tb.ga.registers.INKR2 = 0; tb.ga.registers.INKR3 = 0; tb.ga.registers.INKR4 = 0;
    tb.ga.colourMux.cb0.INK = 0; tb.ga.colourMux.cb1.INK = 0; tb.ga.colourMux.cb2.INK = 0; tb.ga.colourMux.cb3.INK = 0; tb.ga.colourMux.cb4.INK = 0;
  end
  // The ripple counters clock each other while they leave the unknown state: once that has
  // settled, put them where a running chip is long after a VSYNC, with no interrupt pending.
  initial #1 begin
    tb.ga.vsync.intcnt = 0; tb.ga.vsync.intcntclr_52_r = 0; tb.ga.vsync.hdelay = 0;
    tb.ga.vsync.hcnt = 5'b11100;
    #1 tb.ga.vsync.INT_n = 1;
  end
endmodule
