#! /bin/sh
# Package a Titos release (mise run titos:package, after titos:dist and apps:dist) into
# target/titos-release/: the unsigned tarball and titos-….json, what titos-sign.sh needs to know
# about it. No key here: in CI this runs in the job with all the third-party build code, and
# titos-sign.sh in another one (.github/workflows/release.yml, docs/titos/UPDATE.md §3, §10).
# deploy/titos-release.sh does both on the computer.
#
# One version for the whole system: the tarball holds titos/ (apps/home/dist/) and a folder per
# app on the ui crate (apps/<app>/dist/, the apps of apps/multicall), installed on the Kindle in
# /var/local/<app> (system/scripts/install-update.sh). The files that are the same in several
# folders (fonts, libraries, the apps' shared binary) are hard links in the tarball
# (deploy/release-link.py), as kindle-dedupe.sh leaves them on the Kindle. What
# deploy/app-deploy.sh does for an app from the computer goes in titos/scripts/ for
# post-update.sh: its app.conf, its kpm launcher.
#
#   TITOS_RELEASE_DIRTY=1 allow uncommitted changes, or a dist/ of another commit than HEAD (for
#                         trying it out: titos-publish.sh won't put that package on GitHub)
#   TITOS_RELEASE_DIST, TITOS_RELEASE_OUT  another Titos dist/ or output folder (trying updates out)
#   TITOS_RELEASE_APPS    the apps in it (default: those of apps/multicall; "" for Titos alone)
#
# One package per ABI (home::version::PLATFORM), from KINDLE_TARGET (deploy/target.sh): `oasis3`,
# hard-float (Oasis 3, Paperwhite 12), and `oasis2`, soft-float (MISE_ENV=koa2): the Oasis 2 and the
# Voyage (the name stays: Kindles already installed ask for it). Package one, then
# build the other's dist and package it too: the other platform's package of the same commit
# stays, anything else goes.
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
DIST=${TITOS_RELEASE_DIST:-$ROOT/apps/home/dist}
OUT=${TITOS_RELEASE_OUT:-$ROOT/target/titos-release}
# shellcheck disable=SC1091
. "$ROOT/deploy/target.sh"
case $KINDLE_TARGET in
	*gnueabihf) PLATFORM=oasis3 FLOAT=hard ;;
	*gnueabi) PLATFORM=oasis2 FLOAT=soft ;;
	*) echo "KINDLE_TARGET $KINDLE_TARGET: no Titos platform for it." >&2; exit 1 ;;
esac

[ -f "$DIST/VERSION" ] || { echo "No $DIST/VERSION: mise run titos:dist." >&2; exit 1; }
read -r VERSION BUILD GIT < "$DIST/VERSION"
case $GIT in
	*-dirty) [ "$TITOS_RELEASE_DIRTY" = 1 ] || { echo "dist/ was built with uncommitted changes ($GIT): commit, then release." >&2; exit 1; } ;;
esac
case $(git -C "$ROOT" rev-parse HEAD) in
	"${GIT%-dirty}"*) ;;
	*) [ "$TITOS_RELEASE_DIRTY" = 1 ] || { echo "dist/ was built from $GIT, not from HEAD: mise run titos:dist." >&2; exit 1; } ;;
esac
[ "$BUILD" -gt 0 ] 2> /dev/null || { echo "Bad build number in dist/VERSION: $BUILD" >&2; exit 1; }
if [ "${TITOS_RELEASE_APPS+set}" = set ]; then
	APPS=$TITOS_RELEASE_APPS
else
	APPS=$(sed -n 's/^ *("\([a-z-]*\)", .*/\1/p' "$ROOT/apps/multicall/src/main.rs")
fi
for a in $APPS; do
	[ -x "$ROOT/apps/$a/dist/$a" ] || { echo "No apps/$a/dist: mise run apps:dist." >&2; exit 1; }
	# Built before Titos' dist: maybe older code than the rest of the release.
	if [ -n "$(find "$ROOT/apps/$a/dist/$a" ! -newer "$DIST/VERSION")" ] && [ "$TITOS_RELEASE_DIRTY" != 1 ]; then
		echo "apps/$a/dist is older than Titos' dist: mise run apps:dist." >&2
		exit 1
	fi
done

# The binaries must be the platform's ABI: a hard-float Titos in the oasis2 package would never
# start on the Oasis 2 (and the other way round).
for bin in "$DIST/titos" $(for a in $APPS; do echo "$ROOT/apps/$a/dist/$a"; done); do
	python3 -I "$ROOT/deploy/elf-float.py" "$bin" "$FLOAT" || exit 1
done
# The soft-float package is for the Voyage too, a Cortex-A9: no VFPv4 fused multiply-add, no
# integer divide in any of its binaries or libraries (deploy/elf-cpu.py), or it dies there with
# SIGILL.
if [ "$FLOAT" = soft ]; then
	# shellcheck disable=SC2046
	python3 -I "$ROOT/deploy/elf-cpu.py" "$DIST/titos" $(for a in $APPS; do echo "$ROOT/apps/$a/dist/$a"; done) \
		$(find "$DIST" $(for a in $APPS; do echo "$ROOT/apps/$a/dist"; done) -name '*.so*' -type f 2> /dev/null) || exit 1
fi

PKG=titos-$VERSION-b$BUILD-$PLATFORM
NAME=$PKG.tar.gz
mkdir -p "$OUT"
rm -rf "$OUT/stage"
# The manifest is titos-sign.sh's to write, for the packages there are by then.
python3 -I - "$OUT" "$BUILD" "$GIT" "$PLATFORM" <<'EOF'
import glob, json, os, sys
out, build, git, platform = sys.argv[1:]
keep = set()
for path in glob.glob(os.path.join(glob.escape(out), "titos-*.json")):
    info = json.load(open(path))
    if (info["build"], info["git"]) == (int(build), git) and info["platform"] != platform:
        base = path[:-len(".json")]
        keep |= {path, base + ".tar.gz", base + ".tar.gz.minisig"}
for path in glob.glob(os.path.join(glob.escape(out), "titos-*")):
    if path not in keep:
        os.unlink(path)
for name in ("latest.json", "beta.json"):
    if os.path.exists(os.path.join(out, name)):
        os.unlink(os.path.join(out, name))
EOF
STAGE=$OUT/stage
mkdir -p "$STAGE/titos"

# Same files as titos:deploy: never the Kindle's own settings, metadata or log. Through a file,
# not a pipe: sh has no pipefail, a failing first tar would go unnoticed.
tar -C "$DIST" -cf "$OUT/dist.tar" --exclude titos.toml --exclude Settings.toml --exclude Settings.toml.old \
	--exclude .metadata.json --exclude info.log .
tar -C "$STAGE/titos" -xf "$OUT/dist.tar"
rm -f "$OUT/dist.tar"
mkdir -p "$STAGE/titos/scripts/app-conf" "$STAGE/titos/scripts/kpm" "$STAGE/titos/apps"
for a in $APPS; do
	mkdir -p "$STAGE/$a"
	cp -a "$ROOT/apps/$a/dist/." "$STAGE/$a/"
	conf=$ROOT/apps/$a/contrib/app.conf
	cp "$conf" "$STAGE/titos/scripts/app-conf/$a.conf"
	# shellcheck disable=SC2016 # expanded by that shell
	TITOS_APP=$(sh -c 'TITOS_APP= ; . "$1" ; echo "$TITOS_APP"' - "$conf")
	# shellcheck disable=SC2016
	KPM=$(sh -c 'KPM= ; . "$1" ; echo "$KPM"' - "$conf")
	# Titos' Applications menu, as app-deploy.sh puts it.
	if [ -n "$TITOS_APP" ]; then cp "$ROOT/apps/$a/contrib/titos-app.sh" "$STAGE/titos/apps/$TITOS_APP"; fi
	if [ -n "$KPM" ]; then cp "$ROOT/system/applications/$a.sh" "$STAGE/titos/scripts/kpm/$a.sh"; fi
done
cp "$ROOT/system/kpm-app.sh" "$STAGE/titos/scripts/"
[ -z "$(find "$STAGE" -type l)" ] || { echo "Links in the release: $(find "$STAGE" -type l | head -3)" >&2; exit 1; }

# Identical files hard-linked, and the size once unpacked (KB): the Kindle checks it has the room.
UNPACKED=$(python3 -I "$ROOT/deploy/release-link.py" "$STAGE")

# Owned by root, as the Kindle extracts it; gzip -n: the same dist/ gives the same tarball.
# shellcheck disable=SC2086 # app names have no spaces
tar -C "$STAGE" -cf "$OUT/$NAME.tar" --owner=0 --group=0 --numeric-owner --sort=name titos $APPS
gzip -9 -n -c "$OUT/$NAME.tar" > "$OUT/$NAME"
rm -f "$OUT/$NAME.tar"
# Read back: as many entries as the stage has.
# shellcheck disable=SC2086
[ "$(tar -tzf "$OUT/$NAME" | wc -l)" -eq "$(cd "$STAGE" && find titos $APPS | wc -l)" ] ||
	{ echo "The package doesn't hold the whole stage." >&2; exit 1; }
rm -rf "$STAGE"

# The whole commit id: titos-publish.sh tags it, not whatever main is by then.
COMMIT=$(git -C "$ROOT" rev-parse HEAD)
python3 -I - "$OUT/$PKG.json" "$COMMIT" "$VERSION" "$BUILD" "$GIT" "$PLATFORM" "$(sha256sum "$OUT/$NAME" | cut -d ' ' -f 1)" \
	"$(stat -c %s "$OUT/$NAME")" "$UNPACKED" "$TITOS_RELEASE_DIRTY" <<'EOF'
import json, sys
path, commit, version, build, git, platform, sha, size, unpacked, dirty = sys.argv[1:]
with open(path, "w") as f:
    json.dump({"version": version, "build": int(build), "git": git, "commit": commit, "platform": platform, "sha256": sha,
               "size": int(size), "unpacked": int(unpacked), "trial": dirty == "1"}, f, indent=2)
    f.write("\n")
EOF

# shellcheck disable=SC2086
echo "Packaged Titos $VERSION build $BUILD ($GIT), $PLATFORM, with:" $APPS "($UNPACKED KB unpacked): $OUT/$NAME"
