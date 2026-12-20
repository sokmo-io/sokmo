#!/usr/bin/env python3
"""Build the Sokmo logo files in this folder from the mark geometry and Inter Bold.

    python3 design/logo/build.py /path/to/Inter-Bold.ttf

Needs `hb-view` (HarfBuzz, `brew install harfbuzz`) to turn the wordmark into
outlines, and Pillow for the PNG and ICO files. Inter comes from
https://github.com/rsms/inter/releases (extras/ttf/Inter-Bold.ttf, v4.1).

Writes, next to this script:
  sokmo-mark.svg, sokmo-mark-on-dark.svg, sokmo-mark-black.svg, sokmo-mark-white.svg,
  favicon.svg
  sokmo-logo.svg, sokmo-logo-white.svg
  png/sokmo-mark-{16,32,180,192,512}.png, png/sokmo-icon-{180,192,512}.png, favicon.ico
"""

import json
import math
import re
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
# Teal, the brand colour (decision 0024), in two weights:
# TEAL is the mark on dark backgrounds (9.1:1 on #111419, 8.0:1 on #202124). It is
# too light for white (2.0:1), so on light backgrounds, and anywhere the background
# is not known (PNGs, favicon.ico, app icons), the mark uses DEEP_TEAL: 4.4:1 on
# white, 3.4:1 on a light-grey tab strip (#DEE1E6), 3.6:1 on a dark one (#202124).
TEAL = '#2BCCB4'
DEEP_TEAL = '#028779'
BLACK = '#171819'
WHITE = '#FFFFFF'

# The mark, in a 48 x 48 box: two half-discs of radius 18, one step apart.
# Top half-disc: centre (29, 21). Bottom half-disc: centre (19, 27).
# The 6-unit gap and the flat edges at y 21 and 27 land on whole pixels at
# 16 px (7 and 9) and 32 px (14 and 18), so the gap renders as a clean 2 px
# line in a browser tab. The shape is point-symmetric about (24, 24), so its
# optical centre is the centre of the box.
R = 18
TOP_C = (29, 21)
BOT_C = (19, 27)
MARK_PATHS = [
    'M11 21A18 18 0 0 1 47 21Z',
    'M1 27H37A18 18 0 0 1 1 27Z',
]

# Wordmark: Inter Bold, tracking -0.03em, set so its x-height is centred on
# the mark and the k's ascender stays inside the mark's height.
FONT_SIZE = 40  # in mark units (the mark is 42 units tall)
TRACKING = -0.03
GAP = 12  # space between the mark and the wordmark, in mark units


def mark_svg(fill: str) -> str:
    paths = ''.join(f'<path d="{d}"/>' for d in MARK_PATHS)
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" '
        f'fill="{fill}">{paths}</svg>\n'
    )


def favicon_svg() -> str:
    # Deep teal on a light browser chrome, so the mark keeps 3:1 against
    # light-grey tab strips (#DEE1E6), not only white; the brighter teal on dark.
    paths = ''.join(f'<path d="{d}"/>' for d in MARK_PATHS)
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">'
        f'<style>path{{fill:{DEEP_TEAL}}}'
        f'@media (prefers-color-scheme:dark){{path{{fill:{TEAL}}}}}</style>'
        f'{paths}</svg>\n'
    )


def glyph_outlines(font: Path, text: str):
    """Return [(path_d, x_advance_units)] for each glyph, in font units, y down."""
    svg = subprocess.run(
        ['hb-view', str(font), text, '--output-format=svg', '--font-size=upem', '--margin=0', '-o', '/dev/stdout'],
        check=True, capture_output=True, text=True,
    ).stdout
    shaped = subprocess.run(
        ['hb-shape', str(font), text, '--output-format=json'],
        check=True, capture_output=True, text=True,
    ).stdout
    glyphs = json.loads(shaped)
    defs = dict(re.findall(r'<g id="(glyph-[\d-]+)">\s*<path d="([^"]*)"', svg))
    uses = re.findall(r'<use xlink:href="#(glyph-[\d-]+)"', svg)
    assert len(uses) == len(glyphs), (uses, glyphs)
    return [(defs[u], g['ax'], g['dx'], g['dy']) for u, g in zip(uses, glyphs)]


def transform_path(d: str, scale: float, tx: float, ty: float) -> str:
    # hb-view writes absolute M/L/C/Z commands with x,y pairs, y already pointing down.
    out = []
    for cmd, args in re.findall(r'([MLCZ])([^MLCZ]*)', d):
        nums = [float(n) for n in args.split()]
        pts = []
        for i in range(0, len(nums), 2):
            x = nums[i] * scale + tx
            y = nums[i + 1] * scale + ty
            pts.append(f'{x:.2f} {y:.2f}'.replace('.00', ''))
        out.append(cmd + ' '.join(pts))
    return ''.join(out)


def wordmark(font: Path, upem: int = 2048):
    s = FONT_SIZE / upem
    x_height = 1118  # Inter's x-height, font units
    baseline = 24 + x_height * s / 2  # centre the x-height on the mark's centre
    x = 47 + GAP  # the mark's right edge plus the gap
    parts = []
    glyphs = glyph_outlines(font, 'sokmo')
    for i, (d, ax, dx, dy) in enumerate(glyphs):
        parts.append(transform_path(d, s, x + dx * s, baseline - dy * s))
        x += ax * s + (TRACKING * FONT_SIZE if i < len(glyphs) - 1 else 0)
    return ''.join(parts), x


def logo_svg(word_d: str, right: float, mark_fill: str, word_fill: str) -> str:
    # Tight box: the mark's visible extent (x 1, y 3 to 45) to the end of the wordmark.
    w = right - 1
    mark = ''.join(f'<path d="{d}"/>' for d in MARK_PATHS)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="1 3 {w:.2f} 42" '
        f'width="{w * 32 / 42:.1f}" height="32" role="img" aria-label="Sokmo">'
        f'<g fill="{mark_fill}">{mark}</g>'
        f'<path fill="{word_fill}" d="{word_d}"/></svg>\n'
    )


def half_disc(c, top: bool, scale: float, steps: int = 720):
    cx, cy = c
    pts = []
    for i in range(steps + 1):
        a = math.pi * i / steps
        # top: arc from the left end over the top to the right end; bottom: under.
        x = cx - R * math.cos(a)
        y = cy - R * math.sin(a) if top else cy + R * math.sin(a)
        pts.append((x * scale, y * scale))
    return pts


def mark_png(size: int, fill: str, ss: int = 16, pad: float = 0.0, bg=None) -> Image.Image:
    """Render the mark at `size` px by drawing at ss x and box-filtering down.

    `pad` is extra padding on each side as a fraction of size (for app icons)."""
    big = size * ss
    inner = big * (1 - 2 * pad)
    scale = inner / 48
    off = big * pad
    mask = Image.new('L', (big, big), 0)
    d = ImageDraw.Draw(mask)
    for c, top in ((TOP_C, True), (BOT_C, False)):
        d.polygon([(x + off, y + off) for x, y in half_disc(c, top, scale)], fill=255)
    mask = mask.resize((size, size), Image.BOX)
    rgb = tuple(int(fill[i:i + 2], 16) for i in (1, 3, 5))
    if bg:
        img = Image.new('RGBA', (size, size), bg)
        img.paste(Image.new('RGBA', (size, size), rgb + (255,)), (0, 0), mask)
    else:
        img = Image.new('RGBA', (size, size), rgb + (0,))
        img.putalpha(mask)
    return img


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    font = Path(sys.argv[1])

    (HERE / 'sokmo-mark.svg').write_text(mark_svg(DEEP_TEAL))
    (HERE / 'sokmo-mark-on-dark.svg').write_text(mark_svg(TEAL))
    (HERE / 'sokmo-mark-black.svg').write_text(mark_svg(BLACK))
    (HERE / 'sokmo-mark-white.svg').write_text(mark_svg(WHITE))
    (HERE / 'favicon.svg').write_text(favicon_svg())

    word_d, right = wordmark(font)
    (HERE / 'sokmo-logo.svg').write_text(logo_svg(word_d, right, DEEP_TEAL, BLACK))
    (HERE / 'sokmo-logo-white.svg').write_text(logo_svg(word_d, right, TEAL, WHITE))

    png = HERE / 'png'
    png.mkdir(exist_ok=True)
    for size in (16, 32, 180, 192, 512):
        mark_png(size, DEEP_TEAL).save(png / f'sokmo-mark-{size}.png')
    # App icons (apple-touch-icon, manifest): the mark on white with room around it,
    # because iOS and Android fill transparent pixels with black.
    for size in (180, 192, 512):
        mark_png(size, DEEP_TEAL, pad=0.18, bg=(255, 255, 255, 255)).save(png / f'sokmo-icon-{size}.png')

    icons = [mark_png(s, DEEP_TEAL) for s in (16, 32, 48)]
    icons[-1].save(HERE / 'favicon.ico', sizes=[(16, 16), (32, 32), (48, 48)], append_images=icons[:-1])


if __name__ == '__main__':
    main()
