#! /bin/sh
# The parts of assets/ that aren't in the repository, downloaded when they're missing: Plato's
# hyphenation patterns and resources (deploy/plato-download.sh) and the fallback fonts. For dist/
# (apps/home/dist.sh) and the emulator (titos:smoke lays its pages out with the patterns).
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
A=$ROOT/assets
[ -d "$A/resources" ] || "$ROOT/deploy/plato-download.sh" "$A" 'resources/*'
[ -d "$A/hyphenation-patterns" ] || "$ROOT/deploy/plato-download.sh" "$A" 'hyphenation-patterns/*'
[ -d "$A/fonts/fallback" ] || "$ROOT/tools/fetch-fallback-fonts.sh"
