; What a CPC+ reads in the ASIC's register page where no register is. See README.md.
; A cartridge without any firmware: make_cartridge.py builds it.
; With WRITES defined (plusholes2.asm), also where a write to the page goes.
	org &8000
	; the cartridge's page 0 is at &0000: everything goes to the RAM first
	di
	ld bc,&7f89 : out (c),c			; upper ROM off, mode 1 for now
	ld hl,0 : ld de,&8000 : ld bc,end_code-&8000
	ldir
	jp start
start
	ld sp,&bff0
	ld bc,&7f8e : out (c),c			; mode 2, both ROMs off
	ld bc,&7fc0 : out (c),c
	ld bc,&f782 : out (c),c			; the PPI as the firmware sets it
	ld hl,inks
	ld b,&7f
	ld e,3
.ink	ld a,(hl) : inc hl : out (c),a
	ld a,(hl) : inc hl : out (c),a
	dec e : jr nz,.ink
	ld hl,crtc : ld d,0
.reg	ld b,&bc : out (c),d
	ld a,(hl) : inc hl
	inc b : out (c),a
	inc d : ld a,d : cp 14 : jr nz,.reg
	ld hl,&c000 : ld de,&c001 : ld bc,&3fff : ld (hl),0 : ldir

	; the RAM below the page: 00 01 02... 0F
	ld hl,&5000 : call fill
	ld hl,&7800 : call fill
	ifdef WRITES
	ld hl,&7810 : call fill
	ld hl,&5010 : call fill
	ld hl,&4100 : call fill
	endif

	ld hl,unlock : ld b,&bc : ld e,17
.u	ld a,(hl) : inc hl : out (c),a : dec e : jr nz,.u

	; the page mapped, both ROMs off, as BarBar
	ld bc,&7fb8 : out (c),c
	call hide_sprites
	ld iy,results
	call reads
	; the lower ROM on, as Kevin Thacker's tests
	ld bc,&7f8a : out (c),c
	call reads
	ld bc,&7f8e : out (c),c
	ifdef WRITES
	; the page still mapped, both ROMs off: E0 E1... EF written where the RAM has 00 01... 0F
	ld hl,&7810 : call put
	ld hl,&5010 : call put
	ld hl,&4100 : call put			; where a register is: the pixels of a sprite
	ld hl,&7810 : call by_a			; read through the page, after the write
	endif
	ld bc,&7fa0 : out (c),c			; the page away
	ifdef WRITES
	ld hl,&7810 : call by_a			; the RAM below, the page away
	ld hl,&5010 : call by_a
	ld hl,&4100 : call by_a
	endif

	ld hl,messages
	ld iy,results
	ld de,&c000+80*2+4
	call say : call say			; the title, the first heading
	call four
	call say
	call four
	ifdef WRITES
	call say
	call four
	endif
	call say
.end	jr .end

; Four lines of results, each after its name.
four
	ld b,4
.line
	push bc
	call say
	push hl
	push de
	ld hl,-80+20 : add hl,de : ex de,hl	; the bytes on the name's line
	ld b,16
.byte
	ld a,(iy+0) : inc iy
	push af
	rrca : rrca : rrca : rrca
	call digit
	pop af
	call digit
	inc de
	djnz .byte
	pop de
	pop hl
	pop bc
	djnz .line
	ret

digit
	and 15
	add a,'0'
	cp '9'+1
	jr c,char
	add a,7
; The character A at DE, which moves on.
char
	push hl
	push bc
	push de
	sub ' '
	ld l,a : ld h,0
	add hl,hl : add hl,hl : add hl,hl
	ld bc,font : add hl,bc
	ld b,8
.row
	ld a,(hl) : inc hl
	ld (de),a
	ld a,d : add a,8 : ld d,a
	djnz .row
	pop de
	inc de
	pop bc
	pop hl
	ret

; The text at HL, ended by 0, on the line at DE; DE to the next line.
say
	push de
.next
	ld a,(hl) : inc hl
	or a
	jr z,.done
	call char
	jr .next
.done
	ex (sp),hl
	ld de,80 : add hl,de : ex de,hl
	pop hl
	ret

fill
	ld b,16
	xor a
.f	ld (hl),a : inc hl : inc a : djnz .f
	ret

	ifdef WRITES
; E0 E1... EF written from HL on, by LD (HL),A.
put
	ld b,16
	ld a,&e0
.p	ld (hl),a : inc hl : inc a : djnz .p
	ret
	endif

hide_sprites
	ld hl,&6004 : ld de,8 : ld b,16
.s	ld (hl),0 : add hl,de : djnz .s
	ret

; Four ways of reading, 16 bytes each, to IY.
reads
	ld hl,&7800 : ld de,&4000		; 1: LDI to a sprite, as BarBar
	repeat 16
	ldi
	rend
	ld hl,&4000 : ld b,16
.back	ld a,(hl) : inc hl : ld (iy+0),a : inc iy : djnz .back
	push iy : pop de			; 2: LDI to the RAM
	ld hl,&7800
	repeat 16
	ldi
	rend
	push de : pop iy
	ld hl,&7800 : call by_a			; 3: LD A,(HL)
	ld hl,&5000				; 4: the same, elsewhere
by_a
	ld b,16
.l	ld a,(hl) : ld (iy+0),a : inc hl : inc iy : djnz .l
	ret

inks	db &00,&44,&01,&4b,&10,&44		; pen 0 and border blue, pen 1 white
crtc	db 63,40,46,&8e,38,0,25,30,0,7,0,0,&30,0
unlock	db &ff,0,&ff,&77,&b3,&51,&a8,&d4,&62,&39,&9c,&46,&2b,&15,&8a,&cd,&ee
messages
	ifdef WRITES
	db "PLUSHOLES 2 - READS AND WRITES OF THE ASIC PAGE",0
	else
	db "PLUSHOLES - READS OF THE ASIC PAGE",0
	endif
	db "BOTH ROMS OFF",0
	db "LDI (7800) SPRITE",0
	db "LDI (7800) RAM",0
	db "LD A,(HL) 7800",0
	db "LD A,(HL) 5000",0
	db "LOWER ROM ON",0
	db "LDI (7800) SPRITE",0
	db "LDI (7800) RAM",0
	db "LD A,(HL) 7800",0
	db "LD A,(HL) 5000",0
	ifdef WRITES
	db "WRITES OF E0-EF, THE PAGE MAPPED, BOTH ROMS OFF",0
	db "WR 7810 RD MAPPED",0
	db "WR 7810 RAM AFTER",0
	db "WR 5010 RAM AFTER",0
	db "WR 4100 RAM AFTER",0
	endif
	db "DONE",0
	include "font.asm"
end_code
results
	ds 0
