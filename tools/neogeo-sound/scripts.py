"""Writes the scripts for tools/compare-neogeo-sound.sh: register writes
picked at random, with a fixed seed, for one part of the chip at a time and
for all at once. harness.cpp's first lines say what a script holds.
Usage: scripts.py FOLDER"""
import random
import struct
import sys

VOICES = [(0, 1), (0, 2), (2, 1), (2, 2)]


class Script(bytearray):
    def set(self, port, reg, value):
        self.extend((1, port, reg, 1, port + 1, value & 0xFF))

    def wait(self, most):
        self.append(0)
        self.extend(struct.pack("<I", r.randint(0, most)))
        if r.random() < 0.3:
            self.extend((2, 0, 2, 2, 3))

    def operator(self, port, base, shapes):
        self.set(port, 0x30 + base, r.randrange(256))
        self.set(port, 0x40 + base, r.choice([0, r.randrange(50), r.randrange(256)]))
        self.set(port, 0x50 + base, r.choice([31, r.randrange(256)]) | r.randrange(4) << 6)
        self.set(port, 0x60 + base, r.randrange(256))
        self.set(port, 0x70 + base, r.randrange(256))
        self.set(port, 0x80 + base, r.randrange(256))
        self.set(port, 0x90 + base, r.randrange(16) if shapes else 0)

    def voice(self, shapes):
        port, at = r.choice(VOICES)
        for operator in (0, 4, 8, 12):
            self.operator(port, at + operator, shapes)
        self.pitch(port, at)
        self.set(port, 0xB0 + at, r.randrange(64))
        self.set(port, 0xB4 + at, r.choice([0xC0, r.randrange(256)]) | r.choice([0, 0x80, 0x40]))
        self.key()

    def pitch(self, port, at):
        self.set(port, 0xA4 + at, r.randrange(64))
        self.set(port, 0xA0 + at, r.randrange(256))

    def key(self):
        self.set(0, 0x28, r.choice([0, 0xF0, 0xF0, r.randrange(256)]) | r.choice([1, 2, 5, 6]))


def fm(s, shapes=False):
    what = r.random()
    if what < 0.4:
        s.voice(shapes)
    elif what < 0.6:
        s.pitch(*r.choice(VOICES))
    elif what < 0.7 and shapes:
        port, at = r.choice(VOICES)
        s.set(port, 0x90 + at + r.randrange(4) * 4, r.randrange(16))
    else:
        s.key()


def shapes(s):
    fm(s, True)


def slow(s):
    fm(s)
    if r.random() < 0.3:
        s.set(0, 0x22, r.randrange(16))


def timers(s):
    fm(s)
    s.set(0, r.choice([0x24, 0x25, 0x26]), r.choice([255, 255, r.randrange(256)]))
    s.set(0, 0xA8 + r.randrange(8), r.randrange(256))
    if r.random() < 0.5:
        s.set(0, 0x27, r.randrange(256))


def drums(s):
    port, at = 2, r.randrange(6)
    start = r.randrange(0x440)
    end = start + r.choice([0, 1, 3, r.randrange(20), -1])
    s.set(port, 0x10 + at, start)
    s.set(port, 0x18 + at, start >> 8)
    s.set(port, 0x20 + at, end)
    s.set(port, 0x28 + at, end >> 8)
    s.set(port, 8 + at, r.choice([0xDF, r.randrange(256)]))
    s.set(port, 1, r.choice([0x3F, 0x3F, r.randrange(256)]))
    s.set(port, 0, r.choice([1 << at, 1 << at, 0x3F, r.randrange(256)]))
    if r.random() < 0.3:
        s.set(0, 0x1C, r.randrange(256))


def melody(s):
    start = r.randrange(0x840)
    end = start + r.choice([0, 1, 3, r.randrange(20), -1])
    for reg, value in ((0x12, start), (0x13, start >> 8), (0x14, end), (0x15, end >> 8)):
        s.set(0, reg, value)
    speed = r.choice([0xFFFF, r.randrange(65536), r.randrange(65536), r.randrange(4096)])
    s.set(0, 0x19, speed)
    s.set(0, 0x1A, speed >> 8)
    s.set(0, 0x1B, r.choice([255, r.randrange(256)]))
    s.set(0, 0x11, r.choice([0xC0, r.randrange(256)]))
    s.set(0, 0x10, r.choice([0x80, 0x80, 0x90, 1, r.randrange(256)]))
    if r.random() < 0.3:
        s.set(0, 0x1C, r.randrange(256))


def squares(s):
    s.set(0, r.randrange(14), r.choice([r.randrange(256), r.randrange(16)]))
    if r.random() < 0.5:
        s.extend((1, 0, r.randrange(18), 2, 1))


def anything(s):
    r.choice([fm, shapes, slow, timers, drums, melody, squares])(s)
    port = r.choice([0, 2])
    # Not the chip's own copies of a pitch's halves, nor its test bits.
    reg = r.choice([v for v in range(256) if v & 0xF8 != 0xB8 and (port or v != 0x21)])
    s.set(port, reg, r.randrange(256))
    if r.random() < 0.05:
        s.set(0, 0x21, r.choice([0, 8]))
    if r.random() < 0.01:
        s.append(4)
    if r.random() < 0.05:
        s.extend((1, 0, 255, 2, 1, 1, 2, r.randrange(256), 1, 1, r.randrange(256)))


for part in (fm, shapes, slow, timers, drums, melody, squares, anything):
    for number in range(3):
        r = random.Random(f"{part.__name__}{number}")
        script = Script()
        for _ in range(1500):
            part(script)
            script.wait([40, 800, 4000][number])
        with open(f"{sys.argv[1]}/{part.__name__}-{number}.bin", "wb") as f:
            f.write(script)
