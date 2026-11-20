#!/usr/bin/env python3
# Oxide Hour: composes the secret unit's portrait and button cameos.
# Original work, 2026. GPL v3 or later with additional terms. See LICENSE.md.
#
# Not in retail. Input: the Blender renders made by
# tools/kaiju_render_cameos.py from assets/kaiju/tectonyx.blend
# (portrait.png, breath.png, stomp.png, roar.png, burrow.png, 480x384).
# Each ability gets a drawn effect (a soft beam, a dust ring, sound arcs,
# thrown dirt), then a Lanczos downscale to Zero Hour's cameo sizes
# (portrait 120x96 as SNOverlord_L, buttons 60x48 as SNOverlord) and a light
# sharpen. Output: one 256x256 page, IDTectCameos.tga, whose cells
# crates/logic/assets/kaiju/IDTectImages.ini maps.
#
#   python3 tools/kaiju_cameos.py RENDER_DIR OUT_TGA [PREVIEW_PNG]
import random
import sys

from PIL import Image, ImageChops, ImageDraw, ImageEnhance, ImageFilter

# Where the open mouth is in the 480x384 renders.
BREATH_MOUTH = (390, 300)
ROAR_MOUTH = (330, 360)

# Each cell's top-left corner on the page (and IDTectImages.ini's Coords).
CELLS = {
    "portrait": (0, 0),
    "button": (128, 0),
    "breath": (192, 0),
    "stomp": (128, 64),
    "roar": (192, 64),
    "burrow": (0, 112),
}


def mask_of(size, draw_fn, blur, strength):
    mask = Image.new("L", size, 0)
    draw_fn(ImageDraw.Draw(mask))
    soft = mask.filter(ImageFilter.GaussianBlur(blur))
    return soft.point(lambda v: int(min(255, v * strength)))


def cover(base, draw_fn, blur, color, strength=1.0):
    """Paint `color` over `base` through a soft mask."""
    soft = mask_of(base.size, draw_fn, blur, strength)
    return Image.composite(Image.new("RGB", base.size, color), base, soft)


def light(base, draw_fn, blur, color, strength=1.0):
    """Add `color` as light through a soft mask."""
    soft = mask_of(base.size, draw_fn, blur, strength)
    lit = ImageChops.multiply(Image.new("RGB", base.size, color), Image.merge("RGB", [soft] * 3))
    return ImageChops.add(base, lit)


def breath(im):
    mx, my = BREATH_MOUTH
    w_, _ = im.size

    def beam(w):
        return lambda d: d.polygon(
            [(mx, my - w // 3), (w_ + 40, my + 40 - w), (w_ + 40, my + 40 + w), (mx, my + w // 3)],
            fill=255,
        )

    im = light(im, beam(70), 28, (40, 170, 255))
    im = light(im, beam(38), 10, (120, 230, 255))
    im = light(im, beam(14), 3, (235, 255, 255))
    return light(im, lambda d: d.ellipse([mx - 30, my - 30, mx + 30, my + 30], fill=255), 18, (150, 240, 255))


def stomp(im):
    w, h = im.size
    cx, cy = w // 2, int(h * 0.86)
    im = cover(im, lambda d: d.ellipse([cx - 260, cy - 60, cx + 260, cy + 70], fill=255), 40, (170, 130, 90), 0.55)
    for r, width, col in ((330, 22, (200, 160, 110)), (240, 18, (220, 185, 140)), (150, 14, (235, 205, 165))):
        im = cover(
            im,
            lambda d, r=r, width=width: d.ellipse([cx - r, cy - r // 4, cx + r, cy + r // 4], outline=255, width=width),
            6,
            col,
            0.9,
        )
    return im


def roar(im):
    mx, my = ROAR_MOUTH
    for r in (45, 85, 125):
        im = light(
            im,
            lambda d, r=r: d.arc([mx - r, my - r, mx + r, my + r], start=-75, end=5, fill=255, width=12),
            5,
            (255, 230, 160),
            0.9,
        )
    return im


def burrow(im):
    w, h = im.size
    im = cover(im, lambda d: d.ellipse([w * 0.15, h * 0.62, w * 0.95, h * 1.05], fill=255), 30, (140, 100, 62), 0.75)
    rnd = random.Random(7)
    for _ in range(40):
        x, y, s = rnd.uniform(w * 0.2, w * 0.95), rnd.uniform(h * 0.55, h * 0.95), rnd.uniform(5, 14)
        im = cover(im, lambda d, x=x, y=y, s=s: d.ellipse([x - s, y - s, x + s, y + s], fill=255), 2, (95, 68, 42))
    return im


def finish(im, size):
    """A touch of saturation and contrast (Zero Hour's cameos are painted
    and punchy), then the downscale and a light sharpen."""
    im = ImageEnhance.Color(im).enhance(1.15)
    im = ImageEnhance.Contrast(im).enhance(1.1)
    im = im.resize(size, Image.LANCZOS)
    return im.filter(ImageFilter.UnsharpMask(radius=1, percent=60, threshold=2))


def main():
    src, out = sys.argv[1], sys.argv[2]
    preview = sys.argv[3] if len(sys.argv) > 3 else None

    def load(name):
        return Image.open(f"{src}/{name}.png").convert("RGB")

    portrait = load("portrait")
    images = {
        "portrait": finish(portrait, (120, 96)),
        "button": finish(portrait.crop((40, 20, 440, 340)), (60, 48)),
        "breath": finish(breath(load("breath")), (60, 48)),
        "stomp": finish(stomp(load("stomp")), (60, 48)),
        "roar": finish(roar(load("roar")), (60, 48)),
        "burrow": finish(burrow(load("burrow")), (60, 48)),
    }
    page = Image.new("RGBA", (256, 256), (0, 0, 0, 0))
    for name, img in images.items():
        page.paste(img.convert("RGBA"), CELLS[name])
    # Uncompressed 32-bit TGA, bottom-up, which the texture decoder reads.
    page.save(out, compression=None)
    if preview:
        page.resize((1024, 1024), Image.NEAREST).save(preview)


if __name__ == "__main__":
    main()
