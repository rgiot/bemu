; What a monitor locks on when a line has several sync pulses: seven still pictures. See README.md.
; A cartridge without any firmware: make_cartridge.py builds it.
;
; R2 is written every 8 usec, eight times a line, always at the same C0: each value is where the next
; pulse starts. A line of the table is these eight values, from just after a line's own sync to the
; next one's, then the address of what comes after it.
LINES	equ 311				; and the one of frame_end, always an ordinary one
TABLE	equ &6000
OWN	equ &2e
; Where the loop is in the frame (the interrupts always leave the program at the same place), found
; with bemu's `probe_hsync`: the NOPs that bring its writes to their C0 (1 modulo 8), and the display's
; line whose start the table's first line has.
WAITED	equ 20
FIRST	equ -17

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
	ld hl,&c9fb : ld (&38),hl		; EI : RET
	im 1
	; the PSG's register 14, to be read through the port A
	ld bc,&f782 : out (c),c
	ld bc,&f40e : out (c),c
	ld bc,&f6c0 : out (c),c
	ld bc,&f600 : out (c),c
	ld bc,&f792 : out (c),c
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

from_the_first
	ld ix,pictures
picture
	call draw
	call fill_table

	; a frame later (R3 is the picture's), at a place that is always the same
	ld bc,&bc03 : out (c),c
	ld b,&bd : ld a,(ix+0) : out (c),a
	ld bc,&bc02 : out (c),c
	ei
	ld e,3
.frame	ld b,&f5
.high	in a,(c) : rra : jr c,.high
.low	in a,(c) : rra : jr nc,.low
	dec e : jr nz,.frame
	halt : halt
	di
	ld (stack+1),sp
	ds WAITED
	ld sp,TABLE
	ld bc,&bd00
	exx
	ld de,&0c45				; the row of the space, and what makes that of the joystick
	exx
	ld d,OWN

; 64 usec, a write every 8.
line
	repeat 3
	out (c),d
	nop
	pop de
	out (c),e
	ds 4
	rend
	out (c),d
	nop
	pop de
	out (c),e
	pop hl
	jp (hl)

; The frame's last line, R2 as it is: the keys, and the next frame.
frame_end
	ld sp,TABLE
	exx
	ld a,e : xor d : ld e,a
	ld b,&f6 : out (c),e
	ld b,&f4 : in a,(c)
	and &b0 : cp &b0			; space on its row, the two fires on theirs
	exx
	jp nz,pressed
	ld d,OWN
	ds 32
	jp line

pressed
stack	ld sp,0
	ld bc,&bd2e : out (c),c
	ld bc,&bc03 : out (c),c
	ld bc,&bd86 : out (c),c
	; until it is released
.held	ld de,4000
.wait	ld bc,&f645 : call .row : jr nz,.held
	ld bc,&f649 : call .row : jr nz,.held
	dec de : ld a,d : or e : jr nz,.wait
	ld de,SIZE : add ix,de
	ld a,(ix+0) : or a
	jp nz,picture
	jp from_the_first
.row	out (c),c
	ld b,&f4 : in a,(c)
	and &b0 : cp &b0
	ret

; The table of the picture at IX: LINES ordinary lines, then some of them with its pulses.
fill_table
	ld de,TABLE
	ld bc,LINES
.all	push bc
	ld hl,ordinary
	ld bc,10 : ldir
	pop bc
	dec bc : ld a,b : or c : jr nz,.all
	ex de,hl
	ld bc,frame_end
	dec hl : ld (hl),b
	dec hl : ld (hl),c
	ld e,(ix+3) : ld d,(ix+4)		; where the first of its lines is
	ld c,(ix+5) : ld b,(ix+6)		; how many
.some	ld a,b : or c : ret z
	push bc
	ld l,(ix+1) : ld h,(ix+2)
	ld bc,8 : ldir
	inc de : inc de
	pop bc
	dec bc
	jr .some

; The test card: a black line every 4 bytes, the rows' numbers, the columns' letters (the picture may
; slide by many of them), what the picture is.
draw
	ld hl,&c000 : ld de,&c001 : ld bc,&3fff : ld (hl),0 : ldir
	ld hl,&c000
	ld c,8
.block	push hl
	ld b,25
.text	push bc
	ld b,20
.bar	ld (hl),&c0
	ld de,4 : add hl,de
	djnz .bar
	dec hl : ld (hl),3 : inc hl		; (the right edge)
	pop bc
	djnz .text
	pop hl
	ld de,&800 : add hl,de
	dec c : jr nz,.block
	; the rows' numbers, three times
	ld hl,&c000+80*3+1
	ld c,3
.number	push hl
	push hl : pop de : call two
	pop hl : push hl
	ld de,36 : add hl,de : ex de,hl : call two
	pop hl : push hl
	ld de,76 : add hl,de : ex de,hl : call two
	pop hl
	ld de,80 : add hl,de
	inc c : ld a,c : cp 25 : jr nz,.number
	; the columns' letters, on one row of two
	ld de,&c000+80*3+3
	ld c,11
.letters
	ld hl,columns
.letter	ld a,(hl) : inc hl
	call char
	inc de : inc de : inc de
	ld a,(hl) : or a : jr nz,.letter
	ld hl,84 : add hl,de : ex de,hl
	dec c : jr nz,.letters
	; the two lines of text, on a clean ground
	ld l,(ix+7) : ld h,(ix+8)
	ld de,&c000+1 : call say
	ld hl,go_on
	ld de,&c000+80+1 : call say
	ret

; C, two digits, at DE
two
	ld a,c : ld b,'0'-1
.ten	inc b : sub 10 : jr nc,.ten
	add a,10+'0'
	push af
	ld a,b : call char
	pop af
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

; The text at HL, ended by 0, at DE.
say
	ld a,(hl) : inc hl
	or a
	ret z
	call char
	jr say

inks
	db &00,&4b				; bright white
	db &01,&54				; black
	db &10,&57				; the border, a sky blue: the glass is seen to its edge
crtc
	db 63,40,&2e,&86,38,0,25,30,0,7,0,0,&30,0

columns	db "ABCDEFGHILMNOPRSTUW",0			; (the font has no J, K nor Q)
go_on	db "SPACE OR FIRE TO GO ON",0

; The eight writes are made at C0 = &31, &39, 1, 9, &11, &19, &21 and &29.
ordinary db OWN,OWN,OWN,OWN,OWN,OWN,OWN,OWN
	dw line
both	db &0b,&0b,&0b,&0b,&16,OWN,OWN,OWN	; 29 and 40 usec after the line's own
first	db &0b,&0b,&0b,&0b,OWN,OWN,OWN,OWN
second	db &16,&16,&16,&16,&16,OWN,OWN,OWN
eight	db &36,&3e,&06,&0e,&16,&1e,&26,OWN	; every 8 usec

; R3, the eight writes, the first line of the display that has them and how many, the text
	macro PICTURE width,writes,row,count,text
	db {width}
	dw {writes}
	dw TABLE+({row}-FIRST)*10
	dw {count}
	dw {text}
	endm
pictures
	PICTURE &8a,ordinary,40,88,text1
SIZE	equ $-pictures
	PICTURE &8a,both,40,88,text2
	PICTURE &8a,second,40,88,text3
	PICTURE &8a,first,40,88,text4
	PICTURE &8a,both,40,24,text5
	PICTURE &8a,both,FIRST,LINES,text6
	PICTURE &86,eight,40,64,text7
	db 0
text1	db "PICTURE 1 OF 7  ONE PULSE A LINE, THE REFERENCE",0
text2	db "PICTURE 2 OF 7  THREE PULSES A LINE, ROWS 05 TO 15 (TEST AT F)",0
text3	db "PICTURE 3 OF 7  A SECOND PULSE 24 US BEFORE, ROWS 05 TO 15",0
text4	db "PICTURE 4 OF 7  A SECOND PULSE 29 US AFTER, ROWS 05 TO 15",0
text5	db "PICTURE 5 OF 7  THREE PULSES A LINE, ROWS 05 TO 07",0
text6	db "PICTURE 6 OF 7  THREE PULSES A LINE, ALL THE LINES",0
text7	db "PICTURE 7 OF 7  EIGHT PULSES A LINE, ROWS 05 TO 12 (TEST D4)",0

	include "../plusholes/font.asm"
end_code
	assert end_code-&8000<=&4000
