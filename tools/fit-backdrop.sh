#!/bin/sh
# Fits a picture as the classic home screen's backdrop (assets/icons/backdrop-classic.png):
# 1264 × 1680 grayscale, near-white turned white, moved down, and fading into white above
# the bottom of the screen (mist), so that it shows below the activity card with no edge.
#
#   tools/fit-backdrop.sh PICTURE [SHIFT] [MIST_TOP] [MIST_HEIGHT]
#
# PICTURE is portrait, about 3:4, with its subject at the bottom and the rest light.
# SHIFT is how far down to move it, in pixels (85). The picture is white above MIST_TOP
# (1380: the bottom of the activity card) and whole MIST_HEIGHT pixels below it (180).
set -eu
src=$1
shift_down=${2:-85}
mist_top=${3:-1380}
mist_height=${4:-180}
out=$(cd "$(dirname "$0")/.." && pwd)/assets/icons/backdrop-classic.png
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
# vips warns about its optional modules: what it says shows only when it fails.
v() { if ! err=$(vips "$@" 2>&1); then echo "$err" >&2; exit 1; fi; }
v thumbnail "$src" big.v 1264 --height 1680 --size force
v colourspace big.v gray.v b-w
# A background of 245 or more becomes white.
v linear --uchar -- gray.v white.v 1.0408 0
v embed white.v moved.v 0 "$shift_down" 1264 1680 --extend white
# How much of the picture's ink is kept, by row: t from 0 to 1 through the mist, eased
# (3t² − 2t³).
v xyz xy.v 1264 1680
v extract_band xy.v y.v 1
v linear -- y.v t.v "$(awk "BEGIN { print 1 / $mist_height }")" "$(awk "BEGIN { print -$mist_top / $mist_height }")"
v clamp t.v tc.v --min 0 --max 1
v multiply tc.v tc.v t2.v
v multiply t2.v tc.v t3.v
v linear -- t2.v a.v 3 0
v linear -- t3.v b.v -2 0
v add a.v b.v keep.v
v linear -- moved.v ink.v -1 255
v multiply ink.v keep.v kept.v
v linear --uchar -- kept.v done.v -1 255
v copy done.v "$out[compression=9,strip]"
echo "$out"
