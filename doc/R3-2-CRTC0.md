# R3l=2 on a CRTC 0: a plain pulse

Decision, 2026-12-16: an HSYNC of two characters (R3l=2) on a CRTC 0 (HD6845S) is an HSYNC like
any other. The CRTC puts a plain pulse of 32 ticks (2 µs) on its HS pin, after its usual output
delay of one tick. The Gate Array has no rule for it: black while it has the HSYNC, mode taken
when the HSYNC ends.

Before that date bemu had a special case for it ("the cheat" below). It is gone from the code.
This file keeps what it was, what it changed on the screen, and how to bring it back.

## Why

Nothing that was measured on a real machine says the chip or the Gate Array treats R3l=2 apart.

* ACCC 1.11 §9.3.4.1: with R3=2 the mode change happens once the display is back, on CRTC 0, 1,
  2 and 4. An R3.JIT that ends the HSYNC in its 2nd µs gives no mode change, in its 3rd µs it
  does. So the mode is taken at the end of the pulse, not a microsecond into it.
* ACCC §9.3.4.3: the display stops for 2 µs, 32 pixels of mode 2, on CRTC 0 and 1 (33 on
  CRTC 2). Not 33 on a CRTC 0.
* ACCC §14.7.1: the black starts on the 4th, 5th or 6th pixel of mode 2 of the character with
  a CRTC 2, 0 or 1, whatever R3. One pixel apart per chip: the output delays.
* 40010 schematic (`doc/40010-simplified_V03.pdf`; it says of itself "Not verified against real
  40010"). Sheet 8: the monitor HSYNC and MODE_SYNC come from a counter clocked by CCLK and
  reset while the HSYNC pin is low. Sheet 10: the mode is latched on the rising edge of
  MODE_SYNC, that is when the pin falls or at the 6th CCLK edge. Sheet 18: the RGB outputs are
  held in reset by the HSYNC pin itself. No path knows the width of the HSYNC beforehand.
* Overflow's "Hi-Tech" preview 3 (Logon System, 1992; `validation/demos/ovfprev`) writes mode 2
  in the 2nd µs of an R3=2 HSYNC (R2=0, `OUT` 27 ticks into the pulse) and mode 0 three
  characters later, on about 32 lines, to show a strip of text in mode 2. With the plain pulse
  the strip reads "ABCDEFGHIJKLMNOPQRSTUV". With the cheat the mode was taken before the write,
  and the strip was mode 0 garbage. The demo was written on a CRTC 0.

The cheat came from fitting two pictures (HBL's panel, Scroll Factory's title) to AMSpiriT Lite
captures. Those captures are lossy and of an older version; no real CRTC 0 picture of either
exists here.

## What the cheat was

On a CRTC 0 only, for an HSYNC whose R3l is 2:

1. Prepared (R3l already 2 on the character before C0=R2, or R2 moved to the next character):
   the Gate Array blanked through an "early window" that the CRTC opened a character before the
   pulse and kept for two characters. That black went through the pen pipeline, 2 ticks late
   (`BLANK_DELAY_TICKS`), which put it one pixel of mode 2 sooner than an ordinary HSYNC's
   black and made it 33 pixels wide.
2. Not prepared (R3l=2 written on the character before the pulse, or during the first
   character of a running HSYNC): the pulse was not blanked at all, or only for its first
   character.
3. The mode was taken 16 ticks into the HSYNC instead of at its end
   (`MODE_LATCH_TWO_WIDE_TICKS = 16`), and a mode write of the last 5 ticks was not seen
   (`MODE_WRITE_DELAY_TWO_WIDE_TICKS = 5`, against 6 at an ordinary end).
4. An R2.JIT pulse and a prepared pulse made wide at once (R3 raised on the character R2 names,
   HBL's main sync) were ordinary HSYNCs.

The HSYNC itself, the interrupt counter and the monitor always kept the timing of the pin.

## Where to find it

Three versions exist in the history. Take the one that suits.

### master `36ef0f6`: direct calls

`Motherboard::tick` handed the CRTC's knowledge to the Gate Array each tick:

    ga.set_crtc_hsync_two_wide(crtc.hsync_blank_window());
    ga.set_blank_window_late_ticks(crtc.blank_window_late_ticks());

* `crates/bemu-chips/src/crtc/model.rs`: trait hooks `hsync_blank_window(&Core) ->
  Option<bool>` (`Some(true)`: early window open, `Some(false)`: two-wide pulse not blanked,
  `None`: ordinary), `blank_window_late_ticks()`, `hsync_counted`, `character_starts`,
  `before_hsync_check`, `hsync_starting`, `hsync_is_two_wide`.
* `crates/bemu-chips/src/crtc/type0.rs`: fields `early_blank_chars`, `two_wide_pulse`,
  `r3_just_two`, `late_pulse`, `window_late_ticks`, `passed_two`, set in `register_written`,
  `hsync_counted`, `character_starts`, `before_hsync_check`, `hsync_starting`.
* `crates/bemu-chips/src/crtc/mod.rs`: `Crtc::hsync_blank_window`,
  `Crtc::blank_window_late_ticks`, and the calls of the hooks.
* `crates/bemu-chips/src/ga.rs`: `set_crtc_hsync_two_wide`, `set_blank_window_late_ticks`;
  fields `crtc_hsync_two_wide`, `blank_window`, `blank_pipe` (delays the window by
  `HSYNC_GA_DELAY_TICKS = 2`), `blank_late_ticks`, `blank_ring`; constants
  `BLANK_DELAY_TICKS = 2`, `MODE_LATCH_TWO_WIDE_TICKS = 16`,
  `MODE_WRITE_DELAY_TWO_WIDE_TICKS = 5`; the sync black is
  `(blank_window.is_none() && hsync_ga) || vsync_black`.

Note that master has no per-chip HS output delay and no interrupt timed from the pin: it also
has `set_interrupt_skew` and `set_crtc_hsync_restarted`, which the pins replaced. Do not bring
those back with it.

### `7bbbae8` on `claude/chip-pins`: the same, marked

The pin model (HS output delay, DE pin) with the two calls above still there, each marked
`CHEAT` in its comment (`ga.rs`, `Motherboard::tick`). This is the easiest one to restore: the
rest of the code is close to today's. `git diff 7bbbae8 -- crates/bemu-chips/src/ga.rs
crates/bemu-chips/src/crtc crates/bemu-core/src/motherboard.rs` shows what to take.

### `c68132b` on `claude/pins-merged` (commit `04938a8`): encoded on the pin

No direct call. The CRTC 0 shaped its HS pin and the Gate Array decoded the shape:

* prepared pulse: the pin high for one tick on the last tick of the character before
  (`hs_spike`, `PREPARED_HIGH_TICK = 15`), low for a tick, then the pulse, with a one-tick low
  where its second character begins;
* unprepared pulse: a one-tick low on tick 2 of its first character
  (`UNPREPARED_START_LOW_TICK`), or on tick 3 or later when R3 is written during it
  (`UNPREPARED_WRITE_LOW_TICK = 3`, `mark_unprepared`, `hs_low_at`);
* Gate Array: `hs_ticks`, `hs_early`, `hs_two_wide`, `hs_shown_until`, `hs_unblanked`,
  `HS_CHAINED_MIN_TICKS = 14`, `HS_PREPARED_TICKS = 15`, `HS_PREPARED_BLACK_TICKS = 16`, and
  the two `*_TWO_WIDE_*` constants.

It gave the same pictures as master. It was rejected: the pin carried a code that no chip is
known to emit, invented so that the Gate Array could be told what the rule forbids telling it.
It obeyed the letter of "pins only" and nothing else.

## What each variant shows

Pictures are 768 pixels wide; x counts from 0.

| Case | Cheat (master, `7bbbae8`, `c68132b`) | Plain pulse (now) | Reference |
| --- | --- | --- | --- |
| Shaker AR on CRTC 0, A1 and A2: black box | x=467–499 (33 px) | 468–499 (32 px) | AMSpiriT: 467–499 |
| Shaker AR B1, B2: left box | 211–243 (33 px) | 212–243 (32 px) | AMSpiriT: 211–242 (32 px) |
| Shaker AR C1, C2: left box | 227–259 (33 px) | 228–259 (32 px) | AMSpiriT: 227–258 (32 px) |
| Shaker AR, right box of B and C | 467–499 | 468–499 | AMSpiriT: 467–499 |
| All other Shaker pictures, CRTC 0 modules A–E | same | same | |
| HBL's panel (150 pictures of our run) | unprepared pulses show ink black (0,2,1) | they show sync black (0,0,0) | none on disk |
| HBL, same run: 76 pictures differ | | black against ink black, and one pixel column (colour where the cheat had black); nothing else | none on disk |
| Scroll Factory's title | right part in mode 0, pixel-identical with AMSpiriT | the same picture | AMSpiriT (older capture) |
| Overflow preview 3, the 6 pictures `ovfprev_p3_1..6` | mode 0 garbage on rows 422–485 | readable mode 2 strip | no picture; the demo's intent is plain |

The AMSpiriT pictures of AR start where the cheat starts on the left boxes and are 32 pixels
wide: they agree with neither variant on both edges. They are lossy captures of an older
version. ACCC gives 32 pixels.

The 4-pixel dashes of HBL were a fault of the plain pulse as first written, and are gone. On
these lines the panel is in mode 1 left of the R3=2 HSYNC and in mode 0 right of it, and the
black ends in the middle of a byte. ACCC §9.3.4.3.3: when mode 1 is left, the second half of
that byte is not what mode 0 would read there, its colour is made of the bits mode 1 has left
(0, b3, b1, b5 on a 40010). The cheat took the mode 16 ticks sooner, while that byte was being
decoded, and the rule applied there. With the mode taken at the end of the pulse the pixels on
their way out are decoded again, and that half byte was decoded as plain mode 0: a dash of the
wrong ink along the black. The Gate Array of that time (`GateArray::decode_again`, since
replaced by the chip of the schematic) applied the rule there, as it already did when mode 2 is
left. HBL is then the cheat's picture but for the black of the pulses (sync
black, one pixel narrower).

Scroll Factory, run again (30 pictures): 9 differ from the cheat's, by that one pixel column of
black only. Its title is the same.

## What would settle it

* Lossless captures from AMSpiriT Lite of Shaker AR, HBL's panel, Scroll Factory's title and
  Overflow preview 3 on a CRTC 0: `validation/tools/ams_shaker_refs.py`,
  `validation/tools/amspirit_compare.py`.
* Photos of a real CPC with a CRTC 0 showing HBL's panel and Overflow preview 3. One photo of
  the preview's text strip is enough to close the question of the mode.

## Not done: the schematic's automaton

Done since: every board runs on the Gate Array of the schematic (`ga40010.rs`). What follows
describes the Gate Array of that time. It took its HSYNC pin in on one tick in four
(`HSYNC_SAMPLE_CLOCK`) and derived the black, the mode and the monitor HSYNC from that. The schematic does it otherwise:
RGB reset straight from the pin (sheet 18), a CCLK counter for the monitor HSYNC and the mode
(sheets 8 and 10). Replacing the sampling by that automaton is a possible follow-up. It would
move edges by a tick or so on every chip and needs the whole test suite again.
