; What a 6128+ reads in the ASIC's register page where no register is, at &7800, with
; 0, 1, 2... in the RAM below. See README.md.
;     bndbuild --direct basm -- plusholes.asm
; then, on the 6128+: RUN"PLUSHOLE
	org &8000
start
	ld a,2 : call &bc0e
	di
	ld hl,&7800
.f	ld (hl),l : inc l : jr nz,.f
	ld hl,seq : ld bc,&bc00 : ld e,17
.u	ld a,(hl) : out (c),a : inc hl : dec e : jr nz,.u
	ld bc,&7fb8 : out (c),c
	; 1: LDI into the sprites, as Barbar
	ld hl,&7800 : ld de,&4000
	repeat 16
	ldi
	rend
	; 2: LDI into the RAM
	ld hl,&7800 : ld de,res2
	repeat 16
	ldi
	rend
	; 3: LD A,(HL)
	ld hl,&7800 : ld de,res3 : ld b,16
.l	ld a,(hl) : ld (de),a : inc hl : inc de : djnz .l
	ld hl,&4000 : ld de,res1 : ld bc,16 : ldir
	ld bc,&7fa0 : out (c),c
	ei
	ld hl,res1 : call line : ld hl,res2 : call line : ld hl,res3 : call line
	jp $
line	ld b,16
.v	ld a,(hl) : inc hl : call hex : ld a,' ' : call &bb5a : djnz .v
	ld a,13 : call &bb5a : ld a,10 : jp &bb5a
hex	push af : rrca : rrca : rrca : rrca : call .n : pop af
.n	and 15 : add a,&90 : daa : adc a,&40 : daa : jp &bb5a
seq	db &ff,0,&ff,&77,&b3,&51,&a8,&d4,&62,&39,&9c,&46,&2b,&15,&8a,&cd,&ee
res1	ds 16
res2	ds 16
res3	ds 16
	save "PLUSHOLE.BIN",start,$-start,DSK,"plusholes.dsk"
