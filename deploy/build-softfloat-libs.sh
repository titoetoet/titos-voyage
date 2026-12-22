#!/bin/sh
# build-softfloat-libs.sh – FreeType and HarfBuzz for the Kindle Oasis 2 (FW 5.16.2.1.1) and
# Voyage (FW 5.13.6).
#
# Both stay on soft-float firmware (< 5.16.3: /lib/ld-linux.so.3, armel ABI). Plato's prebuilt
# libraries in libs/ are hard-float (Kobo) and can't load there. These are built from source with
# Zig, soft-float ABI with the FPU and NEON ("softfp"), glibc $KINDLE_GLIBC, into libs-softfloat/
# (gitignored), next to the symlinks the linker wants. The CPU is the Cortex-A9 (the Voyage's: VFPv3,
# no fused multiply-add), which the Oasis 2's Cortex-A7 runs too (.cargo/config.toml).
# libs-softfloat/.cpu says which CPU they were built for: deploy/target.sh builds them again when
# it isn't $CPU (libraries built for the Cortex-A7 before 2026-12-20 have VFPv4 instructions).
#
#   deploy/build-softfloat-libs.sh            (mise run koa2:libs)
#
# FreeType: no PNG, bzip2, Brotli or HarfBuzz (its own zlib copy for gzip'd fonts).
# HarfBuzz: the one-file build (harfbuzz.cc) with hb-ft, no exceptions/RTTI: links only libc,
# libm and libfreetype, no C++ runtime.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
FT_VERSION=${FT_VERSION:-2.13.3}
FT_SHA256=${FT_SHA256:-0550350666d427c74daeb85d5ac7bb353acba5f76956395995311a9c6f063289}
HB_VERSION=${HB_VERSION:-10.2.0}
HB_SHA256=${HB_SHA256:-620e3468faec2ea8685d32c46a58469b850ef63040b3565cde05959825b48227}
GLIBC=${KINDLE_GLIBC:-2.19}
TARGET="arm-linux-gnueabi.$GLIBC"
CPU=cortex_a9
CFLAGS="-target $TARGET -mcpu=$CPU -mfloat-abi=softfp -mfpu=neon -O2 -fPIC -ffunction-sections -fdata-sections"
SRC="$ROOT/thirdparty/softfloat-src"
OUT="$ROOT/libs-softfloat"
BUILD="$SRC/build"

mkdir -p "$SRC" "$OUT" "$BUILD"
rm -f "$OUT/.cpu"
cd "$SRC"

# Savannah sends each download to one of its mirrors, which a restricted network may block (a cloud
# session's does): then SourceForge, FreeType's other official place. The same sha256 for both.
"$ROOT/deploy/fetch.sh" "https://download.savannah.gnu.org/releases/freetype/freetype-$FT_VERSION.tar.xz" \
	"freetype-$FT_VERSION.tar.xz" "$FT_SHA256" ||
	"$ROOT/deploy/fetch.sh" "https://downloads.sourceforge.net/project/freetype/freetype2/$FT_VERSION/freetype-$FT_VERSION.tar.xz" \
		"freetype-$FT_VERSION.tar.xz" "$FT_SHA256"
"$ROOT/deploy/fetch.sh" "https://github.com/harfbuzz/harfbuzz/releases/download/$HB_VERSION/harfbuzz-$HB_VERSION.tar.xz" \
	"harfbuzz-$HB_VERSION.tar.xz" "$HB_SHA256"
[ -d "freetype-$FT_VERSION" ] || tar xf "freetype-$FT_VERSION.tar.xz"
[ -d "harfbuzz-$HB_VERSION" ] || tar xf "harfbuzz-$HB_VERSION.tar.xz"

# --- FreeType ------------------------------------------------------------------
FT="$SRC/freetype-$FT_VERSION"
FT_SOURCES="base/ftsystem.c base/ftinit.c base/ftdebug.c base/ftbase.c base/ftbbox.c base/ftbdf.c
	base/ftbitmap.c base/ftcid.c base/ftfstype.c base/ftgasp.c base/ftglyph.c base/ftgxval.c
	base/ftmm.c base/ftotval.c base/ftpatent.c base/ftpfr.c base/ftstroke.c base/ftsynth.c
	base/fttype1.c base/ftwinfnt.c
	autofit/autofit.c bdf/bdf.c cff/cff.c cid/type1cid.c gzip/ftgzip.c lzw/ftlzw.c pcf/pcf.c
	pfr/pfr.c psaux/psaux.c pshinter/pshinter.c psnames/psnames.c raster/raster.c sdf/sdf.c
	sfnt/sfnt.c smooth/smooth.c svg/svg.c truetype/truetype.c type1/type1.c type42/type42.c
	winfonts/winfnt.c cache/ftcache.c"
mkdir -p "$BUILD/ft"
OBJS=""
for f in $FT_SOURCES ; do
	o="$BUILD/ft/$(echo "$f" | tr / _).o"
	# shellcheck disable=SC2086
	zig cc $CFLAGS -DFT2_BUILD_LIBRARY -I"$FT/include" -c "$FT/src/$f" -o "$o"
	OBJS="$OBJS $o"
done
# shellcheck disable=SC2086
zig cc $CFLAGS -shared -s -Wl,--gc-sections -Wl,-z,lazy -Wl,-soname,libfreetype.so.6 -o "$OUT/libfreetype.so.6" $OBJS -lm
ln -sf libfreetype.so.6 "$OUT/libfreetype.so"
echo "Built $OUT/libfreetype.so.6"

# --- HarfBuzz ------------------------------------------------------------------
HB="$SRC/harfbuzz-$HB_VERSION"
# shellcheck disable=SC2086
zig c++ $CFLAGS -std=c++11 -fno-exceptions -fno-rtti -fno-threadsafe-statics -fvisibility-inlines-hidden \
	-DHAVE_FREETYPE=1 -DHAVE_PTHREAD=1 -DHAVE_FT_GET_VAR_BLEND_COORDINATES=1 -DHAVE_FT_SET_VAR_BLEND_COORDINATES=1 \
	-DHAVE_FT_DONE_MM_VAR=1 -DHAVE_FT_GET_TRANSFORM=1 \
	-I"$FT/include" -c "$HB/src/harfbuzz.cc" -o "$BUILD/harfbuzz.o"
# Linked as C: no libc++ in the library.
# shellcheck disable=SC2086
zig cc $CFLAGS -shared -s -Wl,--gc-sections -Wl,-z,lazy -Wl,-soname,libharfbuzz.so.0 -o "$OUT/libharfbuzz.so.0" "$BUILD/harfbuzz.o" \
	-L"$OUT" -lfreetype -lm
ln -sf libharfbuzz.so.0 "$OUT/libharfbuzz.so"
echo "Built $OUT/libharfbuzz.so.0"
echo "$CPU" > "$OUT/.cpu"
