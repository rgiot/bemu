; INTINST - after which instruction of a run is the interrupt taken? (Shaker DI A, ACCC 27.7.2)
;
; Shaker DI A sees the real CRTC 0 in its "HSYNC OFF on 0/16 MHz" column (SET n,(IX+n'): #40,
; CP (IX+n): C2/C2), bemu in the "1-2/16 MHz" one (#44, C5/C5): whether an interrupt is taken at the
; end of an instruction or after the next depends on where, within the instruction's last us, the
; HSYNC ends (ACCC 27.7.2). CLAUDESTRAD's INTPOS covers LD A,(nn), EX (SP),HL and NOP; this test adds
; the instructions of DI A and others.
;
; The last six rows are for bemu's Z80, which lets an instruction that ends on a memory write look
; at /INT one T-state more (CLAUDESTRAD's INTPOS3 on a real CRTC 1: LD (HL),A takes an interrupt
; INC HL misses, both 2 us long). Only LD (HL),A was photographed: the rows tell whether the other
; stores do the same, the indexed ones too, each next to a load of the same length.
;
; For each instruction: synchronise on an interrupt (VSYNC, then two HALTs), wait so that the next
; interrupt, 52 lines later, falls in the middle of a run of copies of the instruction, shifted by
; 0 to 7 us (8 columns). The interrupt handler reads where it was taken: the number of copies run
; before it, in hex. Each row is measured twice: "!" at its end when the second pass differs.
; Build: basm intinst.asm (writes INTINST.BIN on intinst.dsk)   Run: RUN"INTINST"

TXT_OUTPUT equ #bb5a
KM_WAIT_CHAR equ #bb06
TURNS equ 455                   ; delay loop turns (7 us): the interrupt about half way in the runs
scratch equ #7000               ; the bytes the instructions read and write

        org #4000
start:
        di
        push ix : push iy
        ld hl,(#38) : ld (save38),hl
        ld a,(#3a) : ld (save3a),a
        ld a,#c3 : ld (#38),a
        ld hl,isr_sync : ld (#39),hl
        im 1

        ld iy,tests
        ld hl,results
t_loop:
        ld a,(iy+0) : or (iy+1) : jr z,t_done
        ld b,2
t_pass:
        push bc
        ld c,0
p_loop:
        push hl : push bc
        ld a,c
        call measure
        pop bc : pop hl
        ld (hl),e : inc hl
        inc c
        ld a,c : cp 8 : jr nz,p_loop
        pop bc
        djnz t_pass
        ld de,8 : add iy,de
        jr t_loop
t_done:
        ld hl,(save38) : ld (#38),hl
        ld a,(save3a) : ld (#3a),a
        ei

        ld hl,title : call print_str
        ld iy,tests
        ld ix,results
r_loop:
        ld a,(iy+0) : or (iy+1) : jr z,r_done
        ld l,(iy+6) : ld h,(iy+7) : call print_str
        ld b,8
r_col:
        ld a,' ' : call TXT_OUTPUT
        ld a,(ix+0) : call print_hex
        inc ix
        djnz r_col
        ; the second pass, compared with the first
        ld b,8 : ld c,0
r_cmp:
        ld a,(ix-8) : cp (ix+0) : jr z,r_same
        inc c
r_same:
        inc ix
        djnz r_cmp
        ld a,c : or a : jr z,r_eol
        ld a,'!' : call TXT_OUTPUT
r_eol:
        ld a,13 : call TXT_OUTPUT : ld a,10 : call TXT_OUTPUT
        ld de,8 : add iy,de
        jr r_loop
r_done:
        ld hl,txt_end : call print_str
        call KM_WAIT_CHAR
        pop iy : pop ix
        ret

; one measure: A = shift (0..7 us), IY = the test. Out: E = copies run before the interrupt (#FF: none)
measure:
        ld c,a
        ld hl,slide_end : ld b,0 : or a : sbc hl,bc : ld (slide_jp+1),hl
        ld l,(iy+0) : ld h,(iy+1) : ld (block_jp+1),hl
        ld l,(iy+4) : ld h,(iy+5) : ld (delay+1),hl
        ld hl,isr_sync : ld (#39),hl
        push hl                         ; (a word for EX (SP),HL to play with)
        ld (m_sp+1),sp                  ; (PUSH HL's run moves the stack)
        ld b,#f5
m_out:  in a,(c) : rra : jr c,m_out
m_in:   in a,(c) : rra : jr nc,m_in
        ei
        halt
        halt
        ; from here on, every us is counted (LEAD)
        ld hl,isr_measure : ld (#39),hl
delay:  ld de,0
d_loop: dec de : ld a,d : or e : jr nz,d_loop   ; 7 us a turn
        ld hl,scratch : ld de,scratch+#100 : ld bc,#f5ff : ld ix,scratch
slide_jp:
        jp 0
        nop : nop : nop : nop : nop : nop : nop
slide_end:
block_jp:
        jp 0

; after the run of copies, no interrupt
no_int:
        di
        ld hl,0
        jr m_end
isr_measure:
        pop hl                          ; where it was taken
m_end:
m_sp:   ld sp,0
        pop de                          ; (the word)
        ld e,(iy+0) : ld d,(iy+1)
        or a : sbc hl,de
        ld c,(iy+2)                     ; the bytes of one copy
        ld e,#ff
        ret c                           ; (no interrupt)
        ld e,0
m_div:  ld a,l : or h : ret z
        ld b,0 : or a : sbc hl,bc
        jr c,m_odd
        inc e
        jr m_div
m_odd:  ld e,#fe                        ; (not on a copy: should not happen)
        ret

isr_sync:
        ei
        ret

print_hex:
        push af
        rrca : rrca : rrca : rrca
        call print_nibble
        pop af
print_nibble:
        and #0f : add a,'0' : cp '9'+1 : jr c,pn_ok
        add a,'A'-'9'-1
pn_ok:  jp TXT_OUTPUT

print_str:
        ld a,(hl) : or a : ret z
        call TXT_OUTPUT
        inc hl
        jr print_str

; the tests: run, bytes a copy, us a copy, delay turns, name
tests:
        dw b_nop : db 1, 1 : dw TURNS : dw n_nop
        dw b_lda : db 3, 4 : dw TURNS : dw n_lda
        dw b_exsp : db 1, 6 : dw TURNS : dw n_exsp
        dw b_set : db 4, 7 : dw TURNS : dw n_set
        dw b_bit : db 4, 6 : dw TURNS : dw n_bit
        dw b_cp : db 3, 5 : dw TURNS : dw n_cp
        dw b_ldixn : db 4, 6 : dw TURNS : dw n_ldixn
        dw b_decde : db 1, 2 : dw TURNS : dw n_decde
        dw b_addhl : db 1, 3 : dw TURNS : dw n_addhl
        dw b_inchl : db 1, 3 : dw TURNS : dw n_inchl
        dw b_rlchl : db 2, 4 : dw TURNS : dw n_rlchl
        dw b_ldi : db 2, 5 : dw TURNS : dw n_ldi
        dw b_inac : db 2, 4 : dw TURNS : dw n_inac
        dw b_ldhl : db 3, 5 : dw TURNS : dw n_ldhl
        dw b_djnz : db 2, 4 : dw TURNS : dw n_djnz
        dw b_ldhla : db 1, 2 : dw TURNS : dw n_ldhla
        dw b_ldixa : db 3, 5 : dw TURNS : dw n_ldixa
        dw b_ldaix : db 3, 5 : dw TURNS : dw n_ldaix
        dw b_ldnna : db 3, 4 : dw TURNS : dw n_ldnna
        dw b_push : db 1, 4 : dw TURNS : dw n_push
        dw b_rld : db 2, 5 : dw TURNS : dw n_rld
        dw 0

n_nop:   db "NOP         ",0
n_lda:   db "LD A,(nn)   ",0
n_exsp:  db "EX (SP),HL  ",0
n_set:   db "SET 0,(IX+0)",0
n_bit:   db "BIT 0,(IX+0)",0
n_cp:    db "CP (IX+0)   ",0
n_ldixn: db "LD (IX+0),n ",0
n_decde: db "DEC DE      ",0
n_addhl: db "ADD HL,DE   ",0
n_inchl: db "INC (HL)    ",0
n_rlchl: db "RLC (HL)    ",0
n_ldi:   db "LDI         ",0
n_inac:  db "IN A,(C)    ",0
n_ldhl:  db "LD HL,(nn)  ",0
n_djnz:  db "DJNZ next   ",0
n_ldhla: db "LD (HL),A   ",0
n_ldixa: db "LD (IX+0),A ",0
n_ldaix: db "LD A,(IX+0) ",0
n_ldnna: db "LD (nn),A   ",0
n_push:  db "PUSH HL     ",0
n_rld:   db "RLD         ",0

; (the screen is cleared: 21 rows and the three other lines fill it)
title:   db 12,"INTINST: copies run before the interrupt",13,10
         db "shift (us)    0  1  2  3  4  5  6  7",13,10,0
txt_end: db "! = pass 2 differs. Any key.",13,10,0

save38:  dw 0
save3a:  db 0

; the runs: about 210 us of copies each, then no_int
        align 256
b_nop:   repeat 210 : nop : rend : jp no_int
        align 256
b_lda:   repeat 52 : ld a,(scratch) : rend : jp no_int
        align 256
b_exsp:  repeat 35 : ex (sp),hl : rend : jp no_int
        align 256
b_set:   repeat 30 : set 0,(ix+0) : rend : jp no_int
        align 256
b_bit:   repeat 35 : bit 0,(ix+0) : rend : jp no_int
        align 256
b_cp:    repeat 42 : cp (ix+0) : rend : jp no_int
        align 256
b_ldixn: repeat 35 : ld (ix+0),#55 : rend : jp no_int
        align 256
b_decde: repeat 105 : dec de : rend : jp no_int
        align 256
b_addhl: repeat 70 : add hl,de : rend : jp no_int
        align 256
b_inchl: repeat 70 : inc (hl) : rend : jp no_int
        align 256
b_rlchl: repeat 52 : rlc (hl) : rend : jp no_int
        align 256
b_ldi:   repeat 42 : ldi : rend : jp no_int
        align 256
b_inac:  repeat 52 : in a,(c) : rend : jp no_int
        align 256
b_ldhl:  repeat 42 : ld hl,(scratch) : rend : jp no_int
        align 256
b_djnz:  repeat 52 : djnz $+2 : rend : jp no_int
        align 256
b_ldhla: repeat 105 : ld (hl),a : rend : jp no_int
        align 256
b_ldixa: repeat 42 : ld (ix+0),a : rend : jp no_int
        align 256
b_ldaix: repeat 42 : ld a,(ix+0) : rend : jp no_int
        align 256
b_ldnna: repeat 52 : ld (scratch+1),a : rend : jp no_int
        align 256
; (52 words under the stack, which `m_sp` puts back)
b_push:  repeat 52 : push hl : rend : jp no_int
        align 256
b_rld:   repeat 42 : rld : rend : jp no_int

results: defs 21*16
prog_end:
        assert prog_end < scratch
        save "INTINST.BIN", start, prog_end-start, AMSDOS, "intinst.dsk"
        ; (and beside the disc, for tests/intinst_probe.rs)
        save "INTINST.BIN", start, prog_end-start, AMSDOS
