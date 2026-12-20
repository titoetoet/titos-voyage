#! /bin/sh

# Titos: the prebuilt assets come from the upstream Plato release, kept in deploy/.
#   deploy/plato-download.sh <dest> <pattern>…   unzips the matching files into <dest>.
set -e
cd "$(dirname "$0")"
dest=$1
shift
version=${PLATO_VERSION:-0.9.45}
archive="plato-${version}.zip"
if ! [ -e "$archive" ] ; then
	info_url="https://api.github.com/repos/baskerville/plato/releases/tags/${version}"
	echo "Downloading ${archive}."
	release_url=$(wget -q -O - "$info_url" | jq -r ".assets[] | select(.name == \"$archive\").browser_download_url")
	wget -q --show-progress "$release_url"
fi
unzip -o -q "$archive" "$@" -d "$dest"
