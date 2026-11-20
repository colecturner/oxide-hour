#!/usr/bin/env python3
"""Compare retail and port screenshots of the same replay frame.

    tools/compare_retail.py [--hud | --shell] <retail.png> <port.png> <out prefix>

Both images are the same size (tools/retail_screenshots.sh and
`oxide-hour-viewer watch3d --retail-view --size WxH`). Retail's HUD (the
control bar, the replay's player list and counters) is masked out. Both
are box-filtered down by SCALE (4) first, so that sub-pixel offsets and
fine texture grain do not dominate, then split into 8x8 windows (32x32
screen pixels) and compared by SSIM on luminance, which tolerates small
shifts in brightness and noise (particles, client random animation)
better than a pixel difference. A grid of regions then
reports the mean SSIM and the mean colour difference (port minus retail)
of each, to tell geometry and texture differences (low SSIM) from
lighting and tint ones (a colour offset with high SSIM).

--hud compares a live player's view (`play --replay`, retail's shots
with PLAYER_VIEW=1): only the top strip of retail's debug counters and
messages is masked, and the control bar's windows (the bottom fifth, the
HUD) are also scored on their own, as "HUD SSIM", next to the 3D view's
"view SSIM".

--shell compares the shell's menus (tools/retail_shell_screenshots.sh and
`oxide-hour-viewer play --shell-script`): the whole screen but the top
strip of retail's counters is scored.

Writes <out prefix>-side.png (retail | port | SSIM heat map, dark where
they differ, the mask in blue) and <out prefix>.txt, and prints the
report. Needs ImageMagick's `magick` for reading and writing PNGs; the
arithmetic is plain Python.
"""
import os
import subprocess
import sys
import tempfile

WINDOW = 8
SCALE = 4
GRID = (8, 6)
C1 = (0.01 * 255) ** 2
C2 = (0.03 * 255) ** 2


def read_rgb(path, scale=1):
    """The image as (width, height, bytes of RGB rows), through magick,
    box-filtered down by `scale`."""
    resize = ["-filter", "box", "-resize", f"{100.0 / scale}%"] if scale > 1 else []
    out = subprocess.run(
        ["magick", path, "-alpha", "off", *resize, "-depth", "8", "ppm:-"],
        check=True,
        capture_output=True,
    ).stdout
    # P6\n<w> <h>\n255\n<data>; magick writes no comments.
    parts = out.split(b"\n", 3)
    width, height = map(int, parts[1].split())
    return width, height, parts[3]


def scaled(rects, width, height):
    sx, sy = width / 1024.0, height / 768.0
    return [
        (int(x0 * sx), int(y0 * sy), int(x1 * sx + 0.999), int(y1 * sy + 0.999))
        for x0, y0, x1, y1 in rects
    ]


# The control bar at 1024x768: the bottom fifth, under the 3D view.
BAR = [(0, 614, 1024, 768)]
# Retail's debug counters and the "Screen Captured" message, along the top.
TOP = [(0, 0, 1024, 34)]


def hud_mask(width, height):
    """Retail's HUD at 1024x768, scaled to other sizes: the control bar
    along the bottom, the replay's counters and the previous shot's
    "Screen Captured" message along the top, and the observer's player
    list at the left (room for eight players). (Retail draws the 3D view
    only in the top 80% of the screen while the control bar shows; the bar
    covers the rest.)"""
    return scaled([(0, 528, 1024, 768), *TOP, (0, 300, 215, 470)], width, height)


def masked(rects, x0, y0, x1, y1):
    return any(x0 < rx1 and rx0 < x1 and y0 < ry1 and ry0 < y1 for rx0, ry0, rx1, ry1 in rects)


def luminance(width, height, rgb):
    return [
        (299 * rgb[i] + 587 * rgb[i + 1] + 114 * rgb[i + 2]) / 1000.0
        for i in range(0, width * height * 3, 3)
    ]


def window_ssim(a, b, width, x0, y0):
    n = WINDOW * WINDOW
    sa = sb = saa = sbb = sab = 0.0
    for y in range(y0, y0 + WINDOW):
        row = y * width
        for x in range(x0, x0 + WINDOW):
            p, q = a[row + x], b[row + x]
            sa += p
            sb += q
            saa += p * p
            sbb += q * q
            sab += p * q
    ma, mb = sa / n, sb / n
    va = saa / n - ma * ma
    vb = sbb / n - mb * mb
    cov = sab / n - ma * mb
    return ((2 * ma * mb + C1) * (2 * cov + C2)) / ((ma * ma + mb * mb + C1) * (va + vb + C2))


def main():
    args = sys.argv[1:]
    hud = args[:1] == ["--hud"]
    shell = args[:1] == ["--shell"]
    if hud or shell:
        args = args[1:]
    if len(args) != 3:
        sys.exit(__doc__)
    retail_path, port_path, prefix = args
    full = read_rgb(retail_path)[:2]
    if read_rgb(port_path)[:2] != full:
        sys.exit(f"sizes differ: retail {full}, port {read_rgb(port_path)[:2]}")
    w, h, retail = read_rgb(retail_path, SCALE)
    _, _, port = read_rgb(port_path, SCALE)
    rects = scaled(TOP, w, h) if hud or shell else hud_mask(w, h)
    bar = scaled(BAR, w, h)
    la, lb = luminance(w, h, retail), luminance(w, h, port)
    cols, rows = w // WINDOW, h // WINDOW
    ssim = [[None] * cols for _ in range(rows)]
    for j in range(rows):
        for i in range(cols):
            x0, y0 = i * WINDOW, j * WINDOW
            if not masked(rects, x0, y0, x0 + WINDOW, y0 + WINDOW):
                ssim[j][i] = window_ssim(la, lb, w, x0, y0)
    # The regions.
    gx, gy = GRID
    lines = []
    total, count = 0.0, 0
    regions = []
    for rj in range(gy):
        cells = []
        for ri in range(gx):
            ys = range(rj * rows // gy, (rj + 1) * rows // gy)
            xs = range(ri * cols // gx, (ri + 1) * cols // gx)
            values = [ssim[j][i] for j in ys for i in xs if ssim[j][i] is not None]
            if not values:
                cells.append("   --   ")
                continue
            mean = sum(values) / len(values)
            # Colour offset over the unmasked windows' pixels.
            d = [0.0, 0.0, 0.0]
            n = 0
            for j in ys:
                for i in xs:
                    if ssim[j][i] is None:
                        continue
                    for y in range(j * WINDOW, j * WINDOW + WINDOW):
                        for x in range(i * WINDOW, i * WINDOW + WINDOW):
                            k = (y * w + x) * 3
                            for c in range(3):
                                d[c] += port[k + c] - retail[k + c]
                            n += 1
            d = [v / n for v in d]
            regions.append((mean, ri, rj, d))
            cells.append(f"{mean:5.2f}{'*' if max(abs(v) for v in d) > 20 else ' '}  ")
            total += sum(values)
            count += len(values)
        lines.append(" ".join(cells))
    part = {True: [], False: []}
    for j in range(rows):
        for i in range(cols):
            if ssim[j][i] is not None:
                x0, y0 = i * WINDOW, j * WINDOW
                part[masked(bar, x0, y0, x0 + WINDOW, y0 + WINDOW)].append(ssim[j][i])
    mean = lambda v: sum(v) / max(len(v), 1)
    report = [
        f"retail {retail_path}",
        f"port   {port_path}",
        f"mean SSIM {total / max(count, 1):.3f} over {count} {WINDOW * SCALE}x{WINDOW * SCALE} "
        f"windows at 1/{SCALE} scale ({'top strip' if hud or shell else 'HUD'} masked); "
        f"regions {gx}x{gy}, * = colour offset over 20:",
        *lines,
        "worst regions (column,row: SSIM, port-retail RGB):",
    ]
    if hud:
        report.insert(3, f"HUD SSIM {mean(part[True]):.3f}, view SSIM {mean(part[False]):.3f}")
    for mean, ri, rj, d in sorted(regions)[:5]:
        report.append(f"  {ri},{rj}: {mean:.2f}, {d[0]:+.0f} {d[1]:+.0f} {d[2]:+.0f}")
    text = "\n".join(report) + "\n"
    with open(prefix + ".txt", "w") as f:
        f.write(text)
    print(text, end="")
    # The heat map: SSIM 1 white, 0 or less black, masked blue.
    heat = bytearray(w * h * 3)
    for j in range(rows):
        for i in range(cols):
            s = ssim[j][i]
            rgb = (40, 60, 160) if s is None else (max(0, min(255, int(s * 255))),) * 3
            for y in range(j * WINDOW, j * WINDOW + WINDOW):
                for x in range(i * WINDOW, i * WINDOW + WINDOW):
                    k = (y * w + x) * 3
                    heat[k:k + 3] = bytes(rgb)
    with tempfile.TemporaryDirectory() as tmp:
        heat_path = os.path.join(tmp, "heat.ppm")
        with open(heat_path, "wb") as f:
            f.write(b"P6\n%d %d\n255\n" % (w, h))
            f.write(heat)
        subprocess.run(
            [
                "magick",
                retail_path,
                port_path,
                "(",
                heat_path,
                "-scale",
                f"{full[0]}x{full[1]}!",
                ")",
                "+append",
                prefix + "-side.png",
            ],
            check=True,
        )


if __name__ == "__main__":
    main()
