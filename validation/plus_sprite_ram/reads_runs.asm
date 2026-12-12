; CPC+ test: the CPU reads one sprite's pixels (left: 4 reads in a row, alternating
; between two addresses) and another's (right: 2 reads with a read of the RAM between
; them), during the display, unsynchronised. Built as reads_writes.asm.
    org 0
    di
    im 1
    ld sp, 0xc000
    ld bc, 0xbc00 + 17
    ld hl, unlock
.u  ld a, (hl)
    out (c), a
    inc hl
    dec c
    jr nz, .u
    ld bc, 0x7fb8          ; ASIC registers at &4000
    out (c), c
    ; CRTC: the firmware's screen
    ld hl, crtc
    ld d, 0
.c  ld b, 0xbc
    out (c), d
    ld a, (hl)
    inc b
    out (c), a
    inc hl
    inc d
    ld a, d
    cp 14
    jr nz, .c
    ; screen pens and border black
    ld hl, 0x6400
    ld b, 34
.p  ld (hl), 0
    inc hl
    djnz .p
    ; sprite 0 all pen 1, sprite 1 all pen 2
    ld hl, 0x4000
    ld b, 0
.s0 ld (hl), 1
    inc l
    djnz .s0
    ld hl, 0x4100
.s1 ld (hl), 2
    inc l
    djnz .s1
    ; palette: sprite pens 1 white, 2 green; pens 0/border black
    ld hl, 0x0fff
    ld (0x6422), hl
    ld hl, 0x0f00
    ld (0x6424), hl
    ; sprite 0 at (128, 64), sprite 1 at (384, 64), both x4 x4
    ld hl, 128
    ld (0x6000), hl
    ld hl, 64
    ld (0x6002), hl
    ld a, 0x0f
    ld (0x6004), a
    ld hl, 384
    ld (0x6008), hl
    ld hl, 64
    ld (0x600a), hl
    ld (0x600c), a
    ld hl, 0x4000
    ld de, 0x4001
    exx
    ld hl, 0x4100
    ld bc, 0xc000
    exx
loop
    ld a, (hl)
    ld a, (de)
    ld a, (hl)
    ld a, (de)
    exx
    ld a, (hl)
    ld a, (bc)
    ld a, (hl)
    ld a, (bc)
    exx
    jr loop
unlock
    db 0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15, 0x8a, 0xcd, 0xee
crtc
    db 63, 40, 46, 0x8e, 38, 0, 25, 30, 0, 7, 0, 0, 0x30, 0
