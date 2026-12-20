"""Sample files for the emulator: a Books folder like a Kindle's /mnt/us, with an EPUB
that has a cover, text and an image. Usage: sample-home.py <dir>"""
import os
import struct
import sys
import zipfile
import zlib

def png(path, w, h, pixel):
    rows = b"".join(b"\x00" + bytes(pixel(x, y) for x in range(w)) for y in range(h))
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xffffffff)
    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 0, 0, 0, 0))
    data += chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(data)
    return data

def cover(x, y):
    # Mountains on a light sky, a dark band with the title area on top.
    if y < 140:
        return 250
    ridge = 330 + abs((x % 200) - 100)
    return 60 if y > ridge else 235

def epub(path, title, author, with_cover):
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("mimetype", "application/epub+zip", compress_type=zipfile.ZIP_STORED)
        z.writestr("META-INF/container.xml", '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
        meta = '<meta name="cover" content="cover-img"/>' if with_cover else ""
        item = '<item id="cover-img" href="cover.png" media-type="image/png"/>' if with_cover else ""
        z.writestr("OEBPS/content.opf", f'<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{title}</dc:title><dc:creator>{author}</dc:creator>{meta}</metadata><manifest>{item}<item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>')
        z.writestr("OEBPS/c1.xhtml", f"<html><body><h1>{title}</h1><p>Chapter one.</p></body></html>")
        if with_cover:
            tmp = path + ".png"
            z.writestr("OEBPS/cover.png", png(tmp, 400, 600, cover))
            os.remove(tmp)

root = sys.argv[1]
books = os.path.join(root, "Books")
for name, n in [("Java", 12), ("AI", 8), ("Design", 5), ("Math", 9)]:
    d = os.path.join(books, name)
    os.makedirs(d, exist_ok=True)
    for i in range(n):
        with open(os.path.join(d, f"Chapter {i + 1}.txt"), "w") as f:
            f.write(f"{name}, chapter {i + 1}.\n")
with open(os.path.join(books, "Big_Java.pdf"), "wb") as f:
    f.write(b"%PDF-1.4\n" + b"0" * 35_436_900)
epub(os.path.join(books, "Clean_Code.epub"), "Clean Code", "Robert C. Martin", True)
epub(os.path.join(books, "Refactoring.epub"), "Refactoring", "Martin Fowler", False)
with open(os.path.join(books, "Notes.txt"), "w") as f:
    for i in range(1, 200):
        f.write(f"Line {i}: the quick brown fox jumps over the lazy dog, again and again, until the line wraps.\n")
png(os.path.join(books, "Sketch.png"), 600, 400, lambda x, y: (x * 255 // 600) ^ (y % 64))
for name in ["Documents", "Music", "Pictures", "custom", "system"]:
    os.makedirs(os.path.join(root, name), exist_ok=True)
with open(os.path.join(root, "README"), "w") as f:
    f.write("Sample home for the file manager's emulator.\n")
