#!/usr/bin/env python3
"""Cuts the Wibu icon pack out of its three sheets and traces it to SVG.

    python wibu-trace.py SHEET1 SHEET2 SHEET3 [--crops DIR] [--preview]

needs Pillow, NumPy and potracer (pip install pillow numpy potracer). Writes
docs/icon-packs/wibu/ui-*.svg. Each icon is cut inside its frame on the sheet,
upscaled, sharpened and split into three inks (black, gray, white); the black and the
gray are traced (potrace) and stacked, gray under black. Titos draws an icon as an ink
mask, so the gray is a lighter ink.
"""
import os
import subprocess
import sys

import numpy as np
from PIL import Image, ImageFilter

ROOT = os.path.normpath(os.path.join(os.path.dirname(__file__), ".."))
OUT = os.path.join(ROOT, "docs/icon-packs/wibu")

# The sheets' grids: the columns' left edges, the rows' top edges, the cells' size,
# and the icons' names in reading order ("" skips a cell).
SHEETS = [
    {"cols": [84, 256, 424, 596, 764, 936, 1104, 1272], "rows": [397, 599, 928, 1131, 1333, 1535, 1737],
     "size": (140, 140), "names": """
        arrow-left arrow-up arrow-up-down chevron-left chevron-right chevron-up chevron-down chevrons
        corner-down-left triangle-left triangle-right forward external-link maximize minimize swap
        wifi wifi-1 wifi-2 wifi-off bluetooth battery battery-wide bolt
        airplane usb ssh-usb ssh-wifi drive chip power lock
        logout thermometer gauge sun sun-auto moon contrast clock
        calendar database monitor laptop smartphone terminal globe download
        upload refresh refresh-cw rotate rotate-cw""".split()},
    {"cols": [90, 260, 430, 600, 768, 938, 1108, 1278], "rows": [403, 605, 811, 1138, 1339, 1541, 1743],
     "size": (132, 132), "names": """
        book book-open reader library library-f bookmark bookmark-f dictionary
        page-turn history notebook-pen note note-edit newspaper rss rss-bold
        - flashcards tag layers - - - -
        home home-o apps apps-f settings gear sliders tools
        - calculator sudoku chart camera image headphones file-audio
        play play-filled pause pause-bold skip-back skip-forward rewind -
        logo""".split()},
    {"cols": [88, 256, 428, 598, 768, 936, 1104, 1276], "rows": [402, 604, 805, 985, 1156, 1331, 1588, 1759],
     "size": (136, 136), "heights": [136, 136, 136, 80, 122, 122, 122, 122], "names": """
        brush pencil eraser type keyboard-down shift shift-on tilde
        scissors copy clipboard-paste undo redo delete trash edit
        search plus minus x check check-check circle-check circle-x
        square-check - - - - - - -
        info dots more more-h more-v star star-filled heart
        heart-f sparkle lightbulb target pin link eye message-square-text
        list list-ul list-ordered grid layout layout-grid layout-list file
        file-blank file-f folder folder-open folder-plus folder-input""".split()},
]
# Icons the sheets have no cell of: (made from, the part of its cell as fractions x0 y0 x1 y1).
DERIVED = {"close": ("x", (0, 0, 1, 1)), "smile": ("sparkle", (.27, .08, .7, .57))}


def refine(gray, x, y, w, h, reach=10):
    """The frame's exact edges near the guess (the darkest row/column)."""
    dark = gray < 170

    def best(lines, lo, hi):
        scores = [(lines(i), i) for i in range(max(lo, 0), hi)]
        return max(scores)[1]

    top = best(lambda i: dark[i, x + 10:x + w - 10].sum(), y - reach, y + reach)
    bottom = best(lambda i: dark[i, x + 10:x + w - 10].sum(), y + h - reach, y + h + reach)
    left = best(lambda i: dark[top + 10:bottom - 10, i].sum(), x - reach, x + reach)
    right = best(lambda i: dark[top + 10:bottom - 10, i].sum(), x + w - reach, x + w + reach)
    return left, top, right, bottom


def cells(path, sheet):
    img = Image.open(path).convert("L")
    gray = np.asarray(img).astype(int)
    names = iter(sheet["names"])
    w, h = sheet["size"]
    out = {}
    for r, y in enumerate(sheet["rows"]):
        rh = sheet.get("heights", [h] * len(sheet["rows"]))[r]
        for x in sheet["cols"]:
            name = next(names, None)
            if name is None:
                break
            if name == "-":
                continue
            l, t, rr, b = refine(gray, x, y, w, rh)
            inset = 5
            box = (l + inset, t + inset, rr - inset + 1, b - inset + 1)
            out[name] = clean(img.crop(box))
    return out


def clean(crop):
    """Whitens what's left of the frame along the crop's edges."""
    a = np.asarray(crop).astype(np.uint8).copy()
    for edge in (a[:3, :], a[-3:, :], a[:, :3], a[:, -3:]):
        edge[edge > 110] = 255
    return Image.fromarray(a)


# ------------------------------------------------------------------ Tracing

SCALE = 4
BLACK, LIGHT = 105, 205  # below BLACK: ink; up to LIGHT: gray; the rest: paper
GRAY_INK = "#9c9c9c"


def layers(img):
    big = img.resize((img.width * SCALE, img.height * SCALE), Image.LANCZOS)
    big = big.filter(ImageFilter.UnsharpMask(radius=3, percent=120, threshold=2))
    soft = big.filter(ImageFilter.GaussianBlur(2.2))  # melts the screentone into flat gray
    a = np.asarray(big).astype(int)
    s = np.asarray(soft).astype(int)
    black = a < BLACK
    ink = black | (s < LIGHT)
    return black, ink


def trace(mask):
    import potrace
    bm = potrace.Bitmap(~mask)  # potracer traces the dark (False) pixels
    plist = bm.trace(turdsize=40, turnpolicy=potrace.POTRACE_TURNPOLICY_MINORITY, alphamax=1.0,
                     opticurve=True, opttolerance=0.45)
    d = []
    for curve in plist:
        p = curve.start_point
        d.append("M%.1f %.1f" % (p.x, p.y))
        for seg in curve.segments:
            if seg.is_corner:
                d.append("L%.1f %.1fL%.1f %.1f" % (seg.c.x, seg.c.y, seg.end_point.x, seg.end_point.y))
            else:
                d.append("C%.1f %.1f %.1f %.1f %.1f %.1f" % (seg.c1.x, seg.c1.y, seg.c2.x, seg.c2.y,
                                                             seg.end_point.x, seg.end_point.y))
        d.append("Z")
    return "".join(d)


def svg(img):
    black, ink = layers(img)
    h, w = black.shape
    # Fit the drawing's box, with a small margin, in the square.
    ys, xs = np.nonzero(ink)
    if len(xs):
        x0, x1, y0, y1 = xs.min(), xs.max(), ys.min(), ys.max()
    else:
        x0, x1, y0, y1 = 0, w, 0, h
    side = max(x1 - x0, y1 - y0) * 1.06
    s = 24 / side
    tx = 12 - (x0 + x1) / 2 * s
    ty = 12 - (y0 + y1) / 2 * s
    parts = []
    gray_d = trace(ink)
    if gray_d:
        parts.append('<path fill="%s" fill-rule="evenodd" d="%s"/>' % (GRAY_INK, gray_d))
    black_d = trace(black)
    if black_d:
        parts.append('<path fill="black" fill-rule="evenodd" d="%s"/>' % black_d)
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24">'
            '<g transform="translate(%.3f %.3f) scale(%.5f)">%s</g></svg>\n' % (tx, ty, s, "".join(parts)))


def preview(png):
    """All the icons at 48 and 24 px, black on white, then white on black."""
    names = sorted(n[3:-4] for n in os.listdir(OUT) if n.startswith("ui-"))
    cols, cell = 12, 84
    rows = (len(names) + cols - 1) // cols
    W, Hh = cols * cell, rows * cell
    parts = []
    for i, n in enumerate(names):
        x, y = (i % cols) * cell, (i // cols) * cell
        inner = open(os.path.join(OUT, "ui-{}.svg".format(n))).read()
        inner = inner.replace('width="48" height="48"', 'x="{}" y="{}" width="48" height="48"'.format(x + 4, y + 4))
        small = inner.replace('x="{}" y="{}" width="48" height="48"'.format(x + 4, y + 4),
                              'x="{}" y="{}" width="24" height="24"'.format(x + 56, y + 16))
        parts.append(inner + small)
        parts.append('<text x="{}" y="{}" font-family="sans-serif" font-size="10">{}</text>'.format(x + 4, y + 66, n))
    grid = "".join(parts)
    sheet = ('<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}">'
             '<filter id="inv"><feColorMatrix type="matrix" values="-1 0 0 0 1 0 -1 0 0 1 0 0 -1 0 1 0 0 0 1 0"/></filter>'
             '<rect width="{w}" height="{h}" fill="white"/><g>{g}</g>'
             '<g transform="translate(0 {hh})" filter="url(#inv)"><rect width="{w}" height="{hh}" fill="white"/>{g}</g>'
             '</svg>').format(w=W, h=Hh * 2, hh=Hh, g=grid)
    tmp = png + ".svg"
    open(tmp, "w").write(sheet)
    subprocess.run(["rsvg-convert", "-o", png, tmp], check=True)
    os.remove(tmp)


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    crops_dir = sys.argv[sys.argv.index("--crops") + 1] if "--crops" in sys.argv else None
    if crops_dir:
        args = [a for a in args if a != crops_dir]
    if len(args) != 3:
        sys.exit(__doc__)
    icons = {}
    for path, sheet in zip(args, SHEETS):
        icons.update(cells(path, sheet))
    for name, (src, (fx0, fy0, fx1, fy1)) in DERIVED.items():
        im = icons[src]
        icons[name] = im.crop((int(im.width * fx0), int(im.height * fy0), int(im.width * fx1), int(im.height * fy1)))
    if crops_dir:
        os.makedirs(crops_dir, exist_ok=True)
        for name, im in icons.items():
            im.save(os.path.join(crops_dir, name + ".png"))
    only = os.environ.get("ONLY", "").split()
    os.makedirs(OUT, exist_ok=True)
    for name in sorted(icons):
        if only and name not in only:
            continue
        with open(os.path.join(OUT, "ui-%s.svg" % name), "w") as f:
            f.write(svg(icons[name]))
    if "--preview" in sys.argv:
        preview(os.path.join(ROOT, "docs/icon-packs/wibu-preview.png"))
    print(len(icons), "icons")


if __name__ == "__main__":
    main()
