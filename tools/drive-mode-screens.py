#!/usr/bin/env python3
"""Draws the USB drive mode screens that `scripts/usb-ssh.sh wait` shows, with Titos' own
Noto Sans, and the button's place on them.

    python3 tools/drive-mode-screens.py      (needs rsvg-convert and ffmpeg)

Writes scripts/usb-drive/{portrait,landscape}{,-ejecting}.png, one per screen size and
state, and scripts/usb-drive/layout.sh, where usb-ssh.sh reads the Eject button's
rectangle: the image and the place a tap counts can't drift apart.
"""
import os
import subprocess
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "system", "scripts", "usb-drive")

# Four inks, as the e-ink panel shows them well.
BLACK, DARK, MID, LIGHT = "#000000", "#444444", "#8a8a8a", "#e6e6e6"

TITLE = "USB drive mode"
LEAD = "Your computer has your books right now."
HINT = ("Done? Press Eject here,", "or eject the Kindle on the computer.")
EJECT = "Eject"
EJECT_BUSY = "Ejecting…"
FOOT = "Titos opens again by itself."


def illustration(x, y, s):
    """A laptop and an Oasis joined by a USB cable, in a 600 by 330 box at (x, y), scaled by s."""
    w = 8  # stroke, in box units
    return f'''
<g transform="translate({x},{y}) scale({s})" fill="none" stroke="{BLACK}" stroke-width="{w}"
   stroke-linecap="round" stroke-linejoin="round">
  <!-- Laptop -->
  <rect x="30" y="40" width="290" height="190" rx="18" fill="#ffffff"/>
  <rect x="52" y="62" width="246" height="146" rx="6" fill="{LIGHT}" stroke="none"/>
  <path d="M8 250 H342 L330 272 H20 Z" fill="#ffffff"/>
  <!-- A drive, on the laptop's screen -->
  <g transform="translate(135,95)" stroke-width="7">
    <rect x="0" y="0" width="80" height="80" rx="12" fill="#ffffff"/>
    <path d="M0 52 H80"/>
    <circle cx="62" cy="66" r="3" fill="{BLACK}"/>
  </g>
  <!-- Cable, from the laptop's side to the Kindle's port -->
  <path d="M336 262 C420 262 410 318 490 318 C540 318 518 292 518 278"/>
  <rect x="504" y="262" width="28" height="16" rx="3" fill="{BLACK}"/>
  <!-- Kindle Oasis: the wide bezel with the page buttons on the right -->
  <rect x="440" y="16" width="160" height="246" rx="20" fill="#ffffff"/>
  <rect x="456" y="34" width="102" height="210" rx="4" fill="{LIGHT}" stroke="none"/>
  <path d="M580 110 V132 M580 150 V172" stroke-width="7"/>
  <g stroke="{MID}" stroke-width="6">
    <path d="M470 62 H544 M470 82 H544 M470 102 H530 M470 132 H544 M470 152 H544 M470 172 H520"/>
  </g>
</g>'''


def eject_icon(x, y, size, color):
    k = size / 24
    return f'''
<g transform="translate({x},{y}) scale({k})" fill="none" stroke="{color}" stroke-width="2"
   stroke-linecap="round" stroke-linejoin="round">
  <path d="M5 15h14l-7-9z"/><path d="M5 19h14"/>
</g>'''


def text(x, y, size, content, color=BLACK, weight="normal", anchor="middle"):
    return (f'<text x="{x}" y="{y}" font-family="Noto Sans" font-size="{size}" '
            f'font-weight="{weight}" fill="{color}" text-anchor="{anchor}">{content}</text>')


def button(rect, busy):
    """The Eject button: black with white text, or outlined once pressed."""
    bx, by, bw, bh = rect
    label = EJECT_BUSY if busy else EJECT
    fill, ink = ("#ffffff", DARK) if busy else (BLACK, "#ffffff")
    parts = [f'<rect x="{bx}" y="{by}" width="{bw}" height="{bh}" rx="{bh // 2}" '
             f'fill="{fill}" stroke="{BLACK}" stroke-width="6"/>']
    if busy:
        parts.append(text(bx + bw / 2, by + bh / 2 + 18, 52, label, ink, "bold"))
    else:
        icon = 56
        # Icon and label centred together; Noto Sans 52 px is about 0.55 em per character.
        width = icon + 24 + len(label) * 52 * 0.55
        ix = bx + (bw - width) / 2
        parts.append(eject_icon(ix, by + (bh - icon) / 2, icon, ink))
        parts.append(text(ix + icon + 24, by + bh / 2 + 18, 52, label, ink, "bold", "start"))
    return "\n".join(parts)


def portrait(busy):
    W, H = 1264, 1680
    bw, bh = 820, 170
    eject = ((W - bw) // 2, 1250, bw, bh)
    cx = W // 2
    svg = [
        illustration(182, 170, 1.5),
        text(cx, 790, 88, TITLE, weight="bold"),
        text(cx, 875, 44, LEAD, DARK),
        f'<rect x="132" y="970" width="1000" height="190" rx="28" fill="{LIGHT}"/>',
        eject_icon(182, 1029, 72, BLACK),
        text(290, 1050, 42, HINT[0], BLACK, anchor="start"),
        text(290, 1110, 42, HINT[1], DARK, anchor="start"),
        button(eject, busy),
        text(cx, 1530, 36, FOOT, MID),
    ]
    return W, H, svg, eject


def landscape(busy):
    W, H = 1680, 1264
    bw, bh = 700, 160
    left = 800
    eject = (left, 790, bw, bh)
    svg = [
        illustration(80, 440, 1.08),
        text(left, 330, 84, TITLE, weight="bold", anchor="start"),
        text(left, 410, 40, LEAD, DARK, anchor="start"),
        f'<rect x="{left}" y="500" width="800" height="210" rx="28" fill="{LIGHT}"/>',
        eject_icon(left + 36, 569, 72, BLACK),
        text(left + 130, 590, 38, "Done? Press Eject here, or eject", BLACK, anchor="start"),
        text(left + 130, 645, 38, "the Kindle on the computer.", DARK, anchor="start"),
        button(eject, busy),
        text(left + bw // 2, 1030, 34, FOOT, MID),
    ]
    return W, H, svg, eject


def render(name, W, H, body, fontconf):
    svg = (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">'
           f'<rect width="{W}" height="{H}" fill="#ffffff"/>' + "\n".join(body) + "</svg>")
    path = os.path.join(OUT, name + ".png")
    rgba = os.path.join(os.path.dirname(fontconf), name + ".png")
    subprocess.run(["rsvg-convert", "-b", "white", "-o", rgba], input=svg.encode(), check=True,
                   env={**os.environ, "FONTCONFIG_FILE": fontconf})
    # eips -g draws RGBA PNGs stretched: 8-bit grey, no alpha.
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", rgba, "-pix_fmt", "gray", path],
                   check=True)
    return path


def main():
    os.makedirs(OUT, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        # Only Titos' fonts: the screens look the same whatever the computer has.
        fontconf = os.path.join(tmp, "fonts.conf")
        with open(fontconf, "w") as f:
            f.write(f'<?xml version="1.0"?><fontconfig><dir>{os.path.join(ROOT, "assets", "fonts")}</dir>'
                    f'<cachedir>{tmp}</cachedir></fontconfig>')
        rects = {}
        for orient, draw in (("portrait", portrait), ("landscape", landscape)):
            for busy in (False, True):
                W, H, body, eject = draw(busy)
                render(orient + ("-ejecting" if busy else ""), W, H, body, fontconf)
                rects[orient] = eject
    with open(os.path.join(OUT, "layout.sh"), "w") as f:
        f.write("# Written by tools/drive-mode-screens.py: the Eject button on the drive mode\n"
                "# screens, in screen pixels (x y width height). Sourced by usb-ssh.sh.\n")
        for orient, (x, y, w, h) in rects.items():
            f.write(f"BTN_EJECT_{orient.upper()}='{x} {y} {w} {h}'\n")


if __name__ == "__main__":
    main()
