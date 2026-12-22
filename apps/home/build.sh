#! /bin/sh
# Build Titos (and its rescue screen, titos-rescue) for the Kindle (armhf), with Zig as the cross
# linker (see ../../mise.toml).
#   apps/home/build.sh [--libs-only]
# The only C libraries, FreeType and HarfBuzz (with libpng, zlib and bzip2),
# come prebuilt from the Plato release.
set -e
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"

# shellcheck disable=SC1091
. "$ROOT/deploy/target.sh"
# Plato's armhf libraries (hard-float firmware only).
LIBS="libz.so.1 libbz2.so.1.0 libpng16.so.16 libfreetype.so.6 libharfbuzz.so.0"

if [ "$1" = --libs-only ] && ! [ -e libs/libharfbuzz.so ] ; then
	rm -Rf libs
	patterns=""
	for lib in $LIBS ; do
		patterns="$patterns libs/$lib"
	done
	# shellcheck disable=SC2086
	deploy/plato-download.sh "$ROOT" $patterns
	ln -s libfreetype.so.6 libs/libfreetype.so
	ln -s libharfbuzz.so.0 libs/libharfbuzz.so
fi

[ "$1" = --libs-only ] && exit 0
kindle_libs
cargo zigbuild --target-dir "$ROOT/target" --release --target "$KINDLE_TARGET.${KINDLE_GLIBC}" -p titos
# The rescue screen titos.sh shows when Titos keeps crashing (apps/rescue): profile `app` like the
# other apps on the ui crate (panic aborts, smaller), into target/<triple>/app/.
cargo zigbuild --target-dir "$ROOT/target" --profile app --target "$KINDLE_TARGET.${KINDLE_GLIBC}" -p rescue --bin titos-rescue
