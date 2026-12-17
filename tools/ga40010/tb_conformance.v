// Conformance testbench for the Amstrad Gate Array 40010.
//
// It wraps a netlist of the chip (not part of this repository: see README.md) with what the chip
// is wired to on a CPC, each reacting to the chip's own outputs as the real parts do:
//   * a CRTC that counts on the falling edge of CCLK and moves HSYNC, VSYNC and DISPEN a little
//     after it;
//   * a Z80 that runs bus cycles on PHI with the edges of the Zilog data sheet, and waits on READY;
//   * the video RAM and the 74LS244 that put a byte on the chip's data pins.
// Every pin is written once per 16 MHz period, just before the edge the chip's flip-flops take:
// the inputs as that edge sees them, the outputs as the edges before left them.
`timescale 1ns/1ps
module tb;
  // ---- parameters (+args) ----
  integer CRTC_DELAY_TICKS = 1;   // HS/VS/DE after CCLK's fall: 0, 1 or 2 periods of 16 MHz (plus 5 ns)
  integer Z80_DELAY_NS = 30;      // Z80 outputs after the PHI edge
  integer FRAMES = 3;

  reg clk = 0;
  always #31.25 clk = ~clk;

  // ---- the chip ----
  reg rst_n = 1, mreq_n = 1, m1_n = 1, rd_n = 1, iorq_n = 1, hs = 0, vs = 0, de = 0, a15 = 1, a14 = 1;
  wire [7:0] d;
  wire ras, ready, casad, cpu, mwe, e244, cclk, phi_n, cas, sync, intn, r, g, b, romen, ramrd;
  AMS40010 ga(rst_n, mreq_n, m1_n, rd_n, iorq_n, clk, hs, vs, de, a15, a14,
              d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7],
              ras, ready, casad, cpu, mwe, e244, cclk, phi_n, cas, sync, intn, r, g, b, romen, ramrd);
  wire phi = ~phi_n;

  // ---- CRTC ----
  localparam LINES = 80;
  integer hcc = 0, line = 0, frame = 0;
  // per line: HSYNC width in characters, and ticks the HSYNC rises late by (R2.JIT)
  function integer hs_width(input integer l);
    case (l % 16)
      3: hs_width = 6;  4: hs_width = 2;  5: hs_width = 1;  6: hs_width = 3;
      7: hs_width = 4;  8: hs_width = 5;  9: hs_width = 7;  10: hs_width = 2;
      default: hs_width = 14;
    endcase
  endfunction
  function integer hs_late(input integer l);
    case (l % 16)
      10: hs_late = 4;  11: hs_late = 4;  12: hs_late = 8;  13: hs_late = 12;
      default: hs_late = 0;
    endcase
  endfunction
  wire hs_now = hcc >= 46 && hcc < 46 + hs_width(line);
  wire vs_now = line >= 60 && line < 68;
  wire de_now = hcc < 40 && line < 50 && !(line % 16 == 14 && hcc >= 20);
  always @(negedge cclk) begin
    hcc = hcc + 1;
    if (hcc == 64) begin hcc = 0; line = line + 1; if (line == LINES) begin line = 0; frame = frame + 1; end end
    #(CRTC_DELAY_TICKS * 62.5 + 5);
    vs = vs_now; de = de_now;
    if (hs_now && !hs && hs_late(line) > 0) begin
      #(hs_late(line) * 62.5) hs = 1;
    end else hs = hs_now;
  end

  // ---- video RAM and 74LS244 on the chip's data pins ----
  reg [7:0] cpu_d = 8'hff;
  // the address bit 0 of a video byte is CCLK (CPC 6128 schematic)
  wire [7:0] ram_d = (hcc * 37 + line * 11 + (cclk ? 85 : 0)) ^ 8'h5a;
  assign d = e244 ? ram_d : cpu_d;

  // ---- Z80 ----
  reg iff = 0; reg int_seen = 0; integer zd;
  task t_rise; begin @(posedge phi); #(zd); end endtask
  task t_fall; begin @(negedge phi); #(zd); end endtask
  // waits on READY: sampled on the falling edge of T2 and of every Tw
  task wait_states; begin
    @(negedge phi);
    while (!ready) begin @(posedge phi); @(negedge phi); end
    #(zd);
  end endtask
  task m1(input integer extra); integer i; begin
    t_rise; m1_n = 0; a15 = 1; a14 = 0;                 // T1
    t_fall; mreq_n = 0; rd_n = 0;
    @(posedge phi); wait_states;                         // T2 (+Tw)
    t_rise; m1_n = 1; mreq_n = 1; rd_n = 1;              // T3
    t_fall; mreq_n = 0;                                  //   refresh
    @(posedge phi); t_fall; mreq_n = 1;                  // T4
    for (i = 0; i < extra; i = i + 1) begin @(posedge phi); @(negedge phi); end
  end endtask
  task mem(input wr); begin
    t_rise; a15 = 1; a14 = 0;                            // T1
    t_fall; mreq_n = 0; rd_n = wr;
    @(posedge phi); wait_states;                         // T2 (+Tw)
    @(posedge phi); t_fall; mreq_n = 1; rd_n = 1;        // T3
  end endtask
  task idle(input integer n); integer i; begin
    for (i = 0; i < n; i = i + 1) begin @(posedge phi); @(negedge phi); end
  end endtask
  task io(input wr, input [7:0] port_hi, input [7:0] data); begin
    t_rise; a15 = port_hi[7]; a14 = port_hi[6];          // T1
    t_fall; if (wr) cpu_d = data;
    t_rise; iorq_n = 0; rd_n = wr;                       // T2
    @(negedge phi);
    @(posedge phi); wait_states;                         // Tw (+Tw)
    @(posedge phi); t_fall; iorq_n = 1; rd_n = 1;        // T3
  end endtask
  task int_ack; begin
    t_rise; m1_n = 0; a15 = 1; a14 = 0;                  // T1
    @(negedge phi); @(posedge phi); @(negedge phi);      // T2
    @(posedge phi); t_fall; iorq_n = 0;                  // Tw1
    @(posedge phi); wait_states;                         // Tw2 (+Tw)
    t_rise; m1_n = 1; iorq_n = 1;                        // T3
    t_fall; mreq_n = 0;
    @(posedge phi); t_fall; mreq_n = 1;                  // T4
    mem(1); mem(1);                                      // the return address
  end endtask
  // the last T-state of an instruction: INT is sampled on its rising edge
  always @(posedge phi) int_seen <= !intn;
  integer since_ack = 0; realtime last_end = 0; reg trace = 0;
  task after_instruction; begin
    if (trace) $display("instruction: %0.2f us, ends on S=%b", ($realtime - last_end) / 1000.0, ga.S);
    last_end = $realtime;
    since_ack = since_ack + 1;
    if (since_ack == 6) iff = 1;                         // the handler's EI
    if (iff && int_seen) begin iff = 0; since_ack = 0; int_ack; end
  end endtask
  // instructions
  task nop;                       begin m1(0); after_instruction; end endtask
  task out_c_r(input [7:0] hi, input [7:0] v); begin m1(0); m1(0); io(1, hi, v); after_instruction; end endtask
  task out_n_a(input [7:0] hi, input [7:0] v); begin m1(0); mem(0); io(1, hi, v); after_instruction; end endtask
  task outi(input [7:0] hi, input [7:0] v);    begin m1(0); m1(1); mem(0); io(1, hi, v); after_instruction; end endtask
  task ld_hl_a;                   begin m1(0); mem(1); after_instruction; end endtask
  task inc_hl;                    begin m1(2); after_instruction; end endtask
  task in_a_c(input [7:0] hi);    begin m1(0); m1(0); io(0, hi, 0); after_instruction; end endtask

  // ---- the program ----
  integer n = 0;
  initial begin
    zd = Z80_DELAY_NS;
    repeat (40) nop;
    out_c_r(8'h7f, 8'h10); out_c_r(8'h7f, 8'h44);   // border: blue
    out_c_r(8'h7f, 8'h00); out_c_r(8'h7f, 8'h55);   // pen 0: bright blue
    out_c_r(8'h7f, 8'h01); out_c_r(8'h7f, 8'h4a);   // pen 1: bright yellow
    out_c_r(8'h7f, 8'h02); out_c_r(8'h7f, 8'h53);   // pen 2: bright cyan
    out_c_r(8'h7f, 8'h03); out_c_r(8'h7f, 8'h4c);   // pen 3: bright red
    out_c_r(8'h7f, 8'h8d);                          // mode 1
    iff = 1;
    forever begin
      out_c_r(8'h7f, 8'h00);
      out_c_r(8'h7f, 8'h4b);                        // pen 0: white, by OUT (C),r
      ld_hl_a;
      out_n_a(8'h7f, 8'h4c);                        // pen 0: red, by OUT (n),A
      inc_hl;
      outi(8'h7f, 8'h55);                           // pen 0: bright blue, by OUTI
      out_c_r(8'h7f, 8'h8c + (n % 3));              // mode 0, 1, 2 in turn
      in_a_c(8'hf5);
      if (n % 5 == 0) nop;
      if (n % 131 == 0) out_n_a(8'h7f, 8'h9d);       // mode 1 and the interrupt counter's reset
      if (n % 7 == 3) out_n_a(8'h7f, 8'h8e - (n % 3));
      n = n + 1;
    end
  end

  // ---- every pin, once per period ----
  function [1:0] level(input v, input oen); level = oen ? 2'd1 : (v ? 2'd2 : 2'd0); endfunction
  integer out;
  initial begin
    if ($value$plusargs("CRTC_DELAY_TICKS=%d", CRTC_DELAY_TICKS)) ;
    if ($value$plusargs("Z80_DELAY_NS=%d", Z80_DELAY_NS)) ;
    if ($value$plusargs("FRAMES=%d", FRAMES)) ;
    if ($test$plusargs("TRACE")) trace = 1;
    out = $fopen("pins.txt", "w");
    $fwrite(out, "# m1 iorq rd mreq a15 a14 | d | hs vs de | hcc line | phi cclk ready cpu ras cas casad mwe 244en | sync int | r g b | romen ramrd | mode\n");
  end
  always @(negedge clk) if (frame == FRAMES) begin $fclose(out); $finish; end
  always begin
    @(posedge clk); #29.25;   // 2 ns before the edge the chip takes
    $fwrite(out, "%b%b%b%b%b%b %h %b%b%b %0d %0d %b%b%b%b%b%b%b%b%b %b%b %0d%0d%0d %b%b %0d\n",
      m1_n, iorq_n, rd_n, mreq_n, a15, a14, d, hs, vs, de, hcc, line,
      phi, cclk, ready, cpu, ras, cas, casad, mwe, e244, sync, intn,
      level(r, ga.RED_OEn), level(g, ga.GREEN_OEn), level(b, ga.BLUE_OEn), romen, ramrd,
      ga.videoControl._mode_is_0 ? 0 : (ga.videoControl._mode_is_2 ? 2 : 1));
  end
endmodule
