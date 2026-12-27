# Roudoudou's CPC+ cartridge tests

Five test cartridges for the 6128+ / GX4000 ASIC, written by Roudoudou, with photos of some of them
on a real CPC+. bemu checks them in `tests/plus_roudoudou.rs`:

```
cargo test --release --test it plus_roudoudou:: -- --ignored --nocapture
```

## The cartridges

| Cartridge     | What it tests                                                                            | Real photo           |
|---------------|------------------------------------------------------------------------------------------|----------------------|
| `atboot.cpr`  | the Z80 registers at boot, interrupt mode 0, the ASIC unlock and PPI preset, wait states  | `real/atboot.jpg`    |
| `dma.cpr`     | conflicts between the sound DMA channels 0 and 1 and the CPU ("conflit avec le DMA ...")  | `real/dma.jpg`       |
| `split.cpr`   | the ASIC screen split, against the raster                                                | `real/split.jpg`     |
| `sprites.cpr` | the hardware sprites: palette, positions, magnification                                  | `real/sprites.jpg`   |
| `stress.cpr`  | sprites, splits and raster changes together                                              | none                 |

`real/splitadr.jpg` (split address high/low byte, with DMA LOAD/LOOP/REPEAT/STOP/INT/NOP) shows a
program that is not among these cartridges.

The photos were renamed from the archive's names: `ws-20200511-162649.jpg` (atboot),
`DMA-result-20200512-101609.jpg` (dma), `split_realcpc_IMG_20170802_194834.jpg` (split),
`SPR_IMG_small.jpg` (sprites), `splitadr_realcpc.jpg` (splitadr).

## The references

The photos are taken at an angle on a curved screen and cannot be compared pixel for pixel, so the
check compares bemu's picture with ACE-DL's, which agrees with them (atboot: "IM 00", the unlock,
the wait-state wedges; sprites: the magnified red sprite and its 3 thin copies).

`ace/NAME_1.png` and `ace/NAME_2.png` are ACE-DL's screen (web API `getScreen`, debug grid off),
taken a few seconds apart once the program runs. Only the pixels where the two agree are compared:
the rest (the sprites' animation) moves. ACE's 766x544 screen sits in bemu's 768x544 one at
(0, 4).

The photo of atboot reads IR=0000 and AF=0040 at boot, as ACE does; its other registers (SP=BFFE,
IX=BFFE, IY=A67C, BC=0100...) differ from ACE's (SP=C000, IX=IY=FFFF, the others 0000): the
machine's state at power-on, not something to check.

## Where bemu stands

`KNOWN_DIFFERENCES` in `tests/plus_roudoudou.rs` lists the cartridges bemu does not match yet, with
the share of pixels that differ and what they are. Each run leaves bemu's picture and a map of the
differing pixels (in red) in the temporary directory it prints.
