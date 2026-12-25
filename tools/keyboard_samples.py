#!/usr/bin/env python3
"""Cuts the strokes of a CPC's keyboard out of a recording, for Audio > Keyboard:

    ffmpeg -i Clavier.m4a -ac 1 -ar 44100 -c:a pcm_s16le Clavier.wav
    tools/keyboard_samples.py Clavier.wav crates/bemu-commands/src/keyboard.raw

The recording was made for bemu on 25 December 2026, 35 seconds: rows of keys pressed one after the other, then
typing. The times below are seconds into it: a key going down, then the same key coming up.

keyboard.raw has the sounds one after the other, little-endian: a byte for the kind (0 a key going down, 1 the
same coming up, 2 and 3 RETURN's), a byte for the take, two bytes 0, four bytes for the number of samples, then
they, 16 bits, mono, 44100 a second.
"""
import struct
import sys
import wave

import numpy as np

RATE = 44100
KEYS = [(1.782, 1.930), (2.316, 2.448), (2.569, 2.705), (2.849, 2.980), (3.411, 3.529), (3.946, 4.069),
        (7.026, 7.154), (7.272, 7.389), (8.590, 8.735), (8.849, 8.987), (9.124, 9.263), (10.547, 10.692)]
# louder and brighter, with a rattle as it comes up
RETURN = [(11.742, 11.861), (12.036, 12.111), (19.508, 19.620), (19.916, 20.040), (28.474, 28.576)]
BEFORE = 0.004      # kept before the onset
LONGEST = 0.11
FADE = 0.03         # at the end
LEVEL = 0.05        # of a stroke going down (RMS of its first 60 ms), three quarters of the way there
LOW = 120           # Hz: under it, the table


def high_pass(sound):
    spectrum = np.fft.rfft(sound)
    f = np.fft.rfftfreq(len(sound), 1 / RATE)
    return np.fft.irfft(spectrum * np.clip((f - LOW / 2) / (LOW / 2), 0, 1), len(sound))


def take(sound, start, end):
    first = int((start - BEFORE) * RATE)
    cut = sound[first:min(int((end - BEFORE) * RATE), first + int(LONGEST * RATE))].copy()
    n, m = int(BEFORE * RATE), int(FADE * RATE)
    cut[:n] *= np.linspace(0, 1, n)
    cut[-m:] *= np.linspace(1, 0, m) ** 2
    return cut


def main():
    with wave.open(sys.argv[1]) as file:
        assert (file.getnchannels(), file.getframerate(), file.getsampwidth()) == (1, RATE, 2)
        sound = np.frombuffer(file.readframes(file.getnframes()), "<i2") / 32768
    sound = high_pass(sound)
    with open(sys.argv[2], "wb") as out:
        for kind, strokes in ((0, KEYS), (2, RETURN)):
            for number, (down, up) in enumerate(strokes):
                pressed, released = take(sound, down, up), take(sound, up, up + LONGEST + BEFORE)
                level = np.sqrt(np.mean(pressed[:int(0.06 * RATE)] ** 2))
                gain = (LEVEL * (1.3 if kind else 1) / level) ** 0.75
                gain = min(gain, 0.6 / max(abs(pressed).max(), abs(released).max()))
                for which, cut in enumerate((pressed, released)):
                    out.write(struct.pack("<BBHI", kind + which, number, 0, len(cut)))
                    out.write((cut * gain * 32767).astype("<i2").tobytes())


main()
