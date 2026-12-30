; WOBBLE: how far does a monitor move alternate lines when the HSYNC wobbles?
;
; In the middle of the screen R2 is 45 on one line and 47 on the next (46 elsewhere): the HSYNC comes
; 1 usec early, then 1 usec late, the mean is right and the lines keep their 64 usec. Onescreen
; Colonies #2 smooths its diagonal bars that way. The combs are drawn with their odd lines already
; moved left by -1, 0, 1, 2 or 3 mode 2 pixels: the one whose teeth look straight in the wobbling
; zone gives the size of the movement. Any CRTC, any monitor. RUN"WOBBLE", SPACE: wobble on or off.

KM_READ_CHAR    equ &bb09
TXT_OUTPUT      equ &bb5a
TXT_SET_CURSOR  equ &bb75
SCR_SET_MODE    equ &bc0e
SCR_SET_INK     equ &bc32
SCR_SET_BORDER  equ &bc38
MC_WAIT_FLYBACK equ &bd19

ROW_STEADY      equ 3           ; character rows, from 0
ROW_COMB        equ 10
ROW_BARS        equ 16
ROW_WOBBLE      equ 8           ; the wobble starts here
WOBBLE_LINES    equ 15*8        ; and lasts to the end of row 22
VSYNC_TO_TOP    equ (39-30)*8   ; lines from the VSYNC (R7=30) to the first row (R4=38)

        org &4000
start
        ld a, 2
        call SCR_SET_MODE
        xor a
        ld bc, &0000
        call SCR_SET_INK
        ld a, 1
        ld bc, &1a1a
        call SCR_SET_INK
        ld bc, &0000
        call SCR_SET_BORDER
        ld hl, texts
        call show_texts

        ld hl, &c000+ROW_STEADY*80
        ld b, 4
        call combs
        ld hl, &c000+ROW_COMB*80
        ld b, 5
        call combs
        call bars

        ld b, 10                ; the firmware sets the inks during a flyback
.inks   push bc
        call MC_WAIT_FLYBACK
        halt
        halt
        pop bc
        djnz .inks

frame
        ei
        call KM_READ_CHAR
        jr nc, .nokey
        cp ' '
        jr nz, .nokey
        ld a, (wobble)
        xor 1
        ld (wobble), a
.nokey
        di
        ld b, &f5
.low    in a, (c)               ; wait for the start of a VSYNC
        rra
        jr c, .low
.high   in a, (c)
        rra
        jr nc, .high

        ld de, VSYNC_TO_TOP+ROW_WOBBLE*8-2
.down   ld b, 14                ; 64 usec a turn: 2+(13*4+3)+2+1+1+3
        djnz $
        dec de
        ld a, d
        or e
        jr nz, .down

        ds 40                   ; the writes land around C0=10, far from the HSYNC
        ld bc, &bc02
        out (c), c
        ld a, (wobble)
        ld de, &2d2f            ; 45: early, 47: late
        or a
        jr nz, .go
        ld de, &2e2e
.go     ld b, &bd
        ld a, WOBBLE_LINES/2
        ; the last line before the zone (odd) gets an early sync: it leads to an even line
.pair   out (c), d              ; 4
        ds 60
        out (c), e              ; 4
        ds 56
        dec a                   ; 1
        jp nz, .pair            ; 3
        ld d, 46
        out (c), d
        jp frame

; B rows of five combs from HL. Teeth of 2 pixels every 8. On odd lines comb n is moved n-1 pixels left.
combs
.row    push bc
        push hl
        ld c, 0                 ; line of the row
.line   push hl
        ld de, teeth
        bit 0, c
        jr z, .even
        ld de, teeth+5
.even   ld a, 5
.comb   push af
        ld a, (de)
        inc de
        ld b, 13
.fill   ld (hl), a
        inc hl
        djnz .fill
        inc hl
        inc hl
        inc hl
        pop af
        dec a
        jr nz, .comb
        pop hl
        ld a, h
        add a, 8
        ld h, a
        inc c
        ld a, c
        cp 8
        jr nz, .line
        pop hl
        ld de, 80
        add hl, de
        pop bc
        djnz .row
        ret
teeth   db &30, &30, &30, &30, &30
        db &18, &30, &60, &c0, &81

; The demo's bars: 16 pixels of 32, 4 pixels (one of mode 0) to the right every other line
bars
        ld hl, &c000+ROW_BARS*80
        ld b, 6
.row    push bc
        push hl
        ld b, 4
.pair   push bc
        call .line
        call .line
        ld de, (pattern)        ; the 32 pixels turn right by 4
        ld bc, (pattern+2)
        ld a, 4
.turn   push af
        ld a, b                 ; bytes in memory order: E D C B, the last pixel is B's bit 0
        rra
        rr e
        rr d
        rr c
        rr b
        pop af
        dec a
        jr nz, .turn
        ld (pattern), de
        ld (pattern+2), bc
        pop bc
        djnz .pair
        pop hl
        ld de, 80
        add hl, de
        pop bc
        djnz .row
        ret
.line   push hl
        ex de, hl
        ld a, 20
.copy   ld hl, pattern
        ld bc, 4
        ldir
        dec a
        jr nz, .copy
        pop hl
        ld a, h
        add a, 8
        ld h, a
        ret
pattern db &ff, &ff, &00, &00

; column, row, text, 0; ended by 255
show_texts
        ld a, (hl)
        cp 255
        ret z
        ld d, a
        inc hl
        ld e, (hl)
        inc hl
        push hl
        ex de, hl
        call TXT_SET_CURSOR
        pop hl
.char   ld a, (hl)
        inc hl
        or a
        jr z, show_texts
        call TXT_OUTPUT
        jr .char

texts   db 1, 1, "WOBBLE: R2 IS 45, 47, 45... IN THE MIDDLE. WHICH COMB IS STRAIGHT?", 0
        db 1, 3, "-1              0               1               2               3", 0
        db 1, 8, "STEADY ABOVE", 0
        db 1, 10, "-1              0               1               2               3", 0
        db 1, 25, "STEADY BELOW      SPACE: WOBBLE ON / OFF", 0
        db 255
wobble  db 1
prog_end

        save "WOBBLE.BIN", start, prog_end-start, AMSDOS, "wobble.dsk"
        save "WOBBLE.BIN", start, prog_end-start, AMSDOS
