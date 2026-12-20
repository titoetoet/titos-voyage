#! /bin/sh
# Copy the fallback fonts (CJK, Arabic, Indic, emoji…) from the MuPDF source tree
# into assets/fonts/fallback/. Titos loads them from files.
# The list of names comes from `fallback_font_name` in crates/graphics/src/font/mod.rs.
set -e

cd "$(dirname "$0")/.."

[ -e thirdparty/mupdf/resources/fonts ] || (cd thirdparty && ./download.sh mupdf)

mkdir -p assets/fonts/fallback
grep -o '"[A-Za-z0-9-]*\.\(otf\|ttf\)"' crates/graphics/src/font/mod.rs | tr -d '"' | sort -u |
while read -r name; do
	src=$(find thirdparty/mupdf/resources/fonts -name "$name" | head -n 1)
	if [ -z "$src" ]; then
		echo "Missing fallback font: $name" >&2
		exit 1
	fi
	cp "$src" assets/fonts/fallback/
done

echo "$(find assets/fonts/fallback -type f | wc -l) fallback fonts in assets/fonts/fallback."
