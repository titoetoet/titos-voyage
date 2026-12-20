"""Hard-link the identical files of a release's folders and print its size unpacked, in KB.

deploy/titos-release.sh: python3 -I deploy/release-link.py STAGE, STAGE holding titos/ and one
folder per app. A file with the same bytes and mode as one seen before (titos/ first, then the
apps by name) becomes a hard link to it, as kindle-dedupe.sh leaves them on the Kindle: the
tarball stores it once, the Kindle unpacks it once. The size counts each file once, in 4 KB
blocks (the Kindle's ext3), and a block per folder.
"""
import hashlib
import os
import sys


def main(stage):
    first, seen, kb = {}, set(), 0
    tops = ["titos"] + sorted(d for d in os.listdir(stage) if d != "titos")
    for top in tops:
        for d, dirs, files in os.walk(os.path.join(stage, top)):
            dirs.sort()
            kb += 4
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
                ino = os.stat(p).st_ino
                if ino not in seen:
                    seen.add(ino)
                    kb += (st.st_size + 4095) // 4096 * 4
    print(kb)


if __name__ == "__main__":
    main(sys.argv[1])
