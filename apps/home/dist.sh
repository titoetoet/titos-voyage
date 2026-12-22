#! /bin/sh
# Assemble apps/home/dist/, installed in /var/local/titos by `mise run titos:deploy`, from the
# binaries (titos, titos-rescue), assets/ (fonts, icons, css, keyboard layouts, hyphenation,
# resources), system/scripts, system/apps (Titos' app launchers) and system/titos.sh.
set -e
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
A=$ROOT/assets
cd "$ROOT/apps/home"

STRIP=${STRIP:-llvm-strip}
PATCHELF=${PATCHELF:-patchelf}
# shellcheck disable=SC1091
. "$ROOT/deploy/target.sh"

"$ROOT/deploy/assets.sh"

# The version Titos shows and updates compare (apps/home/src/version.rs, docs/titos/UPDATE.md §3):
# the build number is the commit count plus 1574 (TITOS_BUILD set: that one, to try an update on
# the Kindle), the commit gets "-dirty" with uncommitted changes. 1574: the history was made one
# commit on 2026-12-12, after release b1574; builds must keep growing for the Kindles to update.
TITOS_VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
TITOS_BUILD=${TITOS_BUILD:-$((1574 + $(git -C "$ROOT" rev-list --count HEAD)))}
TITOS_GIT=$(git -C "$ROOT" rev-parse --short HEAD)
[ -z "$(git -C "$ROOT" status --porcelain --untracked-files=no)" ] || TITOS_GIT=$TITOS_GIT-dirty
export TITOS_BUILD TITOS_GIT
./build.sh

rm -Rf dist
mkdir -p dist/libs

for lib in $KINDLE_LIBS ; do
	cp -L "$KINDLE_LIBS_DIR/$lib" dist/libs/
done

cp -R "$A/hyphenation-patterns" "$A/icons" "$A/resources" "$A/fonts" "$A/css" "$A/suggest" dist
cp -R "$ROOT/system/scripts" dist
find dist/css -name '*-user.css' -delete
find dist/hyphenation-patterns -name '*.bounds' -delete
# /var/local on the Kindle is only 232 MB. Titos reads *.standard.bincode.zst (6.7 MB → 1.5 MB).
# The patterns never change: compressed once, kept by content in target/.
ZST=$ROOT/target/hyphenation-zst-19
mkdir -p "$ZST"
for f in dist/hyphenation-patterns/*.standard.bincode ; do
	h=$(sha256sum < "$f" | cut -d ' ' -f 1)
	if ! [ -f "$ZST/$h" ] ; then
		zstd -q -f -19 -o "$ZST/$h.$$" "$f"
		mv "$ZST/$h.$$" "$ZST/$h"
	fi
	cp "$ZST/$h" "$f.zst"
	rm "$f"
done
# Fallback fonts of ancient and notation scripts nobody reads on this Kindle (4.6 MB); a missing
# fallback font only leaves those glyphs blank.
for f in NotoSansSignWriting-Regular.otf NotoSerifKhitanSmallScript-Regular.otf \
	NotoSansCuneiform-Regular.otf NotoSansEgyptianHieroglyphs-Regular.otf \
	NotoSansAnatolianHieroglyphs-Regular.otf NotoSerifGrantha-Regular.otf ; do
	rm -f "dist/fonts/fallback/$f"
done

cp "$ROOT/target/$KINDLE_TARGET/release/titos" dist/
cp "$ROOT/target/$KINDLE_TARGET/app/titos-rescue" dist/
cp "$ROOT/system/titos.sh" contrib/app.toml contrib/titos-sample.toml dist/
cp -R "$ROOT/system/apps" dist/
cp "$ROOT/LICENSE-AGPLv3" "$ROOT/NOTICE.md" dist/
# The installer and the hard-linker go with every release: an update installs with the scripts
# it brings (docs/titos/UPDATE.md §5).
cp "$ROOT/deploy/kindle-install.sh" "$ROOT/deploy/kindle-dedupe.sh" dist/scripts/
# What Titos puts on /mnt/us (scripts/kindle-setup.sh) and the boot job, so that a release
# installs on a Kindle that has never seen the computer (system/install/Titos.sh).
mkdir -p dist/scripts/kindle
cp "$ROOT/system/custom-mode.sh" "$ROOT/system/kaf-holder.lua" "$ROOT/system/progress.sh" \
	"$ROOT/system/kpm-app.sh" "$ROOT/system/upstart/titos.conf" dist/scripts/kindle/
cp -R "$ROOT/system/progress" dist/scripts/kindle/
cp "$ROOT/system/emergency.sh" dist/scripts/kindle/titos-autostart.sh
cp "$ROOT/system/applications/titos.sh" dist/scripts/kindle/titos-launcher.sh
# "Titos" in the Library (kindle-setup.sh), with the install page's icon in its header.
sed "s|@ICON@|data:image/png;base64,$(base64 -w 0 "$ROOT/system/install/icon.png")|" \
	"$ROOT/system/library-titos.sh" > dist/scripts/kindle/library-titos.sh
# The Voyage's ext3 store (system/kv/): the installer makes it, kindle-setup.sh keeps it this version's.
mkdir -p dist/scripts/kv
cp "$ROOT/system/kv/store.sh" "$ROOT/system/kv/emergency.sh" dist/scripts/kv/
# "<version> <build> <commit>", for the scripts on the Kindle.
echo "$TITOS_VERSION $TITOS_BUILD $TITOS_GIT" > dist/VERSION

"$ROOT/deploy/check-scripts.sh" dist

$PATCHELF --remove-rpath dist/libs/*
$STRIP dist/titos dist/titos-rescue

echo "dist/ is ready: $(du -sh dist | cut -f 1)."
