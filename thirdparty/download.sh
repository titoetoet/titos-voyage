#! /usr/bin/env bash

# Tito: MuPDF's source is only used for its fallback fonts (tools/fetch-fallback-fonts.sh).
set -e
fetch=$(cd "$(dirname "$0")/../deploy" && pwd)/fetch.sh
declare -A urls=(
	["mupdf"]="https://casper.mupdf.com/downloads/archive/mupdf-1.27.0-source.tar.gz"
)
declare -A sha256=(
	["mupdf"]="ae2442416de499182d37a526c6fa2bacc7a3bed5a888d113ca04844484dfe7c6"
)

for name in "${@:-${!urls[@]}}" ; do
	url="${urls[$name]}"
	if [ ! "$url" ] ; then
		echo "Unknown library: ${name}." 1>&2
		exit 1
	fi
	"$fetch" "$url" "${name}.tgz" "${sha256[$name]}"
	if [ -d "$name" ]; then
		git ls-files -o --directory -z "$name" | xargs -0 rm -rf
	else
		mkdir "$name"
	fi
	tar -xz --strip-components 1 -C "$name" -f "${name}.tgz" && rm "${name}.tgz"
done
