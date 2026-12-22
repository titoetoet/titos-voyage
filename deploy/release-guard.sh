#! /bin/sh
# Refuse to release anything but what is on GitHub's main: HEAD must be origin/main, fetched now
# (deploy/titos-release.sh; first thing in `mise run titos:release` and .github/workflows/release.yml).
#
# The build number is a commit count (apps/home/dist.sh): a checkout that is behind makes a lower
# one, a branch makes one that a different commit of main will have too. titos-publish.sh checks
# the number itself against the published release.
#
#   TITOS_RELEASE_DIRTY=1   go on anyway (for trying it out, never for a release)
set -e
cd "$(dirname "$0")/.."

if [ "$TITOS_RELEASE_DIRTY" = 1 ]; then
	echo "TITOS_RELEASE_DIRTY=1: not checking that this is origin/main. Not for a release." >&2
	exit 0
fi
# FETCH_HEAD, not origin/main: what the server has, whatever refspec this checkout has.
git fetch -q origin main || { echo "Can't fetch origin/main: not releasing without knowing what main is." >&2; exit 1; }
MAIN=$(git rev-parse --verify FETCH_HEAD)
HEAD=$(git rev-parse --verify HEAD)
[ "$HEAD" = "$MAIN" ] && exit 0
BEHIND=$(git rev-list --count "$HEAD..$MAIN" 2> /dev/null) || BEHIND='?'
AHEAD=$(git rev-list --count "$MAIN..$HEAD" 2> /dev/null) || AHEAD='?'
echo "HEAD ($(git rev-parse --short HEAD)) isn't origin/main ($(git rev-parse --short "$MAIN")): $BEHIND commits behind, $AHEAD ahead. Release from an up-to-date main." >&2
exit 1
