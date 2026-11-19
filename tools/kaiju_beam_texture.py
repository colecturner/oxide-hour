#!/usr/bin/env python3
# Not in retail: paints crates/logic/assets/kaiju/IDTectBeam.tga, the
# Tectonyx breath beam's texture (an original asset, built in).
#   tools/kaiju_beam_texture.py crates/logic/assets/kaiju/IDTectBeam.tga
"""Paint IDTectBeam.tga: 64 across the beam by 256 along it, 32-bit, top-down.
A bright core with a gaussian falloff to nothing at the edges, and faint
wavy streaks along the length that tile (period 256)."""
import math, struct, sys
W, H = 64, 256
px = bytearray()
for y in range(H):
    for x in range(W):
        u = (x + 0.5) / W * 2 - 1          # -1..1 across
        t = y / H * 2 * math.pi           # one period along
        # The streaks wander across the beam as it scrolls.
        wob = 0.08 * math.sin(t * 2 + u * 3) + 0.05 * math.sin(t * 5 - u * 7)
        g = math.exp(-((u + wob * 0.5) ** 2) / (2 * 0.32 ** 2))
        edge = max(0.0, 1 - abs(u)) ** 0.5    # exactly 0 at the edges
        streak = 0.85 + 0.15 * math.sin(t * 3 + u * 11 + math.sin(t * 2) * 2)
        core = math.exp(-(u ** 2) / (2 * 0.1 ** 2))
        v = min(1.0, (g * streak * 0.8 + core * 0.35) * edge)
        c = int(round(v * 255))
        px += bytes((c, c, c, c))           # BGRA, white with matching alpha
head = struct.pack('<BBBHHBHHHHBB', 0, 0, 2, 0, 0, 0, 0, 0, W, H, 32, 0x28)
open(sys.argv[1], 'wb').write(head + px)
