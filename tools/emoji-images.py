#!/usr/bin/env python3
"""Emoji for the e-ink screen, from Noto Color Emoji: black lines on white.

Titos draws emoji from these images instead of NotoEmoji-Regular's black shapes
(crates/graphics/src/font/emoji.rs). Each emoji of EMOJI below becomes
assets/fonts/emoji/<code point in hex>.png: 8-bit gray, SIZE pixels square, each pixel
the ink to put down (0 paper, 255 black), drawn like a glyph's coverage.

Colors in gray were hard to read on the screen: what's kept of an emoji is its outline,
the lines between its colors and its near-black parts (`ink`), the rest left white.

Runs on the PC (Linux, FreeType with PNG: `libfreetype.so.6`), with no Python package:
FreeType through ctypes, PNG written with zlib.

    tools/emoji-images.py [/usr/share/fonts/noto/NotoColorEmoji.ttf]

The emoji are those of the keyboard's emoji layer (crates/ui/src/kbd.rs, `EMOJI`): keep
both lists the same. Each must be one code point that NotoEmoji-Regular has, since Titos
shapes and places the emoji with that font.
"""

import ctypes as C
import os
import struct
import sys
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "assets", "fonts", "emoji")
SIZE = 96
# Line widths in the color font's pixels (its emoji are about 130 across): the outline
# inside the shape's edge, and the reach that finds a change of color.
OUTLINE = 3
LINE = 2

# By the keyboard's pages, 30 each (crates/ui/src/kbd.rs).
EMOJI = [
    # Faces.
    "😀😃😄😁😆😅😂😊😇😉😍😘😗😙😚😋😛😜😝😎😏😌😐😑😒😓😔😕😖😞",
    "😟😠😡😢😣😤😥😦😧😨😩😪😫😬😭😮😯😰😱😲😳😴😵😶😷😸😹😻😽🙀",
    # Hands and people.
    "👍👎👌👊✊✌✋👋👏🙌🙏💪👆👇👈👉👐👀👂👃👄👅👶👦👧👨👩👴👵👪",
    # Hearts and symbols.
    "💖💗💓💞💕💘💝💔💙💚💛💜💯💢💥💦💨💫💬💭💤✨⭐🌟🔥✅❌❓❗💡",
    # Nature and food.
    "🌸🌹🌺🌻🌼🌷🌱🌲🌳🌴🍀🍁🍂🍃🌈☀🌙⛅☔❄🐶🐱🐭🐰🐻🐼🐨🐯🐷🐸",
    "🍎🍊🍋🍌🍉🍇🍓🍑🍒🍍🍅🍆🌽🍞🍕🍔🍟🍜🍣🍦🍩🍪🎂🍰🍫🍬☕🍵🍺🍷",
    # Things and activities.
    "🎉🎊🎈🎁🎄🎃🏆⚽🏀🎮🎵🎶🎸📚📖✏📝📌📎📅⏰⌛📷📱💻📞✉🏠🚗✈",
]

FT_LOAD_COLOR = 1 << 20
FT_PIXEL_MODE_BGRA = 7


class Generic(C.Structure):
    _fields_ = [("data", C.c_void_p), ("finalizer", C.c_void_p)]


class BBox(C.Structure):
    _fields_ = [("xMin", C.c_long), ("yMin", C.c_long), ("xMax", C.c_long), ("yMax", C.c_long)]


class Bitmap(C.Structure):
    _fields_ = [("rows", C.c_uint), ("width", C.c_uint), ("pitch", C.c_int),
                ("buffer", C.POINTER(C.c_ubyte)), ("num_grays", C.c_ushort),
                ("pixel_mode", C.c_ubyte), ("palette_mode", C.c_ubyte), ("palette", C.c_void_p)]


class GlyphSlot(C.Structure):
    _fields_ = [("library", C.c_void_p), ("face", C.c_void_p), ("next", C.c_void_p),
                ("glyph_index", C.c_uint), ("generic", Generic),
                ("metrics", C.c_long * 8), ("linearHoriAdvance", C.c_long),
                ("linearVertAdvance", C.c_long), ("advance", C.c_long * 2),
                ("format", C.c_int), ("bitmap", Bitmap),
                ("bitmap_left", C.c_int), ("bitmap_top", C.c_int)]


class Face(C.Structure):
    _fields_ = [("num_faces", C.c_long), ("face_index", C.c_long), ("face_flags", C.c_long),
                ("style_flags", C.c_long), ("num_glyphs", C.c_long),
                ("family_name", C.c_char_p), ("style_name", C.c_char_p),
                ("num_fixed_sizes", C.c_int), ("available_sizes", C.c_void_p),
                ("num_charmaps", C.c_int), ("charmaps", C.c_void_p),
                ("generic", Generic), ("bbox", BBox),
                ("units_per_EM", C.c_ushort), ("ascender", C.c_short),
                ("descender", C.c_short), ("height", C.c_short),
                ("max_advance_width", C.c_short), ("max_advance_height", C.c_short),
                ("underline_position", C.c_short), ("underline_thickness", C.c_short),
                ("glyph", C.POINTER(GlyphSlot))]


def load(font):
    ft = C.CDLL("libfreetype.so.6")
    lib = C.c_void_p()
    assert ft.FT_Init_FreeType(C.byref(lib)) == 0
    face = C.POINTER(Face)()
    assert ft.FT_New_Face(lib, font.encode(), 0, C.byref(face)) == 0, font
    # A bitmap font: its one strike (136 × 128 in Noto Color Emoji).
    assert ft.FT_Select_Size(face, 0) == 0
    ft.FT_Get_Char_Index.restype = C.c_uint
    return ft, face


def rgba(ft, face, cp):
    """The emoji's pixels as rows of (r, g, b, a), with its width and height."""
    gid = ft.FT_Get_Char_Index(face, C.c_ulong(cp))
    if gid == 0:
        raise SystemExit("U+%04X isn't in the color font" % cp)
    assert ft.FT_Load_Glyph(face, gid, FT_LOAD_COLOR) == 0
    bm = face.contents.glyph.contents.bitmap
    assert bm.pixel_mode == FT_PIXEL_MODE_BGRA, "U+%04X: no color bitmap" % cp
    w, h, pitch = bm.width, bm.rows, bm.pitch
    data = C.string_at(bm.buffer, pitch * h)
    px = []
    for y in range(h):
        row = data[y * pitch: y * pitch + 4 * w]
        # Premultiplied BGRA.
        px.append([(row[4 * x + 2], row[4 * x + 1], row[4 * x], row[4 * x + 3]) for x in range(w)])
    return px, w, h


def ink(px, w, h):
    """Ink (0–1) for each pixel: the emoji as black lines on white, like a drawing to color.

    Three kinds of ink: the outline (where the shape meets the paper), the lines between
    its colors (a face and its mouth, a leaf and its stem; soft shading isn't a line), and
    what is nearly black in the emoji (eyes, sunglasses). Everything else is paper."""
    alpha = [[p[3] / 255 for p in row] for row in px]
    # Colors over white paper (premultiplied, so: color + (1 - a) × white).
    rgb = [[tuple(c / 255 + 1 - p[3] / 255 for c in p[:3]) for p in row] for row in px]
    out = [[0.0] * w for _ in range(h)]

    def near(y, x, r):
        for dy in range(-r, r + 1):
            for dx in range(-r, r + 1):
                if dx * dx + dy * dy <= r * r:
                    yy, xx = y + dy, x + dx
                    if 0 <= yy < h and 0 <= xx < w:
                        yield yy, xx
                    else:
                        yield None

    for y in range(h):
        for x in range(w):
            a = alpha[y][x]
            if a < 0.3:
                continue
            r, g, b = rgb[y][x]
            lum = 0.299 * r + 0.587 * g + 0.114 * b
            dark = min(1.0, max(0.0, (0.36 - lum) / 0.1))
            outline = line = 0.0
            for n in near(y, x, OUTLINE):
                outline = max(outline, 1.0 if n is None else 1 - alpha[n[0]][n[1]])
            for n in near(y, x, LINE):
                if n is None:
                    continue
                r2, g2, b2 = rgb[n[0]][n[1]]
                d = ((r - r2) ** 2 + (g - g2) ** 2 + (b - b2) ** 2) ** 0.5
                line = max(line, min(1.0, max(0.0, (d - 0.22) / 0.08)))
            out[y][x] = a * max(dark, outline, line)
    return out


def square(ink_rows, w, h, size):
    """Fits the image in a `size` square (centered, a box filter), as bytes."""
    side = max(w, h)
    ox, oy = (side - w) / 2, (side - h) / 2
    scale = side / size
    out = bytearray(size * size)
    for Y in range(size):
        y0, y1 = Y * scale - oy, (Y + 1) * scale - oy
        for X in range(size):
            x0, x1 = X * scale - ox, (X + 1) * scale - ox
            total = area = 0.0
            for y in range(max(0, int(y0)), min(h, int(y1) + 1)):
                fy = min(y + 1, y1) - max(y, y0)
                if fy <= 0:
                    continue
                for x in range(max(0, int(x0)), min(w, int(x1) + 1)):
                    fx = min(x + 1, x1) - max(x, x0)
                    if fx <= 0:
                        continue
                    total += ink_rows[y][x] * fx * fy
                    area += fx * fy
            out[Y * size + X] = round(255 * total / (scale * scale)) if area else 0
    return bytes(out)


def png(path, data, size):
    def chunk(t, b):
        return struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b) & 0xffffffff)
    raw = b"".join(b"\0" + data[y * size:(y + 1) * size] for y in range(size))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 0, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def main():
    font = sys.argv[1] if len(sys.argv) > 1 else "/usr/share/fonts/noto/NotoColorEmoji.ttf"
    ft, face = load(font)
    os.makedirs(OUT, exist_ok=True)
    seen = set()
    for page in EMOJI:
        for ch in page:
            cp = ord(ch)
            assert cp not in seen, ch
            seen.add(cp)
            px, w, h = rgba(ft, face, cp)
            png(os.path.join(OUT, "%x.png" % cp), square(ink(px, w, h), w, h, SIZE), SIZE)
    print("%d emoji in %s" % (len(seen), os.path.relpath(OUT, ROOT)))


if __name__ == "__main__":
    main()
