#!/usr/bin/env python3
"""Writes a cartridge of more than 512K that tells which page it reads: `make_cartridge.py out [pages]`.

`out` is a .cpr, or an .xpr with [pages per slot] too. Every page has its number at offset &10 (low
byte first). Page 0 copies a program in the RAM, which for each s from 0 to 15:
- reads &3FFF-s in the lower ROM, then notes in &4000 on the pages it sees at &C010 with ROM numbers
  &80 and &81, then at &0010 (6 bytes);
then, back in slot 0 with ROM &80, reads &FFFE in the upper ROM and notes &C010 (at &4060), reads
&FFFE with ROM &81 after &3FFF (at &4062), and ends with &A5 at &4064.
"""
import struct
import sys

out = sys.argv[1]
pages = int(sys.argv[2]) if len(sys.argv) > 2 else 96
per_slot = int(sys.argv[3]) if len(sys.argv) > 3 else 32

PROGRAM = 0x8000
code = bytearray()
code += bytes([0x01, 0x80, 0x7F, 0xED, 0x49])        # LD BC,&7F80 : OUT (C),C   both ROMs on
code += bytes([0x11, 0x00, 0x40])                    # LD DE,&4000
code += bytes([0x21, 0xFF, 0x3F])                    # LD HL,&3FFF
loop = len(code)
code += bytes([0x7E, 0xE5])                          # LD A,(HL) : PUSH HL
def note(rom):
    """The number of the page at &C000 with ROM number `rom`, to (DE)+."""
    return bytes([0x01, rom, 0xDF, 0xED, 0x49,       # LD BC,&DF00+rom : OUT (C),C
                  0x21, 0x10, 0xC0, 0xED, 0xA0, 0xED, 0xA0])  # LD HL,&C010 : LDI : LDI
code += note(0x80) + note(0x81)
code += bytes([0x21, 0x10, 0x00, 0xED, 0xA0, 0xED, 0xA0])  # LD HL,&0010 : LDI : LDI
code += bytes([0xE1, 0x2B, 0x7D, 0xFE, 0xEF])        # POP HL : DEC HL : LD A,L : CP &EF
code += bytes([0x20, (loop - (len(code) + 2)) & 0xFF])     # JR NZ,loop
code += bytes([0x3A, 0xFF, 0x3F])                    # LD A,(&3FFF)
code += bytes([0x01, 0x80, 0xDF, 0xED, 0x49, 0x3A, 0xFE, 0xFF]) + note(0x80)
code += bytes([0x3A, 0xFF, 0x3F])
code += bytes([0x01, 0x81, 0xDF, 0xED, 0x49, 0x3A, 0xFE, 0xFF]) + note(0x80)
code += bytes([0x3E, 0xA5, 0x12, 0x18, 0xFE])        # LD A,&A5 : LD (DE),A : JR $

boot = bytes([0xF3, 0x31, 0x00, 0xC0,                # DI : LD SP,&C000
              0x18, 0x0E])                           # JR &0014
boot = boot.ljust(0x14, b"\0")
source = 0x14 + 14
boot += bytes([0x21, source, 0, 0x11, 0, PROGRAM >> 8, 0x01, len(code), 0, 0xED, 0xB0,
               0xC3, 0, PROGRAM >> 8]) + code

xpr = out.endswith(".xpr")
body = b"CXME" if xpr else b"AMS!"
if xpr:
    body += b"NBBK" + struct.pack("<I", 2) + struct.pack(">H", per_slot)
for number in range(pages):
    page = bytearray(boot if number == 0 else b"").ljust(0x4000, b"\0")
    page[0x10:0x12] = struct.pack("<H", number)
    name = b"CX" + struct.pack(">H", number) if xpr else b"cb%02d" % number
    body += name + struct.pack("<I", len(page)) + page
open(out, "wb").write(b"RIFF" + struct.pack("<I", len(body)) + body)
