#! /usr/bin/env bash

# Tito: MuPDF's source is only used for its fallback fonts (tools/fetch-fallback-fonts.sh).
declare -A urls=(
	["mupdf"]="https://casper.mupdf.com/downloads/archive/mupdf-1.27.0-source.tar.gz"
)

for name in "${@:-${!urls[@]}}" ; do
	url="${urls[$name]}"
	if [ ! "$url" ] ; then
		echo "Unknown library: ${name}." 1>&2
		exit 1
	fi
	echo "Downloading ${name}."
	if [ -d "$name" ]; then
		git ls-files -o --directory -z "$name" | xargs -0 rm -rf
	else
		mkdir "$name"
	fi
	wget -q --show-progress -O "${name}.tgz" "$url"
	tar -xz --strip-components 1 -C "$name" -f "${name}.tgz" && rm "${name}.tgz"
done
