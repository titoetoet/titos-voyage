#!/usr/bin/env python3
"""Draws the screens progress.sh shows while the Kindle switches between the Amazon UI and
Titos, and where the bar, the percentage and the sentinel point go on them.

    python3 -I tools/progress-screens.py [out dir]     (needs rsvg-convert and ffmpeg)

The pictures come from the designs: tools/progress-design.webp (two mock-ups side by side,
the left one is the way back to the Amazon UI) and tools/progress-design-titos.webp (the way
to Titos). Each is scaled to the panel, its words
and bar are painted out and drawn again as vectors with Titos' Noto Sans, so the text stays
sharp after scaling. Landscape puts the picture on the left and the words on the right.

Writes system/progress/{portrait,landscape}-{amazon,titos}.png, the glyphs of the percentage
in two sizes (m-d0.png … m-d9.png, m-pct.png, m-blank.png, and l-…) and system/progress/layout.sh, where progress.sh reads
the places to draw: the images and the places the bar fills can't drift apart.

Two panels: the Oasis' and the Paperwhite 12's, 1264 × 1680, which the designs below are measured
on, and the Voyage's, 1072 × 1448 (kv-portrait-…, kv-landscape-…, KV_… in layout.sh): the same
screen scaled down to fit and centred, the bar and the numbers placed on whole pixels.

The words sit in the lower half: while the framework starts, Amazon may show its
"Application Error" popup in the middle of the screen (docs/00-jailbreak.md).
"""
import base64
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
OUT = os.path.join(ROOT, "system", "progress")

# The panels, in portrait: the prefix of their files, of their names in layout.sh, and their size.
PANELS = [("", "", 1264, 1680), ("kv-", "KV_", 1072, 1448)]
FONTS = os.path.join(ROOT, "assets", "fonts")

BLACK, DARK, GREY, LIGHT = "#000000", "#222222", "#555555", "#e6e6e6"

# The glyphs of the percentage, one set per size: font size, width of a digit, width of "%"
# (wider), height and baseline of the image. m: 36 px tall digits, l: 47 px.
GLYPHS = {"m": (50, 32, 46, 72, 56), "l": (66, 42, 60, 90, 72)}

# Each mock-up: its file and where it is in it (x, y, width, height), inside its frame.
SOURCES = {
    "amazon": ("progress-design.webp", (20, 22, 728, 976)),
    "titos": ("progress-design-titos.webp", (34, 31, 1020, 1357)),
}

# Portrait, measured on the mock-ups scaled to 1264 × 1680: the band to paint out (the words,
# bar and percentage sit on plain white there), each line of text (words, size, baseline,
# colour, weight), the bar's frame (x y w h, stroke, track colour), the top of the digits and
# their size.
PORTRAIT = {
    "amazon": {
        "blank": (1170, 1545),
        "lines": [("Opening the Kindle home", 65, 1251, BLACK, "bold"),
                  ("Amazon's apps are starting. This takes about a minute.", 36, 1319, GREY, "normal")],
        "bar": (211, 1384, 843, 50, 4, LIGHT),
        "digits_top": 1474,
        "glyphs": "m",
        # The illustration: the part landscape shows, and where to look for a sentinel.
        "art": (60, 1150),
        "probe": (860, 740),
    },
    "titos": {
        "blank": (1225, 1610),
        "lines": [("Getting Your Reading Space Ready", 58, 1303, BLACK, "bold"),
                  ("Loading core services and your library…", 38, 1375, DARK, "normal")],
        # The design's track is white: the sentinel in the picture (the logo) still tells
        # Titos' first paint apart.
        "bar": (118, 1436, 1026, 58, 6, "#ffffff"),
        "digits_top": 1533,
        "glyphs": "l",
        "art": (0, 1225),
        "probe": (631, 360),
    },
}


def text(x, y, size, content, color=BLACK, weight="normal", anchor="middle"):
    return (f'<text x="{x}" y="{y}" font-family="Noto Sans" font-size="{size}" '
            f'font-weight="{weight}" fill="{color}" text-anchor="{anchor}">{content}</text>')


class Fit:
    """The design (drawn for dw × dh) on a panel of W × H: scaled by s to fit, centred."""

    def __init__(self, dw, dh, W, H):
        self.W, self.H = W, H
        self.s = min(W / dw, H / dh)
        self.ox, self.oy = (W - dw * self.s) / 2, (H - dh * self.s) / 2

    def x(self, v):
        return round(self.ox + v * self.s)

    def y(self, v):
        return round(self.oy + v * self.s)

    def n(self, v):
        return round(v * self.s)

    def group(self, body):
        """The picture and the words, drawn in the design's coordinates."""
        if self.s == 1 and self.ox == 0 and self.oy == 0:
            return body
        return ([f'<g transform="translate({self.ox:.3f} {self.oy:.3f}) scale({self.s:.6f})">']
                + body + ['</g>'])

    def bar(self, x, y, w, h, stroke, fill):
        """The bar on whole pixels of the panel: the track progress.sh fills must be the one drawn."""
        return self.x(x), self.y(y), self.n(w), self.n(h), max(2, self.n(stroke)), fill, self.n(6)


def bar_svg(x, y, w, h, stroke, fill, pad=6):
    """The frame and the empty track; returns the svg and the track (what progress.sh fills)."""
    inset = pad + stroke
    track = (x + inset, y + inset, w - 2 * inset, h - 2 * inset)
    half = stroke / 2
    svg = (f'<rect x="{x + half}" y="{y + half}" width="{w - stroke}" height="{h - stroke}" '
           f'rx="12" fill="#ffffff" stroke="{BLACK}" stroke-width="{stroke}"/>'
           f'<rect x="{track[0]}" y="{track[1]}" width="{track[2]}" height="{track[3]}" '
           f'rx="3" fill="{fill}"/>')
    return svg, track


def digits_at(center, top, size):
    """Where the first glyph goes, for digits whose top is at `top`."""
    font, gw, pw, _, base = GLYPHS[size]
    return center - (3 * gw + pw) // 2, top - (base - round(font * 0.714))


def portrait(kind, art_uri, W, H):
    P = PORTRAIT[kind]
    DW, DH = 1264, 1680
    f = Fit(DW, DH, W, H)
    y0, y1 = P["blank"]
    body = [f'<image href="{art_uri}" x="0" y="0" width="{DW}" height="{DH}"/>',
            f'<rect x="0" y="{y0}" width="{DW}" height="{y1 - y0}" fill="#ffffff"/>']
    body += [text(DW // 2, base, size, words, color, weight)
             for words, size, base, color, weight in P["lines"]]
    body = f.group(body)
    svg, track = bar_svg(*f.bar(*P["bar"]))
    body.append(svg)
    bx, _, bw = P["bar"][:3]
    digits = digits_at(f.x(bx + bw // 2), f.y(P["digits_top"]), P["glyphs"])
    return body, track, digits, f


def landscape(kind, art_uri, W, H):
    """The portrait picture (without its words) on the left, the words and bar on the right."""
    P = PORTRAIT[kind]
    f = Fit(1680, 1264, W, H)
    H = 1264
    a0, a1 = P["art"]
    # The picture, scaled to fit 820 × 1000 and centred in the left half.
    s = min(820 / 1264, 1000 / (a1 - a0))
    aw, ah = 1264 * s, (a1 - a0) * s
    ax, ay = (840 - aw) / 2 + 20, (H - ah) / 2
    body = [f'<svg x="{ax:.0f}" y="{ay:.0f}" width="{aw:.0f}" height="{ah:.0f}" '
            f'viewBox="0 {a0} 1264 {a1 - a0}" preserveAspectRatio="xMidYMid meet">'
            f'<image href="{art_uri}" x="0" y="0" width="1264" height="1680"/></svg>']
    cx = 840 + 400
    (title, tsize, _, tcol, tw), (sub, ssize, _, scol, sw) = P["lines"]
    # Narrower column: the words shrink to fit 760 px (Noto Sans averages ~0.57 em a character
    # in bold, ~0.5 em in regular).
    tsize = min(tsize, 60, int(760 / (0.57 * len(title))))
    ssize = min(ssize, 30, int(760 / (0.5 * len(sub))))
    body.append(text(cx, 520, tsize, title, tcol, tw))
    body.append(text(cx, 590, ssize, sub, scol, sw))
    body = f.group(body)
    bar = (cx - 360, 660, 720, 50) + P["bar"][4:]
    svg, track = bar_svg(*f.bar(*bar))
    body.append(svg)
    digits = digits_at(f.x(cx), f.y(bar[1] + bar[3] + 40), P["glyphs"])
    return body, track, digits, f, (ax, ay, s, a0)


def glyph(ch, size, pct=False):
    font, gw, pw, h, base = GLYPHS[size]
    w = pw if pct else gw
    body = [text(w // 2, base, font, ch, BLACK, "bold")] if ch else []
    return w, h, body


def run(cmd, **kw):
    subprocess.run(cmd, check=True, **kw)


def render(name, W, H, body, tmp, out):
    """SVG → 8-bit grey PNG in OUT; returns its raw pixels."""
    svg = (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">'
           f'<rect width="{W}" height="{H}" fill="#ffffff"/>' + "\n".join(body) + "</svg>")
    path = os.path.join(out, name + ".png")
    rgba = os.path.join(tmp, name + ".png")
    run(["rsvg-convert", "-b", "white", "-o", rgba], input=svg.encode(),
        env={**os.environ, "FONTCONFIG_FILE": os.path.join(tmp, "fonts.conf")})
    # eips -g draws RGBA PNGs stretched: 8-bit grey, no alpha.
    run(["ffmpeg", "-loglevel", "error", "-y", "-i", rgba, "-pix_fmt", "gray", path])
    raw = os.path.join(tmp, name + ".raw")
    run(["ffmpeg", "-loglevel", "error", "-y", "-i", path, "-f", "rawvideo", "-pix_fmt", "gray", raw])
    with open(raw, "rb") as f:
        return f.read()


def sentinel(pixels, W, near, avoid):
    """A point of the picture in a flat patch that isn't white (white is what the next UI paints
    most), close to `near`. `avoid`: (y0, y1) bands with the bar."""
    nx, ny = near
    H = len(pixels) // W
    best = None
    for y in range(max(3, ny - 300), min(H - 3, ny + 300), 3):
        if any(a <= y <= b for a, b in avoid):
            continue
        for x in range(max(3, nx - 400), min(W - 3, nx + 400), 3):
            v = pixels[y * W + x]
            if v > 225:
                continue
            patch = [pixels[(y + dy) * W + x + dx] for dy in range(-3, 4) for dx in range(-3, 4)]
            if max(patch) - min(patch) > 4:
                continue
            d = (x - nx) ** 2 + (y - ny) ** 2
            if best is None or d < best[0]:
                best = (d, x, y)
    if best is None:
        raise SystemExit(f"no flat dark patch near {near}")
    return best[1], best[2]


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else OUT
    os.makedirs(out, exist_ok=True)
    layout = []
    with tempfile.TemporaryDirectory() as tmp:
        # Only Titos' fonts: the screens look the same whatever the computer has.
        with open(os.path.join(tmp, "fonts.conf"), "w") as f:
            f.write(f'<?xml version="1.0"?><fontconfig><dir>{FONTS}</dir>'
                    f'<cachedir>{tmp}</cachedir></fontconfig>')
        for kind, (src, (x, y, w, h)) in SOURCES.items():
            art = os.path.join(tmp, kind + "-art.png")
            run(["ffmpeg", "-loglevel", "error", "-y", "-i", os.path.join(HERE, src), "-vf",
                 f"crop={w}:{h}:{x}:{y},scale=1264:1680:flags=lanczos,format=gray,"
                 # The mock-ups' paper is 254, not white: on e-ink that shows as a grey
                 # box (landscape) and speckles. Their faintest lines are ~211.
                 "lut=c0='if(gte(val,250),255,val)'", art])
            with open(art, "rb") as f:
                uri = "data:image/png;base64," + base64.b64encode(f.read()).decode()

            P = PORTRAIT[kind]
            for prefix, key, W, H in PANELS:
                body, track, digits, f = portrait(kind, uri, W, H)
                px = render(f"{prefix}portrait-{kind}", W, H, body, tmp, out)
                y0, y1 = P["blank"]
                sent = sentinel(px, W, (f.x(P["probe"][0]), f.y(P["probe"][1])),
                                [(f.y(y0), f.y(y1))])
                layout.append((key + "PORTRAIT", kind, track, sent, digits, P["glyphs"]))

                body, track, digits, f, (ax, ay, s, a0) = landscape(kind, uri, H, W)
                px = render(f"{prefix}landscape-{kind}", H, W, body, tmp, out)
                probe = (f.x(ax + P["probe"][0] * s), f.y(ay + (P["probe"][1] - a0) * s))
                sent = sentinel(px, H, probe, [(track[1] - 20, track[1] + track[3] + 20)])
                layout.append((key + "LANDSCAPE", kind, track, sent, digits, P["glyphs"]))

        for size in GLYPHS:
            for d in range(10):
                render(f"{size}-d{d}", *glyph(str(d), size), tmp, out)
            render(f"{size}-pct", *glyph("%", size, pct=True), tmp, out)
            render(f"{size}-blank", *glyph("", size), tmp, out)

    with open(os.path.join(out, "layout.sh"), "w") as f:
        f.write("# Written by tools/progress-screens.py: where progress.sh draws, in screen pixels.\n"
                "# TRACK: x y width height of what the bar fills; SENT: x y of a flat dark point of\n"
                "# the picture; DIGITS: x y of the first glyph of the percentage, glyph set, digit width.\n"
                "# KV_…: the Voyage's panel (1072 × 1448 in portrait); the others 1264 × 1680.\n")
        for orient, kind, track, sent, digits, size in layout:
            k = f"{orient}_{kind.upper()}"
            f.write(f"TRACK_{k}='{' '.join(map(str, track))}'\n")
            f.write(f"SENT_{k}='{sent[0]} {sent[1]}'\n")
            f.write(f"DIGITS_{k}='{digits[0]} {digits[1]} {size} {GLYPHS[size][1]}'\n")


if __name__ == "__main__":
    main()
