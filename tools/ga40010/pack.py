#!/usr/bin/env python3
"""Packs the pins the testbench wrote (pins.txt) into a fixture of bemu-chips' tests.

    pack.py pins.txt crates/bemu-chips/fixtures/ga40010/crtc1.bin.gz

One record of 5 bytes per 16 MHz period: the data pins, then 30 bits, most significant first:
/M1 /IORQ /RD /MREQ A15 A14, HSYNC VSYNC DISPEN, PHI CCLK READY /CPU /RAS /CAS /CASAD /MWE /244E,
/SYNC /INT, red green blue (two bits each: 0, 1 for a pin that is not driven, 2), /ROMEN /RAMRD,
the mode shown (two bits). Each record is XORed with the one 16 periods before (the sequencer
makes them alike), the file holds the first bytes of all the records, then the second ones and
so on, and gzip does the rest.
"""
import gzip, sys

records = []
for line in open(sys.argv[1]):
    if line.startswith('#'):
        continue
    f = line.split()
    # f: cpu, d, crtc, hcc, line, strobes, sync+int, rgb, roms, mode
    bits = (f[0] + f[2] + f[5] + f[6] + ''.join(format(int(c), '02b') for c in f[7]) + f[8]
            + format(int(f[9]), '02b'))
    assert len(bits) == 30
    records.append(bytes([int(f[1], 16)]) + int(bits, 2).to_bytes(4, 'big'))
delta = [bytes(a ^ b for a, b in zip(r, records[i - 16] if i >= 16 else bytes(5)))
         for i, r in enumerate(records)]
planes = b''.join(bytes(r[k] for r in delta) for k in range(5))
with open(sys.argv[2], 'wb') as out:
    out.write(gzip.compress(planes, 9, mtime=0))
print(len(records), 'periods')
