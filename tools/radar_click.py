#!/usr/bin/env python3
"""radar_click.py <map width> <map height> <world x> <world y> [screen WxH]

The client pixel of a left click on the radar that has retail's tactical
view look at the radar cell holding a world point, and the point it looks
at, for tools/retail_screenshots.sh's LOOK and the port's
`watch3d --retail-view --at X,Y`. Prints "PX,PY X,Y".

The map size is the extent watch3d prints ("map extent: W x H"). The
radar window is ControlBar.wnd's LeftHUD (7,443)-(174,595) at 800x600,
scaled as parseScreenRect scales it; Radar::localPixelToRadar maps a
pixel in it to a cell through findDrawPositions' fitted area, and
radarToWorld2D gives the cell's corner (cell * m_xSample).

The cell is an estimate: a radar cell is about 1.5 pixels at 1024x768,
and on 12-11-35 the oracle's view landed a row above it. The oracle's
logged pivot (retail_screenshots.sh's retail-<frame>.look), which
compare_retail.sh prefers, is exact.
"""
import sys

CELLS = 128


def window(sw, sh):
    xs, ys = sw / 800.0, sh / 600.0
    lo = (int(7 * xs), int(443 * ys))
    hi = (int(174 * xs), int(595 * ys))
    return lo, (hi[0] - lo[0], hi[1] - lo[1])


def fit(size, ext):
    w, h = size
    rw, rh = ext[0] / w, ext[1] / h
    if rw >= rh:
        uy = int((h - ext[1] / rw) / 2)
        return (0, uy), (int(ext[0] / rw), h - uy)
    ux = int((w - ext[0] / rh) / 2)
    return (ux, 0), (w - ux, int(ext[1] / rh))


def to_cell(px, py, size, ext):
    (ulx, uly), (lrx, lry) = fit(size, ext)
    sw, sh = lrx - ulx, lry - uly
    if px < ulx or px > lrx or py < uly or py > lry:
        return None
    w, h = size
    if sw >= sh:
        x = (px - ulx) * CELLS // sw
        y = int(((py - uly) / float(sh)) * h)
        y = (h - y) * CELLS // h
    else:
        x = int(((px - ulx) / float(sw)) * w)
        x = x * CELLS // w
        y = (h - py) * CELLS // h
    clamp = lambda v: min(max(v, 0), CELLS - 1)
    return clamp(x), clamp(y)


def main():
    a = sys.argv[1:]
    if len(a) not in (4, 5):
        sys.exit(__doc__)
    ext = (float(a[0]), float(a[1]))
    wx, wy = float(a[2]), float(a[3])
    sw, sh = map(int, (a[4] if len(a) == 5 else "1024x768").split("x"))
    lo, size = window(sw, sh)
    sample = (ext[0] / CELLS, ext[1] / CELLS)
    want = (min(int(wx / sample[0]), CELLS - 1), min(int(wy / sample[1]), CELLS - 1))
    hits = [(px, py) for px in range(size[0] + 1) for py in range(size[1] + 1)
            if to_cell(px, py, size, ext) == want]
    if not hits:
        sys.exit("no radar pixel for that cell")
    # The pixel in the middle of the cell's, away from its edges.
    cx = sorted(p[0] for p in hits)[len(hits) // 2]
    cy = sorted(p[1] for p in hits)[len(hits) // 2]
    px, py = min(hits, key=lambda p: (p[0] - cx) ** 2 + (p[1] - cy) ** 2)
    print(f"{lo[0] + px},{lo[1] + py} {want[0] * sample[0]:.4f},{want[1] * sample[1]:.4f}")


main()
