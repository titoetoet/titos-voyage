#!/bin/sh
# Fits a drawing for the dashboard's greeting (assets/icons/greeting-picture.png): grayscale,
# near-white turned white, 869 pixels wide, and faded into white in its top left quarter,
# where the greeting and the passage are written over it. Its right side (a tree, someone
# reading) and its bottom (mountains, the ground) stay.
#
#   tools/fit-greeting-picture.sh PICTURE
#
# PICTURE is landscape, about 4:3, its subject on the right.
set -eu
src=$1
out=$(cd "$(dirname "$0")/.." && pwd)/assets/icons/greeting-picture.png
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
# vips warns about its optional modules: what it says shows only when it fails.
v() { if ! err=$(vips "$@" 2>&1); then echo "$err" >&2; exit 1; fi; }
# t from 0 to 1 over a band of the image, eased (3t² − 2t³): BAND IN OUT START LENGTH,
# as fractions of the side.
ease() {
    v linear -- "$1" t.v "$(awk "BEGIN { print 1 / $4 }")" "$(awk "BEGIN { print -$3 / $4 }")"
    v clamp t.v tc.v --min 0 --max 1
    v multiply tc.v tc.v t2.v
    v multiply t2.v tc.v t3.v
    v linear -- t2.v a.v 3 0
    v linear -- t3.v b.v -2 0
    v add a.v b.v "$2"
}
v thumbnail "$src" big.v 869
v colourspace big.v gray.v b-w
v linear --uchar -- gray.v white.v 1.0204 0
w=$(vipsheader -f width white.v 2>/dev/null)
h=$(vipsheader -f height white.v 2>/dev/null)
v xyz xy.v "$w" "$h"
v linear -- xy.v uv.v "$(awk "BEGIN { print 1 / $w }")" 0
v extract_band uv.v u.v 0
v extract_band xy.v y.v 1
v linear -- y.v vv.v "$(awk "BEGIN { print 1 / $h }")" 0
# The ink kept: all of it on the right (from 45 % to 70 % of the width) and at the bottom
# (from 55 % to 75 % of the height).
ease u.v right.v 0.45 0.25
ease vv.v bottom.v 0.55 0.2
v relational right.v bottom.v more.v more
v ifthenelse more.v right.v bottom.v keep.v
v linear -- white.v ink.v -1 255
v multiply ink.v keep.v kept.v
v linear --uchar -- kept.v done.v -1 255
v copy done.v "$out[compression=9,strip]"
echo "$out"
