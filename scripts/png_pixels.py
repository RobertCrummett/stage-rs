#!/usr/bin/env python3
"""Sample pixels from a PNG.

A deliberately minimal decoder used only by oracle probe scripts, so that
verifying our renderer never depends on our own (possibly wrong) PNG decoder.
It handles 8-bit greyscale, RGB, palette-free RGBA and the five standard
filters, which is everything Typst emits.

Usage:
    png_pixels.py FILE X,Y [X,Y ...]
    png_pixels.py FILE --grid N      # sample N evenly spaced columns at mid-height
"""

import struct
import sys
import zlib

CHANNELS = {0: 1, 2: 3, 4: 2, 6: 4}


def decode(path):
    """Returns (width, height, channels, rows) with rows as bytes objects."""
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"{path}: not a PNG")

    pos, idat = 8, b""
    width = height = depth = colortype = 0
    while pos < len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            width, height, depth, colortype = struct.unpack(">IIBB", body[:10])
        elif kind == b"IDAT":
            idat += body
        pos += 12 + length

    if depth != 8:
        raise SystemExit(f"{path}: only 8-bit depth supported, got {depth}")
    if colortype not in CHANNELS:
        raise SystemExit(f"{path}: unsupported colour type {colortype}")

    channels = CHANNELS[colortype]
    stride = width * channels
    raw = zlib.decompress(idat)

    rows, prev, p = [], bytearray(stride), 0
    for _ in range(height):
        ftype = raw[p]
        p += 1
        line = bytearray(raw[p : p + stride])
        p += stride
        for i in range(stride):
            a = line[i - channels] if i >= channels else 0
            b = prev[i]
            c = prev[i - channels] if i >= channels else 0
            if ftype == 1:
                line[i] = (line[i] + a) & 255
            elif ftype == 2:
                line[i] = (line[i] + b) & 255
            elif ftype == 3:
                line[i] = (line[i] + (a + b) // 2) & 255
            elif ftype == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                pred = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pred) & 255
        rows.append(bytes(line))
        prev = line

    return width, height, channels, rows


def main():
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)

    path = sys.argv[1]
    width, height, channels, rows = decode(path)
    print(f"{path}: {width}x{height}, {channels} channels")

    if sys.argv[2] == "--grid":
        count = int(sys.argv[3])
        y = height // 2
        coords = [(int((i + 0.5) * width / count), y) for i in range(count)]
    else:
        coords = [tuple(int(v) for v in arg.split(",")) for arg in sys.argv[2:]]

    for x, y in coords:
        px = rows[y][x * channels : (x + 1) * channels]
        print(f"  ({x:5d},{y:5d}) -> {tuple(px)}")


if __name__ == "__main__":
    main()
