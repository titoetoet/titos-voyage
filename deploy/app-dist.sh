#! /bin/sh
# Build an app on the ui crate for the Kindle and assemble <app>/dist/, copied to /var/local/<app>
# by `mise run <app>:deploy` (deploy/app-deploy.sh). One script for all the apps:
#   deploy/app-dist.sh notes            # build + dist
#   deploy/app-dist.sh --build notes    # build only (`mise run notes:build`)
#
# What differs between the apps is in <app>/contrib/app.conf (shell variables, see
# calculator/contrib/app.conf). dist/ holds:
# - the binary (stripped), contrib/app.toml, Titos' licence and the app's EXTRA files;
# - the launcher <app>.sh: contrib/<app>.sh when the app has its own (Audiobooks), otherwise
#   made from system/app-launcher.sh;
# - copies of Titos' libraries, fonts (+ the app's FALLBACK fonts) and icons: the app runs
#   without Titos installed (`mise run kindle:dedupe` hard-links them back to Titos' on the Kindle).
# Everything is copied, never linked: `find dist -type l` stays empty (a link would be followed
# by a later `rm`/`zstd` in place, or land dangling on the Kindle).
set -e

BUILD_ONLY=
[ "$1" = --build ] && { BUILD_ONLY=1; shift; }
ID=$1
ROOT=$(cd "$(dirname "$0")/.." && pwd)
[ -n "$ID" ] && [ -f "$ROOT/apps/$ID/contrib/app.conf" ] || { echo "Usage: $0 [--build] <app> (needs <app>/contrib/app.conf)" >&2; exit 2; }
cd "$ROOT/apps/$ID"

# Defaults, then the app's own values.
NAME=$ID
ABOUT=
FALLBACK="NotoSansSymbols2-Regular.otf"
EXTRA=
LIGHT=1
RETURN=back
SUGGEST=
# shellcheck disable=SC1091
. ./contrib/app.conf

# shellcheck disable=SC1091
. "$ROOT/deploy/target.sh"
STRIP=${STRIP:-llvm-strip}
PATCHELF=${PATCHELF:-patchelf}

# Build: armhf, glibc $KINDLE_GLIBC, Zig as the cross linker, profile `app` (Cargo.toml: panic
# aborts), into the workspace's target/<triple>/app/. FreeType and HarfBuzz come prebuilt in
# $ROOT/libs (deploy/plato-download.sh, see apps/home/build.sh).
ASSETS=$ROOT/assets
kindle_libs
# The apps listed in apps/multicall (APPS) share one binary, titos-apps, shipped as dist/<app>:
# byte-identical in every app's dist/, so kindle-dedupe.sh hard-links them (~25 MB saved on
# /var/local). It picks the app by the name it runs as. SINGLE=1 builds the app's own binary.
BIN=$ID
if [ -z "$SINGLE" ] && grep -q "(\"$ID\"," "$ROOT/apps/multicall/src/main.rs" ; then
	cargo zigbuild --target-dir "$ROOT/target" --profile app --target "$KINDLE_TARGET.${KINDLE_GLIBC}" -p titos-apps --bin titos-apps
	BIN=titos-apps
else
	cargo zigbuild --target-dir "$ROOT/target" --profile app --target "$KINDLE_TARGET.${KINDLE_GLIBC}" -p "$ID" --bin "$ID"
fi
[ -n "$BUILD_ONLY" ] && exit 0

rm -Rf dist
mkdir -p dist/libs dist/fonts/fallback dist/icons
for lib in $KINDLE_LIBS ; do
	cp -L "$KINDLE_LIBS_DIR/$lib" dist/libs/
done
# The ui crate loads these at startup; of the fallback fonts (other scripts), only the app's.
find -L "$ASSETS/fonts" -maxdepth 1 -type f \( -name 'NotoSans-*' -o -name 'NotoSerif-*' -o -name 'SourceCodeVariable-*' \
	-o -name 'VarelaRound-Regular.ttf' -o -name 'Cormorant-Regular.ttf' \) -exec cp -L {} dist/fonts/ \;
for f in $FALLBACK ; do
	if [ -e "$ASSETS/fonts/fallback/$f" ] ; then
		cp -L "$ASSETS/fonts/fallback/$f" dist/fonts/fallback/
	else
		echo "Warning: no fallback font $f in assets/fonts/fallback (tools/fetch-fallback-fonts.sh)." >&2
	fi
done
# Emoji as black lines on white (tools/emoji-images.py), drawn in place of the fonts' black shapes.
mkdir -p dist/fonts/emoji
cp -L "$ASSETS"/fonts/emoji/*.png dist/fonts/emoji/
# Icons: Titos' set, the one all the apps share.
cp -L "$ASSETS"/icons/ui-*.svg dist/icons/
# The word lists of the keyboard's suggestions (ui::suggest), for the apps that show them.
if [ -n "$SUGGEST" ] ; then
	mkdir -p dist/suggest
	cp -L "$ASSETS"/suggest/*.txt dist/suggest/
fi
cp -L "$ROOT/target/$KINDLE_TARGET/app/$BIN" "dist/$ID"
cp -L contrib/app.toml "$ROOT/LICENSE-AGPLv3" dist/
for e in $EXTRA ; do
	cp -L "${e%%:*}" "dist/${e#*:}"
done

# The launcher: the app's own, or the template with app.conf's values and hooks.
if [ -f "contrib/$ID.sh" ] ; then
	cp -L "contrib/$ID.sh" "dist/$ID.sh"
else
	# A sed replacement can't hold newlines or `&`, `|`: escape them.
	esc() { printf '%s' "$1" | sed -e 's/[&|\\]/\\&/g' -e '$!s/$/\\/'; }
	about=$(printf '%s\n' "$ABOUT" | sed -e '/^$/d' -e 's/^/# /')
	[ -n "$about" ] || about="#"
	awk -v pre="contrib/launcher-prestart.sh" -v post="contrib/launcher-poststop.sh" '
		function include(file,   line, n) {
			n = 0
			while ((getline line < file) > 0) {
				# The hook files start with a comment for whoever reads them: keep it.
				print line; n++
			}
			close(file)
		}
		$0 == "@PRESTART@" { include(pre); next }
		$0 == "@POSTSTOP@" { include(post); next }
		{ print }' "$ROOT/system/app-launcher.sh" |
	sed -e "s|@ID@|$(esc "$ID")|g" -e "s|@NAME@|$(esc "$NAME")|g" -e "s|@LIGHT@|$(esc "$LIGHT")|g" \
		-e "s|@RETURN@|$(esc "$RETURN")|g" -e "s|^@ABOUT@\$|$(esc "$about")|" > "dist/$ID.sh"
fi
chmod +x "dist/$ID.sh"
"$ROOT/deploy/check-scripts.sh" dist

$PATCHELF --remove-rpath dist/libs/*
$STRIP "dist/$ID"

links=$(find dist -type l)
[ -z "$links" ] || { echo "dist/ must hold copies, not links: $links" >&2; exit 1; }
echo "dist/ is ready: $(du -sh dist | cut -f 1)."
