#!/usr/bin/env python3
"""Smoke test of Titos' reading flows in the emulator, headless: what a person would try first.

Run it before a deploy (`mise run titos:smoke`): it builds the emulator, makes a run directory of
its own in a temporary folder (a test book, a test dictionary, no network needed) and checks:

  1. a page-turn button turns the page;
  1b. a swipe with a sharp bend, or two at once (Plato's arrows, corners, cross and diamond),
      does nothing in a book: no bars, no search, no way out of the book, no page turn;
  2. a held word is selected (drawn black) and the selection bar shows at the bottom when the
     finger lifts, without the reader's bars;
  3. Look Up, in the bar, without dictionaries says how to add one;
  4. Explain, in the bar, opens its popup (the answer itself needs a key and the network: not checked);
  5. Look Up with a dictionary shows the held word's entry;
  5b. a single tap on a word selects nothing (it shows the bars); with a held word, a tap on a
      word further on selects the words from one to the other (exactly: not the paragraph
      before the held word), a tap inside makes it the words from the first one to that one, a tap on the first word drops it; two taps on a word select its sentence, a
      tap off the words drops it; a word on the page's last line is selected by a hold; a
      finger put down on the selection's end drags it at once (no hold), and turns no page;
  5c. with a selection: a tap before its start makes it the tapped word to that start, a tap on
      its end keeps it, a hold starts a new one, a tap after a short line's last word stretches
      it to that word, a tap in the margin drops it, a swipe keeps it for a tap on the next page;
  6. a tap between paragraphs shows the reader's bars, and the search bar is above the toolbar;
     another font size (Display) closes a search showing its results, and its bars;
     the toolbar's More opens its sheet (a card as Display's and Light's), whose auto refresh
     choice is taken;
  7. a swipe turns the page and hides the bars;
  7b. a tap on a picture shows the bars, two taps show it on the whole screen;
  8. the keyboard (Global Search) suggests words for the letters typed, and a tapped suggestion
     goes into the field.

Checks 5b to 7b run with the three columns' taps (`reading.touch.tap-zones = "columns"`); then,
in a run directory of its own, the Kindle's, the default:
  9. a tap in the middle of the page turns it forward, one in the left quarter back, one along
     the top shows the bars, and with the bars up a tap puts them away without a page turn;
     with a held word, a tap further on stretches the selection.

In a third one, whose book is no book:
  10. a tap on it says it can't be opened (it did nothing at all), and Home stays.

Screenshots are kept in the run directory, printed at the end, for a look when a check fails.
"""

import os
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EMULATOR = os.path.join(ROOT, "target", "debug", "titos-emulator")

# Where the test book's words are, on the Oasis 3's 1264×1680 screen at the default settings.
WORD = (400, 620)          # "traveller", in the second paragraph
WORD_BOX = (360, 600, 510, 640)
BOOK_ON_HOME = (320, 780)  # the first cover of the library (Classic Home, beside the rail)
BAR_FIRST = (112, 1610)    # the selection bar's first item (Look Up for a word)
BAR_SECOND = (320, 1610)   # its second (Explain)
BAR_BOX = (0, 1540, 1264, 1680)
LATER_WORD = (700, 900)    # "ephemeral", in the third paragraph
BETWEEN = (600, 778)       # the third paragraph's first line, between the two
BETWEEN_BOX = (120, 760, 1100, 800)
BETWEEN_KEPT = (120, 760, 590, 800)     # "The quick brown fox jumps", kept when it shrinks there
BETWEEN_DROPPED = (640, 760, 1100, 800)
PARA_START_BOX = (95, 545, 170, 590)    # "The", the second paragraph's first word
AFTER_LATER_BOX = (735, 870, 980, 905)  # "and beautiful.", after LATER_WORD
FOURTH_PARA_BOX = (120, 970, 1100, 1010)  # the fourth paragraph's first line
PICTURE = (520, 400)       # the picture at the book's end, on the third page
PICTURE_BELOW = (300, 1000, 900, 1100)  # under it on its page; inside it on the whole screen
LAST_LINE_WORD = (400, 1520)  # "something", on the page's last line (its bottom eighth)
LAST_LINE_BOX = (330, 1500, 490, 1540)
GAP = (632, 722)           # between the second and the third paragraph
SEARCH_ICON = (1078, 130)
MORE = (1094, 1620)        # the toolbar's More
CANT_OPEN_ICON = (266, 262, 342, 338)    # the notification's round icon, over Home
DISPLAY = (478, 1620)      # the toolbar's Display
SHEET_CLOSE = (1156, 844)  # the Display sheet's close button
FONT_SMALLER = (212, 1254)  # its A−
FONT_LARGER = (475, 1254)   # its A+
TYPEFACE_ROW = (100, 1010, 700, 1040)   # its typeface row, left of the name
RESULTS_LINE = (0, 1217, 1264, 1219)    # the line above the search's results bar, with the bars up
SEARCH_FIELD_SIDE = (10, 1350, 30, 1450)  # left of the search bar's magnifier, with the bars up
FOX_BOX = (440, 335, 492, 380)          # the first "fox" of the first page
REFRESH_TRACK = (80, 1220, 140, 1300)    # the More sheet's auto refresh track, left of "4"
REFRESH_16 = (908, 1260)   # its "16"
REFRESH_16_BOX = (840, 1230, 870, 1290)  # inside it, left of the label
SEARCH_ICON_BOX = (30, 925, 90, 975)  # the search bar's magnifier, above the keyboard (the page's margin else)
SEARCH_BUTTON = (1160, 1575)  # Home's search button
# Global Search's keyboard: the keys of "viet", the strip's first word, where words are drawn
# and where the field's text is.
KEYS_VIET = [(630, 1525), (946, 1325), (316, 1325), (569, 1325)]
FIRST_WORD = (380, 1235)
STRIP_WORDS = (230, 1205, 1150, 1265)
FIELD_TEXT = (150, 250, 400, 320)


def make_book(path):
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("mimetype", "application/epub+zip", compress_type=zipfile.ZIP_STORED)
        z.writestr("META-INF/container.xml",
                   '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
                   '<rootfiles><rootfile full-path="c.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
        z.writestr("c.opf",
                   '<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">'
                   '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">smoke</dc:identifier>'
                   '<dc:title>Smoke Test</dc:title><dc:language>en</dc:language></metadata>'
                   '<manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>'
                   '<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>'
                   '<item id="pic" href="pic.png" media-type="image/png"/></manifest>'
                   '<spine><itemref idref="c1"/></spine></package>')
        z.writestr("nav.xhtml",
                   '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>'
                   '<nav epub:type="toc"><ol><li><a href="c1.xhtml">One</a></li></ol></nav></body></html>')
        para = ("<p>The quick brown fox jumps over the lazy dog while the serendipitous traveller wanders "
                "through ancient streets looking for something ephemeral and beautiful.</p>")
        z.writestr("c1.xhtml", '<html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title></head>'
                               "<body><h1>Chapter One</h1>" + para * 12 +
                               '<p><img src="pic.png" alt="" style="width: 80%"/></p></body></html>')
        z.writestr("pic.png", gray_png(400, 300))


def gray_png(w, h):
    """A dark gray picture with a black frame, `w`×`h`."""
    rows = b""
    for y in range(h):
        edge = y < 8 or y >= h - 8
        rows += b"\0" + bytes(0 if edge or x < 8 or x >= w - 8 else 60 for x in range(w))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 0, 0, 0, 0)) +
            chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def make_dictionary(folder):
    """A StarDict dictionary of one word: "traveller"."""
    os.makedirs(folder)
    definition = b"a person who is travelling"
    (open(os.path.join(folder, "smoke.dict"), "wb")).write(definition)
    idx = b"traveller\0" + struct.pack(">II", 0, len(definition))
    open(os.path.join(folder, "smoke.idx"), "wb").write(idx)
    open(os.path.join(folder, "smoke.ifo"), "w").write(
        "StarDict's dict ifo file\nversion=2.4.2\nwordcount=1\nidxfilesize=%d\n"
        "bookname=Smoke\nsametypesequence=m\n" % len(idx))


def read_png(path):
    """The gray levels of a PNG, rows of bytes (the emulator writes 8-bit gray or RGB)."""
    data = open(path, "rb").read()
    i, idat = 8, b""
    while i < len(data):
        length, kind = struct.unpack(">I4s", data[i:i + 8])
        chunk = data[i + 8:i + 8 + length]
        i += 12 + length
        if kind == b"IHDR":
            width, height, _, color = struct.unpack(">IIBB", chunk[:10])
        elif kind == b"IDAT":
            idat += chunk
    raw = zlib.decompress(idat)
    bpp = {0: 1, 2: 3, 4: 2, 6: 4}[color]
    stride = width * bpp
    rows, prev, k = [], bytearray(stride), 0
    for _ in range(height):
        kind, line = raw[k], bytearray(raw[k + 1:k + 1 + stride])
        k += 1 + stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b = prev[x]
            c = prev[x - bpp] if x >= bpp else 0
            if kind == 1:
                line[x] = (line[x] + a) & 255
            elif kind == 2:
                line[x] = (line[x] + b) & 255
            elif kind == 3:
                line[x] = (line[x] + (a + b) // 2) & 255
            elif kind == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(bytes(line[::bpp]))
        prev = line
    return rows


def dark_share(rows, box):
    x0, y0, x1, y1 = box
    pixels = [rows[y][x] for y in range(y0, y1) for x in range(x0, x1)]
    return sum(1 for p in pixels if p < 96) / len(pixels)


def gray_share(rows, box, lo=0xD0, hi=0xE8):
    """How much of `box` is the light gray of the sheets' tracks."""
    x0, y0, x1, y1 = box
    pixels = [rows[y][x] for y in range(y0, y1) for x in range(x0, x1)]
    return sum(1 for p in pixels if lo <= p <= hi) / len(pixels)


def run(run_dir, script):
    env = dict(os.environ, SDL_VIDEODRIVER="offscreen", TITOS_SCRIPT=script + "; quit")
    out = subprocess.run([EMULATOR], cwd=run_dir, env=env, capture_output=True, text=True, timeout=180)
    return out.stdout + out.stderr


def make_run_dir(extra=""):
    """A run directory: the assets, a test book, titos.toml with `extra` at its end."""
    run_dir = tempfile.mkdtemp(prefix="titos-smoke-")
    for name in ["fonts", "icons", "css", "hyphenation-patterns", "resources", "suggest"]:
        os.symlink(os.path.join(ROOT, "assets", name), os.path.join(run_dir, name))
    os.symlink(os.path.join(ROOT, "system", "scripts"), os.path.join(run_dir, "scripts"))
    os.symlink(os.path.join(ROOT, "system", "apps"), os.path.join(run_dir, "apps"))
    books = os.path.join(run_dir, "books")
    os.makedirs(books)
    make_book(os.path.join(books, "smoke.epub"))
    with open(os.path.join(run_dir, "titos.toml"), "w") as f:
        f.write('[home]\nlibrary = 0\n[[home.libraries]]\nname = "Smoke"\npath = "%s"\nmode = "filesystem"\n' % books + extra)
    return run_dir


def main():
    print("Building the emulator…")
    # --target-dir: EMULATOR is in this checkout's target/, wherever CARGO_TARGET_DIR or a cargo
    # config would have the build go (the emulator run would then be an old one, or missing).
    subprocess.run(["cargo", "build", "-q", "--target-dir", os.path.join(ROOT, "target"),
                    "-p", "titos", "--features", "titos/emulator", "--bin", "titos-emulator"],
                   cwd=ROOT, check=True)

    # The checks below are those of the three columns' taps (a tap in the middle shows the
    # bars, two taps select a sentence); the Kindle's (the default) are checked at the end, in
    # a run directory of their own (the book opened at its first page).
    run_dir = make_run_dir('[reading.touch]\ntap-zones = "columns"\n')
    shot = lambda name: os.path.join(run_dir, name)
    hold_word = "down %d %d; hold %d %d; up %d %d; wait 1" % (WORD * 3)
    open_book = "wait 2; tap %d %d; wait 2" % BOOK_ON_HOME
    failures = []

    def check(ok, what):
        print(("  ok   " if ok else "  FAIL ") + what)
        if not ok:
            failures.append(what)

    print("Page turn, selection, Look Up without dictionaries, Explain…")
    log = run(run_dir, "; ".join([
        open_book, "shot p0.png", "button forward", "wait 1", "shot p1.png", "button backward", "wait 1",
        hold_word, "shot s1.png",
        "tap %d %d" % BAR_FIRST, "wait 1", "shot s2.png",
        "tap 600 300", "wait 1",
        hold_word, "tap %d %d" % BAR_SECOND, "wait 1", "shot s3.png",
    ]))
    check(read_png(shot("p0.png")) != read_png(shot("p1.png")), "the forward button turns the page")
    s1 = read_png(shot("s1.png"))
    check(dark_share(s1, WORD_BOX) > 0.5, "a held word is drawn black")
    check(dark_share(s1, (0, 0, 1264, 60)) < 0.01 and 0.01 < dark_share(s1, BAR_BOX) < 0.5,
          "the selection bar shows when the finger lifts, the reader's bars don't")
    check('Dictionary: "traveller": no dictionary.' in log, "Look Up without dictionaries says how to add one")
    check("Explain: opened for" in log, "Explain opens its popup")

    print("Bent swipes…")
    shapes = ["arrow-west", "arrow-east", "arrow-north", "arrow-south", "corner-nw", "corner-ne", "corner-sw",
              "corner-se", "multicorner-nw", "multicorner-ne", "cross", "diamond"]
    names = ["g-%s.png" % s for s in shapes]
    run(run_dir, "; ".join([open_book, "shot g.png"] +
                           ["shape %s; wait 1; shot %s" % (s, n) for s, n in zip(shapes, names)]))
    g = read_png(shot("g.png"))
    changed = [s for s, n in zip(shapes, names) if read_png(shot(n)) != g]
    check(not changed, "a bent swipe does nothing in a book" + (" (not so: %s)" % ", ".join(changed) if changed else ""))

    print("Look Up with a dictionary…")
    make_dictionary(os.path.join(run_dir, "dictionaries", "smoke"))
    log = run(run_dir, "; ".join([open_book, "wait 2", hold_word, "shot l1.png",
                                  "tap %d %d" % BAR_FIRST, "wait 1", "shot l2.png"]))
    check('Dictionary: "traveller": 1 entries.' in log, "Look Up shows the held word's dictionary entry")
    vocabulary = open(os.path.join(run_dir, "vocabulary.json")).read() if os.path.exists(os.path.join(run_dir, "vocabulary.json")) else ""
    check('"word":"traveller"' in vocabulary, "a word found by Look Up is kept in the book's words")

    print("Selection by taps…")
    run(run_dir, "; ".join([open_book, "tap %d %d" % WORD, "wait 1", "shot t0.png"]))
    t0 = read_png(shot("t0.png"))
    check(dark_share(t0, WORD_BOX) < 0.3 and dark_share(t0, (0, 0, 1264, 60)) > 0.01,
          "a single tap on a word selects nothing and shows the bars")
    run(run_dir, "; ".join([open_book, hold_word, "tap %d %d" % LATER_WORD, "wait 1", "shot t1.png",
                            "tap %d %d" % BETWEEN, "wait 1", "shot t2.png",
                            "tap %d %d" % WORD, "wait 1", "shot t3.png"]))
    t1, t2, t3 = read_png(shot("t1.png")), read_png(shot("t2.png")), read_png(shot("t3.png"))
    check(dark_share(t1, BETWEEN_BOX) > 0.5 and dark_share(t1, PARA_START_BOX) < 0.3 and
          dark_share(t1, AFTER_LATER_BOX) < 0.3,
          "a tap on a second word selects the words from the held word to it, no more")
    check(dark_share(t2, WORD_BOX) > 0.5 and dark_share(t2, BETWEEN_KEPT) > 0.5 and
          dark_share(t2, BETWEEN_DROPPED) < 0.3 and dark_share(t2, PARA_START_BOX) < 0.3 and dark_share(t2, BAR_BOX) > 0.01,
          "a tap inside the selection makes it the words from the first one to that one")
    check(dark_share(t3, WORD_BOX) < 0.3 and dark_share(t3, BAR_BOX) < 0.01,
          "a tap on the first word drops the selection, and its bar")
    run(run_dir, "; ".join([open_book, "dtap %d %d" % WORD, "wait 1", "shot t4.png",
                            "tap %d %d" % GAP, "wait 1", "shot t5.png"]))
    t4, t5 = read_png(shot("t4.png")), read_png(shot("t5.png"))
    check(dark_share(t4, WORD_BOX) > 0.5 and dark_share(t4, PARA_START_BOX) > 0.5, "two taps on a word select its sentence")
    check(dark_share(t5, WORD_BOX) < 0.3 and dark_share(t5, BAR_BOX) < 0.01, "a tap off the words drops the selection")
    run(run_dir, "; ".join([open_book, "down %d %d; hold %d %d; up %d %d; wait 1" % (LAST_LINE_WORD * 3), "shot t6.png"]))
    check(dark_share(read_png(shot("t6.png")), LAST_LINE_BOX) > 0.5, "a held word on the last line is selected")
    run(run_dir, "; ".join([open_book, hold_word, "drag %d %d 1000 1100" % (WORD[0] + 20, WORD[1]), "wait 1", "shot t7.png"]))
    t7 = read_png(shot("t7.png"))
    check(dark_share(t7, WORD_BOX) > 0.5 and dark_share(t7, FOURTH_PARA_BOX) > 0.5 and dark_share(t7, PARA_START_BOX) < 0.3,
          "a finger put down on the selection's end drags it, without a hold or a page turn")

    print("Selection: the start, the end, holds, line blanks, page turns…")
    para_start = (PARA_START_BOX[0] + 30, (PARA_START_BOX[1] + PARA_START_BOX[3]) // 2)
    fourth = (300, (FOURTH_PARA_BOX[1] + FOURTH_PARA_BOX[3]) // 2)
    run(run_dir, "; ".join([open_book, hold_word, "tap %d %d" % LATER_WORD, "wait 1",
                            "tap %d %d" % para_start, "wait 1", "shot u1.png",
                            "tap %d %d" % LATER_WORD, "wait 1", "shot u2.png",
                            "tap %d %d" % LATER_WORD, "wait 1", "shot u3.png",
                            "tap %d %d" % para_start, "wait 1", "shot u4.png"]))
    u1, u2, u3, u4 = (read_png(shot(n)) for n in ("u1.png", "u2.png", "u3.png", "u4.png"))
    check(dark_share(u1, PARA_START_BOX) > 0.5 and dark_share(u1, WORD_BOX) > 0.5 and dark_share(u1, BETWEEN_BOX) < 0.3,
          "a tap before the start lets go of what was after it: the tapped word to the old start")
    check(dark_share(u2, PARA_START_BOX) > 0.5 and dark_share(u2, BETWEEN_BOX) > 0.5,
          "then a tap further on stretches it from the new start")
    check(dark_share(u3, PARA_START_BOX) > 0.5 and dark_share(u3, BETWEEN_BOX) > 0.5, "a tap on the end keeps it")
    check(dark_share(u4, PARA_START_BOX) < 0.3 and dark_share(u4, BETWEEN_BOX) < 0.3, "a tap on the new start drops it")
    run(run_dir, "; ".join([open_book, hold_word, "tap %d %d" % LATER_WORD, "wait 1",
                            "down %d %d; hold %d %d; up %d %d; wait 1" % (fourth * 3), "shot u5.png"]))
    u5 = read_png(shot("u5.png"))
    check(dark_share(u5, WORD_BOX) < 0.3 and dark_share(u5, BETWEEN_BOX) < 0.3 and dark_share(u5, (305, 965, 415, 1005)) > 0.5,
          "a hold with a selection starts a new one there")
    run(run_dir, "; ".join([open_book, hold_word, "tap 1120 %d" % ((AFTER_LATER_BOX[1] + AFTER_LATER_BOX[3]) // 2),
                            "wait 1", "shot u6.png", "tap 1240 %d" % WORD[1], "wait 1", "shot u7.png"]))
    u6, u7 = read_png(shot("u6.png")), read_png(shot("u7.png"))
    check(dark_share(u6, AFTER_LATER_BOX) > 0.5 and dark_share(u6, FOURTH_PARA_BOX) < 0.3,
          "a tap after a short line's last word stretches the selection to it")
    check(dark_share(u7, WORD_BOX) < 0.3, "a tap in the margin drops it")
    log = run(run_dir, "; ".join([open_book, hold_word, "swipe 1000 800 200 800", "wait 1",
                                  "tap 300 600", "wait 1", "swipe 200 800 1000 800", "wait 1", "shot u8.png"]))
    u8 = read_png(shot("u8.png"))
    check("Selection: kept over the page turn." in log and dark_share(u8, WORD_BOX) > 0.5 and dark_share(u8, FOURTH_PARA_BOX) > 0.5,
          "a swipe keeps the selection, a tap on the next page stretches it there")

    print("Bars and search…")
    log = run(run_dir, "; ".join([open_book, "tap %d %d" % GAP, "wait 1", "shot b1.png",
                                  "tap %d %d" % SEARCH_ICON, "wait 1", "type fox", "wait 1", "shot b2.png"]))
    check(dark_share(read_png(shot("b1.png")), (0, 0, 1264, 60)) > 0.01, "a tap between paragraphs shows the bars")
    check(dark_share(read_png(shot("b2.png")), SEARCH_ICON_BOX) > 0.02, "the search field is seen above the keyboard")
    display = "tap %d %d; wait 1; tap %d %d; wait 1" % (GAP + DISPLAY)
    run(run_dir, "; ".join([open_book, "tap %d %d" % GAP, "wait 1", "tap %d %d" % SEARCH_ICON, "wait 1", "type fox",
                            "key return", "wait 3", display, "tap %d %d" % SHEET_CLOSE, "wait 1", "shot f1.png",
                            "tap %d %d" % DISPLAY, "wait 1", "tap %d %d" % FONT_LARGER, "wait 2", "shot f2.png",
                            "tap %d %d" % SHEET_CLOSE, "wait 1", "shot f3.png",
                            "tap %d %d" % DISPLAY, "wait 1", "tap %d %d" % FONT_SMALLER, "wait 2"]))
    f1, f2, f3 = read_png(shot("f1.png")), read_png(shot("f2.png")), read_png(shot("f3.png"))
    check(dark_share(f1, RESULTS_LINE) > 0.9 and dark_share(f1, FOX_BOX) > 0.5,
          "a search shows its matches, and its results above the search bar")
    check(gray_share(f2, TYPEFACE_ROW) > 0.5 and dark_share(f3, RESULTS_LINE) < 0.3 and
          gray_share(f3, SEARCH_FIELD_SIDE, 0xEA, 0xF2) < 0.1,
          "another font size closes the search, its two bars too, and leaves the Display sheet open")
    run(run_dir, "; ".join([open_book, "tap %d %d" % GAP, "wait 1", "tap %d %d" % MORE, "wait 1", "shot m1.png",
                            "tap %d %d" % REFRESH_16, "wait 1", "shot m2.png", "tap %d %d" % MORE, "wait 1", "shot m3.png"]))
    m1, m2, m3 = read_png(shot("m1.png")), read_png(shot("m2.png")), read_png(shot("m3.png"))
    check(gray_share(m1, REFRESH_TRACK) > 0.5 and gray_share(m1, REFRESH_16_BOX) > 0.5,
          "the toolbar's More opens its sheet")
    check(gray_share(m2, REFRESH_16_BOX) < 0.3 and gray_share(m3, REFRESH_TRACK) < 0.1,
          "the More sheet takes a refresh rate, and More closes it")
    run(run_dir, "; ".join([open_book, "tap %d %d" % GAP, "wait 1", "shot w1.png",
                            "swipe 900 800 300 800", "wait 1", "shot w2.png"]))
    w1, w2 = read_png(shot("w1.png")), read_png(shot("w2.png"))
    check(dark_share(w1, (0, 0, 1264, 60)) > 0.01 and dark_share(w2, (0, 0, 1264, 60)) < 0.01 and
          dark_share(w2, BAR_BOX) < 0.01 and w1[700:1400] != w2[700:1400],
          "a swipe turns the page and hides the bars")

    # Last of the book's: it leaves the book open on its last page.
    print("Pictures…")
    # From the first page, wherever the book was left.
    to_picture = "button backward; wait 1; button backward; wait 1; button forward; wait 1; button forward; wait 1"
    # The picture is decoded on a thread, with nothing on the screen to wait for: on a loaded
    # machine it came after the screenshot. Longer waits then, before it's called a failure.
    for wait in (1, 5, 15):
        log = run(run_dir, "; ".join([open_book, to_picture, "tap %d %d" % PICTURE, "wait 1", "shot i1.png",
                                      "tap %d %d" % PICTURE, "wait 1", "dtap %d %d" % PICTURE, "wait %d" % wait, "shot i2.png"]))
        if "Picture: double tap" not in log or dark_share(read_png(shot("i2.png")), PICTURE_BELOW) > 0.5:
            break
    i1, i2 = read_png(shot("i1.png")), read_png(shot("i2.png"))
    check(dark_share(i1, (0, 0, 1264, 60)) > 0.01 and dark_share(i1, PICTURE_BELOW) < 0.01,
          "a tap on a picture shows the bars, not the picture alone")
    check("Picture: double tap" in log and dark_share(i2, PICTURE_BELOW) > 0.5,
          "two taps on a picture show it on the whole screen")

    print("Keyboard suggestions…")
    taps = "; ".join("tap %d %d" % k for k in KEYS_VIET)
    run(run_dir, "; ".join(["wait 2", "tap %d %d" % SEARCH_BUTTON, "wait 2", "shot k0.png", taps, "wait 1",
                            "shot k1.png", "tap %d %d" % FIRST_WORD, "wait 1", "shot k2.png"]))
    k0, k1, k2 = (read_png(shot(n)) for n in ("k0.png", "k1.png", "k2.png"))
    check(dark_share(k0, STRIP_WORDS) < 0.002 and dark_share(k1, STRIP_WORDS) > 0.005,
          "the keyboard suggests words for the letters typed")
    check(dark_share(k2, STRIP_WORDS) < 0.002 and k2[FIELD_TEXT[1]:FIELD_TEXT[3]] != k1[FIELD_TEXT[1]:FIELD_TEXT[3]],
          "a tapped suggestion goes into the field")

    print("Taps like a Kindle (the default)…")
    kdir = make_run_dir()
    kshot = lambda name: os.path.join(kdir, name)
    # The text, below the top bar and above the bottom one.
    text = lambda rows: rows[300:1300]
    run(kdir, "; ".join([open_book, "shot n0.png", "tap 950 900", "wait 1", "shot n1.png",
                         "tap 100 900", "wait 1", "shot n2.png", "tap 600 80", "wait 1", "shot n3.png",
                         "tap 950 900", "wait 1", "shot n4.png"]))
    n0, n1, n2, n3, n4 = (read_png(kshot("n%d.png" % i)) for i in range(5))
    check(text(n1) != text(n0) and dark_share(n1, (0, 0, 1264, 60)) < 0.01, "a tap in the middle of the page turns it forward")
    check(text(n2) == text(n0), "a tap in the left quarter turns it back")
    check(dark_share(n3, (0, 0, 1264, 60)) > 0.01, "a tap along the top shows the bars")
    check(dark_share(n4, (0, 0, 1264, 60)) < 0.01 and text(n4) == text(n2),
          "with the bars up, a tap puts them away and turns no page")
    run(kdir, "; ".join([open_book, hold_word, "tap %d %d" % LATER_WORD, "wait 1", "shot n5.png"]))
    n5 = read_png(kshot("n5.png"))
    check(dark_share(n5, BETWEEN_BOX) > 0.5 and dark_share(n5, PARA_START_BOX) < 0.3,
          "with a held word, a tap further on stretches the selection, and turns no page")

    print("A book that can't be opened…")
    bdir = make_run_dir()
    with open(os.path.join(bdir, "books", "smoke.epub"), "wb") as f:
        f.write(b"not a book at all " * 100)
    log = run(bdir, "; ".join(["wait 2", "shot x0.png", "tap %d %d" % BOOK_ON_HOME, "wait 2", "shot x1.png"]))
    x0, x1 = read_png(os.path.join(bdir, "x0.png")), read_png(os.path.join(bdir, "x1.png"))
    check("Can't open smoke: the file is damaged." in log and dark_share(x1, CANT_OPEN_ICON) > 0.5 and dark_share(x0, CANT_OPEN_ICON) < 0.1 and
          x1[1500:] == x0[1500:],
          "a tap on a book that can't be opened says so, and Home stays")

    print("Screenshots in", run_dir, kdir, bdir)
    if failures:
        print("%d check(s) failed." % len(failures))
        sys.exit(1)
    if os.environ.get("TITOS_SMOKE_CLEAN"):
        shutil.rmtree(run_dir)
        shutil.rmtree(kdir)
        shutil.rmtree(bdir)
    print("All checks passed.")


if __name__ == "__main__":
    main()
