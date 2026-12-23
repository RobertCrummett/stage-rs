#!/usr/bin/env python3
"""Writes the generated assets: a frame sequence, and a mark with alpha.

A video here is a directory of numbered frames (AGENTS.md §55): no codec, and
it is what a simulation writes anyway. So rather than ship somebody else's
video, this generates one -- a plane wave crossing a medium whose speed changes
across a boundary, which refracts it. Twenty-four frames, 420x236.

Run from anywhere:

    python examples/assets/generate.py

The PNG writer is twenty lines of `zlib`, which the standard library has. That
is deliberate: no dependency to install, and the script still runs in five
years.
"""

import math
import pathlib
import struct
import zlib

WIDTH, HEIGHT, FRAMES = 420, 236, 24
HERE = pathlib.Path(__file__).parent
FRAMES_DIR = HERE / "frames"


def png(path, rows, width, height, colour=2):
    """Writes 8-bit `rows` as a PNG. `colour` is 2 for RGB, 6 for RGBA."""

    def chunk(kind, body):
        return (
            struct.pack(">I", len(body))
            + kind
            + body
            + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)
        )

    # Every row gets a *different* filter, cycling 0..4. PNG allows that and
    # real encoders use it; a fixture written with filter 0 throughout leaves
    # the unfiltering code untested, which is most of what a PNG decoder is.
    bpp = 4 if colour == 6 else 3
    raw = bytearray()
    prior = bytearray(len(rows[0])) if rows else bytearray()
    for y, row in enumerate(rows):
        kind = y % 5
        raw.append(kind)
        for at, value in enumerate(row):
            left = row[at - bpp] if at >= bpp else 0
            up = prior[at]
            upleft = prior[at - bpp] if at >= bpp else 0
            if kind == 0:
                out = value
            elif kind == 1:
                out = value - left
            elif kind == 2:
                out = value - up
            elif kind == 3:
                out = value - (left + up) // 2
            else:
                guess = left + up - upleft
                da, db, dc = abs(guess - left), abs(guess - up), abs(guess - upleft)
                nearest = left if (da <= db and da <= dc) else (up if db <= dc else upleft)
                out = value - nearest
            raw.append(out & 0xFF)
        prior = row
    header = struct.pack(">IIBBBBB", width, height, 8, colour, 0, 0, 0)
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def frame(t):
    """One frame: circular wavefronts from a source, and their reflection.

    A point source near the left radiates; a horizontal interface two thirds of
    the way down reflects, which the mirror source below it accounts for. The
    two sets of rings interfere, which is the part that looks like a wavefield
    rather than like a pattern.
    """
    source = (0.18 * WIDTH, 0.34 * HEIGHT)
    interface = 0.66 * HEIGHT
    mirror = (source[0], 2.0 * interface - source[1])
    wavelength = 0.085 * WIDTH
    speed = 0.55 * WIDTH

    rows = []
    for y in range(HEIGHT):
        row = bytearray()
        for x in range(WIDTH):
            value = 0.0
            for (sx, sy), weight in ((source, 1.0), (mirror, 0.55)):
                r = math.hypot(x - sx, y - sy)
                # A ring that has not arrived yet contributes nothing, which is
                # what makes the front a front rather than a standing pattern.
                front = speed * t - r
                if front < 0.0:
                    continue
                envelope = math.exp(-front / (0.55 * WIDTH)) / (1.0 + r / (0.30 * WIDTH))
                value += weight * envelope * math.sin(2.0 * math.pi * r / wavelength)
            warm = max(0.0, value)
            cool = max(0.0, -value)
            row += bytes(
                (
                    min(255, int(18 + 240 * warm + 30 * cool)),
                    min(255, int(22 + 150 * warm + 90 * cool)),
                    min(255, int(34 + 60 * warm + 230 * cool)),
                )
            )
        rows.append(row)
    return rows


def mark():
    """A small image *with alpha*, which several decoder tests need.

    A ring on transparency: the alpha channel varies smoothly, so a test can
    tell a decoder that ignores alpha from one that reads it.
    """
    size = 96
    rows = []
    for y in range(size):
        row = bytearray()
        for x in range(size):
            dx, dy = x - size / 2 + 0.5, y - size / 2 + 0.5
            r = math.hypot(dx, dy) / (size / 2)
            # A ring: opaque at 0.7 of the radius, clear at the centre and edge.
            alpha = max(0.0, 1.0 - abs(r - 0.7) / 0.22)
            angle = (math.atan2(dy, dx) + math.pi) / (2 * math.pi)
            row += bytes(
                (
                    int(60 + 190 * angle),
                    int(150 + 80 * (1.0 - angle)),
                    int(230 - 120 * angle),
                    int(255 * alpha),
                )
            )
        rows.append(row)
    png(HERE / "mark.png", rows, size, size, colour=6)


# --- two surveys over the same ground -----------------------------------------
#
# For the matched-zoom example (AGENTS.md §19b): two grids of *different data
# types* over *the same territory*, which is the case the feature exists for.
#
# Both are computed from one set of buried bodies, so the two pictures are
# genuinely related without being the same picture -- which is what makes
# comparing them worth doing, and what makes a matched zoom show something.
# Magnetics is a dipole response and changes sign across each body; gravity is
# a monopole response and does not. A geophysicist reads that difference off
# the two pictures, and the audience can only make it if the two are on the
# same ground at the same magnification.
#
# Deliberately at *different pixel sizes*. Nothing in this system requires two
# figures on a plane to be the same size, and shipping them identical would
# leave that untested by the one example anybody reads.

SURVEY = (512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0)  # west, south, east, north

# Buried bodies: easting, northing, depth, how magnetic, how dense.
#
# Deep enough that each anomaly is a broad feature rather than a dot. A dipole
# falls off as the fifth power of distance, so shallow bodies give a picture
# that is background everywhere except a few pixels -- which looks wrong and,
# worse for an example about zooming, has nothing in it to zoom into.
BODIES = (
    (513_400.0, 4_311_900.0, 620.0, 1.00, 0.55),
    (515_100.0, 4_310_800.0, 900.0, -0.70, 0.90),
    (516_600.0, 4_312_200.0, 700.0, 0.85, 0.30),
    (514_300.0, 4_310_400.0, 480.0, 0.40, 0.20),
    (517_200.0, 4_311_100.0, 1100.0, -0.50, 0.75),
    (512_600.0, 4_310_700.0, 540.0, 0.55, 0.45),
)


def _texture(x, y, scale):
    """Fine structure, so that magnifying the picture shows something new.

    A sum of sinusoids at halving wavelengths. Not physics -- it stands in for
    the shallow geology a real survey picks up, and its point here is that the
    figure keeps rewarding a closer look, which is what the example is about.
    """
    value = 0.0
    wavelength, weight = 2400.0, 1.0
    for turn in range(6):
        angle = 0.7 + turn * 1.1
        u = (x * math.cos(angle) + y * math.sin(angle)) / wavelength
        v = (-x * math.sin(angle) + y * math.cos(angle)) / wavelength
        value += weight * math.sin(2 * math.pi * u) * math.cos(2 * math.pi * v * 1.3)
        wavelength *= 0.5
        weight *= 0.55
    return scale * value


def _fields(width, height):
    """The magnetic and gravity response of `BODIES`, on a grid."""
    west, south, east, north = SURVEY
    mag = [[0.0] * width for _ in range(height)]
    grav = [[0.0] * width for _ in range(height)]
    for j in range(height):
        # Pixel centres, and north is at the top.
        y = north + (south - north) * (j + 0.5) / height
        for i in range(width):
            x = west + (east - west) * (i + 0.5) / width
            m = g = 0.0
            for bx, by, depth, moment, density in BODIES:
                dx, dy = x - bx, y - by
                r2 = dx * dx + dy * dy + depth * depth
                r = math.sqrt(r2)
                # A vertical dipole read on a horizontal plane: positive over
                # the body, negative in a ring around it. Scaled by the depth
                # cubed so that a deep body is not simply a faint one.
                m += (
                    moment
                    * depth**4
                    * (2.0 * depth * depth - dx * dx - dy * dy)
                    / (r2 * r2 * r)
                )
                # And the vertical gravity of a buried sphere, which is
                # positive everywhere and peaks over the body. A plain 1/r
                # potential was the first try and is far too smooth: after
                # rescaling, the whole grid came out mid-range and the bodies
                # were invisible.
                g += density * depth**3 / (r2 * r)
            mag[j][i] = m
            grav[j][i] = g

    # Texture added *relative to* each field's own strength, not at an absolute
    # size. The two fields differ by orders of magnitude -- one is a fifth-power
    # falloff and the other a first -- so a fixed weight is either invisible in
    # one or the whole picture in the other. A first version used 0.16 for both
    # and neither figure had any fine structure at all.
    for grid, share in ((mag, 0.11), (grav, 0.05)):
        peak = max(abs(v) for row in grid for v in row) or 1.0
        for j in range(height):
            y = north + (south - north) * (j + 0.5) / height
            for i in range(width):
                x = west + (east - west) * (i + 0.5) / width
                grid[j][i] += _texture(x, y, share * peak)
    return mag, grav


def _symmetric(grid, clip=0.85):
    """Rescales a signed grid to 0..1 with zero at the middle.

    Clipped to a fraction of the largest excursion, because one body twice as
    strong as the rest would otherwise flatten everything else to the
    background colour -- which is what a first version of this did.
    """
    peak = max(abs(v) for row in grid for v in row) * clip or 1.0
    return [[0.5 + 0.5 * max(-1.0, min(1.0, v / peak)) for v in row] for row in grid]


def _spread(grid):
    """Rescales a grid to 0..1 by its own extremes."""
    lo = min(min(row) for row in grid)
    hi = max(max(row) for row in grid)
    span = hi - lo or 1.0
    return [[(v - lo) / span for v in row] for row in grid]


def _paint(grid, colour):
    return [bytearray(b for value in row for b in colour(value)) for row in grid]


def surveys():
    """Two figures of the same ground, at two sizes, in two colour schemes."""

    def divergent(v):
        # Blue through white to red, about the middle: the convention for a
        # field that changes sign, and unreadable if it did not.
        t = (v - 0.5) * 2.0
        if t < 0.0:
            k = min(1.0, -t)
            return (int(250 * (1 - k) + 25 * k), int(250 * (1 - k) + 65 * k), int(250 + 5 * k))
        k = min(1.0, t)
        return (int(250 + 5 * k), int(250 * (1 - k) + 45 * k), int(250 * (1 - k) + 35 * k))

    def sequential(v):
        # Dark blue through green to yellow, for a field that only increases.
        return (
            int(20 + 235 * v**1.6),
            int(15 + 215 * v**0.85),
            int(85 + 55 * (1 - v) ** 2 - 40 * v**2),
        )

    # Different sizes on purpose; the same ground either way.
    mag, _ = _fields(640, 320)
    _, grav = _fields(480, 240)
    png(HERE / "magnetics.png", _paint(_symmetric(mag), divergent), 640, 320)
    png(HERE / "gravity.png", _paint(_spread(grav), sequential), 480, 240)


# --- a DEM and the anomaly under it, on one grid -----------------------------
#
# For the blend example (`examples/16-blend.rs`), which dissolves one into the
# other. Two figures of the *same* ground at the *same* size, because that is
# what a blend needs and what nothing in the engine will do for an author: the
# layers are drawn from one origin and nothing resamples them to fit.
#
# The scientific point of the pair, and the reason the deck says it out loud:
# the topography and the anomaly are *related but not the same*. Two of the
# bodies are resistant intrusions and stand proud; the dense one under the
# middle of the survey sits beneath a basin. An audience shown the two side by
# side has to hold one in their head while looking at the other. Dissolved, the
# hills stay put and the colours change underneath them, and the
# anti-correlation is simply visible.

BLEND_SIZE = (1280, 640)

# Which bodies show at the surface, and how. Positive stands proud -- a
# resistant intrusion -- and negative is a basin over a dense body, which is the
# comparison the example is about.
RELIEF = ((0, 150.0, 700.0), (2, 130.0, 700.0), (1, -180.0, 1150.0))


def _lattice(i, j):
    """A deterministic pseudo-random value in 0..1 at an integer lattice point.

    Integer hashing rather than `random`, so the DEM is the same on every
    machine and in every Python version -- an asset regenerated into a
    *different* picture would move a committed reference image and look like a
    renderer bug.
    """
    n = (i * 374_761_393 + j * 668_265_263) & 0xFFFF_FFFF
    n = ((n ^ (n >> 13)) * 1_274_126_177) & 0xFFFF_FFFF
    return ((n ^ (n >> 16)) & 0xFFFF_FFFF) / 0xFFFF_FFFF


def _value_noise(x, y, cell):
    """Smoothly interpolated lattice noise at one scale."""
    fx, fy = x / cell, y / cell
    i, j = math.floor(fx), math.floor(fy)
    u, v = fx - i, fy - j
    # Smoothstep, so the derivative is continuous across a cell edge. With
    # linear interpolation the hillshade draws the lattice itself as a grid of
    # creases, which is exactly the artefact this whole function exists to avoid.
    u = u * u * (3.0 - 2.0 * u)
    v = v * v * (3.0 - 2.0 * v)
    a, b = _lattice(i, j), _lattice(i + 1, j)
    c, d = _lattice(i, j + 1), _lattice(i + 1, j + 1)
    return (a * (1 - u) + b * u) * (1 - v) + (c * (1 - u) + d * u) * v


def _relief(x, y):
    """Terrain-like fine structure, in metres.

    Five octaves of value noise. Deliberately *not* the survey grids'
    `_texture`, which multiplies a sine by a cosine at consistent angles: that
    is a checkerboard, which is fine as a stand-in for shallow geology under a
    colour ramp and which a hillshade turns unmistakably into woven cloth. The
    first version of this DEM used it and came out as tweed; the second used
    plane waves and came out as corduroy. Terrain needs noise that is
    two-dimensional, and interpolated lattice noise is the smallest thing that
    is.

    The finest octave is a cell of about 160 m, twenty-six pixels here. Below
    that is slope rather than landform: it does not survive being looked at, and
    a hillshade renders it as grain.
    """
    value = 0.0
    cell, weight = 2600.0, 1.0
    for _ in range(5):
        value += weight * (_value_noise(x, y, cell) - 0.5)
        cell *= 0.5
        weight *= 0.5
    return 260.0 * value


def _elevation(width, height):
    """A synthetic DEM over `SURVEY`, in metres."""
    west, south, east, north = SURVEY
    grid = [[0.0] * width for _ in range(height)]
    for j in range(height):
        y = north + (south - north) * (j + 0.5) / height
        for i in range(width):
            x = west + (east - west) * (i + 0.5) / width
            # A broad ridge running north-east, and a valley cut across it.
            u = (x - west) / (east - west)
            v = (y - south) / (north - south)
            value = 900.0 + 260.0 * math.sin(2.2 * u + 1.4 * v) + 140.0 * math.cos(1.1 * v - 0.6)
            value -= 210.0 * math.exp(-(((u - 0.55) * 3.4) ** 2) - (((v - 0.42) * 2.1) ** 2))
            # What the buried bodies do to the surface.
            for index, height_m, radius in RELIEF:
                bx, by = BODIES[index][0], BODIES[index][1]
                dx, dy = x - bx, y - by
                value += height_m * math.exp(-(dx * dx + dy * dy) / (radius * radius))
            # And the fine structure, so magnifying the DEM shows something.
            value += _relief(x, y)
            grid[j][i] = value
    return grid


def _hillshade(grid, spacing):
    """Standard hillshade: sun in the north-west, 45 degrees up."""
    height, width = len(grid), len(grid[0])
    azimuth, altitude = math.radians(315.0), math.radians(45.0)
    out = [[0.0] * width for _ in range(height)]
    for j in range(height):
        for i in range(width):
            # Clamped at the edges rather than wrapped: a wrapped gradient puts
            # a seam of false shading down two sides of the picture.
            left, right = max(i - 1, 0), min(i + 1, width - 1)
            up, down = max(j - 1, 0), min(j + 1, height - 1)
            dzdx = (grid[j][right] - grid[j][left]) / ((right - left) * spacing or spacing)
            # North is at the top, so a positive dz/dy points *south*.
            dzdy = (grid[down][i] - grid[up][i]) / ((down - up) * spacing or spacing)
            # Vertical exaggeration of 1.8: enough that the relief reads at a
            # glance, short of the point where the finest octave becomes grain.
            slope = math.atan(1.8 * math.hypot(dzdx, dzdy))
            aspect = math.atan2(dzdy, -dzdx)
            shade = math.sin(altitude) * math.cos(slope) + math.cos(altitude) * math.sin(
                slope
            ) * math.cos(azimuth - aspect)
            out[j][i] = max(0.0, min(1.0, shade))
    return out


def blending():
    """A DEM and the residual gravity beneath it: same ground, same size."""
    width, height = BLEND_SIZE
    west, south, east, north = SURVEY

    elevation = _elevation(width, height)
    shade = _hillshade(elevation, (east - west) / width)
    tint = _spread(elevation)

    def hypsometric(v):
        # Green through tan to grey: what a reader already knows a DEM to look
        # like, so the picture needs no legend to be read as topography.
        stops = ((0.0, (36, 92, 58)), (0.45, (150, 142, 84)), (0.75, (166, 130, 104)),
                 (1.0, (232, 232, 228)))
        for (a, lo), (b, hi) in zip(stops, stops[1:]):
            if v <= b or b == 1.0:
                k = 0.0 if b == a else max(0.0, min(1.0, (v - a) / (b - a)))
                return tuple(int(lo[c] + (hi[c] - lo[c]) * k) for c in range(3))
        return stops[-1][1]

    rows = []
    for j in range(height):
        row = bytearray()
        for i in range(width):
            r, g, b = hypsometric(tint[j][i])
            # Relief multiplied in, brightened so the flat ground is not dark.
            k = 0.45 + 0.75 * shade[j][i]
            row += bytes(max(0, min(255, int(c * k))) for c in (r, g, b))
        rows.append(row)
    png(HERE / "terrain.png", rows, width, height)

    # The residual gravity: the field with its own mean taken out, so it changes
    # sign and is read on a divergent ramp -- which is how a residual Bouguer
    # anomaly is shown and what makes "high" and "low" mean anything.
    _, gravity = _fields(width, height)
    mean = sum(sum(row) for row in gravity) / (width * height)
    residual = [[v - mean for v in row] for row in gravity]

    def divergent(v):
        # Blue (low, light rock) through white to red (high, dense rock).
        t = (v - 0.5) * 2.0
        if t < 0.0:
            k = min(1.0, -t)
            return (int(246 * (1 - k) + 30 * k), int(246 * (1 - k) + 74 * k), int(246 - 6 * k))
        k = min(1.0, t)
        return (int(246 + 9 * k), int(246 * (1 - k) + 40 * k), int(246 * (1 - k) + 38 * k))

    png(HERE / "bouguer.png", _paint(_symmetric(residual, 0.9), divergent), width, height)


def main():
    FRAMES_DIR.mkdir(exist_ok=True)
    for i in range(FRAMES):
        png(FRAMES_DIR / f"frame-{i:03d}.png", frame(i / FRAMES), WIDTH, HEIGHT)
    mark()
    surveys()
    blending()
    print(f"wrote {FRAMES} frames, mark.png and four grids to {HERE}")


if __name__ == "__main__":
    main()
