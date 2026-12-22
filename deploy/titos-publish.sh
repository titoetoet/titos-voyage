#! /bin/sh
# Upload the release in target/titos-release/ (mise run titos:release) where the Kindles look for
# updates (docs/titos/UPDATE.md §3). The manifest goes last: a Kindle never sees a manifest whose
# tarball isn't there yet.
#
#   TITOS_RELEASE_DEST=github:OWNER/REPO   a GitHub release vVERSION-bBUILD (gh, logged in); the
#                                         Kindle's [update] url is then
#                                         https://github.com/OWNER/REPO/releases/latest/download/
#   TITOS_RELEASE_DEST=host:/srv/titos/     anything rsync takes; the Kindle's url is where it's served
#
# Only a build higher than the published one goes up: the Kindles take nothing else, and a lower
# "latest" tells them all they are up to date. Not knowing what is published counts as a no.
#   TITOS_PUBLISHED_MANIFEST=path or URL   where to read the published manifest instead
#   TITOS_PUBLISH_FIRST=1                  nothing is published there yet: don't look
#   TITOS_RELEASE_OUT                      another release folder than target/titos-release/
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${TITOS_RELEASE_OUT:-$ROOT/target/titos-release}
DEST=$TITOS_RELEASE_DEST

[ -n "$DEST" ] || { echo "TITOS_RELEASE_DEST: github:OWNER/REPO or an rsync destination." >&2; exit 1; }
# One package: `oasis2`, the soft-float build, the name the Voyages already installed ask for.
set -- "$OUT"/titos-*.tar.gz
[ -f "$1" ] || { echo "No release in $OUT: MISE_ENV=kv mise run titos:release." >&2; exit 1; }
for p in "$@"; do
	case $p in
		*-oasis2.tar.gz) ;;
		*) echo "${p##*/} isn't the Voyage's package (oasis2), the only one released here." >&2; exit 1 ;;
	esac
done
PKG=$1
MANIFEST=$OUT/latest.json
[ -f "$MANIFEST" ] || MANIFEST=$OUT/beta.json
[ -f "$MANIFEST" ] || { echo "Missing the manifest in $OUT." >&2; exit 1; }
FILES=
for p in "$@"; do
	[ -f "$p.minisig" ] || { echo "Missing the signature of $p." >&2; exit 1; }
	FILES="$FILES $p $p.minisig"
	# Made with TITOS_RELEASE_DIRTY=1: not what is on main.
	case $DEST in
		github:*) python3 -I -c 'import json,sys; sys.exit(json.load(open(sys.argv[1]))["trial"] is not False)' "${p%.tar.gz}.json" 2> /dev/null ||
			{ echo "$p is a trial package (TITOS_RELEASE_DIRTY=1), or not made by titos-package.sh: not for GitHub." >&2; exit 1; } ;;
	esac
done
# The commit the packages were built from (titos-package.sh), one for all of them: the release's
# tag goes there. Without it GitHub tags the tip of main, which may have moved on since the build
# (in CI the approval comes after it).
# shellcheck disable=SC2046 # one path per package
COMMIT=$(python3 -I -c '
import json, re, sys
commits = {json.load(open(p[:-len(".tar.gz")] + ".json")).get("commit", "") for p in sys.argv[1:]}
c = commits.pop() if len(commits) == 1 else ""
print(c if re.fullmatch("[0-9a-f]{40}", c) else "")' "$@" 2> /dev/null) || COMMIT=
PLATFORMS=$(python3 -I -c 'import json,sys; print(" ".join(json.load(open(sys.argv[1]))["packages"]))' "$MANIFEST")
[ "$PLATFORMS" = oasis2 ] || { echo "$MANIFEST names other packages than the Voyage's (oasis2): $PLATFORMS." >&2; exit 1; }

# titos-0.1.0-b1234-oasis2.tar.gz → v0.1.0-b1234
TAG=v$(basename "$PKG" | sed 's/^titos-\(.*-b[0-9]*\)-.*$/\1/')

# The published manifest, as the Kindles read it.
published() {
	from=$TITOS_PUBLISHED_MANIFEST
	if [ -z "$from" ]; then
		case $DEST in
			github:*) from=https://github.com/${DEST#github:}/releases/latest/download/${MANIFEST##*/} ;;
			*) rsync -q "${DEST%/}/${MANIFEST##*/}" "$1"; return ;;
		esac
	fi
	case $from in
		*://*) curl -fsSL --retry 3 --max-time 60 -o "$1" "$from" ;;
		*) cp "$from" "$1" ;;
	esac
}
build_of() {
	python3 -I -c 'import json,sys; b=json.load(open(sys.argv[1]))["build"]; assert type(b) is int and b > 0, b; print(b)' "$1"
}

BUILD=$(build_of "$MANIFEST") || { echo "No build number in $MANIFEST." >&2; exit 1; }
[ "${TAG##*-b}" = "$BUILD" ] || { echo "$PKG isn't build $BUILD, the one in $MANIFEST." >&2; exit 1; }
if [ "$TITOS_PUBLISH_FIRST" = 1 ]; then
	echo "TITOS_PUBLISH_FIRST=1: not comparing build $BUILD with a published one."
else
	TMP=$(mktemp)
	trap 'rm -f "$TMP"' EXIT
	published "$TMP" || { echo "Can't read the published manifest: not publishing (TITOS_PUBLISH_FIRST=1 if nothing is published yet)." >&2; exit 1; }
	NOW=$(build_of "$TMP" 2> /dev/null) || { echo "No build number in the published manifest: not publishing." >&2; exit 1; }
	[ "$BUILD" -gt "$NOW" ] || { echo "Build $BUILD isn't higher than the published build $NOW: not publishing. Is this checkout up to date?" >&2; exit 1; }
	echo "Published: build $NOW. This one: build $BUILD."
fi

case $DEST in
	github:*)
		REPO=${DEST#github:}
		# releases/latest/ never points at a prerelease: the beta channel needs its own host.
		[ "${MANIFEST##*/}" = latest.json ] || { echo "Beta releases: an rsync destination, not GitHub." >&2; exit 1; }
		# Created as a draft with the tarball first, published with the manifest: "latest"
		# only ever points at a complete release.
		# shellcheck disable=SC2086 # paths without spaces
		[ -n "$COMMIT" ] || { echo "The packages don't say which commit they are (or not the same one): mise run titos:package." >&2; exit 1; }
		gh release create "$TAG" --repo "$REPO" --target "$COMMIT" --draft --title "Titos $TAG" --notes-file /dev/null $FILES
		gh release upload "$TAG" --repo "$REPO" "$MANIFEST"
		gh release edit "$TAG" --repo "$REPO" --draft=false --latest
		;;
	*)
		# shellcheck disable=SC2086
		rsync -v $FILES "$DEST"
		rsync -v "$MANIFEST" "$DEST"
		;;
esac
echo "Published $TAG to $DEST."
