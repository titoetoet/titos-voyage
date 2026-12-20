"""Hard-link the identical files of a release's folders and print its size unpacked, in KB.

deploy/titos-release.sh: python3 -I deploy/release-link.py STAGE, STAGE holding titos/ and one
folder per app. A file with the same bytes and mode as one seen before (titos/ first, then the
apps by name) becomes a hard link to it, as kindle-dedupe.sh leaves them on the Kindle: the
tarball stores it once, the Kindle unpacks it once. The size counts each file once, in 4 KB
blocks (the Kindle's ext3), and a block per folder.

It also writes titos/scripts/package.list, for the Voyage's store on /mnt/us (FAT, no hard links:
deploy/kindle-install.sh --unpack): "files<TAB>N" and "bytes<TAB>N", the files stored once and
their bytes (the list itself counted), then "link<TAB>PATH<TAB>FIRST" for each file that is a hard
link to FIRST. Names FAT can't hold, or that differ only by case, stop the release.
"""
import hashlib
import os
import sys


def main(stage):
    first, seen, kb = {}, set(), 0
    links, count, total, names = [], 0, 0, {}
    listing = os.path.join(stage, "titos", "scripts", "package.list")
    if os.path.exists(listing):
        os.unlink(listing)
    tops = ["titos"] + sorted(d for d in os.listdir(stage) if d != "titos")
    for top in tops:
        for d, dirs, files in os.walk(os.path.join(stage, top)):
            dirs.sort()
            kb += 4
            for f in sorted(files) + dirs:
                rel = os.path.relpath(os.path.join(d, f), stage)
                if (set(f) & set('\\:*?"<>|\t\n') or f.endswith((".", " ")) or f.startswith(" ")
                        or names.setdefault(rel.lower(), rel) != rel):
                    sys.exit(f"release-link: {rel!r} can't be stored on the Kindle's drive (FAT)")
            for f in sorted(files):
                p = os.path.join(d, f)
                st = os.lstat(p)
                h = hashlib.sha256()
                with open(p, "rb") as fh:
                    for chunk in iter(lambda: fh.read(1 << 20), b""):
                        h.update(chunk)
                o = first.setdefault((st.st_size, st.st_mode, h.digest()), p)
                if o != p:
                    os.unlink(p)
                    os.link(o, p)
                    links.append((os.path.relpath(p, stage), os.path.relpath(o, stage)))
                else:
                    count += 1
                    total += st.st_size
                ino = os.stat(p).st_ino
                if ino not in seen:
                    seen.add(ino)
                    kb += (st.st_size + 4095) // 4096 * 4
    body = "".join(f"link\t{a}\t{b}\n" for a, b in links)
    count += 1
    # Its own size is in "bytes": found by trying, the number's length changes it.
    size = 0
    while True:
        text = f"files\t{count}\nbytes\t{total + size}\n{body}"
        if len(text.encode()) == size:
            break
        size = len(text.encode())
    with open(listing, "w") as fh:
        fh.write(text)
    kb += (size + 4095) // 4096 * 4
    print(kb)


if __name__ == "__main__":
    main(sys.argv[1])
