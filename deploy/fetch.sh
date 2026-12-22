#! /bin/sh
# Download a third-party file and check it against the sha256 written in the script that wants it:
# what comes in here ends up in the signed package, run as root on the Kindles.
#   deploy/fetch.sh <url> <file> <sha256>
# A <file> that is there already (an earlier run, the CI cache) is checked the same way, and
# removed and downloaded again when it's another one. <file> only ever appears whole and checked.
# A new version: read its hash from upstream's release page, not only from the error below.
set -e
[ $# = 3 ] || { echo "Usage: $0 <url> <file> <sha256>" >&2; exit 2; }
URL=$1 FILE=$2 WANT=$3

sum() { sha256sum < "$1" | cut -d ' ' -f 1; }

if [ -e "$FILE" ]; then
	[ "$(sum "$FILE")" = "$WANT" ] && exit 0
	echo "$FILE isn't the one expected ($WANT): removed, downloading it again." >&2
	# Now, not after the download: if that fails, nothing is left for a script to pick up unchecked.
	rm -f "$FILE"
fi
echo "Downloading $URL"
trap 'rm -f "$FILE.part"' EXIT
curl -fsSL --retry 3 --connect-timeout 30 -o "$FILE.part" "$URL" || { echo "Can't download $URL." >&2; exit 1; }
GOT=$(sum "$FILE.part")
[ "$GOT" = "$WANT" ] || { echo "$URL: sha256 $GOT, expected $WANT. Not used." >&2; exit 1; }
mv -f "$FILE.part" "$FILE"
