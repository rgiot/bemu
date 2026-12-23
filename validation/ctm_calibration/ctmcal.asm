; CTM644 calibration screens: written by make_ctmcal.py, do not edit.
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
SCREENS         equ 34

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
    dw screen_00, screen_01, screen_02, screen_03, screen_04, screen_05, screen_06, screen_07, screen_08, screen_09, screen_10, screen_11, screen_12, screen_13, screen_14, screen_15, screen_16, screen_17, screen_18, screen_19, screen_20, screen_21, screen_22, screen_23, screen_24, screen_25, screen_26, screen_27, screen_28, screen_29, screen_30, screen_31, screen_32, screen_33

screen_00:  ; instructions
    db 1, 0
    db 0, 26, 13, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 2, 3, 1
    db "CTM644 CALIBRATION", 0
    db 2, 2, 5, 1
    db "SPACE: next screen   B: previous", 0
    db 2, 2, 7, 1
    db "33 screens follow, numbered at their", 0
    db 2, 2, 8, 1
    db "top left. Photograph each one with the", 0
    db 2, 2, 9, 1
    db "SAME manual exposure, white balance,", 0
    db 2, 2, 10, 1
    db "focus and position (see the README).", 0
    db 2, 2, 12, 1
    db "Keep the CTM's knobs as you use them", 0
    db 2, 2, 13, 1
    db "and note where they are.", 0
    db 0
screen_01:  ; palette 1-12
    db 0, 0
    db 0, 26, 13, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0
    db 2, 1, 1, 1
    db "01/33 PALETTE", 0
    db 1, 20, 38, 2, 16, 0xc0, 0xc0
    db 1, 20, 38, 22, 16, 0xcc, 0xcc
    db 1, 20, 38, 42, 16, 0x30, 0x30
    db 1, 20, 38, 62, 16, 0x0c, 0x0c
    db 1, 66, 38, 2, 16, 0xf0, 0xf0
    db 1, 66, 38, 22, 16, 0x3c, 0x3c
    db 1, 66, 38, 42, 16, 0xfc, 0xfc
    db 1, 66, 38, 62, 16, 0x03, 0x03
    db 1, 112, 38, 2, 16, 0xc3, 0xc3
    db 1, 112, 38, 22, 16, 0x0f, 0x0f
    db 1, 112, 38, 42, 16, 0xcf, 0xcf
    db 1, 112, 38, 62, 16, 0x33, 0x33
    db 1, 158, 38, 2, 16, 0x0c, 0x0c
    db 1, 158, 38, 22, 16, 0xf3, 0xf3
    db 1, 158, 38, 42, 16, 0x3f, 0x3f
    db 1, 158, 38, 62, 16, 0xc0, 0xc0
    db 0
screen_02:  ; palette 14-25
    db 0, 0
    db 0, 26, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 0
    db 2, 1, 1, 1
    db "02/33 PALETTE", 0
    db 1, 20, 38, 2, 16, 0xc0, 0xc0
    db 1, 20, 38, 22, 16, 0xcc, 0xcc
    db 1, 20, 38, 42, 16, 0x30, 0x30
    db 1, 20, 38, 62, 16, 0x0c, 0x0c
    db 1, 66, 38, 2, 16, 0xf0, 0xf0
    db 1, 66, 38, 22, 16, 0x3c, 0x3c
    db 1, 66, 38, 42, 16, 0xfc, 0xfc
    db 1, 66, 38, 62, 16, 0x03, 0x03
    db 1, 112, 38, 2, 16, 0xc3, 0xc3
    db 1, 112, 38, 22, 16, 0x0f, 0x0f
    db 1, 112, 38, 42, 16, 0xcf, 0xcf
    db 1, 112, 38, 62, 16, 0x33, 0x33
    db 1, 158, 38, 2, 16, 0x0c, 0x0c
    db 1, 158, 38, 22, 16, 0xf3, 0xf3
    db 1, 158, 38, 42, 16, 0x3f, 0x3f
    db 1, 158, 38, 62, 16, 0xc0, 0xc0
    db 0
screen_03:  ; mode 2 stripes
    db 2, 0
    db 0, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "03/33 STRIPES: SOLID, 1, 2, 4, 8 DOTS, LINES, CHECKERBOARD", 0
    db 1, 16, 20, 0, 80, 0xff, 0xff
    db 1, 40, 20, 0, 80, 0xaa, 0xaa
    db 1, 64, 20, 0, 80, 0xcc, 0xcc
    db 1, 88, 20, 0, 80, 0xf0, 0xf0
    db 1, 112, 20, 0, 80, 0xff, 0x00
    db 1, 136, 1, 0, 80, 0xff, 0xff
    db 1, 138, 1, 0, 80, 0xff, 0xff
    db 1, 140, 1, 0, 80, 0xff, 0xff
    db 1, 142, 1, 0, 80, 0xff, 0xff
    db 1, 144, 1, 0, 80, 0xff, 0xff
    db 1, 146, 1, 0, 80, 0xff, 0xff
    db 1, 148, 1, 0, 80, 0xff, 0xff
    db 1, 150, 1, 0, 80, 0xff, 0xff
    db 1, 152, 1, 0, 80, 0xff, 0xff
    db 1, 154, 1, 0, 80, 0xff, 0xff
    db 1, 160, 1, 0, 80, 0xaa, 0xaa
    db 1, 161, 1, 0, 80, 0x55, 0x55
    db 1, 162, 1, 0, 80, 0xaa, 0xaa
    db 1, 163, 1, 0, 80, 0x55, 0x55
    db 1, 164, 1, 0, 80, 0xaa, 0xaa
    db 1, 165, 1, 0, 80, 0x55, 0x55
    db 1, 166, 1, 0, 80, 0xaa, 0xaa
    db 1, 167, 1, 0, 80, 0x55, 0x55
    db 1, 168, 1, 0, 80, 0xaa, 0xaa
    db 1, 169, 1, 0, 80, 0x55, 0x55
    db 1, 170, 1, 0, 80, 0xaa, 0xaa
    db 1, 171, 1, 0, 80, 0x55, 0x55
    db 1, 172, 1, 0, 80, 0xaa, 0xaa
    db 1, 173, 1, 0, 80, 0x55, 0x55
    db 1, 174, 1, 0, 80, 0xaa, 0xaa
    db 1, 175, 1, 0, 80, 0x55, 0x55
    db 1, 176, 1, 0, 80, 0xaa, 0xaa
    db 1, 177, 1, 0, 80, 0x55, 0x55
    db 1, 178, 1, 0, 80, 0xaa, 0xaa
    db 1, 179, 1, 0, 80, 0x55, 0x55
    db 0
screen_04:  ; mode 1 colour pairs
    db 1, 0
    db 0, 6, 18, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "04/33 R G B, RG RB GB, RK GK BK", 0
    db 1, 16, 16, 0, 80, 0xf0, 0xf0
    db 1, 36, 16, 0, 80, 0x0f, 0x0f
    db 1, 56, 16, 0, 80, 0xff, 0xff
    db 1, 76, 16, 0, 80, 0xa5, 0xa5
    db 1, 96, 16, 0, 80, 0xf5, 0xf5
    db 1, 116, 16, 0, 80, 0x5f, 0x5f
    db 1, 136, 16, 0, 80, 0xa0, 0xa0
    db 1, 156, 16, 0, 80, 0x0a, 0x0a
    db 1, 176, 16, 0, 80, 0xaa, 0xaa
    db 0
screen_05:  ; geometry grid
    db 2, 0
    db 0, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 2, 2, 1
    db "05", 0
    db 1, 0, 200, 0, 1, 0x80, 0x80
    db 1, 0, 200, 4, 1, 0x80, 0x80
    db 1, 0, 200, 8, 1, 0x80, 0x80
    db 1, 0, 200, 12, 1, 0x80, 0x80
    db 1, 0, 200, 16, 1, 0x80, 0x80
    db 1, 0, 200, 20, 1, 0x80, 0x80
    db 1, 0, 200, 24, 1, 0x80, 0x80
    db 1, 0, 200, 28, 1, 0x80, 0x80
    db 1, 0, 200, 32, 1, 0x80, 0x80
    db 1, 0, 200, 36, 1, 0x80, 0x80
    db 1, 0, 200, 40, 1, 0x80, 0x80
    db 1, 0, 200, 44, 1, 0x80, 0x80
    db 1, 0, 200, 48, 1, 0x80, 0x80
    db 1, 0, 200, 52, 1, 0x80, 0x80
    db 1, 0, 200, 56, 1, 0x80, 0x80
    db 1, 0, 200, 60, 1, 0x80, 0x80
    db 1, 0, 200, 64, 1, 0x80, 0x80
    db 1, 0, 200, 68, 1, 0x80, 0x80
    db 1, 0, 200, 72, 1, 0x80, 0x80
    db 1, 0, 200, 76, 1, 0x80, 0x80
    db 1, 0, 200, 79, 1, 0x01, 0x01
    db 1, 0, 1, 0, 80, 0xff, 0xff
    db 1, 20, 1, 0, 80, 0xff, 0xff
    db 1, 40, 1, 0, 80, 0xff, 0xff
    db 1, 60, 1, 0, 80, 0xff, 0xff
    db 1, 80, 1, 0, 80, 0xff, 0xff
    db 1, 100, 1, 0, 80, 0xff, 0xff
    db 1, 120, 1, 0, 80, 0xff, 0xff
    db 1, 140, 1, 0, 80, 0xff, 0xff
    db 1, 160, 1, 0, 80, 0xff, 0xff
    db 1, 180, 1, 0, 80, 0xff, 0xff
    db 1, 199, 1, 0, 80, 0xff, 0xff
    db 0
screen_06:  ; border
    db 2, 26
    db 0, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 3, 3, 1
    db "06/33 BORDER", 0
    db 1, 0, 1, 0, 80, 0xff, 0xff
    db 1, 199, 1, 0, 80, 0xff, 0xff
    db 1, 0, 200, 0, 1, 0x80, 0x80
    db 1, 0, 200, 79, 1, 0x01, 0x01
    db 1, 100, 1, 30, 20, 0xff, 0xff
    db 1, 80, 40, 40, 1, 0x80, 0x80
    db 0
screen_07:  ; colour 0
    db 0, 0
    db 0, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "07/33 COLOUR 0", 0
    db 0
screen_08:  ; colour 1
    db 0, 1
    db 1, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "08/33 COLOUR 1", 0
    db 0
screen_09:  ; colour 2
    db 0, 2
    db 2, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "09/33 COLOUR 2", 0
    db 0
screen_10:  ; colour 3
    db 0, 3
    db 3, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "10/33 COLOUR 3", 0
    db 0
screen_11:  ; colour 4
    db 0, 4
    db 4, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "11/33 COLOUR 4", 0
    db 0
screen_12:  ; colour 5
    db 0, 5
    db 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "12/33 COLOUR 5", 0
    db 0
screen_13:  ; colour 6
    db 0, 6
    db 6, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "13/33 COLOUR 6", 0
    db 0
screen_14:  ; colour 7
    db 0, 7
    db 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "14/33 COLOUR 7", 0
    db 0
screen_15:  ; colour 8
    db 0, 8
    db 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "15/33 COLOUR 8", 0
    db 0
screen_16:  ; colour 9
    db 0, 9
    db 9, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "16/33 COLOUR 9", 0
    db 0
screen_17:  ; colour 10
    db 0, 10
    db 10, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "17/33 COLOUR 10", 0
    db 0
screen_18:  ; colour 11
    db 0, 11
    db 11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "18/33 COLOUR 11", 0
    db 0
screen_19:  ; colour 12
    db 0, 12
    db 12, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "19/33 COLOUR 12", 0
    db 0
screen_20:  ; colour 13
    db 0, 13
    db 13, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "20/33 COLOUR 13", 0
    db 0
screen_21:  ; colour 14
    db 0, 14
    db 14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "21/33 COLOUR 14", 0
    db 0
screen_22:  ; colour 15
    db 0, 15
    db 15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "22/33 COLOUR 15", 0
    db 0
screen_23:  ; colour 16
    db 0, 16
    db 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "23/33 COLOUR 16", 0
    db 0
screen_24:  ; colour 17
    db 0, 17
    db 17, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "24/33 COLOUR 17", 0
    db 0
screen_25:  ; colour 18
    db 0, 18
    db 18, 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "25/33 COLOUR 18", 0
    db 0
screen_26:  ; colour 19
    db 0, 19
    db 19, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "26/33 COLOUR 19", 0
    db 0
screen_27:  ; colour 20
    db 0, 20
    db 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "27/33 COLOUR 20", 0
    db 0
screen_28:  ; colour 21
    db 0, 21
    db 21, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "28/33 COLOUR 21", 0
    db 0
screen_29:  ; colour 22
    db 0, 22
    db 22, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "29/33 COLOUR 22", 0
    db 0
screen_30:  ; colour 23
    db 0, 23
    db 23, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "30/33 COLOUR 23", 0
    db 0
screen_31:  ; colour 24
    db 0, 24
    db 24, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "31/33 COLOUR 24", 0
    db 0
screen_32:  ; colour 25
    db 0, 25
    db 25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "32/33 COLOUR 25", 0
    db 0
screen_33:  ; colour 26
    db 0, 26
    db 26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    db 2, 1, 1, 1
    db "33/33 COLOUR 26", 0
    db 0
program_end:

    save "CTMCAL.BIN", start, program_end - start, AMSDOS
    save "CTMCAL.BIN", start, program_end - start, DSK, "ctmcal.dsk"
