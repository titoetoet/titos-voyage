#! /usr/bin/env python3
"""The keyboard's word lists (assets/suggest/en.txt, vi.txt), counted in an English–Vietnamese
StarDict dictionary whose entries (HTML) give English examples in <i>…</i> and their
translation after them, like the sachxy.com "tudien Anh-Việt tổng hợp":

    tools/make-suggest-words.py path/to/dictionary.ifo

en.txt: English words, from the examples, the headwords counting once more and more again with
a CEFR level (A1 most). vi.txt: Vietnamese syllables, from the translations. One "word count"
per line, most frequent first; ui::suggest reads them.
"""

import gzip
import html
import os
import re
import struct
import sys
import unicodedata
from collections import Counter

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "assets", "suggest")
EN_MAX = 30000
VI_MAX = 7000

TAG = re.compile(r"<[^>]+>")
ITALIC = re.compile(r"<i>(.*?)</i>", re.S)
HEAD = re.compile(r'<b style="font-size:130%">.*?</b>(?: — /[^/<]*/)?', re.S)
# The entries' section titles ("■ danh từ", "■ đồng nghĩa/liên quan"), the dictionary's words.
SECTION = re.compile(r'<b style="font-size:110%">■.*?</b>', re.S)
CEFR = re.compile(r"<b>CEFR:</b>\s*([ABC][12])")
EN_WORD = re.compile(r"[A-Za-z]+(?:'[a-z]+)?")
VI_WORD = re.compile(r"\w+")
# Vietnamese letters without their tone marks; f, j, w and z only come in loanwords.
# An onset, one run of vowels, a final consonant: the shape of a Vietnamese syllable.
VI_SHAPE = re.compile(r"(ngh|ng|nh|ch|gh|gi|kh|ph|qu|th|tr|[bcdđghklmnprstvx])?"
                      r"[aeiouyăâêôơư]{1,3}(ch|ng|nh|[cmnpt])?")
TONES = {"̀", "́", "̃", "̉", "̣"}
CEFR_BONUS = {"A1": 400, "A2": 200, "B1": 100, "B2": 50, "C1": 20, "C2": 10}


def entries(base):
    idx = open(base + ".idx", "rb").read()
    dz = base + ".dict.dz"
    data = gzip.open(dz).read() if os.path.exists(dz) else open(base + ".dict", "rb").read()
    i = 0
    while i < len(idx):
        j = idx.index(b"\0", i)
        word = idx[i:j].decode("utf-8", "replace")
        off, size = struct.unpack(">II", idx[j + 1:j + 9])
        i = j + 9
        yield word, data[off:off + size].decode("utf-8", "replace")


def vi_syllable(w):
    """A Vietnamese syllable (lower case): its letters, one tone mark at most, a vowel."""
    if len(w) > 7:
        return False
    nfd = unicodedata.normalize("NFD", w)
    tones = sum(1 for c in nfd if c in TONES)
    if tones > 1:
        return False
    base = unicodedata.normalize("NFC", "".join(c for c in nfd if c not in TONES))
    return VI_SHAPE.fullmatch(base) is not None


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    base = re.sub(r"\.ifo$", "", sys.argv[1])
    en, vi = Counter(), Counter()
    for head, body in entries(base):
        level = CEFR.search(body)
        h = head.strip()
        if EN_WORD.fullmatch(h):
            en[h.lower()] += 1 + (CEFR_BONUS[level.group(1)] if level else 0)
        body = SECTION.sub(" ", HEAD.sub(" ", body)).replace("sachxy.com", " ")
        for ex in ITALIC.findall(body):
            for w in EN_WORD.findall(html.unescape(TAG.sub(" ", ex))):
                en[w.lower()] += 1
        rest = html.unescape(TAG.sub(" ", ITALIC.sub(" ", body)))
        for w in VI_WORD.findall(rest):
            w = unicodedata.normalize("NFC", w.lower())
            if vi_syllable(w):
                vi[w] += 1
    # English left in the translations ("the", "to", "us", "uk"): an unmarked syllable counted
    # more often in English stays English.
    for w in [w for w in vi if w.isascii() and en[w] > vi[w]]:
        del vi[w]
    os.makedirs(OUT, exist_ok=True)
    for name, counts, top, least in (("en", en, EN_MAX, 2), ("vi", vi, VI_MAX, 3)):
        rows = [(w, c) for w, c in counts.most_common(top) if c >= least and len(w) > 1 or w in ("a", "i", "à", "ạ", "ở", "ừ", "ồ", "ô", "ơ", "y", "ý")]
        with open(os.path.join(OUT, name + ".txt"), "w") as f:
            for w, c in rows:
                f.write(f"{w} {c}\n")
        print(f"{name}: {len(rows)} words, top: {' '.join(w for w, _ in rows[:25])}")


main()
