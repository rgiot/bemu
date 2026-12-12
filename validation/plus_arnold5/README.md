# Arnold 5 Diagnostic ROM v1.3

`arnold5.cpr` is Amstrad's CPC+ diagnostic cartridge (1990): a menu of hardware tests (frame
flyback, interrupts, RAM, sound, screen modes, palettes, keyboard, printer, tape, DTEST the floppy
test, analogue joystick, sprites, split screen, soft scroll, raster interrupts, DMA sound).

`ace/` holds ACE-DL's pictures of each test, 4 s after entering it from the menu (`tNN.png`, NN
the menu item; `dtest.png` is item 10), taken through ACE's web API. `tests/plus_arnold5.rs`
enters each test in bemu on a 6128+ and compares its pictures with them.
