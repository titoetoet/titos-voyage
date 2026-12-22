#! /bin/sh

# Titos: the prebuilt assets come from the upstream Plato release, kept in deploy/.
#   deploy/plato-download.sh <dest> <pattern>…   unzips the matching files into <dest>.
set -e
cd "$(dirname "$0")"
dest=$1
shift
version=${PLATO_VERSION:-0.9.45}
# GitHub's own digest of the asset: gh api repos/baskerville/plato/releases/tags/0.9.45
sha256=${PLATO_SHA256:-d89b828ff02ae2c835e14476be58b5475c612310a101dae00ad367935cece8cb}
archive="plato-${version}.zip"
./fetch.sh "https://github.com/baskerville/plato/releases/download/${version}/${archive}" "$archive" "$sha256"
unzip -o -q "$archive" "$@" -d "$dest"
