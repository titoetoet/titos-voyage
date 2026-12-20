#!/usr/bin/env python3
"""Sleep screen pictures for the Kindle Oasis 3: ten grayscale drawings, 1264 × 1680.

    python3 tools/gen-wallpapers.py OUT_DIR

Writes OUT_DIR/svg/*.svg, then OUT_DIR/*.png through rsvg-convert and vips (8-bit gray,
what the e-ink panel shows). Copy the PNGs to /mnt/us/wallpapers, then pick one in
Settings → Power & Sleep. Same seed, same pictures.
"""

import math
import os
import random
import subprocess
import sys

W, H = 1264, 1680


def svg(body, bg="#fff"):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">'
            f'<rect width="{W}" height="{H}" fill="{bg}"/>{body}</svg>')


def gray(v):
    v = max(0, min(255, int(v)))
    return f"#{v:02x}{v:02x}{v:02x}"


class Noise:
    """1-D and 2-D value noise, smooth enough for ridges and flow fields."""

    def __init__(self, seed):
        r = random.Random(seed)
        self.p = [r.random() for _ in range(512)]

    def n1(self, x):
        i = math.floor(x)
        f = x - i
        f = f * f * (3 - 2 * f)
        a, b = self.p[i % 512], self.p[(i + 1) % 512]
        return a + (b - a) * f

    def fbm1(self, x, octaves=5):
        return sum(self.n1(x * 2 ** o + o * 17.3) / 2 ** o for o in range(octaves)) / 1.94

    def n2(self, x, y):
        xi, yi = math.floor(x), math.floor(y)
        fx, fy = x - xi, y - yi
        fx, fy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)
        h = lambda a, b: self.p[(a * 57 + b * 131) % 512]
        top = h(xi, yi) + (h(xi + 1, yi) - h(xi, yi)) * fx
        bot = h(xi, yi + 1) + (h(xi + 1, yi + 1) - h(xi, yi + 1)) * fx
        return top + (bot - top) * fy

    def fbm2(self, x, y, octaves=4):
        return sum(self.n2(x * 2 ** o, y * 2 ** o) / 2 ** o for o in range(octaves)) / 1.875


def path(points, close=None):
    d = "M" + " L".join(f"{x:.1f},{y:.1f}" for x, y in points)
    return d + (close or "")


# ---------------------------------------------------------------- The pictures

def mountains():
    n = Noise(1)
    body = [f'<circle cx="{W * 0.7:.0f}" cy="380" r="120" fill="{gray(235)}"/>']
    layers = 6
    for k in range(layers):
        base = 760 + k * 150
        amp = 260 - k * 25
        pts = [(x, base - amp * n.fbm1(x / (420 - k * 40) + k * 9.1)) for x in range(0, W + 9, 8)]
        body.append(f'<path d="{path(pts, f" L{W},{H} L0,{H} Z")}" fill="{gray(205 - k * 36)}"/>')
    return svg("".join(body), gray(250))


def waves():
    body = []
    r = random.Random(2)
    rows = 46
    for k in range(rows):
        y0 = 120 + k * (H - 240) / rows
        amp = 10 + 30 * math.sin(k / rows * math.pi)
        f1, f2, ph = r.uniform(0.004, 0.007), r.uniform(0.011, 0.016), r.uniform(0, 6.3)
        pts = [(x, y0 + amp * math.sin(x * f1 + ph) + amp * 0.4 * math.sin(x * f2 + ph * 2))
               for x in range(-10, W + 20, 10)]
        body.append(f'<path d="{path(pts)}" fill="none" stroke="#000" stroke-width="{2 + 3 * math.sin(k / rows * math.pi):.1f}"/>')
    return svg("".join(body))


def night_sky():
    r = random.Random(3)
    body = []
    for _ in range(420):
        x, y = r.uniform(0, W), r.uniform(0, H * 0.78)
        s = r.random() ** 3 * 3.2 + 0.6
        body.append(f'<circle cx="{x:.0f}" cy="{y:.0f}" r="{s:.1f}" fill="{gray(150 + r.random() * 105)}"/>')
    # A few bright four-pointed stars.
    for _ in range(9):
        x, y, s = r.uniform(60, W - 60), r.uniform(60, H * 0.7), r.uniform(10, 22)
        body.append(f'<path d="M{x},{y - s} Q{x},{y} {x + s},{y} Q{x},{y} {x},{y + s} Q{x},{y} {x - s},{y} Q{x},{y} {x},{y - s} Z" fill="#fff"/>')
    # The crescent: a disc, then a disc of the sky over it.
    body.append(f'<circle cx="900" cy="360" r="150" fill="{gray(240)}"/><circle cx="960" cy="320" r="140" fill="{gray(18)}"/>')
    n = Noise(33)
    pts = [(x, H * 0.84 - 90 * n.fbm1(x / 300)) for x in range(0, W + 9, 8)]
    body.append(f'<path d="{path(pts, f" L{W},{H} L0,{H} Z")}" fill="#000"/>')
    return svg("".join(body), gray(18))


def contours():
    n = Noise(4)
    body = []
    cx, cy = W * 0.45, H * 0.5
    for k in range(1, 40):
        base = k * 34
        pts = []
        for i in range(181):
            a = i / 180 * 2 * math.pi
            rr = base * (0.75 + 0.5 * n.fbm2(math.cos(a) * 1.3 + 5, math.sin(a) * 1.3 + 5 + k * 0.02))
            pts.append((cx + rr * math.cos(a), cy + rr * math.sin(a) * 1.15))
        sw = 3.5 if k % 5 == 0 else 1.6
        body.append(f'<path d="{path(pts, " Z")}" fill="none" stroke="{gray(20 if k % 5 == 0 else 90)}" stroke-width="{sw}"/>')
    return svg("".join(body), gray(248))


def truchet():
    r = random.Random(5)
    s = 79  # 16 × ~21 tiles
    body = []
    for j in range(math.ceil(H / s)):
        for i in range(W // s + 1):
            x, y = i * s, j * s
            h = s / 2
            if r.random() < 0.5:
                d = f"M{x + h},{y} A{h},{h} 0 0 1 {x},{y + h} M{x + s},{y + h} A{h},{h} 0 0 0 {x + h},{y + s}"
            else:
                d = f"M{x + h},{y} A{h},{h} 0 0 0 {x + s},{y + h} M{x},{y + h} A{h},{h} 0 0 1 {x + h},{y + s}"
            body.append(f'<path d="{d}" fill="none" stroke="#000" stroke-width="9" stroke-linecap="round"/>')
    return svg("".join(body))


def sunset_sea():
    body = []
    horizon = H * 0.55
    cx = W / 2
    for k in range(36):
        a0 = math.pi + k * math.pi / 36
        a1 = a0 + math.pi / 72
        R = 2000
        body.append(f'<path d="M{cx},{horizon} L{cx + R * math.cos(a0):.0f},{horizon + R * math.sin(a0):.0f} '
                    f'L{cx + R * math.cos(a1):.0f},{horizon + R * math.sin(a1):.0f} Z" fill="{gray(225)}"/>')
    body.append(f'<circle cx="{cx}" cy="{horizon}" r="230" fill="#000"/>')
    body.append(f'<rect x="0" y="{horizon}" width="{W}" height="{H - horizon}" fill="#fff"/>')
    # The reflection: broken lines, shorter away from the sun.
    r = random.Random(6)
    y = horizon + 24
    k = 0
    while y < H - 20:
        half = 230 * (1 - k / 40) + r.uniform(-20, 20)
        th = 6 + k * 0.6
        if half > 10:
            body.append(f'<rect x="{cx - half:.0f}" y="{y:.0f}" width="{2 * half:.0f}" height="{th:.0f}" fill="#000"/>')
        for _ in range(3):
            w = r.uniform(30, 140)
            x = r.choice([r.uniform(20, cx - half - w - 30), r.uniform(cx + half + 30, W - w - 20)])
            body.append(f'<rect x="{x:.0f}" y="{y + th / 3:.0f}" width="{w:.0f}" height="3" fill="{gray(120)}"/>')
        y += th + 18 + k * 0.8
        k += 1
    return svg("".join(body))


def forest():
    r = random.Random(7)
    body = []
    rows = 5
    for k in range(rows):
        base = 820 + k * 190
        tone = gray(215 - k * 48)
        x = -40
        while x < W + 40:
            h = r.uniform(260, 460) * (0.7 + k * 0.12)
            w = h * r.uniform(0.28, 0.36)
            pts = [(x, base - h)]
            tiers = 6
            for t in range(1, tiers + 1):
                yy = base - h + h * t / tiers
                ww = w * t / tiers
                pts.append((x + ww / 2, yy))
                if t < tiers:
                    pts.append((x + ww / 4, yy))
            pts += [(x - p[0] + x, p[1]) for p in reversed(pts[1:])]
            body.append(f'<path d="{path(pts, " Z")}" fill="{tone}"/>')
            x += w * r.uniform(0.55, 0.9)
        body.append(f'<rect x="0" y="{base}" width="{W}" height="{H - base}" fill="{tone}"/>')
    # Birds.
    for _ in range(7):
        bx, by, s = r.uniform(150, W - 150), r.uniform(160, 520), r.uniform(14, 26)
        body.append(f'<path d="M{bx - s},{by} Q{bx - s / 2},{by - s / 2} {bx},{by} Q{bx + s / 2},{by - s / 2} {bx + s},{by}" '
                    f'fill="none" stroke="{gray(60)}" stroke-width="3"/>')
    return svg("".join(body), gray(246))


def bauhaus():
    g = 158  # 8 × ~10.6 cells
    r = random.Random(8)
    tones = ["#000", gray(70), gray(150), gray(215)]
    body = []
    for j in range(math.ceil(H / g)):
        for i in range(W // g + 1):
            x, y = i * g, j * g
            bg, fg = r.sample(tones + ["#fff"], 2)
            body.append(f'<rect x="{x}" y="{y}" width="{g}" height="{g}" fill="{bg}"/>')
            kind = r.randrange(5)
            if kind == 0:
                body.append(f'<circle cx="{x + g / 2}" cy="{y + g / 2}" r="{g * 0.38}" fill="{fg}"/>')
            elif kind == 1:
                cx, cy = r.choice([(x, y), (x + g, y), (x, y + g), (x + g, y + g)])
                body.append(f'<clipPath id="c{i}_{j}"><rect x="{x}" y="{y}" width="{g}" height="{g}"/></clipPath>'
                            f'<circle cx="{cx}" cy="{cy}" r="{g}" fill="{fg}" clip-path="url(#c{i}_{j})"/>')
            elif kind == 2:
                body.append(f'<path d="M{x},{y + g} L{x + g},{y + g} L{x + g},{y} Z" fill="{fg}"/>')
            elif kind == 3:
                body.append(f'<rect x="{x}" y="{y}" width="{g / 2}" height="{g}" fill="{fg}"/>')
            else:
                body.append(f'<path d="M{x},{y + g / 2} A{g / 2},{g / 2} 0 0 1 {x + g},{y + g / 2} Z" fill="{fg}"/>')
    return svg("".join(body))


def flow_field():
    n = Noise(9)
    r = random.Random(9)
    body = []
    for _ in range(900):
        x, y = r.uniform(-50, W + 50), r.uniform(-50, H + 50)
        pts = [(x, y)]
        for _ in range(60):
            a = n.fbm2(x / 380, y / 380) * 4 * math.pi
            x += 6 * math.cos(a)
            y += 6 * math.sin(a)
            pts.append((x, y))
        body.append(f'<path d="{path(pts)}" fill="none" stroke="{gray(r.choice([0, 40, 100]))}" '
                    f'stroke-width="{r.uniform(1.2, 3.2):.1f}" stroke-linecap="round"/>')
    return svg("".join(body), gray(250))


def moire():
    body = []
    for cx, cy in ((W * 0.38, H * 0.42), (W * 0.62, H * 0.58)):
        for k in range(1, 70):
            body.append(f'<circle cx="{cx:.0f}" cy="{cy:.0f}" r="{k * 22}" fill="none" stroke="#000" stroke-width="7"/>')
    return svg("".join(body))


PICTURES = [
    ("01-mountains", mountains),
    ("02-waves", waves),
    ("03-night-sky", night_sky),
    ("04-contours", contours),
    ("05-truchet", truchet),
    ("06-sunset-sea", sunset_sea),
    ("07-forest", forest),
    ("08-bauhaus", bauhaus),
    ("09-flow-field", flow_field),
    ("10-moire", moire),
]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    out = sys.argv[1]
    os.makedirs(os.path.join(out, "svg"), exist_ok=True)
    for name, draw in PICTURES:
        src = os.path.join(out, "svg", name + ".svg")
        rgb = os.path.join(out, "svg", name + ".rgb.png")
        png = os.path.join(out, name + ".png")
        with open(src, "w") as f:
            f.write(draw())
        subprocess.run(["rsvg-convert", "-w", str(W), "-h", str(H), "-b", "white", "-o", rgb, src], check=True)
        subprocess.run(["vips", "colourspace", rgb, png + "[compression=9]", "b-w"], check=True)
        os.remove(rgb)
        print(png)


if __name__ == "__main__":
    main()
