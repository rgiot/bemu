#!/usr/bin/env python3
"""Writes ctmcal.asm: the CTM644 calibration screens, to photograph on a real CPC and CTM.

    python3 make_ctmcal.py && basm ctmcal.asm   (gives CTMCAL.BIN, with its AMSDOS header, and ctmcal.dsk)

The screens (SPACE: next, B: previous; the number at the top left names the photo):
  00     what to do
  01-02  the palette, 12 colours each, white (26) and grey (13) in the corners of both
  03     mode 2 stripes, white on black: 1, 2, 4, 8 dots, lines, checkerboard
  04     mode 1 colour pairs side by side: red, green, blue, black
  05     geometry: a grid of 1-dot lines, every 32 dots and 20 lines, framing the picture
  06     geometry: the border white around a black picture with a frame and a cross
  07-33  each of the 27 colours alone, on the whole tube (the border too)
"""

from pathlib import Path

# the firmware's 27 colours: 9 G + 3 R + B, each gun 0, 1 (half) or 2 (full)
def levels(colour):
    return colour // 3 % 3, colour // 9, colour % 3  # R, G, B


def mode0(p0, p1):
    """A mode 0 byte: two pixels of inks p0 (left) and p1."""
    byte = 0
    for ink, bits in ((p0, (7, 3, 5, 1)), (p1, (6, 2, 4, 0))):
        for i, bit in enumerate(bits):
            if ink >> i & 1:
                byte |= 1 << bit
    return byte


def mode1(*pixels):
    """A mode 1 byte: four pixels, left first."""
    byte = 0
    for i, ink in enumerate(pixels):
        byte |= (ink & 1) << (7 - i) | (ink >> 1 & 1) << (3 - i)
    return byte


class Screen:
    def __init__(self, label, mode, border, inks):
        self.label, self.mode, self.border = label, mode, border
        self.inks = (inks + [0] * 16)[:16]
        self.commands = []

    def rect(self, y, h, x, w, even, odd=None):
        """Lines y to y+h-1, bytes x to x+w-1: `even` in the even columns, `odd` in the odd ones."""
        assert 0 <= y and y + h <= 200 and 0 <= x and x + w <= 80 and h > 0 and w > 0
        self.commands.append(f"    db 1, {y}, {h}, {x}, {w}, 0x{even:02x}, 0x{(even if odd is None else odd):02x}")

    def text(self, col, row, pen, string):
        self.commands.append(f'    db 2, {col}, {row}, {pen}')
        self.commands.append(f'    db "{string}", 0')

    def asm(self, name):
        lines = [f"{name}:  ; {self.label}", f"    db {self.mode}, {self.border}",
                 "    db " + ", ".join(str(c) for c in self.inks)]
        return "\n".join(lines + self.commands + ["    db 0"])


screens = []
total = 34

# 00: what to do
s = Screen("instructions", 1, 0, [0, 26, 13, 6])
for row, line in enumerate([
    "CTM644 CALIBRATION",
    "",
    "SPACE: next screen   B: previous",
    "",
    "33 screens follow, numbered at their",
    "top left. Photograph each one with the",
    "SAME manual exposure, white balance,",
    "focus and position (see the README).",
    "",
    "Keep the CTM's knobs as you use them",
    "and note where they are.",
], start=3):
    if line:
        s.text(2, row, 1, line)
screens.append(s)

# 01-02: the palette. 4 x 4 patches of 16 x 38 bytes (32 x 38 pixels) on black, under a line of
# text; white (ink 1) and grey (ink 2) in the corners, 12 colours in between.
def palette(number, colours):
    inks = [0, 26, 13] + colours + [0]
    s = Screen(f"palette {colours[0]}-{colours[-1]}", 0, 0, inks)
    s.text(1, 1, 1, f"{number:02d}/{total - 1} PALETTE")
    slots = [1, 3, 4, 2, 5, 6, 7, 8, 9, 10, 11, 12, 2, 13, 14, 1]  # inks, row by row
    for i, ink in enumerate(slots):
        row, col = divmod(i, 4)
        s.rect(16 + row * 46 + 4, 38, col * 20 + 2, 16, mode0(ink, ink))
    return s

screens.append(palette(1, list(range(1, 13))))
screens.append(palette(2, list(range(14, 26))))

# 03: mode 2, white on black: bands of 20 lines, 4 between them
s = Screen("mode 2 stripes", 2, 0, [0, 26])
s.text(1, 1, 1, f"03/{total - 1} STRIPES: SOLID, 1, 2, 4, 8 DOTS, LINES, CHECKERBOARD")
y = 16
for even, odd in ((0xFF, 0xFF), (0xAA, 0xAA), (0xCC, 0xCC), (0xF0, 0xF0), (0xFF, 0x00)):
    s.rect(y, 20, 0, 80, even, odd)
    y += 24
for line in range(20):  # every other line
    if line % 2 == 0:
        s.rect(y + line, 1, 0, 80, 0xFF)
y += 24
for line in range(20):  # 1-dot checkerboard
    s.rect(y + line, 1, 0, 80, 0xAA if line % 2 == 0 else 0x55)
screens.append(s)

# 04: mode 1, red, green, blue alone and side by side, a pixel (2 dots) each, and beside black
s = Screen("mode 1 colour pairs", 1, 0, [0, 6, 18, 2])
s.text(1, 1, 1, f"04/{total - 1} R G B, RG RB GB, RK GK BK")
y = 16
for a, b in ((1, 1), (2, 2), (3, 3), (1, 2), (1, 3), (2, 3), (1, 0), (2, 0), (3, 0)):
    s.rect(y, 16, 0, 80, mode1(a, b, a, b))
    y += 20
screens.append(s)

# 05: geometry, a grid of 1-dot white lines on black: 21 columns (every 32 dots, the last on the
# picture's right edge), 11 rows (every 20 lines, the last on its bottom line)
s = Screen("geometry grid", 2, 0, [0, 26])
s.text(2, 2, 1, "05")
for x in range(0, 80, 4):
    s.rect(0, 200, x, 1, 0x80)
s.rect(0, 200, 79, 1, 0x01)
for y in list(range(0, 200, 20)) + [199]:
    s.rect(y, 1, 0, 80, 0xFF)
screens.append(s)

# 06: geometry, the border white around the black picture, its frame and a cross at its centre
s = Screen("border", 2, 26, [0, 26])
s.text(3, 3, 1, f"06/{total - 1} BORDER")
for y in (0, 199):
    s.rect(y, 1, 0, 80, 0xFF)
s.rect(0, 200, 0, 1, 0x80)
s.rect(0, 200, 79, 1, 0x01)
s.rect(100, 1, 30, 20, 0xFF)
s.rect(80, 40, 40, 1, 0x80)
screens.append(s)

# 07-33: each colour on the whole tube, its number on a line at the top left
for colour in range(27):
    number = 7 + colour
    r, g, b = levels(colour)
    pen_colour = 0 if r + g + b >= 3 else 26
    s = Screen(f"colour {colour}", 0, colour, [colour, pen_colour])
    s.text(1, 1, 1, f"{number:02d}/{total - 1} COLOUR {colour}")
    screens.append(s)

assert len(screens) == total

program = f"""; CTM644 calibration screens: written by make_ctmcal.py, do not edit.
; RUN"CTMCAL. SPACE: the next screen, B: the previous one.

KM_WAIT_KEY     equ 0xBB18
TXT_OUTPUT      equ 0xBB5A
TXT_SET_CURSOR  equ 0xBB75
TXT_CUR_DISABLE equ 0xBB7E
TXT_CUR_OFF     equ 0xBB84
TXT_SET_PEN     equ 0xBB90
TXT_SET_PAPER   equ 0xBB96
SCR_SET_OFFSET  equ 0xBC05
SCR_SET_MODE    equ 0xBC0E
SCR_SET_INK     equ 0xBC32
SCR_SET_BORDER  equ 0xBC38
SCREENS         equ {total}

    org 0x4000
start:
    call TXT_CUR_DISABLE
    call TXT_CUR_OFF
show:
    ld a, (screen)
    ld l, a
    ld h, 0
    add hl, hl
    ld de, screens
    add hl, de
    ld e, (hl)
    inc hl
    ld d, (hl)
    ex de, hl
    call draw
    call KM_WAIT_KEY
    cp 'b'
    jr z, previous
    cp 'B'
    jr z, previous
    ld a, (screen)
    inc a
    cp SCREENS
    jr c, next_ok
    xor a
next_ok:
    ld (screen), a
    jr show
previous:
    ld a, (screen)
    or a
    jr nz, previous_ok
    ld a, SCREENS
previous_ok:
    dec a
    ld (screen), a
    jr show

; draw the screen HL describes: mode, border, 16 inks, then commands (1: rect, 2: text, 0: end)
draw:
    push hl
    ld hl, 0
    call SCR_SET_OFFSET
    pop hl
    ld a, (hl)
    inc hl
    push hl
    call SCR_SET_MODE
    pop hl
    ld b, (hl)
    ld c, b
    inc hl
    push hl
    call SCR_SET_BORDER
    pop hl
    xor a
draw_inks:
    ld b, (hl)
    ld c, b
    inc hl
    push af
    push hl
    call SCR_SET_INK
    pop hl
    pop af
    inc a
    cp 16
    jr c, draw_inks
draw_commands:
    ld a, (hl)
    inc hl
    or a
    ret z
    cp 1
    jr nz, draw_text
    call rect
    jr draw_commands
draw_text:
    ld d, (hl)
    inc hl
    ld e, (hl)
    inc hl
    ld a, (hl)
    inc hl
    push hl
    push de
    call TXT_SET_PEN
    xor a
    call TXT_SET_PAPER
    pop hl
    call TXT_SET_CURSOR
    pop hl
draw_char:
    ld a, (hl)
    inc hl
    or a
    jr z, draw_commands
    push hl
    call TXT_OUTPUT
    pop hl
    jr draw_char

; a rectangle: y, height, x (bytes), width (bytes), the byte of the even columns, of the odd ones
rect:
    ld a, (hl)
    inc hl
    ld (r_y), a
    ld a, (hl)
    inc hl
    ld (r_h), a
    ld a, (hl)
    inc hl
    ld (r_x), a
    ld a, (hl)
    inc hl
    ld (r_w), a
    ld a, (hl)
    inc hl
    ld (r_even), a
    ld a, (hl)
    inc hl
    ld (r_odd), a
    push hl
    ld hl, 0xC000
    ld a, (r_y)
    or a
    jr z, rect_x
    ld b, a
rect_down:
    call next_line
    djnz rect_down
rect_x:
    ld a, (r_x)
    ld e, a
    ld d, 0
    add hl, de
    ld a, (r_h)
    ld c, a
rect_line:
    push hl
    ld a, (r_w)
    ld b, a
    ld a, (r_x)
    and 1
    ld d, a
rect_column:
    ld a, d
    or a
    ld a, (r_even)
    jr z, rect_put
    ld a, (r_odd)
rect_put:
    ld (hl), a
    inc hl
    ld a, d
    xor 1
    ld d, a
    djnz rect_column
    pop hl
    call next_line
    dec c
    jr nz, rect_line
    pop hl
    ret

; HL: the address of the next line of the screen (at 0xC000, 80 bytes a line)
next_line:
    ld a, h
    add a, 8
    ld h, a
    and 0x38
    ret nz
    ld a, l
    add a, 0x50
    ld l, a
    ld a, h
    adc a, 0xC0
    ld h, a
    ret

screen: db 0
r_y: db 0
r_h: db 0
r_x: db 0
r_w: db 0
r_even: db 0
r_odd: db 0

screens:
    dw {", ".join(f"screen_{i:02d}" for i in range(total))}

{chr(10).join(s.asm(f"screen_{i:02d}") for i, s in enumerate(screens))}
program_end:

    save "CTMCAL.BIN", start, program_end - start, AMSDOS
    save "CTMCAL.BIN", start, program_end - start, DSK, "ctmcal.dsk"
"""

Path(__file__).with_name("ctmcal.asm").write_text(program)
print(f"ctmcal.asm: {total} screens")
