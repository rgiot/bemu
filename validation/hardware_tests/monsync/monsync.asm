; How a monitor takes the line syncs that are not one a line: ten still pictures. See README.md.
; A cartridge without any firmware: make_cartridge.py builds it.
;
; Every picture is a table of 312 lines, and a line is two writes to the CRTC's R2: its first value is
; where the line's own sync starts (&2E, or &FF for none), and the second, written as that sync is
; being made, where another one starts before the next line's.
LINES	equ 312
TABLE	equ &7000
NONE	equ &ff
; Where the loop is in the frame (the interrupts always leave the program at the same place), found
; with bemu's `probe_hsync`: the NOPs that bring its writes to their C0, and the display's line it
; starts on.
WAITED	equ 18
FIRST	equ -18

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
	ld hl,LINES
	ld de,&0c45				; the row of the space, and what makes that of the joystick
	exx

; 64 usec. The writes are made at C0 = &2A or &2B, and &30 or &31.
line
	pop de
	out (c),e
	nop : nop
	out (c),d
	exx
	dec hl
	ld a,h
	or l
	exx
	jp z,frame_end
	ds 39
	jp line

; The last line of the table: 42 usec left, for the keys and the next frame.
frame_end
	ld sp,TABLE
	exx
	ld hl,LINES
	ld a,e : xor d : ld e,a
	ld b,&f6 : out (c),e
	ld b,&f4 : in a,(c)
	and &b0 : cp &b0			; space on its row, the two fires on theirs
	exx
	jp nz,pressed
	ds 9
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

; The table of the picture at IX.
fill_table
	ld hl,TABLE
	ld de,LINES
.all	ld (hl),&2e : inc hl
	ld (hl),&2e : inc hl			; (the sync is over when it is written: none more)
	dec de : ld a,d : or e : jr nz,.all
	ld l,(ix+3) : ld h,(ix+4)		; the first line that is not so, in the table
	add hl,hl : ld de,TABLE : add hl,de
	ld e,(ix+5) : ld d,(ix+6)		; how many
.some	ld a,d : or e : ret z
	ld a,(ix+1) : ld (hl),a : inc hl
	ld a,(ix+2) : ld (hl),a : inc hl
	; (the table is a frame: its end goes on at its start)
	push de
	ex de,hl
	ld hl,TABLE+LINES*2 : or a : sbc hl,de
	ex de,hl
	jr nz,.in
	ld hl,TABLE
.in	pop de
	dec de
	jr .some

; The test card: a black line every 4 bytes, the rows' numbers, what the picture is.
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

go_on	db "SPACE OR FIRE TO GO ON",0

; R3, the two values of R2, the first line of the table that has them and how many, the text
	macro PICTURE width,own,other,row,count,text
	db {width},{own},{other}
	dw {row}-FIRST			; (never more than a frame)
	dw {count}
	dw {text}
	endm
pictures
	PICTURE &86,&2e,&2e,FIRST,LINES,text1
SIZE	equ $-pictures
	PICTURE &84,&2e,&33,FIRST,LINES,text2
	PICTURE &86,&2e,&35,64,64,text3
	PICTURE &86,&2e,&01,64,64,text4
	PICTURE &86,&2e,&0b,64,64,text5
	PICTURE &86,&2e,&0c,64,64,text6
	PICTURE &86,&2e,&21,64,64,text7
	PICTURE &86,&2e,&27,64,64,text8
	PICTURE &86,NONE,NONE,64,16,text9
	PICTURE &86,NONE,NONE,64,64,text10
	db 0
text1	db "PICTURE 1 OF 10  ONE PULSE OF 4 US ON EACH LINE",0
text2	db "PICTURE 2 OF 10  TWO PULSES OF 2 US, 5 US APART, ON ALL THE LINES",0
text3	db "PICTURE 3 OF 10  A SECOND PULSE 7 US AFTER, ROWS 08 TO 15",0
text4	db "PICTURE 4 OF 10  A SECOND PULSE 19 US AFTER, ROWS 08 TO 15",0
text5	db "PICTURE 5 OF 10  A SECOND PULSE 29 US AFTER, ROWS 08 TO 15",0
text6	db "PICTURE 6 OF 10  A SECOND PULSE 30 US AFTER, ROWS 08 TO 15",0
text7	db "PICTURE 7 OF 10  A SECOND PULSE 13 US BEFORE, ROWS 08 TO 15",0
text8	db "PICTURE 8 OF 10  A SECOND PULSE 7 US BEFORE, ROWS 08 TO 15",0
text9	db "PICTURE 9 OF 10  NO PULSE ON ROWS 08 AND 09",0
text10	db "PICTURE 10 OF 10  NO PULSE ON ROWS 08 TO 15",0

	include "../plusholes/font.asm"
end_code
	assert end_code-&8000<=&4000
