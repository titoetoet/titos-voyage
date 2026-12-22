# deploy/target.sh – the Kindle build target, sourced by the build and dist scripts ($ROOT set).
# shellcheck shell=sh disable=SC2034  # sourced: the variables are used by the scripts that source it
#
# Hard-float firmware (default; >= 5.16.3: Oasis 3 on 5.18.2, Paperwhite 12 on 5.20.2):
# arm-unknown-linux-gnueabihf, Plato's prebuilt armhf libraries in libs/ (apps/home/build.sh
# downloads them).
#
# Kindle Oasis 2 and Voyage (MISE_ENV=koa2, mise.koa2.toml; MISE_ENV=kv, mise.kv.toml): FW
# 5.16.2.1.1 and 5.13.6 are their last firmwares and they are soft-float (/lib/ld-linux.so.3):
# KINDLE_TARGET=armv7-unknown-linux-gnueabi, one build for both, the FPU still used through
# .cargo/config.toml ("softfp", Cortex-A9 baseline), FreeType and HarfBuzz built by
# deploy/build-softfloat-libs.sh (libs-softfloat/).
# The scripts that source this take the binaries from $ROOT/target, where cargo puts them unless
# told otherwise: with CARGO_TARGET_DIR set the build goes elsewhere and what is copied from
# $ROOT/target is an old binary; a target that is a link is shared with another checkout, whose
# build it may hold. Either would end up in a dist/, on the Kindle or in a release.
# A cargo config can send the build elsewhere too ([build] target-dir): every cargo call of these
# scripts says --target-dir "$ROOT/target", which wins over all of them.
if [ -n "${CARGO_TARGET_DIR:-}${CARGO_BUILD_TARGET_DIR:-}" ]; then
	echo "CARGO_TARGET_DIR is set (${CARGO_TARGET_DIR:-$CARGO_BUILD_TARGET_DIR}): the binaries are taken from $ROOT/target, which that build wouldn't touch. Unset it." >&2
	exit 1
fi
if [ -L "$ROOT/target" ]; then
	echo "$ROOT/target is a link (to $(readlink "$ROOT/target")): it may hold another checkout's build. Remove the link: this checkout needs a target/ of its own." >&2
	exit 1
fi

KINDLE_GLIBC=${KINDLE_GLIBC:-2.19}
KINDLE_TARGET=${KINDLE_TARGET:-arm-unknown-linux-gnueabihf}
case $KINDLE_TARGET in
	*gnueabihf)
		KINDLE_LIBS_DIR=$ROOT/libs
		KINDLE_LIBS="libz.so.1 libbz2.so.1.0 libpng16.so.16 libfreetype.so.6 libharfbuzz.so.0" ;;
	*)
		KINDLE_LIBS_DIR=$ROOT/libs-softfloat
		KINDLE_LIBS="libfreetype.so.6 libharfbuzz.so.0" ;;
esac

# Makes sure the C libraries of the target are there.
kindle_libs() {
	case $KINDLE_TARGET in
		*gnueabihf) [ -e "$KINDLE_LIBS_DIR/libharfbuzz.so" ] && return 0 ;;
		# Soft-float: built for the Cortex-A9 (build-softfloat-libs.sh), else built again.
		*) [ -e "$KINDLE_LIBS_DIR/libharfbuzz.so" ] && [ "$(cat "$KINDLE_LIBS_DIR/.cpu" 2> /dev/null)" = cortex_a9 ] && return 0 ;;
	esac
	case $KINDLE_TARGET in
		*gnueabihf) "$ROOT/apps/home/build.sh" --libs-only ;;
		*) KINDLE_GLIBC=$KINDLE_GLIBC "$ROOT/deploy/build-softfloat-libs.sh" ;;
	esac
}
