#! /bin/sh
# Run the Titos UI on the PC (SDL2), emulating a Kindle Oasis 3, in apps/home/emulator-data/:
# its library, settings and feeds, with links to assets/ and system/ as on the Kindle.
set -e
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
DATA=$ROOT/apps/home/emulator-data
mkdir -p "$DATA"
cd "$DATA"
for d in fonts icons css hyphenation-patterns resources suggest ; do
	[ -e "$d" ] || ln -s "../../../assets/$d" "$d"
done
[ -e scripts ] || ln -s ../../../system/scripts scripts
[ -e apps ] || ln -s ../../../system/apps apps
# Titos' settings (an old Settings.toml here is moved to titos.toml when Titos starts).
if ! [ -e titos.toml ] && ! [ -e Settings.toml ]; then
	cat <<- EOF2 > titos.toml
	[home]
	library = 0
	[[home.libraries]]
	name = "Example"
	path = "$PWD"
	mode = "database"
	EOF2
fi
[ -d "$ROOT/assets/fonts/fallback" ] || "$ROOT/tools/fetch-fallback-fonts.sh"
cargo run -p titos --features emulator --bin titos-emulator -- "$@"
